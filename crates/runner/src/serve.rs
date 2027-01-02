//! Answers the host on the runner's socket.

use std::fs;
use std::io;
use std::os::unix::fs::{ MetadataExt as _ , chown };
use std::os::unix::net::UnixStream as Connection;
use std::path::{ Path , PathBuf };
use std::sync::{ Arc , Mutex , MutexGuard , PoisonError };
use std::time::Duration;

use anyhow::{ Context as _ , Result , bail , ensure };
use link::{ Answer , Ask , LINE_LIMIT , Open , Pass , RUNNER_SOCKET , Reply , Request , receive , send };
use rustix::fs::Mode;
use serde::Serialize;
use serde::de::DeserializeOwned;
use tokio::io::{ AsyncBufReadExt as _ , AsyncReadExt as _ , AsyncWriteExt as _ , BufReader };
use tokio::net::{ UnixListener , UnixStream };
use tokio::signal::unix::{ SignalKind , signal };
use tokio::sync::mpsc;
use tokio::task::JoinSet;
use tokio::time::{ sleep , timeout };

use crate::disks::Disks;
use crate::processes::{ Processes , Roots };
use crate::vms::{ Machines , Parts };
use crate::wasm::Programs;
use crate::{ COMMIT , LINK , confine };

/// How long a new connection may take to say what it is for.
const FIRST_LINE: Duration = Duration::from_secs( 10 );

/// Where everything is. In the container it is always the same.
#[ derive( Clone , Debug ) ]
pub struct Places {
	pub parts: Parts ,
	pub link: PathBuf ,
	pub disks: PathBuf ,
	pub sockets: PathBuf ,
	/// The files that lambdas without a virtual machine see.
	pub roots: PathBuf ,
	/// The disks that came with a packed app.
	pub given: Option<PathBuf> ,
}

/// What runs the lambdas.
#[ derive( Clone , Copy , Debug , PartialEq , Eq ) ]
pub enum Kind {
	Machines ,
	/// Weaker, and only for a packed app.
	Processes ,
}

impl Default for Places {
	fn default() -> Self {
		let part = |name: &str| Path::new( "/app/parts" ).join( name );
		let parts = Parts {
			firecracker: part( "firecracker" ) ,
			kernel: part( "vmlinux" ) ,
			start: part( "start.cpio" ) ,
			root: part( "root.squashfs" ) ,
			builder: part( "builder.squashfs" ) ,
		};
		Self {
			parts ,
			link: LINK.into() ,
			disks: "/vm".into() ,
			sockets: "/tmp/machines".into() ,
			roots: "/roots".into() ,
			given: None ,
		}
	}
}

struct Sandboxes {
	others: Others ,
	/// What needs neither.
	programs: Arc<Programs> ,
}

enum Others {
	Machines( Arc<Machines> ) ,
	Processes( Arc<Processes> ) ,
}

struct Runner {
	sandboxes: Arc<Sandboxes> ,
	/// The pass of the host, while there is one.
	host: Mutex<Option<Pass>> ,
}

/// Runs until the container is stopped.
///
/// # Errors
///
/// Something is missing that every sandbox needs.
pub fn serve( places: &Places , kind: Kind ) -> Result<()> {
	let threads =
		tokio::runtime::Builder::new_multi_thread().worker_threads( 2 ).enable_all().build()?;
	threads.block_on( async {
		let sandboxes = Arc::new( Sandboxes::open( places , kind ).await? );
		let runner = Arc::new( Runner { sandboxes , host: Mutex::default() } );
		let mut stop = signal( SignalKind::terminate() )?;
		let mut interrupt = signal( SignalKind::interrupt() )?;
		let listener = listen( &places.link.join( RUNNER_SOCKET ) )?;
		eprintln!( "[start] commit {COMMIT}" );
		match confine::check() {
			Ok( () ) => eprintln!( "[start] each sandbox gets a wall of its own" ) ,
			Err( error ) => eprintln!(
				"[start] warning: the sandboxes have no wall, or only a part of it: {error:#}"
			) ,
		}
		loop {
			tokio::select! {
				arrived = listener.accept() => match arrived {
					Ok( ( connection , _ ) ) => {
						tokio::spawn( Arc::clone( &runner ).answer( connection ) );
					}
					Err( error ) => {
						eprintln!( "[error] a connection: {error}" );
						sleep( Duration::from_millis( 100 ) ).await;
					}
				} ,
				_ = stop.recv() => break ,
				_ = interrupt.recv() => break ,
			}
		}
		drop( listener );
		runner.sandboxes.stop_all().await;
		Ok( () )
	})
}

impl Sandboxes {
	async fn open( places: &Places , kind: Kind ) -> Result<Self> {
		let Parts { firecracker , kernel , start , root , builder } = &places.parts;
		let given = places.given.clone();
		if kind == Kind::Processes {
			let given =
				given.context( "lambdas without virtual machines are only for a packed app" )?;
			let roots = Roots::open( &places.roots , &given , root ).await?;
			let others = Others::Processes( Processes::new( roots , &places.link ).await? );
			let programs = Programs::open(
				&places.roots.join( "wasm" ) ,
				&places.sockets ,
				&places.link ,
				true ,
			)?;
			return Ok( Self { others , programs: Arc::new( programs ) } );
		}
		let mut needed = vec![ Path::new( "/dev/kvm" ) , firecracker , kernel , start , root ];
		// A packed app has its images already.
		needed.extend( given.is_none().then_some( builder.as_path() ) );
		for path in needed {
			fs::File::open( path ).with_context( || path.display().to_string() )?;
		}
		let disks = Disks::open( &places.disks , given )?;
		let machines = Machines::new( places.parts.clone() , &places.sockets , &places.link , disks )?;
		let programs =
			Programs::open( &places.disks.join( "wasm" ) , &places.sockets , &places.link , false )?;
		Ok( Self { others: Others::Machines( Arc::new( machines ) ) , programs: Arc::new( programs ) } )
	}

	fn join( &self , id: &str , stream: Stream ) -> Result<()> {
		let Some( stream ) = self.programs.join( id , stream )? else { return Ok( () ) };
		match &self.others {
			Others::Machines( all ) => all.join( id , stream ) ,
			Others::Processes( all ) => all.join( id , stream ) ,
		}
	}

	async fn stop( &self , id: &str ) {
		self.programs.stop( id ).await;
		match &self.others {
			Others::Machines( all ) => all.stop( id ).await ,
			Others::Processes( all ) => all.stop( id ).await ,
		}
	}

	async fn stop_all( &self ) {
		self.programs.stop_all().await;
		match &self.others {
			Others::Machines( all ) => all.stop_all().await ,
			Others::Processes( all ) => all.stop_all().await ,
		}
	}

	async fn make( &self , id: &str , from: &mut Stream , size: u64 , wasm: bool ) -> Result<()> {
		if wasm {
			return self.programs.make( id , from , size ).await;
		}
		match &self.others {
			Others::Machines( all ) => all.disks.make( id , from , size ).await ,
			Others::Processes( all ) => all.roots.make( id , from , size ).await ,
		}
	}

	/// Opens the disk of an image, for the host that packs an app.
	async fn read( &self , id: &str ) -> Result<( tokio::fs::File , u64 )> {
		let Others::Machines( all ) = &self.others else { bail!( "this app is packed already" ) };
		ensure!( id.starts_with( "image-" ) , "{id:?} is no image" );
		let file = tokio::fs::File::open( all.disks.find( id )? ).await?;
		let size = file.metadata().await?.len();
		Ok( ( file , size ) )
	}

	async fn answer( &self , ask: Ask , pass: &Pass ) -> Reply {
		match ask {
			Ask::Start( what ) if what.wasm => reply( self.programs.start( &what , pass ).await ) ,
			Ask::Start( what ) => reply( match &self.others {
				Others::Machines( all ) => all.start( &what , pass ).await ,
				Others::Processes( all ) => all.start( &what , pass ).await ,
			}) ,
			Ask::Stop { id } => {
				self.stop( &id ).await;
				Reply::Done
			}
			Ask::Finish { id , cache , image } => match &self.others {
				Others::Machines( all ) => {
					reply( all.finish( &id , cache.as_deref() , image.as_ref() ).await )
				}
				Others::Processes( _ ) => Reply::Failed( "nothing is built here".to_owned() ) ,
			} ,
			Ask::DeleteDisk { id } if self.programs.has( &id ) => reply( self.programs.delete( &id ) ) ,
			Ask::DeleteDisk { id } => reply( match &self.others {
				Others::Machines( all ) => all.disks.delete( &id ) ,
				Others::Processes( all ) => all.roots.delete( &id ) ,
			}) ,
			Ask::ListDisks => {
				let disks = match &self.others {
					Others::Machines( all ) => all.disks.list() ,
					Others::Processes( all ) => all.roots.list() ,
				};
				let all = disks.and_then( |mut disks| {
					disks.extend( self.programs.list()? );
					Ok( disks )
				});
				all.map_or_else( |error| reply( Err( error ) ) , Reply::Disks )
			}
			Ask::Usage => {
				let mut usage = match &self.others {
					Others::Machines( all ) => all.usage() ,
					Others::Processes( all ) => all.usage() ,
				};
				usage.sandboxes.extend( self.programs.usage() );
				Reply::Usage( usage )
			}
		}
	}
}

/// Opens the socket for the host's user, who shares the folder's group.
fn listen( path: &Path ) -> Result<UnixListener> {
	match fs::remove_file( path ) {
		Err( error ) if error.kind() != io::ErrorKind::NotFound => {
			return Err( error ).context( path.display().to_string() );
		}
		_ => {}
	}
	let before = rustix::process::umask( Mode::from_raw_mode( 0o007 ) );
	let listener = UnixListener::bind( path ).with_context( || path.display().to_string() );
	rustix::process::umask( before );
	let listener = listener?;
	// In a packed app the folder does not pass its group on.
	let group = path.parent().map( fs::metadata ).transpose()?.map( |about| about.gid() );
	chown( path , None , group ).with_context( || path.display().to_string() )?;
	Ok( listener )
}

/// Whether the runner whose socket is in `link` answers.
///
/// # Errors
///
/// It does not.
pub fn health( link: &Path ) -> Result<()> {
	let mut connection = Connection::connect( link.join( RUNNER_SOCKET ) )?;
	connection.set_read_timeout( Some( Duration::from_secs( 4 ) ) )?;
	send( &mut connection , &Open::Health )?;
	match receive( &mut connection )? {
		Reply::Done => Ok( () ) ,
		other => bail!( "{other:?}" ) ,
	}
}

type Stream = BufReader<UnixStream>;

impl Runner {
	fn host( &self ) -> MutexGuard<'_ , Option<Pass>> {
		// A panic cannot leave it half changed.
		self.host.lock().unwrap_or_else( PoisonError::into_inner )
	}

	/// Whether there was no host yet. This one is it then.
	fn take_host( &self , pass: &Pass ) -> bool {
		let mut host = self.host();
		let is_free = host.is_none();
		if is_free {
			*host = Some( pass.clone() );
		}
		is_free
	}

	/// # Errors
	///
	/// It is not the pass of the host.
	fn check( &self , pass: &Pass ) -> Result<()> {
		ensure!( self.host().as_ref() == Some( pass ) , "it does not have the host's pass" );
		Ok( () )
	}

	async fn answer( self: Arc<Self> , connection: UnixStream ) {
		let mut stream = BufReader::new( connection );
		let open = match timeout( FIRST_LINE , read_line( &mut stream ) ).await {
			Ok( Ok( Some( open ) ) ) => open ,
			Ok( Ok( None ) ) => return ,
			Ok( Err( error ) ) => return eprintln!( "[error] the first line: {error:#}" ) ,
			Err( _ ) => return eprintln!( "[error] a connection that says nothing" ) ,
		};
		let sent = match open {
			Open::Health => write_line( &mut stream , &Reply::Done ).await ,
			Open::Control { pass , .. } if !self.take_host( &pass ) => {
				let reply = Reply::Failed( "the runner has a host already".to_owned() );
				write_line( &mut stream , &Answer { number: 0 , reply } ).await
			}
			Open::Control { commit , pass } => {
				let ended = self.control( stream , &commit , &pass ).await;
				// Nothing runs on without the host, whatever ended it.
				self.sandboxes.stop_all().await;
				self.host().take();
				ended
			}
			Open::Sandbox { id , pass } => self
				.check( &pass )
				.and_then( |()| self.sandboxes.join( &id , stream ) )
				.with_context( || id ) ,
			Open::Files { id , size , wasm , pass } => match self.check( &pass ) {
				Ok( () ) => {
					let made = self.sandboxes.make( &id , &mut stream , size , wasm ).await;
					write_line( &mut stream , &reply( made ) ).await
				}
				Err( error ) => Err( error ).with_context( || id ) ,
			} ,
			Open::Disk { id , pass } => match self.check( &pass ) {
				Ok( () ) => self.send_disk( &id , &mut stream ).await ,
				Err( error ) => Err( error ).with_context( || id ) ,
			} ,
		};
		if let Err( error ) = sent {
			eprintln!( "[error] a connection of the host: {error:#}" );
		}
	}

	async fn send_disk( &self , id: &str , stream: &mut Stream ) -> Result<()> {
		let ( file , size ) = match self.sandboxes.read( id ).await {
			Ok( found ) => found ,
			Err( error ) => return write_line( stream , &reply( Err( error ) ) ).await ,
		};
		write_line( stream , &Reply::Size( size ) ).await?;
		tokio::io::copy( &mut file.take( size ) , stream ).await?;
		Ok( () )
	}

	async fn control( &self , stream: Stream , commit: &str , pass: &Pass ) -> Result<()> {
		let ( from , mut to ) = tokio::io::split( stream );
		let mut from = BufReader::new( from );
		let first = Answer { number: 0 , reply: Reply::Commit( COMMIT.to_owned() ) };
		write_line( &mut to , &first ).await?;
		if commit != COMMIT {
			bail!( "the host is from commit {commit}, and the runner from {COMMIT}" );
		}
		eprintln!( "[start] the host is there" );
		let ( answers , mut next ) = mpsc::unbounded_channel::<Answer>();
		let write = async {
			while let Some( answer ) = next.recv().await {
				if write_line( &mut to , &answer ).await.is_err() {
					return;
				}
			}
		};
		// They are dropped with this connection, so that none starts a machine after it.
		let mut work = JoinSet::new();
		let read = async {
			while let Some( Request { number , ask } ) = read_line( &mut from ).await? {
				let ( all , answers , pass ) =
					( Arc::clone( &self.sandboxes ) , answers.clone() , pass.clone() );
				while work.try_join_next().is_some() {}
				work.spawn( async move {
					let reply = all.answer( ask , &pass ).await;
					let _ = answers.send( Answer { number , reply } );
				});
			}
			eprintln!( "[stop] the host has gone" );
			Ok( () )
		};
		let result = tokio::select! {
			result = read => result ,
			() = write => Ok( () ) ,
		};
		work.shutdown().await;
		result
	}
}

fn reply( result: Result<()> ) -> Reply {
	result.map_or_else( |error| Reply::Failed( format!( "{error:#}" ) ) , |()| Reply::Done )
}

/// Reads a line. There is none when the connection has ended.
async fn read_line<T: DeserializeOwned>(
	from: &mut ( impl tokio::io::AsyncBufRead + Unpin ) ,
) -> Result<Option<T>> {
	let mut line = Vec::new();
	from.take( LINE_LIMIT ).read_until( b'\n' , &mut line ).await?;
	if line.is_empty() {
		return Ok( None );
	}
	if line.last() != Some( &b'\n' ) {
		bail!( "a line that is cut short or too long" );
	}
	Ok( Some( serde_json::from_slice( &line )? ) )
}

async fn write_line(
	to: &mut ( impl tokio::io::AsyncWrite + Unpin ) ,
	what: &impl Serialize ,
) -> Result<()> {
	let mut line = serde_json::to_vec( what )?;
	line.push( b'\n' );
	Ok( to.write_all( &line ).await? )
}
