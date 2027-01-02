//! Virtual machines: each is one Firecracker process, with a folder of its own for
//! its sockets.

use std::collections::HashMap;
use std::fs::{ self , DirBuilder };
use std::io;
use std::os::unix::fs::DirBuilderExt as _;
use std::path::{ Path , PathBuf };
use std::process::Stdio;
use std::sync::{ Arc , Mutex , MutexGuard , PoisonError };
use std::time::Duration;

use anyhow::{ Context as _ , Result , ensure };
use link::{
	Arrived , Door , FRAMES_PORT , Finished , HOST_PORT , HOST_SOCKET , OUTSIDE_PORT , Pass , Running ,
	Start , Usage , is_id ,
};
use rustix::process::{ Pid , setpriority_process };
use serde_json::json;
use tokio::io::{ AsyncReadExt as _ , AsyncWriteExt as _ , BufReader , copy , copy_bidirectional };
use tokio::net::unix::pipe;
use tokio::net::{ UnixListener , UnixStream };
use tokio::process::{ Child , Command };
use tokio::sync::{ Semaphore , oneshot , watch };
use tokio::task::JoinSet;
use tokio::time::sleep;

use crate::confine::Wall;
use crate::disks::{ Disks , Scratch };

/// How many connections one machine can have through each door.
const CONNECTIONS: usize = 64;

/// The device that Firecracker needs besides its own files.
const KVM: &str = "/dev/kvm";

/// How far builds stand behind everything else that wants a processor.
const BUILD_PRIORITY: i32 = 10;

/// What the kernel is told. No serial console and no search for a keyboard, which
/// take most of the time of a start. The kernel does not test its own encryption
/// each time either, which would take a third of what is left. With psi it says when a
/// lambda stands still for want of memory. The words after -- go to the first program.
const KERNEL_WORDS: &str = "reboot=k panic=-1 quiet loglevel=0 8250.nr_uarts=0 pci=off \
     i8042.noaux i8042.nomux i8042.dumbkbd i8042.nopnp psi=1 cryptomgr.notests";

/// The checked files that every machine is started with.
#[ derive( Clone , Debug ) ]
pub struct Parts {
	pub firecracker: PathBuf ,
	pub kernel: PathBuf ,
	/// The first program, packed as the kernel's first file system.
	pub start: PathBuf ,
	/// The disk of lambdas that have no image of their own.
	pub root: PathBuf ,
	/// The disk of the system that builds images.
	pub builder: PathBuf ,
}

pub struct Machines {
	parts: Parts ,
	/// Has a folder for each machine. It is in memory.
	sockets: PathBuf ,
	link: PathBuf ,
	pub disks: Disks ,
	running: Mutex<HashMap<String , Machine>> ,
	/// The disks of builds, by the machine.
	builds: Mutex<HashMap<String , BuildDisks>> ,
}

struct BuildDisks {
	cache: Scratch ,
	/// Gets the finished files, as a tar file.
	out: Scratch ,
}

struct Machine {
	process: u32 ,
	/// Set to true to end it.
	end: watch::Sender<bool> ,
	/// Closed when nothing of it is left.
	gone: watch::Receiver<()> ,
	/// Takes the host's connection. There is only one.
	host: Option<oneshot::Sender<BufReader<UnixStream>>> ,
}

impl Machines {
	/// # Errors
	///
	/// The folder for sockets cannot be made.
	pub fn new( parts: Parts , sockets: &Path , link: &Path , disks: Disks ) -> Result<Self> {
		DirBuilder::new().mode( 0o700 ).recursive( true ).create( sockets )?;
		let ( sockets , link ) = ( sockets.to_owned() , link.to_owned() );
		let ( running , builds ) = ( Mutex::default() , Mutex::default() );
		Ok( Self { parts , sockets , link , disks , running , builds } )
	}

	fn running( &self ) -> MutexGuard<'_ , HashMap<String , Machine>> {
		// A panic cannot leave the list half changed.
		self.running.lock().unwrap_or_else( PoisonError::into_inner )
	}

	fn builds( &self ) -> MutexGuard<'_ , HashMap<String , BuildDisks>> {
		self.builds.lock().unwrap_or_else( PoisonError::into_inner )
	}

	/// Starts a machine. It ends by itself, by `stop`, when its time is up, or with the
	/// host's connection. What it sends to the host goes there with `pass`.
	///
	/// # Errors
	///
	/// Something is wrong with what was asked for, or with the runner.
	pub async fn start( self: &Arc<Self> , what: &Start , pass: &Pass ) -> Result<()> {
		ensure!( is_id( &what.id ) , "{:?} cannot be the ID of a sandbox" , what.id );
		ensure!( !self.running().contains_key( &what.id ) , "{} is running already" , what.id );
		let folder = Folder::make( self.sockets.join( &what.id ) )?;
		let socket = folder.0.join( "v.sock" );
		// Firecracker connects to these when the machine opens a port.
		let listen = |port: u32| UnixListener::bind( folder.0.join( format!( "v.sock_{port}" ) ) );
		let frames = listen( FRAMES_PORT )?;
		let host = listen( HOST_PORT.into() )?;
		let outside = listen( OUTSIDE_PORT.into() )?;

		let usual = if what.build.is_some() { &self.parts.builder } else { &self.parts.root };
		let root =
			what.root.as_ref().map_or_else( || Ok( usual.clone() ) , |id| self.disks.find( id ) )?;
		let mut drives = vec![ drive( "root" , &root , true ) ];
		// The files Firecracker may touch, besides the parts that every machine reads.
		let mut reads = vec![ root.clone() ];
		let mut writes = Vec::new();
		if let Some( code ) = &what.code {
			let name = if what.build.is_some() { "context" } else { "code" };
			let path = self.disks.find( code )?;
			drives.push( drive( name , &path , true ) );
			reads.push( path );
		}
		let mut build = None;
		if let Some( link::Build { cache , disk } ) = &what.build {
			let cache = self.disks.cache( cache.as_deref() , &what.id , *disk ).await?;
			let out = self.disks.out( &what.id , *disk )?;
			drives.push( drive( "cache" , cache.path() , false ) );
			drives.push( drive( "out" , out.path() , false ) );
			writes.push( cache.path().to_owned() );
			writes.push( out.path().to_owned() );
			build = Some( BuildDisks { cache , out } );
		}
		let mut scratch = None;
		if what.scratch > 0 {
			let disk = self.disks.scratch( &what.id , what.scratch ).await?;
			drives.push( drive( "scratch" , disk.path() , false ) );
			writes.push( disk.path().to_owned() );
			scratch = Some( disk );
		}
		// They are /dev/vda, /dev/vdb and so on, in this order.
		let names: Vec<&str> =
			drives.iter().filter_map( |drive| drive[ "drive_id" ].as_str() ).collect();
		let settings = json!( {
			"boot-source": {
				"kernel_image_path": self.parts.kernel ,
				"initrd_path": self.parts.start ,
				"boot_args": format!( "{KERNEL_WORDS} -- {}" , names.join( " " ) ) ,
			} ,
			"drives": drives ,
			"machine-config": { "vcpu_count": what.cpu , "mem_size_mib": what.memory } ,
			// The number only has to be above 2. No machine can see another one's.
			"vsock": { "guest_cid": 3 , "uds_path": socket } ,
			"entropy": {} ,
		});
		let file = folder.0.join( "vm.json" );
		fs::write( &file , settings.to_string() )?;

		let ( reader , writer ) = std::io::pipe()?;
		let words = pipe::Receiver::from_owned_fd( reader.into() )?;
		let mut command = std::process::Command::new( &self.parts.firecracker );
		command
			.args( [ "--no-api" , "--config-file" ] )
			.arg( &file )
			.env_clear()
			.stdin( Stdio::null() )
			.stdout( Stdio::from( writer.try_clone()? ) )
			.stderr( Stdio::from( writer ) );
		// Even one that breaks out of its machine can open only these files.
		let Parts { firecracker , kernel , start , .. } = &self.parts;
		reads.extend( [ kernel.clone() , start.clone() ] );
		let wall = Wall {
			own: vec![ folder.0.clone() ] ,
			reads ,
			writes ,
			runs: vec![ firecracker.clone() ] ,
			devices: vec![ KVM.into() ] ,
		};
		wall.around( &mut command )?;
		let mut child =
			Command::from( command ).kill_on_drop( true ).spawn().context( "firecracker" )?;
		let process = child.id().context( "a new process has no number" )?;
		// If the container runs out of memory, a machine goes and not the runner.
		if let Err( error ) = fs::write( format!( "/proc/{process}/oom_score_adj" ) , "900" ) {
			eprintln!( "[error] the memory score of a machine: {error}" );
		}

		if let Some( build ) = build {
			let number = i32::try_from( process ).ok().and_then( Pid::from_raw );
			if let Err( error ) = setpriority_process( number , BUILD_PRIORITY ) {
				eprintln!( "[error] the priority of a build: {error}" );
			}
			self.builds().insert( what.id.clone() , build );
		}

		let ( end , ending ) = watch::channel( false );
		let ( is_gone , gone ) = watch::channel( () );
		let ( host_sender , host_arrives ) = oneshot::channel();
		let machine = Machine { process , end , gone , host: Some( host_sender ) };
		self.running().insert( what.id.clone() , machine );

		let mut work = JoinSet::new();
		for ( listener , door ) in [ ( host , Door::Host ) , ( outside , Door::Outside ) ] {
			let line = Arrived { from: what.id.clone() , to: door , pass: pass.clone() };
			work.spawn( pass_on( listener , process , line , self.link.join( HOST_SOCKET ) ) );
		}
		let ( all , id , longest ) =
			( Arc::clone( self ) , what.id.clone() , Duration::from_secs( what.longest ) );
		tokio::spawn( async move {
			// Only the first connection is the first program's. Nothing in the machine can open
			// another one.
			let first = async move { accept_from( &frames , process ).await };
			let why =
				wait_for_end( &mut child , words , first , host_arrives , ending , longest ).await;
			if let Some( why ) = why {
				eprintln!( "[machine] {id} {why}" );
			}
			let _ = child.kill().await;
			work.shutdown().await;
			drop( ( scratch , folder ) );
			all.running().remove( &id );
			drop( is_gone );
		});
		Ok( () )
	}

	/// Gives a machine the host's connection for its frames.
	///
	/// # Errors
	///
	/// There is no such machine, or it has one already.
	pub fn join( &self , id: &str , host: BufReader<UnixStream> ) -> Result<()> {
		let sender = self.running().get_mut( id ).context( "there is no such sandbox" )?.host.take();
		// If it ended just now, the connection is dropped, and the host sees that.
		let _ = sender.context( "it has a connection already" )?.send( host );
		Ok( () )
	}

	/// Ends a machine and waits until nothing of it is left.
	pub async fn stop( &self , id: &str ) {
		self.end( id ).await;
		self.builds().remove( id );
	}

	/// Ends the machine of a build, and keeps its cache and its image if they have a name.
	///
	/// # Errors
	///
	/// There is no such build, or its finished files are no tar file. The cache is kept then
	/// too.
	pub async fn finish(
		&self ,
		id: &str ,
		cache: Option<&str> ,
		image: Option<&Finished> ,
	) -> Result<()> {
		self.end( id ).await;
		let BuildDisks { cache: disk , out } =
			self.builds().remove( id ).context( "there is no such build" )?;
		if let Some( name ) = cache {
			self.disks.keep_cache( &disk , name )?;
		}
		if let Some( Finished { id , size } ) = image {
			self.disks.make_image( id , out.path() , *size ).await?;
		}
		Ok( () )
	}

	async fn end( &self , id: &str ) {
		let gone = self.running().get( id ).map( Machine::stop );
		if let Some( mut gone ) = gone {
			while gone.changed().await.is_ok() {}
		}
	}

	pub async fn stop_all( &self ) {
		let all: Vec<_> = self.running().values().map( Machine::stop ).collect();
		for mut gone in all {
			while gone.changed().await.is_ok() {}
		}
		self.builds().clear();
	}

	#[ must_use ]
	pub fn usage( &self ) -> Usage {
		let mut sandboxes: Vec<_> = self
			.running()
			.iter()
			.map( |( id , machine )| Running { id: id.clone() , memory: memory_of( machine.process ) } )
			.collect();
		sandboxes.sort_by( |a , b| a.id.cmp( &b.id ) );
		Usage { sandboxes , scratch: self.disks.scratch_used() }
	}
}

impl Machine {
	fn stop( &self ) -> watch::Receiver<()> {
		self.end.send_replace( true );
		self.gone.clone()
	}
}

fn drive( name: &str , path: &Path , read_only: bool ) -> serde_json::Value {
	json!( { "drive_id": name , "path_on_host": path , "is_root_device": false , "is_read_only": read_only } )
}

/// Joins the machine and the host, and waits for the first reason to end the
/// machine. Gives a line for the log if that is not how it should end.
pub( crate ) async fn wait_for_end(
	child: &mut Child ,
	mut words: pipe::Receiver ,
	machine: impl Future<Output = io::Result<UnixStream>> ,
	host: oneshot::Receiver<BufReader<UnixStream>> ,
	mut ending: watch::Receiver<bool> ,
	longest: Duration ,
) -> Option<String> {
	let mut last_words = Vec::new();
	let ended = {
		let read_words = async {
			let mut part = [ 0; 2048 ];
			while let Ok( count @ 1.. ) = words.read( &mut part ).await {
				last_words.extend_from_slice( &part[ ..count ] );
				let too_many = last_words.len().saturating_sub( 2000 );
				last_words.drain( ..too_many );
			}
		};
		let joined = async {
			let ( machine , host ) = tokio::join!( machine , host );
			if let ( Ok( machine ) , Ok( host ) ) = ( machine , host ) {
				splice( machine , host ).await;
			}
		};
		tokio::select! {
			ended = async { tokio::join!( child.wait() , read_words ).0 } => Some( ended ) ,
			() = joined => None ,
			_ = ending.wait_for( |end| *end ) => None ,
			() = sleep( longest ) => return Some( "was ended, because its time was up".to_owned() ) ,
		}
	};
	let status = ended?.map_or_else( |error| error.to_string() , |status| status.to_string() );
	Some( format!( "ended by itself, {status}. {}" , String::from_utf8_lossy( &last_words ).trim() ) )
}

/// Passes bytes on in both directions until one of the two sides has ended.
pub( crate ) async fn splice( machine: UnixStream , host: BufReader<UnixStream> ) {
	let ( mut from_machine , mut to_machine ) = machine.into_split();
	let ( mut from_host , mut to_host ) = tokio::io::split( host );
	tokio::select! {
		_ = copy( &mut from_machine , &mut to_host ) => {}
		_ = copy( &mut from_host , &mut to_machine ) => {}
	}
}

/// Waits for the next connection from this process. All machines have the same user, so one that
/// broke out could connect here too, and is turned away.
async fn accept_from( listener: &UnixListener , process: u32 ) -> io::Result<UnixStream> {
	loop {
		let ( connection , _ ) = listener.accept().await?;
		let from = connection.peer_cred()?.pid().and_then( |from| u32::try_from( from ).ok() );
		if from == Some( process ) {
			return Ok( connection );
		}
		eprintln!( "[error] process {from:?} came to the socket of machine process {process}" );
	}
}

/// Takes the connections that a machine opens to one door, and passes each on to
/// the host with a line that says where it comes from.
pub( crate ) async fn pass_on( listener: UnixListener , process: u32 , line: Arrived , host: PathBuf ) {
	let mut first = serde_json::to_vec( &line ).unwrap_or_default();
	first.push( b'\n' );
	let ( first , host ) = ( Arc::new( first ) , Arc::new( host ) );
	let room = Arc::new( Semaphore::new( CONNECTIONS ) );
	// They end with this task.
	let mut open = JoinSet::new();
	loop {
		let Ok( place ) = Arc::clone( &room ).acquire_owned().await else { return };
		while open.try_join_next().is_some() {}
		let Ok( mut machine ) = accept_from( &listener , process ).await else {
			sleep( Duration::from_millis( 100 ) ).await;
			continue;
		};
		let ( first , host ) = ( Arc::clone( &first ) , Arc::clone( &host ) );
		open.spawn( async move {
			let _place = place;
			// Without a host, the lambda sees that the connection was closed.
			if let Ok( mut host ) = UnixStream::connect( host.as_path() ).await
				&& host.write_all( &first ).await.is_ok()
			{
				let _ = copy_bidirectional( &mut machine , &mut host ).await;
			}
		});
	}
}

/// What a process takes of the machine's memory, in bytes.
pub( crate ) fn memory_of( process: u32 ) -> u64 {
	let text = fs::read_to_string( format!( "/proc/{process}/statm" ) ).unwrap_or_default();
	let pages: u64 = text.split( ' ' ).nth( 1 ).and_then( |pages| pages.parse().ok() ).unwrap_or( 0 );
	pages * rustix::param::page_size() as u64
}

/// The folder of one machine. It goes with everything in it.
pub( crate ) struct Folder( pub PathBuf );

impl Folder {
	pub fn make( path: PathBuf ) -> Result<Self> {
		DirBuilder::new().mode( 0o700 ).create( &path ).context( "the folder of a sandbox" )?;
		Ok( Self( path ) )
	}
}

impl Drop for Folder {
	fn drop( &mut self ) {
		if let Err( error ) = fs::remove_dir_all( &self.0 ) {
			eprintln!( "[error] {} is still there: {error}" , self.0.display() );
		}
	}
}
