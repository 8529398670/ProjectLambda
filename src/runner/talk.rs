//! The talk with one lambda: input in, output back, until its answer is there. It is the
//! same for every runner.

use std::collections::VecDeque;
use std::io;
use std::sync::mpsc::{ Receiver , Sender , SyncSender , TryRecvError , channel , sync_channel };
use std::thread;
use std::time::{ Duration , Instant };

use zeroize::Zeroizing;

use super::{ End , Limits , Outcome , Stop };

/// How many pieces of output can wait to be read. The lambda waits with the rest.
const WAITING: usize = 16;

/// How much a lambda can write before its first call. It waits with the rest.
const EARLY_LIMIT: usize = 1_000_000;

/// How long the input of a call can still be on its way when the answer is there.
const INPUT_WAIT: Duration = Duration::from_millis( 100 );

/// How often a call looks whether it has to stop.
const LOOKS: Duration = Duration::from_millis( 200 );

/// How long a lambda has to stay after its start to count as one that runs.
const STAYS: Duration = Duration::from_secs( 1 );

/// What comes from a lambda.
pub( super ) enum Event {
	/// It runs.
	Ready ,
	Stdout( Vec<u8> ) ,
	Stderr( Vec<u8> ) ,
	/// The input is written, all of it or not.
	Taken( bool ) ,
	/// Always the last one, with the most memory it used where that is known.
	Ended( End , Option<u64> ) ,
}

/// The host's end of the talk.
pub( super ) struct Talk {
	inputs: Sender<Zeroizing<Vec<u8>>> ,
	events: Receiver<Event> ,
	/// What came before anybody listened.
	early: VecDeque<Event> ,
	is_warm: bool ,
	is_over: bool ,
}

/// The lambda's end.
pub( super ) struct Ends {
	/// Closed when there will be no more calls.
	pub inputs: Receiver<Zeroizing<Vec<u8>>> ,
	pub events: SyncSender<Event> ,
}

impl Talk {
	pub fn new( is_warm: bool ) -> ( Self , Ends ) {
		let ( ( inputs , get ) , ( sender , events ) ) = ( channel() , sync_channel( WAITING ) );
		let talk = Self { inputs , events , early: VecDeque::new() , is_warm , is_over: false };
		( talk , Ends { inputs: get , events: sender } )
	}

	/// Whether a call can be sent. After `Answered` the lambda is asked for the next one.
	pub fn is_waiting( &mut self ) -> bool {
		loop {
			let size = |event: &Event| match event {
				Event::Stdout( bytes ) | Event::Stderr( bytes ) => bytes.len() ,
				_ => 0 ,
			};
			if self.is_over || self.early.iter().map( size ).sum::<usize>() > EARLY_LIMIT {
				return !self.is_over;
			}
			match self.events.try_recv() {
				Err( TryRecvError::Empty ) => return true ,
				// What a fresh one writes early is the start of its answer.
				Ok( Event::Stdout( _ ) ) if self.is_warm => self.is_over = true ,
				Ok( Event::Ended( .. ) ) | Err( TryRecvError::Disconnected ) => self.is_over = true ,
				Ok( event ) => self.early.push_back( event ) ,
			}
		}
	}

	/// Waits until the lambda runs, and then for a moment. If it does not stay, this gives how
	/// it ended. It gets no call after this.
	pub fn check( &mut self , longest: Duration ) -> Option<End> {
		let mut ends = Instant::now() + longest;
		let mut is_ready = false;
		loop {
			match self.next( ends.saturating_duration_since( Instant::now() ) ) {
				Some( Event::Ready ) => {
					is_ready = true;
					ends = Instant::now() + STAYS;
				}
				Some( Event::Ended( end , _ ) ) => return Some( end ) ,
				Some( _ ) if Instant::now() < ends => {}
				_ if is_ready => return None ,
				None if Instant::now() < ends => return Some( End::Gone ) ,
				_ => return Some( End::TimedOut ) ,
			}
		}
	}

	/// Sends one call and waits for its end. Unless that is `Answered`, the talk is over.
	pub fn call(
		&mut self ,
		input: Zeroizing<Vec<u8>> ,
		limits: &Limits<'_> ,
		stderr: &mut dyn FnMut( &[ u8 ] ) ,
	) -> Outcome {
		let started = Instant::now();
		// If nobody takes it, the last event says why.
		let _ = self.inputs.send( input );
		let ( mut stdout , mut size , mut is_taken ) = ( Vec::new() , 0 , false );
		let ( end , memory ) = loop {
			let left = limits.time.saturating_sub( started.elapsed() );
			if left.is_zero() {
				break ( End::TimedOut , None );
			}
			if limits.stop.is_some_and( Stop::is_over ) {
				break ( End::Stopped , None );
			}
			let wait = if limits.stop.is_some() { left.min( LOOKS ) } else { left };
			let asked = Instant::now();
			match self.next( wait ) {
				// Everyone who could say something is gone.
				None if asked.elapsed() < wait => break ( End::Gone , None ) ,
				None => {}
				Some( Event::Ready ) => {}
				Some( Event::Stderr( bytes ) ) => stderr( &bytes ) ,
				Some( Event::Taken( is_all ) ) => is_taken = is_all ,
				Some( Event::Ended( end , memory ) ) => break ( end , memory ) ,
				Some( Event::Stdout( bytes ) ) => {
					size += bytes.len() as u64;
					if size > limits.output {
						break ( End::TooMuchOutput( size ) , None );
					}
					let line =
						bytes.iter().position( |byte| *byte == b'\n' ).filter( |_| self.is_warm );
					let kept = line.map_or( bytes.len() , |at| at + 1 );
					stdout.extend_from_slice( &bytes[ ..kept ] );
					if line.is_some() {
						self.is_over = kept < bytes.len();
						break ( End::Answered , None );
					}
				}
			}
		};
		let took = started.elapsed();
		if end == End::Answered {
			self.settle( is_taken , stderr );
		} else {
			self.is_over = true;
		}
		Outcome { end , stdout , took , memory }
	}

	/// Waits until all of the input is with the lambda, which can answer before that. Otherwise
	/// the rest would become a part of the next call.
	fn settle( &mut self , mut is_taken: bool , stderr: &mut dyn FnMut( &[ u8 ] ) ) {
		let ends = Instant::now() + INPUT_WAIT;
		while !is_taken && !self.is_over {
			match self.next( ends.saturating_duration_since( Instant::now() ) ) {
				Some( Event::Taken( true ) ) => is_taken = true ,
				Some( Event::Ready ) => {}
				Some( Event::Stderr( bytes ) ) if Instant::now() < ends => stderr( &bytes ) ,
				_ => self.is_over = true ,
			}
		}
	}

	fn next( &mut self , longest: Duration ) -> Option<Event> {
		self.early.pop_front().or_else( || self.events.recv_timeout( longest ).ok() )
	}
}

/// Writes the input of each call, from a thread of its own, because a lambda can answer or
/// end before it has read everything. `write` gets `None` where stdin ends.
pub( super ) fn feed(
	ends: Ends ,
	is_warm: bool ,
	mut write: impl FnMut( Option<&[ u8 ]> ) -> io::Result<()> + Send + 'static ,
) -> io::Result<()> {
	let Ends { inputs , events } = ends;
	let work = move || {
		while let Ok( input ) = inputs.recv() {
			let written =
				write( Some( &input ) ).and_then( |()| if is_warm { Ok( () ) } else { write( None ) } );
			drop( input );
			if events.send( Event::Taken( written.is_ok() ) ).is_err() || !is_warm {
				return;
			}
		}
	};
	thread::Builder::new().name( "input".to_owned() ).spawn( work ).map( drop )
}
