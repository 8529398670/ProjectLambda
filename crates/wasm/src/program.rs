//! The process of one lambda: it loads the compiled code, closes itself in, and runs it. stdin is
//! the connection to the host, with the same frames as that of a virtual machine.

use std::io;
use std::os::fd::AsFd as _;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::process;
use std::sync::{ Arc , Condvar , Mutex , PoisonError };
use std::thread;
use std::time::{ Duration , Instant };

use anyhow::{ Context as _ , Result , bail , ensure };
use link::Ended as Said;
use link::frame::{ self , Kind as Frame };
use tokio::sync::mpsc::{ UnboundedSender , unbounded_channel };
use wasmtime::{ Engine , Linker , Module , ResourceLimiter , Store , Trap , UpdateDeadline };

use crate::answers::{ Answers , Ended , Held , Memory };
use crate::engine::{ STACK , engine , load };
use crate::files::Files;
use crate::input::Input;
use crate::net::{ Doors , Net };
use crate::requests::{ Requests , Started };
use crate::{ calls , filter , wasi };

/// The stack of the thread that a lambda runs on. What this process needs comes on top.
const WHOLE_STACK: usize = STACK + 2 * 1024 * 1024;

/// How often a lambda that has to stop is stopped, until it has.
const TICK: Duration = Duration::from_millis( 10 );

/// How long one that was stopped can take to end.
const LAST_WAIT: Duration = Duration::from_secs( 1 );

/// The most places in a table of functions.
const MOST_IN_TABLE: usize = 1_000_000;

/// What a lambda that broke ends with, as a program does that a signal ended.
const BROKEN: i32 = 134;

/// What is run.
#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub enum Kind {
	/// The compiled `main.wasm`.
	Wasm( PathBuf ) ,
	/// The compiled engine, and the files of the package as a tar file.
	JavaScript( PathBuf , PathBuf ) ,
	/// Nothing, for this reason. It is how a lambda that could not be compiled says so.
	Broken( String ) ,
}

#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub struct Run {
	pub kind: Kind ,
	/// The most memory, in bytes.
	pub memory: u64 ,
	/// It ends by itself after this many seconds.
	pub longest: u64 ,
	/// The sockets to the host and to its proxy. Without them it connects by itself.
	pub doors: Option<( PathBuf , PathBuf )> ,
}

impl Run {
	/// The words that start this program as this run.
	#[ must_use ]
	pub fn words( &self ) -> Vec<String> {
		let text = |path: &PathBuf| path.display().to_string();
		let mut words = vec![ crate::WORD.to_owned() , "run".to_owned() ];
		words.extend( [ self.memory.to_string() , self.longest.to_string() ] );
		match &self.doors {
			Some( ( host , outside ) ) => words.extend( [ text( host ) , text( outside ) ] ) ,
			None => words.extend( [ String::new() , String::new() ] ) ,
		}
		match &self.kind {
			Kind::Wasm( code ) => words.extend( [ "wasm".to_owned() , text( code ) ] ) ,
			Kind::JavaScript( code , files ) => {
				words.extend( [ "js".to_owned() , text( code ) , text( files ) ] );
			}
			Kind::Broken( why ) => words.extend( [ "broken".to_owned() , why.clone() ] ) ,
		}
		words
	}

	pub( crate ) fn read( words: &[ &str ] ) -> Result<Self> {
		let [ memory , longest , host , outside , what @ .. ] = words else {
			bail!( "there are too few words" )
		};
		Ok( Self {
			kind: match what {
				[ "wasm" , code ] => Kind::Wasm( code.into() ) ,
				[ "js" , code , files ] => Kind::JavaScript( code.into() , files.into() ) ,
				[ "broken" , why ] => Kind::Broken( ( *why ).to_owned() ) ,
				_ => bail!( "it is not clear what to run" ) ,
			} ,
			memory: memory.parse()? ,
			longest: longest.parse()? ,
			doors: ( !host.is_empty() ).then( || ( host.into() , outside.into() ) ) ,
		})
	}
}

/// The connection to the host, for several threads that write.
#[ derive( Clone ) ]
pub struct ToHost( Arc<Mutex<UnixStream>> );

impl ToHost {
	pub fn send( &self , kind: Frame , bytes: &[ u8 ] ) -> io::Result<()> {
		frame::write( &mut *self.0.lock().unwrap_or_else( PoisonError::into_inner ) , kind , bytes )
	}
}

/// Ends the lambda when its time is up, or earlier.
#[ derive( Default ) ]
pub struct Clock {
	is_stopped: Mutex<bool> ,
	changed: Condvar ,
}

impl Clock {
	pub fn stop( &self ) {
		*self.is_stopped.lock().unwrap_or_else( PoisonError::into_inner ) = true;
		self.changed.notify_all();
	}

	pub fn is_stopped( &self ) -> bool {
		*self.is_stopped.lock().unwrap_or_else( PoisonError::into_inner )
	}

	/// Waits until it has to end.
	fn wait( &self , longest: Duration ) {
		let is_stopped = self.is_stopped.lock().unwrap_or_else( PoisonError::into_inner );
		let _ = self.changed.wait_timeout_while( is_stopped , longest , |is_stopped| !*is_stopped );
		self.stop();
	}
}

/// What the functions of a running lambda work on.
pub struct Guest {
	pub input: Arc<Input> ,
	pub to_host: ToHost ,
	pub answers: Arc<Answers> ,
	pub files: Arc<Files> ,
	pub starts: UnboundedSender<Started> ,
	pub clock: Arc<Clock> ,
	pub born: Instant ,
	/// The part that is being read, and whose it is.
	pub part: Option<Held> ,
	pub which: u32 ,
	/// Whether it wrote something to stderr.
	pub has_said: bool ,
	/// Whether it was refused more memory.
	pub was_refused: bool ,
}

impl ResourceLimiter for Guest {
	fn memory_growing(
		&mut self ,
		_: usize ,
		desired: usize ,
		_: Option<usize> ,
	) -> wasmtime::Result<bool> {
		let fits = self.answers.memory.grow( desired );
		self.was_refused |= !fits;
		Ok( fits )
	}

	fn table_growing(
		&mut self ,
		_: usize ,
		desired: usize ,
		_: Option<usize> ,
	) -> wasmtime::Result<bool> {
		Ok( desired <= MOST_IN_TABLE )
	}
}

/// Runs a lambda. stdin is the connection to the host.
///
/// # Errors
///
/// That connection is not there.
pub fn run( what: &Run ) -> Result<()> {
	let link = UnixStream::from( io::stdin().as_fd().try_clone_to_owned()? );
	run_on( what , link )
}

pub fn run_on( what: &Run , mut link: UnixStream ) -> Result<()> {
	let to_host = ToHost( Arc::new( Mutex::new( link.try_clone()? ) ) );
	let memory = Arc::new( Memory::new( usize::try_from( what.memory )? ) );
	let ended = prepare( what , &mut link , &to_host , &memory ).unwrap_or_else( |error| Said {
		not_started: Some( format!( "{error:#}" ) ) ,
		..Said::default()
	});
	let _ = to_host.send( Frame::Ended , &serde_json::to_vec( &ended )? );
	// The host closes it as soon as it has read that.
	let _ = io::copy( &mut link , &mut io::sink() );
	Ok( () )
}

fn prepare(
	what: &Run ,
	link: &mut UnixStream ,
	to_host: &ToHost ,
	memory: &Arc<Memory> ,
) -> Result<Said> {
	let ( engine , mut bytes ) = ( engine()? , Vec::new() );
	let ( code , files ) = match &what.kind {
		Kind::Broken( why ) => bail!( "{why}" ) ,
		Kind::Wasm( code ) => ( code , Files::default() ) ,
		Kind::JavaScript( code , files ) => ( code , Files::read( files )? ) ,
	};
	let module = load( &engine , code ).context( "the compiled code" )?;
	// The variables in the settings are those of an image, and there is none.
	ensure!(
		frame::read( link , &mut bytes )? == Some( Frame::Settings ) ,
		"the first frame has to be the settings"
	);

	let ( input , clock ) = ( Arc::new( Input::default() ) , Arc::new( Clock::default() ) );
	let answers = Arc::new( Answers::new( Arc::clone( memory ) ) );
	let ( host , outside ) = what.doors.clone().unzip();
	let requests =
		Arc::new( Requests::new( Arc::clone( &answers ) , Net::new( Doors { host , outside } )? ) );
	let ( starts , mut started ) = unbounded_channel::<Started>();
	let guest = Guest {
		input: Arc::clone( &input ) ,
		to_host: to_host.clone() ,
		answers: Arc::clone( &answers ) ,
		files: Arc::new( files ) ,
		starts ,
		clock: Arc::clone( &clock ) ,
		born: Instant::now() ,
		part: None ,
		which: 0 ,
		has_said: false ,
		was_refused: false ,
	};

	// All threads are there before the filter, which allows no more of them.
	let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
	thread::Builder::new().name( "requests".to_owned() ).spawn( move || {
		runtime.block_on( async {
			while let Some( started ) = started.recv().await {
				tokio::spawn( Arc::clone( &requests ).run( started ) );
			}
		});
	})?;
	let ( mut from_host , ends ) = ( link.try_clone()? , Arc::clone( &clock ) );
	let given = Arc::clone( &input );
	thread::Builder::new().name( "input".to_owned() ).spawn( move || {
		while let Ok( Some( kind ) ) = frame::read( &mut from_host , &mut bytes ) {
			match kind {
				Frame::Input => given.add( &bytes ) ,
				Frame::InputEnd => given.end() ,
				_ => break ,
			}
		}
		// The host has gone, and nobody wants an answer any more.
		ends.stop();
	})?;
	let ( longest , ticking ) = ( Duration::from_secs( what.longest ) , engine.clone() );
	thread::Builder::new().name( "clock".to_owned() ).spawn( move || {
		clock.wait( longest );
		input.stop();
		answers.end( Ended::Stopped );
		let stopped = Instant::now();
		while stopped.elapsed() < LAST_WAIT {
			ticking.increment_epoch();
			thread::sleep( TICK );
		}
		process::exit( 1 );
	})?;
	let ( sender , receiver ) = std::sync::mpsc::channel::<()>();
	let is_javascript = matches!( what.kind , Kind::JavaScript( .. ) );
	let lambda = thread::Builder::new().name( "lambda".to_owned() ).stack_size( WHOLE_STACK ).spawn(
		move || {
			// The filter has to be closed first.
			let _ = receiver.recv();
			call( &engine , &module , guest , is_javascript )
		} ,
	)?;
	filter::close().context( "the filter on system calls" )?;
	drop( sender );
	match lambda.join() {
		Ok( said ) => said.map( |said| Said { memory: memory.peak() as u64 , ..said } ) ,
		Err( _ ) => bail!( "the WebAssembly runner broke" ) ,
	}
}

/// Runs the program from its beginning to its end.
fn call( engine: &Engine , module: &Module , guest: Guest , is_javascript: bool ) -> Result<Said> {
	let mut linker = Linker::new( engine );
	wasi::link( &mut linker )?;
	calls::link( &mut linker )?;
	if is_javascript {
		calls::link_files( &mut linker )?;
	}
	wasi::link_rest( &mut linker , module )?;
	let to_host = guest.to_host.clone();
	let mut store = Store::new( engine , guest );
	store.limiter( |guest| guest );
	store.set_epoch_deadline( 1 );
	store.epoch_deadline_callback( |store| {
		if store.data().clock.is_stopped() {
			return Err( Ended::Stopped.into() );
		}
		Ok( UpdateDeadline::Continue( 1 ) )
	});
	let instance = match linker.instantiate( &mut store , module ) {
		Ok( instance ) => instance ,
		Err( _ ) if store.data().was_refused => {
			return Ok( Said { out_of_memory: true , ..Said::default() } );
		}
		Err( error ) => bail!( "{error:#}" ) ,
	};
	let start = instance.get_typed_func::<() , ()>( &mut store , "_start" )?;
	to_host.send( Frame::Ready , b"" )?;
	let result = start.call( &mut store , () );
	let guest = store.data();
	let code = match &result {
		Ok( () ) => 0 ,
		Err( error ) => match error.downcast_ref::<Ended>() {
			Some( Ended::Exit( code ) ) => *code ,
			_ => BROKEN ,
		} ,
	};
	let is_full =
		matches!( &result , Err( error ) if error.downcast_ref() == Some( &Ended::OutOfMemory ) );
	// One that is refused more memory ends by itself, each language in its own way.
	if is_full || ( guest.was_refused && code != 0 ) {
		return Ok( Said { out_of_memory: true , ..Said::default() } );
	}
	if let Err( error ) = &result
		&& code == BROKEN
	{
		// A program that gives up has said why, and the trap after that says nothing.
		let is_told = guest.has_said
			&& error.downcast_ref::<Trap>() == Some( &Trap::UnreachableCodeReached );
		if !is_told {
			let why = error.downcast_ref::<Ended>().map_or_else(
				|| {
					error.downcast_ref::<Trap>()
						.map_or_else( || format!( "{error:#}" ) , Trap::to_string )
				} ,
				Ended::to_string ,
			);
			let _ = to_host.send( Frame::Stderr , format!( "{why}\n" ).as_bytes() );
		}
	}
	Ok( Said { code: Some( code ) , ..Said::default() } )
}
