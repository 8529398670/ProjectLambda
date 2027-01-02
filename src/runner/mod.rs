//! Starts sandboxes and passes on what goes in and comes out. A runner knows nothing
//! of docs, people or keys, so that another one can take its place.

mod firecracker;
mod process;
mod talk;

use std::collections::{ BTreeMap , HashSet };
use std::io::Read;
use std::path::Path;
use std::sync::{ Condvar , Mutex , MutexGuard , PoisonError };
use std::time::{ Duration , Instant };

use anyhow::{ Result , bail };
use zeroize::Zeroizing;

pub use firecracker::FirecrackerRunner;
pub use process::{ Compiled , ProcessRunner , compile };

use crate::encryption::Uuid;

/// A sandbox to start.
#[ derive( Clone , Copy , Debug ) ]
pub struct Start<'a> {
	/// One that no other sandbox had.
	pub id: Uuid ,
	/// The lambda's files as a tar file, with its `main`.
	pub package: &'a Path ,
	/// Stands for exactly those files.
	pub version: Uuid ,
	/// Whether it runs in an image of its own.
	pub has_dockerfile: bool ,
	/// That image, once it is built.
	pub image: Option<Uuid> ,
	/// Whether it is WebAssembly or JavaScript, which needs no machine.
	pub is_wasm: bool ,
	/// The most memory it can use, in bytes.
	pub memory: u64 ,
	/// Whole processors.
	pub cpu: u8 ,
	/// The size of the scratch disk, in bytes. 0 is for none.
	pub scratch: u64 ,
	/// It ends after this long, whatever the host does.
	pub longest: Duration ,
	/// Whether it can take another call after the first. Then an answer is one line, and stdin
	/// stays open.
	pub is_warm: bool ,
}

/// An image to build from the `Dockerfile` of a lambda.
#[ derive( Clone , Copy , Debug ) ]
pub struct Build<'a> {
	/// One that no other sandbox had.
	pub id: Uuid ,
	/// The lambda's files as a tar file.
	pub package: &'a Path ,
	/// What the image is called after that. No other one had it.
	pub image: Uuid ,
	/// Its cache is shared with the other lambdas of this repo, and with nobody else.
	pub repo: &'a str ,
	/// Whether everything is downloaded and built again.
	pub is_fresh: bool ,
	/// In bytes.
	pub memory: u64 ,
	/// The size of its disk, in bytes.
	pub disk: u64 ,
	/// It ends after this long, whatever the host does.
	pub longest: Duration ,
}

/// All of an image, to run it elsewhere.
pub struct ImageFiles {
	/// The variables that it sets.
	pub env: BTreeMap<String , String> ,
	/// Its files, as a disk of this many bytes.
	pub disk: Box<dyn Read> ,
	pub size: u64 ,
}

/// How a build ended.
#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub enum Built {
	/// The image is there. It sets these variables.
	Done( BTreeMap<String , String> ) ,
	/// For a reason that is for the owner.
	Failed( String ) ,
	/// The cache is broken or too full, and is gone now.
	BadCache ,
	/// `goes_on` said no.
	Stopped ,
}

/// Ends a call before its time is up. Many can look at it.
#[ derive( Debug , Default ) ]
pub struct Stop {
	/// When it ends, if someone wants it to.
	at: Mutex<Option<Instant>> ,
	asked: Condvar ,
}

impl Stop {
	/// Lets the call go on for this long at most. An earlier end that was asked for stays.
	pub fn within( &self , time: Duration ) {
		let end = Instant::now() + time;
		let mut at = self.lock();
		*at = Some( at.map_or( end , |old| old.min( end ) ) );
		self.asked.notify_all();
	}

	/// Forgets that someone wanted it to end, once it has and will run again.
	pub fn forget( &self ) {
		*self.lock() = None;
	}

	/// Whether someone wants it to end.
	#[ must_use ]
	pub fn is_asked( &self ) -> bool {
		self.lock().is_some()
	}

	/// Whether it has to be over by now.
	#[ must_use ]
	pub fn is_over( &self ) -> bool {
		self.lock().is_some_and( |at| at <= Instant::now() )
	}

	/// Waits this long, or until someone wants it to end. Then this is false.
	#[ must_use ]
	pub fn rest( &self , time: Duration ) -> bool {
		let waited = self.asked.wait_timeout_while( self.lock() , time , |at| at.is_none() );
		waited.unwrap_or_else( PoisonError::into_inner ).0.is_none()
	}

	fn lock( &self ) -> MutexGuard<'_ , Option<Instant>> {
		self.at.lock().unwrap_or_else( PoisonError::into_inner )
	}
}

/// What one call may use.
#[ derive( Clone , Copy , Debug ) ]
pub struct Limits<'a> {
	/// The most it may write on stdout, in bytes.
	pub output: u64 ,
	pub time: Duration ,
	/// Can end it earlier.
	pub stop: Option<&'a Stop> ,
}

/// How a call ended.
#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub enum End {
	/// With one line, and the sandbox waits for the next call.
	Answered ,
	/// The lambda ended by itself. There is no exit code if a signal ended it.
	Exited( Option<i32> ) ,
	/// The runner stopped it, because its time was up.
	TimedOut ,
	/// The runner stopped it, because its [`Stop`] was over.
	Stopped ,
	/// The runner stopped it when it had written this many bytes.
	TooMuchOutput( u64 ) ,
	/// It used all the memory it could have.
	OutOfMemory ,
	/// The sandbox itself is not there any more.
	Gone ,
	/// It never ran, for a reason that is for the log.
	NotStarted( String ) ,
}

/// What came out of a call.
#[ derive( Clone , Debug ) ]
pub struct Outcome {
	pub end: End ,
	pub stdout: Vec<u8> ,
	pub took: Duration ,
	/// The most memory it used, in bytes, where the runner knows.
	pub memory: Option<u64> ,
}

impl Outcome {
	/// That of a call whose sandbox is not there.
	pub( crate ) fn gone() -> Self {
		Self { end: End::Gone , stdout: Vec::new() , took: Duration::ZERO , memory: None }
	}
}

/// What a runner takes besides the memory that was asked for.
#[ derive( Clone , Copy , Debug , Default , PartialEq , Eq ) ]
pub struct Usage {
	/// In bytes, in a part of the data folder that the host cannot look into.
	pub disk: u64 ,
}

/// What a runner has to keep for the next start. It can delete the rest.
#[ derive( Clone , Debug , Default , PartialEq , Eq ) ]
pub struct Kept {
	/// The versions of lambdas whose files are needed.
	pub versions: HashSet<Uuid> ,
	pub images: HashSet<Uuid> ,
	/// The repos, for the caches of their builds.
	pub repos: HashSet<String> ,
}

/// Many threads use one at the same time.
pub trait Runner: Send + Sync {
	/// Starts a lambda, which then waits for its first call.
	///
	/// # Errors
	///
	/// If there can be no sandbox. What is wrong with the lambda is in the outcome of its
	/// first call.
	fn start( &self , what: &Start ) -> Result<Box<dyn Sandbox>>;

	fn usage( &self ) -> Usage;

	/// Says what is needed from now on.
	fn keep( &self , _: Kept ) {}

	/// Deletes every image and cache that nothing needs.
	///
	/// # Errors
	///
	/// Those of the runner.
	fn drop_old( &self ) -> Result<()> {
		Ok( () )
	}

	/// Whether an image is there.
	fn has_image( &self , _: Uuid ) -> bool {
		false
	}

	/// Reads an image for another host.
	///
	/// # Errors
	///
	/// If it is not there, and those of the runner.
	fn read_image( &self , _: Uuid ) -> Result<ImageFiles> {
		bail!( "only the runner of virtual machines has images" )
	}

	/// Whether a build takes only little room, whatever its limit is.
	fn builds_are_small( &self ) -> bool {
		false
	}

	/// Builds an image, which `start` uses after that. `log` gets what the build says, and
	/// `goes_on` is asked every now and then.
	///
	/// # Errors
	///
	/// If nothing can be built here. What is wrong with the `Dockerfile` is in `Built`.
	fn build(
		&self ,
		what: &Build ,
		log: &mut dyn FnMut( &[ u8 ] ) ,
		goes_on: &mut dyn FnMut() -> bool ,
	) -> Result<Built>;

	/// Ends everything that runs, at once, and lets nothing start after.
	fn stop( &self );
}

/// One lambda that was started. It ends when this is dropped.
pub trait Sandbox: Send {
	/// Whether it still waits for a call. One that has ended does not, and neither does a warm
	/// one that has written something on stdout.
	fn is_waiting( &mut self ) -> bool;

	/// Waits until its lambda runs, and for a moment to see that it stays. If it does not, this
	/// gives how it ended.
	fn check( &mut self , longest: Duration ) -> Option<End>;

	/// Gives it one call and waits for the end of that. `stderr` gets what it writes there, and
	/// what it wrote since the last call. Unless it answered, all that is left to do is `end`.
	fn call(
		&mut self ,
		input: Zeroizing<Vec<u8>> ,
		limits: &Limits<'_> ,
		stderr: &mut dyn FnMut( &[ u8 ] ) ,
	) -> Outcome;

	/// Ends it, and waits until nothing of it is left.
	fn end( self: Box<Self> );
}
