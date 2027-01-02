//! Runs a lambda as an ordinary process of the host's own user. This is not a
//! sandbox: the lambda could read everything the host can.

mod compile;
#[ cfg( feature = "wasm" ) ]
mod program;
#[ cfg( test ) ]
mod tests;

use std::collections::{ BTreeMap , HashMap , HashSet };
use std::env;
use std::fs::{ self , DirBuilder };
use std::io::{ Read , Write as _ };
use std::os::unix::fs::{ DirBuilderExt as _ , symlink };
use std::os::unix::process::CommandExt as _;
use std::path::{ Path , PathBuf };
use std::process::{ Child , Command , Stdio };
use std::sync::mpsc::{ Sender , SyncSender , channel };
use std::sync::{ Arc , Mutex , MutexGuard , PoisonError };
use std::thread::{ self , JoinHandle , sleep };
use std::time::{ Duration , Instant };

use anyhow::{ Context as _ , Result , bail , ensure };
use rustix::io::retry_on_intr;
use rustix::process::{
	Pid , Signal , WaitId , WaitIdOptions , kill_process_group , test_kill_process_group , waitid ,
};
use zeroize::Zeroizing;

use super::talk::{ Event , Talk , feed };
use super::{ Build , Built , End , Kept , Limits , Outcome , Runner , Sandbox , Start , Usage };
use crate::encryption::{ Uuid , code_hash };
use crate::log;
use crate::pieces::Code;

pub use compile::{ Compiled , compile };

/// Where a lambda finds programs. It is the same on every machine, whatever the
/// host itself was started with.
const PATH: &str = "/usr/local/bin:/opt/homebrew/bin:/usr/bin:/bin:/usr/sbin:/sbin";

/// Where a lambda in Python has its packages, in its folder.
const PACKAGES: &str = ".packages";

/// Holds the temporary folder of each lambda.
const SCRATCH: &str = "/tmp";

/// How long to wait for the last output, and for the last process to go, after all
/// of them were killed. Only one that left its group can make this take long.
const LAST_WAIT: Duration = Duration::from_secs( 1 );

/// Memory, processors and the size of the scratch folder are not limited here.
#[ derive( Default ) ]
pub struct ProcessRunner( Arc<Mutex<Running>> );

#[ derive( Default ) ]
struct Running {
	is_stopped: bool ,
	/// The process group of each lambda. One is taken out before its first process is
	/// reaped, because the number can be somebody else's after that.
	groups: HashSet<Pid> ,
	/// The unpacked files of each version. All its processes share them, because macOS looks
	/// through every new program before it runs, which takes a while.
	code: HashMap<Uuid , Arc<Scratch>> ,
}

fn lock( running: &Mutex<Running> ) -> MutexGuard<'_ , Running> {
	// A panic cannot leave the list half changed.
	running.lock().unwrap_or_else( PoisonError::into_inner )
}

impl Runner for ProcessRunner {
	fn start( &self , what: &Start ) -> Result<Box<dyn Sandbox>> {
		#[ cfg( feature = "wasm" ) ]
		if what.is_wasm {
			return self.start_program( what );
		}
		ensure!( !what.is_wasm , "this host was built without WebAssembly" );
		let scratch = Scratch::make().context( "the temporary folder of a lambda" )?;
		let ( talk , ends ) = Talk::new( what.is_warm );
		let events = ends.events.clone();
		// Nothing starts after a stop, because that takes the same lock.
		let mut running = lock( &self.0 );
		ensure!( !running.is_stopped , "the host stops" );
		let code = running.code_of( what ).context( "the files of a lambda" )?;
		let folder = code.0.join( "code" );
		let spawned = Command::new( folder.join( "main" ) )
			.current_dir( &folder )
			.env_clear()
			.env( "PATH" , format!( "{}:{PATH}" , folder.join( PACKAGES ).join( "bin" ).display() ) )
			.env( "TMPDIR" , &scratch.0 )
			.stdin( Stdio::piped() )
			.stdout( Stdio::piped() )
			.stderr( Stdio::piped() )
			.process_group( 0 )
			.spawn();
		let mut child = match spawned {
			Ok( child ) => child ,
			Err( error ) => {
				events.send( Event::Ended( End::NotStarted( error.to_string() ) , None ) )?;
				return Ok( Box::new( Process {
					talk ,
					group: None ,
					running: Arc::default() ,
					last: None ,
				}));
			}
		};
		// Nobody has taken anything yet, so there is room for it.
		events.send( Event::Ready )?;
		let group = Pid::from_child( &child );
		running.groups.insert( group );
		drop( running );

		let mut stdin = child.stdin.take();
		let feeding = feed( ends , what.is_warm , move |bytes| match ( bytes , &mut stdin ) {
			( Some( bytes ) , Some( stdin ) ) => stdin.write_all( bytes ) ,
			_ => {
				stdin = None;
				Ok( () )
			}
		});
		let all = Arc::clone( &self.0 );
		let watch = move || watch( child , group , &all , &events , ( scratch , code ) );
		let last = thread::Builder::new().name( "lambda".to_owned() ).spawn( watch );
		let last = last.inspect_err( |_| kill( group ) )?;
		let process =
			Process { talk , group: Some( group ) , running: Arc::clone( &self.0 ) , last: Some( last ) };
		feeding?;
		Ok( Box::new( process ) )
	}

	fn usage( &self ) -> Usage {
		Usage::default()
	}

	fn build(
		&self ,
		what: &Build ,
		_: &mut dyn FnMut( &[ u8 ] ) ,
		_: &mut dyn FnMut() -> bool ,
	) -> Result<Built> {
		// It makes the program, which `start` then finds.
		let folder = Scratch::make()?;
		Ok( match unpack( what.package , &folder.0 )? {
			None => Built::Done( BTreeMap::new() ) ,
			Some( problem ) => Built::Failed( problem ) ,
		})
	}

	/// Only a program comes out of it.
	fn builds_are_small( &self ) -> bool {
		true
	}

	/// There are none here. A lambda that lacks its program gets it when it starts.
	fn has_image( &self , _: Uuid ) -> bool {
		true
	}

	fn stop( &self ) {
		let mut running = lock( &self.0 );
		running.is_stopped = true;
		running.groups.iter().copied().for_each( kill );
		running.code.clear();
	}

	fn keep( &self , kept: Kept ) {
		// One that still runs has its folder until it ends.
		lock( &self.0 ).code.retain( |version , _| kept.versions.contains( version ) );
	}
}

impl Running {
	/// The folder with the files of a version, which are unpacked the first time.
	fn code_of( &mut self , what: &Start ) -> Result<Arc<Scratch>> {
		if let Some( code ) = self.code.get( &what.version ) {
			return Ok( Arc::clone( code ) );
		}
		let code = Scratch::make()?;
		let folder = code.0.join( "code" );
		DirBuilder::new().mode( 0o700 ).create( &folder )?;
		if what.is_wasm {
			Code::write_to( &fs::read( what.package )? , &folder )?;
		} else if let Some( problem ) =
			unpack( what.package , &folder )?.filter( |_| what.has_dockerfile )
		{
			bail!( problem );
		}
		let code = Arc::new( code );
		self.code.insert( what.version , Arc::clone( &code ) );
		Ok( code )
	}
}

/// Unpacks a lambda into an empty folder. If its image would compile it, this machine does, and
/// keeps the program for the next time. It gives the reason if there is no `main` after that.
fn unpack( package: &Path , folder: &Path ) -> Result<Option<String>> {
	let packed = fs::read( package )?;
	Code::write_to( &packed , folder )?;
	let main = folder.join( "main" );
	let home = env::home_dir().context( "this user has no home folder" )?;
	let cache = home.join( ".cache/projectlambda" );
	if main.exists() {
		let has_packages =
			folder.join( "Dockerfile" ).exists() && folder.join( "requirements.txt" ).exists();
		return if has_packages { add_packages( &cache.join( "python" ) , folder ) } else { Ok( None ) };
	}
	let programs = cache.join( "programs" );
	let kept = programs.join( code_hash( &packed ).to_string() );
	if !kept.exists() {
		match compile( folder )? {
			Compiled::Not( why ) | Compiled::Broken( why ) => return Ok( Some( why ) ) ,
			Compiled::Main( program ) => {
				fs::create_dir_all( &programs )?;
				// Another host can do the same now, and nobody may find half of it.
				let new = programs.join( format!( "new-{}" , Uuid::random() ) );
				fs::copy( program , &new )?;
				fs::rename( new , &kept )?;
			}
		}
	}
	fs::copy( kept , main )?;
	Ok( None )
}

/// Installs what `requirements.txt` names, once for each such text, and links it into the folder of
/// the lambda. It gives the reason if that does not work.
fn add_packages( cache: &Path , folder: &Path ) -> Result<Option<String>> {
	let list = folder.join( "requirements.txt" );
	let kept = cache.join( code_hash( &fs::read( &list )? ).to_string() );
	if !kept.exists() {
		fs::create_dir_all( cache )?;
		let new = cache.join( format!( "new-{}" , Uuid::random() ) );
		let mut make = Command::new( "python3" );
		make.args( [ "-m" , "venv" ] ).arg( &new );
		let mut install = Command::new( new.join( "bin/python3" ) );
		install.args( [ "-m" , "pip" , "install" , "--quiet" , "--requirement" ] ).arg( &list );
		for command in [ &mut make , &mut install ] {
			let output = command.env( "PATH" , PATH ).stdin( Stdio::null() ).output()?;
			if !output.status.success() {
				let said = String::from_utf8_lossy( &output.stderr );
				let line =
					said.lines().find( |line| line.starts_with( "ERROR" ) ).unwrap_or_default();
				let _ = fs::remove_dir_all( &new );
				return Ok( Some( format!(
					"its packages cannot be installed on this machine: {line}"
				)));
			}
		}
		// Another host can have been faster.
		if fs::rename( &new , &kept ).is_err() {
			fs::remove_dir_all( new )?;
		}
	}
	symlink( kept , folder.join( PACKAGES ) )?;
	Ok( None )
}

/// Passes on what a process writes. When it has ended, nothing that it started may stay.
fn watch(
	mut child: Child ,
	group: Pid ,
	running: &Mutex<Running> ,
	events: &SyncSender<Event> ,
	folders: ( Scratch , Arc<Scratch> ) ,
) {
	let ( done , finished ) = channel();
	let ( stdout , stderr ) = ( child.stdout.take() , child.stderr.take() );
	read( stdout , events.clone() , done.clone() , Event::Stdout );
	read( stderr , events.clone() , done , Event::Stderr );
	// It is left there to be reaped, so that its number still belongs to it.
	let options = WaitIdOptions::EXITED | WaitIdOptions::NOWAIT;
	let waited = retry_on_intr( || waitid( WaitId::Pid( group ) , options ) );
	{
		let mut running = lock( running );
		kill( group );
		running.groups.remove( &group );
	}
	let status = child.wait();
	wait_until_gone( group );
	// Both end with an error, because nobody ever sends anything.
	let _ = finished.recv_timeout( LAST_WAIT );
	drop( folders );
	let end = match ( waited , status ) {
		( Ok( _ ) , Ok( status ) ) => End::Exited( status.code() ) ,
		( waited , status ) => {
			log!(
				"[error] a lambda could not be waited for: {:?} {:?}" ,
				waited.err() ,
				status.err()
			);
			End::Gone
		}
	};
	let _ = events.send( Event::Ended( end , None ) );
}

/// Reads a pipe to its end, from a thread of its own. `done` goes with that.
fn read(
	from: Option<impl Read + Send + 'static> ,
	events: SyncSender<Event> ,
	done: Sender<()> ,
	event: fn( Vec<u8> ) -> Event ,
) {
	let work = move || {
		let ( _done , Some( mut from ) ) = ( done , from ) else { return };
		let mut part = vec![ 0; 64 * 1024 ];
		// A pipe that breaks has ended.
		while let Ok( count @ 1.. ) = from.read( &mut part ) {
			if events.send( event( part[ ..count ].to_vec() ) ).is_err() {
				return;
			}
		}
	};
	if let Err( error ) = thread::Builder::new().name( "output".to_owned() ).spawn( work ) {
		log!( "[error] the output of a lambda is not read: {error}" );
	}
}

fn kill( group: Pid ) {
	// It fails if all of them have ended.
	let _ = kill_process_group( group , Signal::KILL );
}

/// Waits for the processes that the lambda left behind. They are not the host's
/// own children, so it can only look whether there are any.
fn wait_until_gone( group: Pid ) {
	let started = Instant::now();
	while test_kill_process_group( group ).is_ok() {
		if started.elapsed() > LAST_WAIT {
			log!( "[error] a process of a lambda is still there after it was killed" );
			return;
		}
		sleep( Duration::from_millis( 5 ) );
	}
}

/// One lambda with all processes that it started.
struct Process {
	talk: Talk ,
	/// There is none if it did not start.
	group: Option<Pid> ,
	running: Arc<Mutex<Running>> ,
	last: Option<JoinHandle<()>> ,
}

impl Sandbox for Process {
	fn is_waiting( &mut self ) -> bool {
		self.talk.is_waiting()
	}

	fn check( &mut self , longest: Duration ) -> Option<End> {
		self.talk.check( longest )
	}

	fn call(
		&mut self ,
		input: Zeroizing<Vec<u8>> ,
		limits: &Limits<'_> ,
		stderr: &mut dyn FnMut( &[ u8 ] ) ,
	) -> Outcome {
		self.talk.call( input , limits , stderr )
	}

	fn end( mut self: Box<Self> ) {
		let last = self.last.take();
		// Whoever still sends something would wait for ever for somebody to take it.
		drop( self );
		if let Some( last ) = last {
			let _ = last.join();
		}
	}
}

impl Drop for Process {
	fn drop( &mut self ) {
		let running = lock( &self.running );
		if let Some( group ) = self.group.filter( |group| running.groups.contains( group ) ) {
			kill( group );
		}
	}
}

/// The temporary folder of one lambda. It goes with everything in it.
struct Scratch( PathBuf );

impl Scratch {
	fn make() -> std::io::Result<Self> {
		let path = Path::new( SCRATCH ).join( format!( "lambda-{}" , Uuid::random() ) );
		DirBuilder::new().mode( 0o700 ).create( &path )?;
		Ok( Self( path ) )
	}
}

impl Drop for Scratch {
	fn drop( &mut self ) {
		if let Err( error ) = fs::remove_dir_all( &self.0 ) {
			log!( "[error] {} is still there: {error}" , self.0.display() );
		}
	}
}
