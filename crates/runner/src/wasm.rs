//! Lambdas that are WebAssembly or JavaScript. They need no virtual machine, so they are here in
//! every runner, beside what it has for all others.
//!
//! Each run is a process of its own, which is this same program once more: see crates/wasm. It can
//! open the compiled code and its two doors, and nothing else, and after its start not even that.
//! What is compiled stays here under the ID that the host gave it, as the disks do.

use std::collections::{ BTreeSet , HashMap };
use std::ffi::OsStr;
use std::fs::{ self , DirBuilder , File , Permissions };
use std::io::{ self , Read , Write as _ };
use std::os::fd::OwnedFd;
use std::os::unix::fs::{ DirBuilderExt as _ , MetadataExt as _ , PermissionsExt as _ };
use std::os::unix::process::CommandExt as _;
use std::path::{ Path , PathBuf };
use std::process::Stdio;
use std::sync::{ Arc , Mutex , MutexGuard , PoisonError };
use std::time::Duration;

use anyhow::{ Context as _ , Result , bail , ensure };
use link::{
	Arrived , Disk , Door , HOST_PORT , HOST_SOCKET , OUTSIDE_PORT , Pass , Running , Start , is_id ,
};
use sha2::{ Digest as _ , Sha256 };
use tokio::io::{ AsyncRead , AsyncReadExt as _ , AsyncWriteExt as _ , BufReader };
use tokio::net::unix::pipe;
use tokio::net::{ UnixListener , UnixStream };
use tokio::process::Command;
use tokio::sync::{ Semaphore , oneshot , watch };
use tokio::task::JoinSet;
use tokio::time::timeout;
use wasm::{ Kind , Run };

use crate::confine::Wall;
use crate::vms::{ Folder , memory_of , pass_on , wait_for_end };

/// How many are compiled at the same time.
const AT_ONCE: usize = 2;

/// The longest that compiling one takes.
const LONGEST: Duration = Duration::from_secs( 2 * 60 );

/// The largest lambda, and the largest thing that comes out of compiling one, in bytes.
const MOST_FILES: u64 = 256 * MIB;
const MOST_COMPILED: u64 = 1024 * MIB;

/// How much of what is wrong with a lambda is kept.
const MOST_SAID: usize = 2000;

/// How much longer than it is told a process can take to end by itself.
const SPARE: Duration = Duration::from_secs( 3 );

/// How long a process can take to go after it was ended.
const LONGEST_END: Duration = Duration::from_secs( 10 );

/// In the container of a packed app that has no virtual machines, each process has a user that no
/// other one has: this and its number.
const USERS: u32 = 22_000;
const SLOTS: u32 = 1000;

const MIB: u64 = 1024 * 1024;

/// The compiled engine for JavaScript. No ID of the host is the same, as they have a number.
const ENGINE: &str = "javascript";

/// The ends of the names of the files. The last one is written when all else is there.
const COMPILED: &str = "cwasm";
const FILES: &str = "tar";
const PROBLEM: &str = "problem";
const SUM: &str = "sum";

pub struct Programs {
	folder: PathBuf ,
	/// Has a folder for each process.
	sockets: PathBuf ,
	link: PathBuf ,
	/// Whether each process has a user of its own.
	has_users: bool ,
	/// The version of the compiler. What another one made cannot be used.
	stamp: String ,
	compiling: Semaphore ,
	/// Held while the engine for JavaScript is compiled.
	engine: tokio::sync::Mutex<()> ,
	running: Mutex<HashMap<String , Process>> ,
	slots: Mutex<Slots> ,
}

/// The numbers of the users, which are used in turn.
#[ derive( Default ) ]
struct Slots {
	used: BTreeSet<u32> ,
	next: u32 ,
}

struct Process {
	process: u32 ,
	end: watch::Sender<bool> ,
	/// Closed when nothing of it is left.
	gone: watch::Receiver<()> ,
	host: Option<oneshot::Sender<BufReader<UnixStream>>> ,
}

fn lock<T>( mutex: &Mutex<T> ) -> MutexGuard<'_ , T> {
	// A panic cannot leave any of them half changed.
	mutex.lock().unwrap_or_else( PoisonError::into_inner )
}

/// What a tar file of a lambda is.
enum Package {
	/// Its `main.wasm`.
	Wasm( Vec<u8> ) ,
	/// It has a `main.js`.
	JavaScript ,
}

impl Programs {
	/// Uses `folder`, and removes what is broken there or was made by another version. The host
	/// sends that again.
	///
	/// # Errors
	///
	/// The folder cannot be used, or this machine has no WebAssembly.
	pub fn open( folder: &Path , sockets: &Path , link: &Path , has_users: bool ) -> Result<Self> {
		// Others have to read what is in them. They are behind a wall, and nothing here is secret
		// from a lambda that got out of WebAssembly into a process with no rights.
		let mode = if has_users { 0o755 } else { 0o700 };
		for folder in [ folder , sockets ] {
			DirBuilder::new().mode( mode ).recursive( true ).create( folder )?;
		}
		let stamp = wasm::stamp().context( "WebAssembly" )?;
		let all = Self {
			folder: folder.to_owned() ,
			sockets: sockets.to_owned() ,
			link: link.to_owned() ,
			has_users ,
			stamp ,
			compiling: Semaphore::new( AT_ONCE ) ,
			engine: tokio::sync::Mutex::default() ,
			running: Mutex::default() ,
			slots: Mutex::default() ,
		};
		let names: Vec<_> =
			fs::read_dir( folder )?.map( |entry| Ok( entry?.path() ) ).collect::<io::Result<_>>()?;
		let mut good = BTreeSet::new();
		for path in names.iter().filter( |path| path.extension() == Some( OsStr::new( SUM ) ) ) {
			let is_good = names
				.iter()
				.find( |other| {
					other.extension() != path.extension()
						&& other.file_stem() == path.file_stem()
				})
				.is_some_and( |other| all.is_whole( other ) );
			if is_good {
				good.insert( path.file_stem().map( OsStr::to_owned ) );
			}
		}
		for path in names {
			if !good.contains( &path.file_stem().map( OsStr::to_owned ) ) {
				fs::remove_file( &path ).with_context( || path.display().to_string() )?;
			}
		}
		Ok( all )
	}

	/// Whether a file is the same as when it was written, and by this version.
	fn is_whole( &self , path: &Path ) -> bool {
		let sum = fs::read_to_string( path.with_extension( SUM ) );
		sum.is_ok_and( |sum| self.sum_of( path ).is_ok_and( |now| now == sum ) )
	}

	fn sum_of( &self , path: &Path ) -> Result<String> {
		let ( mut hash , mut file ) = ( Sha256::new() , File::open( path )? );
		let mut part = vec![ 0; 256 * 1024 ];
		while let count @ 1.. = file.read( &mut part )? {
			hash.update( &part[ ..count ] );
		}
		// JavaScript is compiled again if its engine is another one.
		let mut of = self.stamp.clone();
		if path.file_stem() == Some( OsStr::new( ENGINE ) ) {
			of = format!( "{of} {}" , hex( &Sha256::digest( wasm::javascript() ) ) );
		}
		Ok( format!( "{of} {}\n" , hex( &hash.finalize() ) ) )
	}

	fn path( &self , id: &str , end: &str ) -> Result<PathBuf> {
		ensure!( is_id( id ) && id != ENGINE , "{id:?} cannot be the ID of a lambda" );
		Ok( self.folder.join( format!( "{id}.{end}" ) ) )
	}

	/// Whether this has the lambda with this ID.
	#[ must_use ]
	pub fn has( &self , id: &str ) -> bool {
		self.path( id , SUM ).is_ok_and( |path| path.exists() )
	}

	/// Compiles a lambda from a tar file of `size` bytes. If something is wrong with it, that is
	/// kept instead, and comes when it starts.
	///
	/// # Errors
	///
	/// There is one with this ID, the tar file is broken or cut short, or the disk is full.
	pub async fn make( &self , id: &str , from: impl AsyncRead + Unpin , size: u64 ) -> Result<()> {
		ensure!( !self.path( id , SUM )?.exists() , "there is a lambda {id} already" );
		ensure!( size <= MOST_FILES , "a lambda for WebAssembly can have at most 256 MB" );
		let mut tar = Vec::new();
		from.take( size ).read_to_end( &mut tar ).await?;
		ensure!( tar.len() as u64 == size , "the tar file was cut short" );
		let ( end , bytes ) = match look( &tar )? {
			Package::JavaScript => {
				self.engine().await?;
				( FILES , tar )
			}
			Package::Wasm( code ) => match self.compile( code ).await? {
				Ok( compiled ) => ( COMPILED , compiled ) ,
				Err( said ) => ( PROBLEM , format!( "main.wasm {said}" ).into_bytes() ) ,
			} ,
		};
		self.keep( self.path( id , end )? , bytes )
	}

	/// Writes a file, and then what says that it is whole.
	fn keep( &self , path: PathBuf , bytes: Vec<u8> ) -> Result<()> {
		let write = |path: &Path , bytes: &[ u8 ]| -> io::Result<()> {
			let mut file = File::create( path )?;
			file.set_permissions( Permissions::from_mode( if self.has_users {
				0o644
			} else {
				0o600
			}))?;
			file.write_all( bytes )?;
			file.sync_all()
		};
		let sum = path.with_extension( SUM );
		let written = write( &path , &bytes ).map_err( Into::into ).and_then( |()| {
			let part = path.with_extension( "part" );
			write( &part , self.sum_of( &path )?.as_bytes() )?;
			Ok( fs::rename( part , sum )? )
		});
		written.inspect_err( |_: &anyhow::Error| drop( fs::remove_file( &path ) ) )
	}

	/// The compiled engine for JavaScript. It is made once for each version.
	async fn engine( &self ) -> Result<PathBuf> {
		let path = self.folder.join( format!( "{ENGINE}.{COMPILED}" ) );
		let _one_at_a_time = self.engine.lock().await;
		if !path.with_extension( SUM ).exists() {
			match self.compile( wasm::javascript().to_vec() ).await? {
				Ok( compiled ) => self.keep( path.clone() , compiled )? ,
				Err( said ) => bail!( "the engine for JavaScript {said}" ) ,
			}
		}
		Ok( path )
	}

	/// Compiles in a process that can open nothing. Gives what is wrong with the code if it cannot
	/// be compiled.
	async fn compile( &self , code: Vec<u8> ) -> Result<std::result::Result<Vec<u8> , String>> {
		let _turn = self.compiling.acquire().await?;
		let slot = self.take_slot()?;
		let done = async {
			let mut command = self.command( &[ "compile".to_owned() ] , Wall::default() , slot )?;
			command.stdin( Stdio::piped() ).stdout( Stdio::piped() ).stderr( Stdio::piped() );
			let mut child = Command::from( command ).kill_on_drop( true ).spawn()?;
			let mut stdin = child.stdin.take().context( "no stdin" )?;
			let mut stdout = child.stdout.take().context( "no stdout" )?.take( MOST_COMPILED );
			let feed = async move {
				// If it ends before it has read all, it says why.
				let _ = stdin.write_all( &code ).await;
			};
			let mut compiled = Vec::new();
			let work = async {
				let ( () , read , done ) = tokio::join!(
					feed ,
					stdout.read_to_end( &mut compiled ) ,
					child.wait_with_output()
				);
				read.and( done )
			};
			let done =
				timeout( LONGEST , work ).await.context( "a lambda took too long to compile" )??;
			match done.status.code() {
				Some( 0 ) => Ok( Ok( compiled ) ) ,
				Some( wasm::WRONG ) => {
					compiled.truncate( MOST_SAID );
					Ok( Err( String::from_utf8_lossy( &compiled ).into_owned() ) )
				}
				_ => {
					let said = String::from_utf8_lossy( &done.stderr ).trim().to_owned();
					bail!( "the compiler ended with {}. {said}" , done.status )
				}
			}
		};
		let done = done.await;
		self.free_slot( slot );
		done
	}

	/// This same program with these words, behind a wall.
	fn command(
		&self ,
		words: &[ String ] ,
		wall: Wall ,
		slot: Option<u32> ,
	) -> Result<std::process::Command> {
		let own = std::env::current_exe()?;
		let mut command = std::process::Command::new( &own );
		command.arg( wasm::WORD ).args( words ).env_clear();
		if let Some( slot ) = slot {
			// This gives up every right of root, and the groups.
			command.uid( USERS + slot ).gid( USERS + slot );
		}
		Wall { runs: vec![ own ] , ..wall }.around( &mut command )?;
		Ok( command )
	}

	fn take_slot( &self ) -> Result<Option<u32>> {
		if !self.has_users {
			return Ok( None );
		}
		let mut slots = lock( &self.slots );
		let free = ( 0..SLOTS )
			.map( |step| ( slots.next + step ) % SLOTS )
			.find( |slot| !slots.used.contains( slot ) )
			.context( "there are too many lambdas" )?;
		slots.used.insert( free );
		slots.next = ( free + 1 ) % SLOTS;
		Ok( Some( free ) )
	}

	fn free_slot( &self , slot: Option<u32> ) {
		if let Some( slot ) = slot {
			lock( &self.slots ).used.remove( &slot );
		}
	}

	/// # Errors
	///
	/// It is there and stays there.
	pub fn delete( &self , id: &str ) -> Result<()> {
		for end in [ SUM , COMPILED , FILES , PROBLEM ] {
			match fs::remove_file( self.path( id , end )? ) {
				Err( error ) if error.kind() != io::ErrorKind::NotFound => {
					return Err( error.into() );
				}
				_ => {}
			}
		}
		Ok( () )
	}

	/// # Errors
	///
	/// The folder cannot be read.
	pub fn list( &self ) -> Result<Vec<Disk>> {
		let mut all = Vec::new();
		for entry in fs::read_dir( &self.folder )? {
			let name = entry?.file_name().to_string_lossy().into_owned();
			let Some( ( id , SUM ) ) = name.rsplit_once( '.' ) else { continue };
			if id != ENGINE {
				let about = [ COMPILED , FILES , PROBLEM ].iter().find_map( |end| {
					fs::metadata( self.folder.join( format!( "{id}.{end}" ) ) ).ok()
				});
				let bytes = about.map_or( 0 , |about| about.blocks() * 512 );
				all.push( Disk { id: id.to_owned() , bytes } );
			}
		}
		Ok( all )
	}

	/// Starts one. It ends by itself, by `stop`, when its time is up, or with the host's
	/// connection.
	///
	/// # Errors
	///
	/// Something is wrong with what was asked for, or with the runner.
	pub async fn start( self: &Arc<Self> , what: &Start , pass: &Pass ) -> Result<()> {
		ensure!( is_id( &what.id ) , "{:?} cannot be the ID of a sandbox" , what.id );
		ensure!( !lock( &self.running ).contains_key( &what.id ) , "{} is running already" , what.id );
		let code = what.code.as_deref().context( "there is no lambda to run" )?;
		let at = |end: &str| self.path( code , end ).map( |path| path.exists().then_some( path ) );
		let ( kind , reads ) = if let Some( code ) = at( COMPILED )? {
			( Kind::Wasm( code.clone() ) , vec![ code ] )
		} else if let Some( files ) = at( FILES )? {
			let engine = self.engine().await?;
			( Kind::JavaScript( engine.clone() , files.clone() ) , vec![ engine , files ] )
		} else if let Some( problem ) = at( PROBLEM )? {
			( Kind::Broken( fs::read_to_string( problem )? ) , Vec::new() )
		} else {
			bail!( "there is no lambda {code}" );
		};
		let slot = self.take_slot()?;
		let started = self.spawn( what , pass , kind , reads , slot );
		if started.is_err() {
			self.free_slot( slot );
		}
		started
	}

	fn spawn(
		self: &Arc<Self> ,
		what: &Start ,
		pass: &Pass ,
		kind: Kind ,
		reads: Vec<PathBuf> ,
		slot: Option<u32> ,
	) -> Result<()> {
		let folder = Folder::make( self.sockets.join( &what.id ) )?;
		let listen = |name: &str , mode: u32| -> Result<( PathBuf , UnixListener )> {
			let path = folder.0.join( name );
			let listener = UnixListener::bind( &path )?;
			fs::set_permissions( &path , Permissions::from_mode( mode ) )?;
			Ok( ( path , listener ) )
		};
		// Anybody can come to these, and only this process is let in.
		let mode = if slot.is_some() { 0o666 } else { 0o600 };
		let ( host_path , host ) = listen( &format!( "host-{HOST_PORT}" ) , mode )?;
		let ( outside_path , outside ) = listen( &format!( "outside-{OUTSIDE_PORT}" ) , mode )?;
		if slot.is_some() {
			fs::set_permissions( &folder.0 , Permissions::from_mode( 0o711 ) )?;
		}
		let run = Run {
			kind ,
			memory: what.memory * MIB ,
			longest: what.longest ,
			doors: Some( ( host_path , outside_path ) ) ,
		};
		let ( near , far ) = std::os::unix::net::UnixStream::pair()?;
		near.set_nonblocking( true )?;
		let near = UnixStream::from_std( near )?;
		let ( reader , writer ) = io::pipe()?;
		let words = pipe::Receiver::from_owned_fd( reader.into() )?;
		// Its doors are not among these, because a wall knows no rule for connecting.
		let wall = Wall { reads , ..Wall::default() };
		let mut command = self.command( &run.words()[ 1.. ] , wall , slot )?;
		command
			.stdin( Stdio::from( OwnedFd::from( far ) ) )
			.stdout( Stdio::null() )
			.stderr( Stdio::from( writer ) );
		let mut child = Command::from( command ).kill_on_drop( true ).spawn().context( "a lambda" )?;
		let process = child.id().context( "a new process has no number" )?;
		// As with a virtual machine. The runner of a packed app may not do it for another user.
		if slot.is_none()
			&& let Err( error ) = fs::write( format!( "/proc/{process}/oom_score_adj" ) , "900" )
		{
			eprintln!( "[error] the memory score of a lambda: {error}" );
		}

		let ( end , ending ) = watch::channel( false );
		let ( is_gone , gone ) = watch::channel( () );
		let ( host_sender , host_arrives ) = oneshot::channel();
		let one = Process { process , end , gone , host: Some( host_sender ) };
		lock( &self.running ).insert( what.id.clone() , one );
		let mut work = JoinSet::new();
		for ( listener , door ) in [ ( host , Door::Host ) , ( outside , Door::Outside ) ] {
			let line = Arrived { from: what.id.clone() , to: door , pass: pass.clone() };
			work.spawn( pass_on( listener , process , line , self.link.join( HOST_SOCKET ) ) );
		}
		let ( all , id ) = ( Arc::clone( self ) , what.id.clone() );
		let longest = Duration::from_secs( what.longest ) + SPARE;
		tokio::spawn( async move {
			let near = async { Ok( near ) };
			let why = wait_for_end( &mut child , words , near , host_arrives , ending , longest ).await;
			if let Some( why ) = why {
				eprintln!( "[wasm] {id} {why}" );
			}
			let is_over = match slot {
				None => child.kill().await.is_ok() ,
				Some( slot ) => end_as( USERS + slot , &mut child ).await ,
			};
			work.shutdown().await;
			drop( folder );
			lock( &all.running ).remove( &id );
			// The number of one that could not be ended is never used again.
			if is_over {
				all.free_slot( slot );
			} else {
				eprintln!( "[error] the process of {id} does not end" );
			}
			drop( is_gone );
		});
		Ok( () )
	}

	/// Gives one the host's connection for its frames, if it is here.
	///
	/// # Errors
	///
	/// It has a connection already.
	pub fn join(
		&self ,
		id: &str ,
		host: BufReader<UnixStream> ,
	) -> Result<Option<BufReader<UnixStream>>> {
		let mut running = lock( &self.running );
		let Some( process ) = running.get_mut( id ) else { return Ok( Some( host ) ) };
		// If it ended just now, the connection is dropped, and the host sees that.
		let _ = process.host.take().context( "it has a connection already" )?.send( host );
		Ok( None )
	}

	/// Ends one and waits until nothing of it is left. One that is not here is fine.
	pub async fn stop( &self , id: &str ) {
		let gone = lock( &self.running ).get( id ).map( Process::stop );
		if let Some( mut gone ) = gone {
			while gone.changed().await.is_ok() {}
		}
	}

	pub async fn stop_all( &self ) {
		let all: Vec<_> = lock( &self.running ).values().map( Process::stop ).collect();
		for mut gone in all {
			while gone.changed().await.is_ok() {}
		}
	}

	/// What each takes of the machine's memory.
	#[ must_use ]
	pub fn usage( &self ) -> Vec<Running> {
		let running = lock( &self.running );
		let one = |( id , one ): ( &String , &Process )| Running {
			id: id.clone() ,
			memory: memory_of( one.process ) ,
		};
		running.iter().map( one ).collect()
	}
}

impl Process {
	fn stop( &self ) -> watch::Receiver<()> {
		self.end.send_replace( true );
		self.gone.clone()
	}
}

/// Ends a process that belongs to another user, which needs somebody who is that user.
async fn end_as( user: u32 , child: &mut tokio::process::Child ) -> bool {
	let Some( process ) = child.id() else { return true };
	let sent = async {
		let mut command = Command::new( std::env::current_exe()? );
		command.args( [ "end" , &process.to_string() , "now" ] ).uid( user ).gid( user );
		command.env_clear().stdin( Stdio::null() ).status().await
	};
	if let Err( error ) = sent.await {
		eprintln!( "[error] a lambda cannot be ended: {error}" );
	}
	timeout( LONGEST_END , child.wait() ).await.is_ok()
}

/// Finds out what is in the tar file of a lambda.
fn look( tar: &[ u8 ] ) -> Result<Package> {
	let mut has_script = false;
	for entry in tar::Archive::new( tar ).entries()? {
		let mut entry = entry?;
		let name = entry.path()?.into_owned();
		let name = name.strip_prefix( "." ).unwrap_or( &name );
		if name == Path::new( "main.wasm" ) {
			let mut code = Vec::new();
			entry.read_to_end( &mut code )?;
			return Ok( Package::Wasm( code ) );
		}
		has_script |= name == Path::new( "main.js" );
	}
	ensure!( has_script , "there is no main.wasm and no main.js" );
	Ok( Package::JavaScript )
}

fn hex( bytes: &[ u8 ] ) -> String {
	bytes.iter().map( |byte| format!( "{byte:02x}" ) ).collect()
}
