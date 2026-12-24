//! Answers the host on the runner's socket.

use std::fs;
use std::io;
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
use crate::vms::{ Machines , Parts };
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
		Self { parts , link: LINK.into() , disks: "/vm".into() , sockets: "/tmp/machines".into() }
	}
}

struct Runner {
	machines: Arc<Machines> ,
	/// The pass of the host, while there is one.
	host: Mutex<Option<Pass>> ,
}

/// Runs until the container is stopped.
///
/// # Errors
///
/// Something is missing that every machine needs.
pub fn serve( places: &Places ) -> Result<()> {
	let threads =
		tokio::runtime::Builder::new_multi_thread().worker_threads( 2 ).enable_all().build()?;
	threads.block_on( async {
		let Parts { firecracker , kernel , start , root , builder } = &places.parts;
		for path in [ Path::new( "/dev/kvm" ) , firecracker , kernel , start , root , builder ] {
			fs::File::open( path ).with_context( || path.display().to_string() )?;
		}
		let disks = Disks::open( &places.disks )?;
		let machines = Machines::new( places.parts.clone() , &places.sockets , &places.link , disks )?;
		let runner = Arc::new( Runner { machines: Arc::new( machines ) , host: Mutex::default() } );
		let mut stop = signal( SignalKind::terminate() )?;
		let mut interrupt = signal( SignalKind::interrupt() )?;
		let listener = listen( &places.link.join( RUNNER_SOCKET ) )?;
		eprintln!( "[start] commit {COMMIT}" );
		match confine::check() {
			Ok( () ) => eprintln!( "[start] each machine gets a wall of its own" ) ,
			Err( error ) => eprintln!(
				"[start] warning: the machines have no wall, or only a part of it: {error:#}"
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
		runner.machines.stop_all().await;
		Ok( () )
	} )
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
	listener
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
				self.machines.stop_all().await;
				self.host().take();
				ended
			}
			Open::Sandbox { id , pass } => self
				.check( &pass )
				.and_then( |()| self.machines.join( &id , stream ) )
				.with_context( || id ) ,
			Open::Files { id , size , pass } => match self.check( &pass ) {
				Ok( () ) => {
					let made = self.machines.disks.make( &id , &mut stream , size ).await;
					write_line( &mut stream , &reply( made ) ).await
				}
				Err( error ) => Err( error ).with_context( || id ) ,
			} ,
		};
		if let Err( error ) = sent {
			eprintln!( "[error] a connection of the host: {error:#}" );
		}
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
					( Arc::clone( &self.machines ) , answers.clone() , pass.clone() );
				while work.try_join_next().is_some() {}
				work.spawn( async move {
					let reply = answer_one( &all , ask , &pass ).await;
					let _ = answers.send( Answer { number , reply } );
				} );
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

async fn answer_one( machines: &Arc<Machines> , ask: Ask , pass: &Pass ) -> Reply {
	match ask {
		Ask::Start( what ) => reply( machines.start( &what , pass ).await ) ,
		Ask::Stop { id } => {
			machines.stop( &id ).await;
			Reply::Done
		}
		Ask::Finish { id , cache , image } => {
			reply( machines.finish( &id , cache.as_deref() , image.as_ref() ).await )
		}
		Ask::DeleteDisk { id } => reply( machines.disks.delete( &id ) ) ,
		Ask::ListDisks => {
			machines.disks.list().map_or_else( |error| reply( Err( error ) ) , Reply::Disks )
		}
		Ask::Usage => Reply::Usage( machines.usage() ) ,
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
