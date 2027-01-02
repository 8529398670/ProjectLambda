//! What the requests of a lambda have brought so far. The lambda takes it from one side, on its own
//! thread, and the requests add to it from the other.

use std::collections::{ HashMap , VecDeque };
use std::fmt;
use std::sync::atomic::{ AtomicUsize , Ordering };
use std::sync::{ Arc , Condvar , Mutex , MutexGuard , PoisonError };

use bytes::Bytes;
use tokio::sync::Notify;

/// What one request takes besides its bytes, so that starting them for ever ends too.
const ONE: usize = 1024;

/// Why a lambda was ended from inside a function that it called.
#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub enum Ended {
	/// By itself, with this code.
	Exit( i32 ) ,
	/// Nobody waits for it any more, or its time is up.
	Stopped ,
	/// Its memory and what it has not read yet take more than it can have.
	OutOfMemory ,
	/// It gave a function something that cannot be.
	Wrong( String ) ,
}

impl fmt::Display for Ended {
	fn fmt( &self , out: &mut fmt::Formatter<'_> ) -> fmt::Result {
		match self {
			Self::Exit( code ) => write!( out , "it ended with {code}" ) ,
			Self::Stopped => out.write_str( "it was stopped" ) ,
			Self::OutOfMemory => out.write_str( "it used all its memory" ) ,
			Self::Wrong( what ) => out.write_str( what ) ,
		}
	}
}

impl std::error::Error for Ended {}

/// The memory of a lambda, in bytes: its own, and what this process holds for it.
#[ derive( Debug ) ]
pub struct Memory {
	most: usize ,
	own: AtomicUsize ,
	held: AtomicUsize ,
	peak: AtomicUsize ,
}

impl Memory {
	pub fn new( most: usize ) -> Self {
		let zero = || AtomicUsize::new( 0 );
		Self { most , own: zero() , held: zero() , peak: zero() }
	}

	/// Whether its own can become this large.
	pub fn grow( &self , own: usize ) -> bool {
		let fits = own.saturating_add( self.held.load( Ordering::Relaxed ) ) <= self.most;
		if fits {
			self.own.store( own , Ordering::Relaxed );
			self.note();
		}
		fits
	}

	/// What there is still room for.
	pub fn room( &self ) -> usize {
		let used = self.own.load( Ordering::Relaxed ) + self.held.load( Ordering::Relaxed );
		self.most.saturating_sub( used )
	}

	fn hold( &self , bytes: usize ) -> bool {
		let fits = bytes <= self.room();
		if fits {
			self.held.fetch_add( bytes , Ordering::Relaxed );
			self.note();
		}
		fits
	}

	fn free( &self , bytes: usize ) {
		self.held.fetch_sub( bytes , Ordering::Relaxed );
	}

	fn note( &self ) {
		let used = self.own.load( Ordering::Relaxed ) + self.held.load( Ordering::Relaxed );
		self.peak.fetch_max( used , Ordering::Relaxed );
	}

	pub fn peak( &self ) -> usize {
		self.peak.load( Ordering::Relaxed )
	}
}

/// Bytes that count as the lambda's memory for as long as they are here.
#[ derive( Debug ) ]
pub struct Held {
	pub bytes: Bytes ,
	counted: usize ,
	memory: Arc<Memory> ,
}

impl Held {
	pub fn new( bytes: Bytes , memory: &Arc<Memory> ) -> Result<Self , Ended> {
		let counted = bytes.len();
		if !memory.hold( counted ) {
			return Err( Ended::OutOfMemory );
		}
		Ok( Self { bytes , counted , memory: Arc::clone( memory ) } )
	}
}

impl Drop for Held {
	fn drop( &mut self ) {
		self.memory.free( self.counted );
	}
}

pub struct Answers {
	state: Mutex<State> ,
	changed: Condvar ,
	pub memory: Arc<Memory> ,
}

#[ derive( Default ) ]
struct State {
	last: u32 ,
	open: HashMap<u32 , Answer> ,
	/// The requests that brought something, in that order. One that was read already can still be
	/// in it.
	arrived: VecDeque<u32> ,
	ended: Option<Ended> ,
}

struct Answer {
	parts: VecDeque<Held> ,
	is_over: bool ,
	/// Whoever waits for any request does not get this one.
	is_paused: bool ,
	signals: Arc<Signals> ,
}

/// What the lambda says to the task of a request.
#[ derive( Default ) ]
pub struct Signals {
	/// A part was read, so there is room for the next one.
	pub read: Notify ,
	/// The lambda waits for this very request.
	pub wanted: Notify ,
	/// It gave up on it.
	pub stopped: Notify ,
}

/// The next thing that a lambda waited for.
#[ derive( Debug ) ]
pub enum Next {
	Part( u32 , Held ) ,
	/// This request has nothing more.
	Over( u32 ) ,
	/// Nothing is open, or all of it is paused.
	Nothing ,
}

impl Answers {
	pub fn new( memory: Arc<Memory> ) -> Self {
		Self { state: Mutex::default() , changed: Condvar::new() , memory }
	}

	fn lock( &self ) -> MutexGuard<'_ , State> {
		// A panic cannot leave it half changed.
		self.state.lock().unwrap_or_else( PoisonError::into_inner )
	}

	/// Makes room for the answer of a new request, and gives its number.
	pub fn open( &self ) -> Result<( u32 , Arc<Signals> ) , Ended> {
		let mut state = self.lock();
		if let Some( ended ) = &state.ended {
			return Err( ended.clone() );
		}
		if !self.memory.hold( ONE ) {
			return Err( Ended::OutOfMemory );
		}
		// It is a number above 0 for the lambda too, which may read it with a sign.
		loop {
			state.last = if state.last >= i32::MAX as u32 { 1 } else { state.last + 1 };
			if !state.open.contains_key( &state.last ) {
				break;
			}
		}
		let ( id , signals ) = ( state.last , Arc::new( Signals::default() ) );
		let answer = Answer {
			parts: VecDeque::new() ,
			is_over: false ,
			is_paused: false ,
			signals: Arc::clone( &signals ) ,
		};
		state.open.insert( id , answer );
		Ok( ( id , signals ) )
	}

	/// Adds a part. It says no if nobody wants it any more.
	pub fn add( &self , id: u32 , bytes: Bytes ) -> bool {
		// A part without any bytes would look like the end.
		if bytes.is_empty() {
			return true;
		}
		let mut state = self.lock();
		if !state.open.contains_key( &id ) {
			return false;
		}
		match Held::new( bytes , &self.memory ) {
			Ok( held ) => {
				state.open.entry( id ).and_modify( |answer| answer.parts.push_back( held ) );
				state.arrived.push_back( id );
			}
			Err( ended ) => state.ended = Some( ended ) ,
		}
		let goes_on = state.ended.is_none();
		drop( state );
		self.changed.notify_all();
		goes_on
	}

	/// Whether the lambda has read all that this request brought.
	pub fn is_read( &self , id: u32 ) -> bool {
		self.lock().open.get( &id ).is_none_or( |answer| answer.parts.is_empty() )
	}

	/// Nothing more comes.
	pub fn finish( &self , id: u32 ) {
		let mut state = self.lock();
		if let Some( answer ) = state.open.get_mut( &id ) {
			answer.is_over = true;
			state.arrived.push_back( id );
		}
		drop( state );
		self.changed.notify_all();
	}

	/// Ends the lambda the next time it waits, or right away if it does.
	pub fn end( &self , why: Ended ) {
		self.lock().ended.get_or_insert( why );
		self.changed.notify_all();
	}

	/// Gives up on a request. One that is over already is fine.
	pub fn stop( &self , id: u32 ) {
		if let Some( answer ) = self.lock().open.remove( &id ) {
			answer.signals.stopped.notify_one();
			self.memory.free( ONE );
		}
	}

	/// Leaves a request out for whoever waits for any, or not any more.
	pub fn pause( &self , id: u32 , is_paused: bool ) {
		let mut state = self.lock();
		let Some( answer ) = state.open.get_mut( &id ) else { return };
		let was_paused = std::mem::replace( &mut answer.is_paused , is_paused );
		if was_paused && !is_paused {
			let waiting = answer.parts.len() + usize::from( answer.is_over );
			state.arrived.extend( std::iter::repeat_n( id , waiting ) );
		}
	}

	/// Waits for the next part of this request, or of any if it is 0.
	pub fn wait( &self , id: u32 ) -> Result<Next , Ended> {
		let mut state = self.lock();
		if let Some( answer ) = state.open.get( &id ) {
			answer.signals.wanted.notify_one();
		}
		loop {
			if let Some( ended ) = &state.ended {
				return Err( ended.clone() );
			}
			if let Some( next ) = self.next( &mut state , id ) {
				return Ok( next );
			}
			state = self.changed.wait( state ).unwrap_or_else( PoisonError::into_inner );
		}
	}

	fn next( &self , state: &mut State , id: u32 ) -> Option<Next> {
		if id != 0 {
			return match state.open.contains_key( &id ) {
				true => self.take( state , id ) ,
				// It is over, or never was.
				false => Some( Next::Over( id ) ) ,
			};
		}
		while let Some( id ) = state.arrived.pop_front() {
			if state.open.get( &id ).is_some_and( |answer| !answer.is_paused )
				&& let Some( next ) = self.take( state , id )
			{
				return Some( next );
			}
		}
		state.open.values().all( |answer| answer.is_paused ).then_some( Next::Nothing )
	}

	/// What a request has for the lambda right now.
	fn take( &self , state: &mut State , id: u32 ) -> Option<Next> {
		let answer = state.open.get_mut( &id )?;
		if let Some( part ) = answer.parts.pop_front() {
			answer.signals.read.notify_one();
			return Some( Next::Part( id , part ) );
		}
		if !answer.is_over {
			return None;
		}
		state.open.remove( &id );
		self.memory.free( ONE );
		Some( Next::Over( id ) )
	}
}
