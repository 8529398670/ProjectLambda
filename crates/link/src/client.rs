//! The host's side of the link. Many threads use one `Client`.

use std::collections::{ BTreeMap , HashMap };
use std::io::{ self , BufReader , Read };
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::path::{ Path , PathBuf };
use std::sync::atomic::{ AtomicU64 , Ordering };
use std::sync::mpsc::{ Sender , channel };
use std::sync::{ Arc , Mutex , MutexGuard , PoisonError };
use std::thread;

use crate::frame::{ self , Kind };
use crate::{
	Answer , Ask , Disk , Ended , Finished , Open , Pass , RUNNER_SOCKET , Reply , Request , Settings ,
	Start , Usage , receive , send ,
};

/// The control connection. When it is dropped, every virtual machine ends.
pub struct Client {
	socket: PathBuf ,
	pass: Pass ,
	control: Mutex<UnixStream> ,
	number: AtomicU64 ,
	waiting: Arc<Mutex<Waiting>> ,
}

/// Who waits for which answer. There is none any more when the connection has ended.
type Waiting = Option<HashMap<u64 , Sender<Reply>>>;

fn lock<T>( mutex: &Mutex<T> ) -> MutexGuard<'_ , T> {
	// A panic cannot leave any of them half changed.
	mutex.lock().unwrap_or_else( PoisonError::into_inner )
}

fn gone() -> io::Error {
	io::Error::new( io::ErrorKind::BrokenPipe , "the runner is not there any more" )
}

fn unexpected( reply: &Reply ) -> io::Error {
	match reply {
		Reply::Failed( why ) => io::Error::other( why.clone() ) ,
		_ => io::Error::other( "the runner gave an answer to something else" ) ,
	}
}

fn done( reply: &Reply ) -> io::Result<()> {
	if *reply == Reply::Done { Ok( () ) } else { Err( unexpected( reply ) ) }
}

impl Client {
	/// Connects to the runner whose socket is in `folder`. What the runner brings to the host has
	/// this pass then.
	///
	/// # Errors
	///
	/// There is no runner, it was built from another commit, or it has a host already.
	pub fn connect( folder: &Path , commit: &str , pass: &Pass ) -> io::Result<Self> {
		let socket = folder.join( RUNNER_SOCKET );
		let mut control = UnixStream::connect( &socket )?;
		let open = Open::Control { commit: commit.to_owned() , pass: pass.clone() };
		send( &mut control , &open )?;
		let first: Answer = receive( &mut control )?;
		match first.reply {
			Reply::Commit( other ) if other == commit => {}
			Reply::Commit( other ) => {
				let help = format!( "the runner is from commit {other}, and this is {commit}" );
				return Err( io::Error::other( help ) );
			}
			reply => return Err( unexpected( &reply ) ) ,
		}
		let waiting = Arc::new( Mutex::new( Some( HashMap::new() ) ) );
		let ( from , answers ) = ( BufReader::new( control.try_clone()? ) , Arc::clone( &waiting ) );
		thread::spawn( move || hand_out( from , &answers ) );
		let ( control , number ) = ( Mutex::new( control ) , AtomicU64::new( 1 ) );
		Ok( Self { socket , pass: pass.clone() , control , number , waiting } )
	}

	/// Whether the runner is still there. It says nothing about the next moment.
	#[ must_use ]
	pub fn is_there( &self ) -> bool {
		lock( &self.waiting ).is_some()
	}

	/// Ends the connection, and so every virtual machine.
	pub fn close( &self ) {
		// The thread that reads has a copy of it, so dropping this one is not enough.
		let _ = lock( &self.control ).shutdown( Shutdown::Both );
	}

	fn ask( &self , ask: Ask ) -> io::Result<Reply> {
		let number = self.number.fetch_add( 1 , Ordering::Relaxed );
		let ( sender , answer ) = channel();
		lock( &self.waiting ).as_mut().ok_or_else( gone )?.insert( number , sender );
		send( &mut *lock( &self.control ) , &Request { number , ask } )?;
		answer.recv().map_err( |_| gone() )
	}

	/// Starts a virtual machine and gives it its settings. It is not ready yet.
	///
	/// # Errors
	///
	/// Those of the runner, such as a disk that is not there.
	pub fn start( &self , what: &Start , env: &BTreeMap<String , String> ) -> io::Result<Machine> {
		done( &self.ask( Ask::Start( what.clone() ) )? )?;
		let mut link = UnixStream::connect( &self.socket )?;
		send( &mut link , &Open::Sandbox { id: what.id.clone() , pass: self.pass.clone() } )?;
		Machine::over( link , env )
	}

	/// Ends a virtual machine, and waits until nothing of it is left.
	///
	/// # Errors
	///
	/// The runner is not there.
	pub fn stop( &self , id: &str ) -> io::Result<()> {
		done( &self.ask( Ask::Stop { id: id.to_owned() } )? )
	}

	/// Ends the virtual machine of a build, and keeps its cache under this name and its image,
	/// if there are any.
	///
	/// # Errors
	///
	/// Those of the runner, such as finished files that are no tar file.
	pub fn finish(
		&self ,
		id: &str ,
		cache: Option<String> ,
		image: Option<Finished> ,
	) -> io::Result<()> {
		done( &self.ask( Ask::Finish { id: id.to_owned() , cache , image } )? )
	}

	/// Makes a disk from a tar file.
	///
	/// # Errors
	///
	/// Those of the runner, such as a disk with this ID that is there already.
	pub fn make_disk( &self , id: &str , tar: &mut dyn Read , size: u64 ) -> io::Result<()> {
		self.send_files( id , tar , size , false )
	}

	/// Compiles a lambda for the WebAssembly runner from its tar file. What is wrong with the
	/// lambda itself comes when it starts.
	///
	/// # Errors
	///
	/// As `make_disk`.
	pub fn make_program( &self , id: &str , tar: &mut dyn Read , size: u64 ) -> io::Result<()> {
		self.send_files( id , tar , size , true )
	}

	fn send_files( &self , id: &str , tar: &mut dyn Read , size: u64 , wasm: bool ) -> io::Result<()> {
		let mut link = UnixStream::connect( &self.socket )?;
		let open = Open::Files { id: id.to_owned() , size , wasm , pass: self.pass.clone() };
		send( &mut link , &open )?;
		// If the runner stops reading, its answer says why.
		let copied = io::copy( tar , &mut link );
		let _ = link.shutdown( Shutdown::Write );
		match receive::<Reply>( &mut link ) {
			Ok( reply ) => done( &reply ) ,
			Err( error ) => Err( copied.err().unwrap_or( error ) ) ,
		}
	}

	/// Reads a disk. Gives its size too, and that many bytes come.
	///
	/// # Errors
	///
	/// Those of the runner, such as a disk that is not there.
	pub fn read_disk( &self , id: &str ) -> io::Result<( u64 , impl Read + use<> )> {
		let mut link = UnixStream::connect( &self.socket )?;
		send( &mut link , &Open::Disk { id: id.to_owned() , pass: self.pass.clone() } )?;
		match receive( &mut link )? {
			Reply::Size( size ) => Ok( ( size , link.take( size ) ) ) ,
			reply => Err( unexpected( &reply ) ) ,
		}
	}

	/// # Errors
	///
	/// Those of the runner.
	pub fn delete_disk( &self , id: &str ) -> io::Result<()> {
		done( &self.ask( Ask::DeleteDisk { id: id.to_owned() } )? )
	}

	/// # Errors
	///
	/// Those of the runner.
	pub fn disks( &self ) -> io::Result<Vec<Disk>> {
		match self.ask( Ask::ListDisks )? {
			Reply::Disks( disks ) => Ok( disks ) ,
			reply => Err( unexpected( &reply ) ) ,
		}
	}

	/// # Errors
	///
	/// Those of the runner.
	pub fn usage( &self ) -> io::Result<Usage> {
		match self.ask( Ask::Usage )? {
			Reply::Usage( usage ) => Ok( usage ) ,
			reply => Err( unexpected( &reply ) ) ,
		}
	}
}

impl Drop for Client {
	fn drop( &mut self ) {
		self.close();
	}
}

/// Gives each answer to whoever waits for it, until the connection ends.
fn hand_out( mut from: impl Read , waiting: &Mutex<Waiting> ) {
	while let Ok( Answer { number , reply } ) = receive( &mut from ) {
		let sender = lock( waiting ).as_mut().and_then( |all| all.remove( &number ) );
		if let Some( sender ) = sender {
			let _ = sender.send( reply );
		}
	}
	// Everyone who still waits gets an error.
	lock( waiting ).take();
}

/// What a virtual machine says.
#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub enum Said<'a> {
	Ready ,
	Stdout( &'a [ u8 ] ) ,
	Stderr( &'a [ u8 ] ) ,
	Ended( Ended ) ,
	/// The machine went without a word: it crashed, was stopped, or its time was up.
	Gone ,
}

/// One virtual machine. It ends when this is dropped.
pub struct Machine {
	link: UnixStream ,
	bytes: Vec<u8> ,
}

impl Machine {
	/// Talks over a connection that nobody has used yet, and sends the settings.
	///
	/// # Errors
	///
	/// Those of the connection.
	pub fn over( mut link: UnixStream , env: &BTreeMap<String , String> ) -> io::Result<Self> {
		let settings = serde_json::to_vec( &Settings { env: env.clone() } )?;
		frame::write( &mut link , Kind::Settings , &settings )?;
		Ok( Self { link , bytes: Vec::new() } )
	}

	/// Another handle for `write` and `end_input`, for another thread.
	///
	/// # Errors
	///
	/// Those of the system.
	pub fn input( &self ) -> io::Result<Input> {
		Ok( Input( self.link.try_clone()? ) )
	}

	/// Waits for the next thing it says, as long as the read timeout of `link` allows.
	///
	/// # Errors
	///
	/// That time was up, or bytes that make no sense. The machine is of no use then.
	pub fn hear( &mut self ) -> io::Result<Said<'_>> {
		let kind = match frame::read( &mut self.link , &mut self.bytes ) {
			Ok( Some( kind ) ) => kind ,
			Ok( None ) => return Ok( Said::Gone ) ,
			Err( error ) => match error.kind() {
				io::ErrorKind::UnexpectedEof | io::ErrorKind::ConnectionReset => {
					return Ok( Said::Gone );
				}
				_ => return Err( error ) ,
			} ,
		};
		Ok( match kind {
			Kind::Ready => Said::Ready ,
			Kind::Stdout => Said::Stdout( &self.bytes ) ,
			Kind::Stderr => Said::Stderr( &self.bytes ) ,
			Kind::Ended => Said::Ended( serde_json::from_slice( &self.bytes )? ) ,
			_ => return Err( io::Error::other( "a frame that goes the other way" ) ) ,
		})
	}

	/// The connection itself, to set how long to wait for it.
	#[ must_use ]
	pub fn link( &self ) -> &UnixStream {
		&self.link
	}
}

impl Drop for Machine {
	fn drop( &mut self ) {
		let _ = self.link.shutdown( Shutdown::Both );
	}
}

/// Stdin of `main` in a virtual machine.
pub struct Input( UnixStream );

impl Input {
	/// # Errors
	///
	/// The machine has ended.
	pub fn write( &mut self , bytes: &[ u8 ] ) -> io::Result<()> {
		frame::write( &mut self.0 , Kind::Input , bytes )
	}

	/// # Errors
	///
	/// The machine has ended.
	pub fn end( &mut self ) -> io::Result<()> {
		frame::write( &mut self.0 , Kind::InputEnd , b"" )
	}
}
