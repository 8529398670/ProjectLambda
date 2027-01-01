//! How a command on this machine asks the running host for something, over a unix
//! socket. Only one process can have the databases open, so a command cannot open
//! them itself.
//!
//! The socket has no password. It is in a folder that only the host's own user can
//! enter, and that user can read `secret.key` and the databases anyway. So it must
//! never be moved to a folder that others can enter, nor to a port.
//!
//! A command writes one line with what it wants, and gets one line of JSON back. A build takes
//! long, so others are answered meanwhile.

use std::fs::{ self , DirBuilder , Permissions };
use std::io::{ self , BufRead as _ , BufReader , ErrorKind , Read as _ , Write };
use std::net::Shutdown;
use std::os::unix::fs::{ DirBuilderExt as _ , MetadataExt as _ , PermissionsExt as _ };
use std::os::unix::net::{ UnixListener , UnixStream };
use std::path::{ Path , PathBuf };
use std::sync::Arc;
use std::sync::atomic::{ AtomicBool , Ordering };
use std::thread::{ self , JoinHandle };
use std::time::{ Duration , Instant };

use anyhow::{ Context as _ , Result , anyhow , bail };

use crate::apps::Added;
use crate::backup::Next;
use crate::backup::keys::Public;
use crate::config::Hidden;
use crate::encryption::Uuid;
use crate::export::{ ForApp , Wanted };
use crate::json::{ Json , Object };
use crate::log;
use crate::people::Link;
use crate::releases::{ Order , Report };

const SOCKET: &str = "host.sock";
/// What macOS takes for the path of a socket. Linux takes 107.
const LONGEST_PATH: usize = 103;
const OWNER_LINK: &str = "owner-link";
const SIGN_OUT: &str = "sign-out";
const RESET_2FA: &str = "reset-2fa";
/// What can be with it.
const OWNER_LINK_CAN: [ &str; 2 ] = [ SIGN_OUT , RESET_2FA ];
const INVITE: &str = "invite";
const START_OVER: &str = "start-over";
const START_OVER_BACK: &str = "start-over-back";
const END_MAINTENANCE: &str = "end-maintenance";
const CARRIES: &str = "carries";
const ADD_APP: &str = "add-app";
const BUILD: &str = "build";
const BUILD_FRESH: &str = "build-fresh";
const LOOK: &str = "look";
const RELEASES: &str = "releases";
const ADD_REPO: &str = "add-repo";
const GO_BACK: &str = "go-back";
const FOLLOW: &str = "follow";
const NEW_KEYS: &str = "new-keys";
const BACKUPS: &str = "backups";
const BACKUP_NEXT: &str = "backup-next";
const BACKUP_READ: &str = "backup-read";
const BACKUP_DONE: &str = "backup-done";
const BACKUP_LISTED: &str = "backup-listed";
const BACKUP_FAILED: &str = "backup-failed";
const BACKUP_LOCAL: &str = "backup-local";
const STOP_SOON: &str = "stop-soon";
const CLOSE: &str = "close";
const TRY_LIVE: &str = "try-live";
const OPEN: &str = "open";
const WENT_BACK: &str = "went-back";
const EXPORT: &str = "export";
const PACK: &str = "pack";
const IMPORT: &str = "import";
const TAKE_IMPORT: &str = "take-import";
const DROP_IMPORT: &str = "drop-import";
#[ cfg( feature = "portal" ) ]
const PORTAL_CONNECT: &str = "portal-connect";
const PATIENCE: Duration = Duration::from_secs( 10 );
/// How often the socket is tried again on a full disk.
const AFTER_FULL: Duration = Duration::from_secs( 10 );
/// A build can wait for memory for an hour, before each time that it runs.
const BUILD_PATIENCE: Duration = Duration::from_secs( 3 * 60 * 60 );
/// How long the one who reads a backup can take for a part of it.
const SEND_PATIENCE: Duration = Duration::from_secs( 10 * 60 );
const GLANCE: Duration = Duration::from_secs( 1 );
/// More than any app's file has.
const LONGEST_LINE: u64 = 1_000_000;
/// The same for what rclone says. The longest is the list of what is at the place of the backups.
const LONGEST_LIST: u64 = 200_000_000;
/// More than any answer has. The log of a build is 1 MB, and JSON can make it longer.
const LONGEST_ANSWER: u64 = 10_000_000;

/// What a command wants from the host.
#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub enum Command {
	/// A sign-in link for the owner. It can also end every session.
	OwnerLink {
		signs_out: bool ,
		/// Whether the owner's codes are forgotten.
		resets: bool ,
	} ,
	/// A link that gives somebody new an account in an instance.
	Invite {
		instance: String ,
		role: Option<String> ,
	} ,
	/// Set the owner list aside, or put the other one back.
	StartOver {
		is_back: bool ,
	} ,
	/// Add the app with this `config.yaml`.
	AddApp( String ) ,
	/// Something for the releases.
	Order( Order ) ,
	/// Look at every repo now. The answer is a number for `Releases`.
	Look ,
	/// How far everything is, and whether the look with this number is done.
	Releases( u64 ) ,
	AddRepo {
		name: String ,
		address: String ,
		token: Option<Hidden> ,
	} ,
	/// Take the public halves of new keys for backups.
	NewKeys( Public ) ,
	Backups ,
	BackupNext ,
	/// Write a file that was asked for into the pipe: its size as one line of JSON, and then so
	/// many bytes. The answer comes after them.
	BackupRead {
		name: String ,
		to: Pipe ,
	} ,
	/// With what is there now under that name.
	BackupDone {
		name: String ,
		said: String ,
	} ,
	BackupListed( String ) ,
	BackupFailed( String ) ,
	/// Write one to this disk.
	BackupLocal ,
	Update( Step ) ,
	/// Write an export into the pipe, as `BackupRead` does.
	Export {
		wanted: Wanted ,
		phrase: Hidden ,
		to: Pipe ,
	} ,
	/// Write the folder of the packed app with this slug into the pipe, as `BackupRead` does.
	Pack {
		app: String ,
		to: Pipe ,
	} ,
	/// Read one from the pipe until it ends, and open it. The host says when it can begin.
	Import {
		phrase: Hidden ,
		from: Pipe ,
	} ,
	/// Take in what was opened. Without a choice for its app, the host looks what fits.
	TakeImport {
		id: Uuid ,
		for_app: Option<ForApp> ,
	} ,
	DropImport( Uuid ) ,
	/// End the planned maintenance, or call it off.
	EndMaintenance ,
	/// What moves to another place.
	Carries ,
	/// Make a key for the portal.
	#[ cfg( feature = "portal" ) ]
	PortalConnect {
		days: u64 ,
		lets_in: bool ,
	} ,
}

/// What docker/run.sh has the two hosts do when one takes the place of the other.
#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub enum Step {
	/// Take no new private jobs, and wait for the others.
	StopSoon ,
	/// Let nobody in, and wait until everything has ended.
	Close ,
	/// See whether this version works.
	TryLive ,
	/// Let everyone in.
	Open ,
	/// Remember why an update went back to this version.
	WentBack( String ) ,
}

/// The way back to a command that reads more than one line.
#[ derive( Clone , Debug ) ]
pub struct Pipe( Arc<UnixStream> );

impl Pipe {
	#[ must_use ]
	pub fn writer( &self ) -> impl Write + '_ {
		&*self.0
	}

	#[ must_use ]
	pub fn reader( &self ) -> impl io::Read + '_ {
		Glancing( &self.0 )
	}
}

/// Reads and looks again every `GLANCE`, for as long as `SEND_PATIENCE`. macOS can forget to wake a
/// reader when the other side has ended, and one that looks again sees it.
struct Glancing<'a>( &'a UnixStream );

impl io::Read for Glancing<'_> {
	fn read( &mut self , buffer: &mut [ u8 ] ) -> io::Result<usize> {
		let start = Instant::now();
		loop {
			match self.0.read( buffer ) {
				Err( error )
					if matches!( error.kind() , ErrorKind::WouldBlock | ErrorKind::TimedOut )
						&& start.elapsed() < SEND_PATIENCE => {}
				read => return read ,
			}
		}
	}
}

impl PartialEq for Pipe {
	fn eq( &self , other: &Self ) -> bool {
		Arc::ptr_eq( &self.0 , &other.0 )
	}
}

impl Eq for Pipe {}

/// Answers the commands, on a thread of its own, until it is dropped.
#[ derive( Debug ) ]
pub struct Control {
	path: PathBuf ,
	stop: Arc<AtomicBool> ,
	thread: Option<JoinHandle<()>> ,
}

/// Starts answering with what `run` gives. `folder` is made if it is missing.
///
/// `host.db` has to be open already: that no other host has it is what makes it
/// safe to remove a socket that is still there.
///
/// # Errors
///
/// If others could reach the socket, or it cannot be made. On a full disk it is made once there is
/// room.
pub fn listen(
	folder: &Path ,
	run: impl Fn( Command ) -> Result<Json> + Send + Sync + 'static ,
) -> Result<Control> {
	let path = folder.join( SOCKET );
	if path.as_os_str().len() > LONGEST_PATH {
		bail!(
			"the path of the socket, {}, is longer than the {LONGEST_PATH} characters a system \
                takes. Use a data folder with a shorter path" ,
			path.display()
		);
	}
	let first = match bind( folder , &path ) {
		Err( error ) if is_full( &error ) => {
			log!( "[error] the disk is full, so the host takes no commands yet" );
			None
		}
		tried => Some( tried? ) ,
	};

	let stop = Arc::new( AtomicBool::new( false ) );
	let ( stopped , run ) = ( Arc::clone( &stop ) , Arc::new( run ) );
	let again = ( folder.to_owned() , path.clone() );
	let thread = thread::Builder::new().name( "control".to_owned() ).spawn( move || {
		let mut found = first;
		let listener = loop {
			if let Some( listener ) = found {
				break listener;
			}
			thread::sleep( AFTER_FULL );
			if stopped.load( Ordering::Acquire ) {
				return;
			}
			found = bind( &again.0 , &again.1 ).ok();
		};
		for stream in listener.incoming() {
			if stopped.load( Ordering::Acquire ) {
				return;
			}
			if let Err( error ) = stream.and_then( |stream| answer( stream , &run ) ) {
				log!( "[error] a command on the control socket: {error}" );
				// So that an error that stays does not fill the log.
				thread::sleep( Duration::from_millis( 100 ) );
			}
		}
	})?;
	Ok( Control { path , stop , thread: Some( thread ) } )
}

/// Makes the socket, which only the user of the host can reach.
fn bind( folder: &Path , path: &Path ) -> Result<UnixListener> {
	private_folder( folder )?;
	remove( path )?;
	let listener = UnixListener::bind( path ).with_context( || path.display().to_string() )?;
	fs::set_permissions( path , Permissions::from_mode( 0o600 ) )?;
	Ok( listener )
}

fn is_full( error: &anyhow::Error ) -> bool {
	let kinds = error.chain().filter_map( |error| error.downcast_ref::<io::Error>() );
	kinds.map( io::Error::kind ).any( |kind| kind == ErrorKind::StorageFull )
}

impl Drop for Control {
	fn drop( &mut self ) {
		self.stop.store( true , Ordering::Release );
		// The thread waits for a connection, so it gets one. If that fails, it is
		// left to end with the host.
		if UnixStream::connect( &self.path ).is_ok()
			&& let Some( thread ) = self.thread.take()
		{
			let _ = thread.join();
		}
		if let Err( error ) = remove( &self.path ) {
			log!( "[error] the control socket is still there: {error}" );
		}
	}
}

fn answer(
	stream: UnixStream ,
	run: &Arc<impl Fn( Command ) -> Result<Json> + Send + Sync + 'static> ,
) -> io::Result<()> {
	stream.set_read_timeout( Some( PATIENCE ) )?;
	stream.set_write_timeout( Some( PATIENCE ) )?;
	let mut line = String::new();
	let mut from = BufReader::new( &stream );
	( &mut from ).take( LONGEST_LINE ).read_line( &mut line )?;
	if !line.ends_with( '\n' ) && line.starts_with( "backup-" ) {
		( &mut from ).take( LONGEST_LIST ).read_line( &mut line )?;
	}
	let ( name , rest ) = line.trim_end().split_once( ' ' ).unwrap_or( ( line.trim_end() , "" ) );
	let command = match ( name , Json::parse( rest.as_bytes() ) ) {
		( OWNER_LINK , _ ) if rest.split_whitespace().all( |word| OWNER_LINK_CAN.contains( &word ) ) => {
			let has = |word| rest.split_whitespace().any( |one| one == word );
			Command::OwnerLink { signs_out: has( SIGN_OUT ) , resets: has( RESET_2FA ) }
		}
		( INVITE , Ok( Json::Object( mut what ) ) ) => match taken( &mut what , "instance" ) {
			Some( instance ) => Command::Invite { instance , role: taken( &mut what , "role" ) } ,
			None => return Ok( () ) ,
		} ,
		( START_OVER , _ ) if rest.is_empty() => Command::StartOver { is_back: false } ,
		( START_OVER_BACK , _ ) if rest.is_empty() => Command::StartOver { is_back: true } ,
		( END_MAINTENANCE , _ ) if rest.is_empty() => Command::EndMaintenance ,
		( CARRIES , _ ) if rest.is_empty() => Command::Carries ,
		( ADD_APP , Ok( Json::Text( file ) ) ) => Command::AddApp( file ) ,
		( BUILD | BUILD_FRESH , Ok( Json::Text( lambda ) ) ) => {
			Command::Order( Order::Build { name: lambda , is_fresh: name == BUILD_FRESH } )
		}
		( FOLLOW , Ok( Json::Text( name ) ) ) => Command::Order( Order::Follow { name } ) ,
		( GO_BACK , Ok( Json::Object( mut what ) ) ) => {
			match ( taken( &mut what , "name" ) , taken( &mut what , "commit" ) ) {
				( Some( name ) , commit ) => Command::Order( Order::GoBack { name , commit } ) ,
				_ => return Ok( () ) ,
			}
		}
		( LOOK , _ ) if rest.is_empty() => Command::Look ,
		( RELEASES , Ok( Json::Number( digits ) ) ) => Command::Releases( digits.parse().unwrap_or( 0 ) ) ,
		( ADD_REPO , Ok( Json::Object( mut what ) ) ) => {
			match ( taken( &mut what , "name" ) , taken( &mut what , "address" ) ) {
				( Some( name ) , Some( address ) ) => Command::AddRepo {
					name ,
					address ,
					token: taken( &mut what , "token" ).map( Hidden::new ) ,
				} ,
				_ => return Ok( () ) ,
			}
		}
		( NEW_KEYS , Ok( Json::Object( mut what ) ) ) => {
			let mut part = |name| taken( &mut what , name ).unwrap_or_default();
			match Public::read( part( "backup" ) , part( "report" ) , part( "code" ) ) {
				Ok( public ) => Command::NewKeys( public ) ,
				Err( _ ) => return Ok( () ) ,
			}
		}
		( BACKUPS , _ ) if rest.is_empty() => Command::Backups ,
		( BACKUP_NEXT , _ ) if rest.is_empty() => Command::BackupNext ,
		( BACKUP_READ , Ok( Json::Text( name ) ) ) => {
			stream.set_write_timeout( Some( SEND_PATIENCE ) )?;
			Command::BackupRead { name , to: Pipe( Arc::new( stream.try_clone()? ) ) }
		}
		( BACKUP_DONE , Ok( Json::Object( mut what ) ) ) => {
			match ( taken( &mut what , "name" ) , taken( &mut what , "said" ) ) {
				( Some( name ) , Some( said ) ) => Command::BackupDone { name , said } ,
				_ => return Ok( () ) ,
			}
		}
		( BACKUP_LISTED , Ok( Json::Text( said ) ) ) => Command::BackupListed( said ) ,
		( BACKUP_FAILED , Ok( Json::Text( said ) ) ) => Command::BackupFailed( said ) ,
		( BACKUP_LOCAL , _ ) if rest.is_empty() => Command::BackupLocal ,
		( STOP_SOON , _ ) if rest.is_empty() => Command::Update( Step::StopSoon ) ,
		( CLOSE , _ ) if rest.is_empty() => Command::Update( Step::Close ) ,
		( TRY_LIVE , _ ) if rest.is_empty() => Command::Update( Step::TryLive ) ,
		( OPEN , _ ) if rest.is_empty() => Command::Update( Step::Open ) ,
		( EXPORT , Ok( Json::Object( mut what ) ) ) => {
			let wanted = texts( &what , "what" )
				.ok()
				.map( |all| Wanted::read( all.iter().map( String::as_str ) ) );
			let ( Some( Ok( wanted ) ) , Some( phrase ) ) = ( wanted , taken( &mut what , "passphrase" ) )
			else {
				return Ok( () );
			};
			stream.set_write_timeout( Some( SEND_PATIENCE ) )?;
			let to = Pipe( Arc::new( stream.try_clone()? ) );
			Command::Export { wanted , phrase: Hidden::new( phrase ) , to }
		}
		( PACK , Ok( Json::Text( app ) ) ) => {
			stream.set_write_timeout( Some( SEND_PATIENCE ) )?;
			Command::Pack { app , to: Pipe( Arc::new( stream.try_clone()? ) ) }
		}
		( IMPORT , Ok( Json::Text( phrase ) ) ) => {
			stream.set_read_timeout( Some( GLANCE ) )?;
			let from = Pipe( Arc::new( stream.try_clone()? ) );
			Command::Import { phrase: Hidden::new( phrase ) , from }
		}
		( TAKE_IMPORT , Ok( Json::Object( mut what ) ) ) => {
			let mut part = |name| taken( &mut what , name );
			let ( id , app , slug ) = ( part( "id" ) , part( "app" ) , part( "slug" ) );
			let for_app = match app.as_deref() {
				None => None ,
				Some( "skip" ) => Some( ForApp::Skip ) ,
				Some( "replace" ) => Some( ForApp::Replace ) ,
				Some( _ ) => Some( ForApp::Add( slug ) ) ,
			};
			match id.and_then( |id| id.parse().ok() ) {
				Some( id ) => Command::TakeImport { id , for_app } ,
				None => return Ok( () ) ,
			}
		}
		( DROP_IMPORT , Ok( Json::Text( id ) ) ) => match id.parse() {
			Ok( id ) => Command::DropImport( id ) ,
			Err( _ ) => return Ok( () ) ,
		} ,
		#[ cfg( feature = "portal" ) ]
		( PORTAL_CONNECT , Ok( Json::Object( what ) ) ) => match what.get( "days" ) {
			Some( Json::Number( days ) ) => Command::PortalConnect {
				days: days.parse().unwrap_or( 0 ) ,
				lets_in: what.get( "lets_in" ) == Some( &Json::Bool( true ) ) ,
			} ,
			_ => return Ok( () ) ,
		} ,
		( WENT_BACK , Ok( Json::Text( why ) ) ) => Command::Update( Step::WentBack( why ) ) ,
		_ => return Ok( () ) ,
	};
	let is_long = matches!(
		command ,
		Command::Order( _ )
			| Command::AddRepo { .. }
			| Command::StartOver { .. }
			| Command::BackupNext
			| Command::BackupRead { .. }
			| Command::BackupDone { .. }
			| Command::BackupListed( _ )
			| Command::BackupLocal
			| Command::Update( _ )
			| Command::Export { .. }
			| Command::Pack { .. }
			| Command::Import { .. }
			| Command::TakeImport { .. }
	);
	let ( name , run ) = ( name.to_owned() , Arc::clone( run ) );
	let work = move || {
		let made = run( command ).map_err( |error| log!( "[error] {name}: {error:#}" ) );
		writeln!( &stream , "{}" , made.unwrap_or( Json::Null ) )
	};
	if is_long {
		// Whoever asked can have left before it is done.
		return thread::Builder::new()
			.name( "command".to_owned() )
			.spawn( || drop( work() ) )
			.map( drop );
	}
	work()
}

fn taken( what: &mut Object , name: &str ) -> Option<String> {
	match what.remove( name ) {
		Some( Json::Text( text ) ) => Some( text ) ,
		_ => None ,
	}
}

fn remove( path: &Path ) -> io::Result<()> {
	match fs::remove_file( path ) {
		Err( error ) if error.kind() != ErrorKind::NotFound => Err( error ) ,
		_ => Ok( () ) ,
	}
}

/// Makes a folder, or takes one that is there if nobody else can enter it. In a
/// container it is in /tmp, where anyone could have made it first.
fn private_folder( folder: &Path ) -> Result<()> {
	match DirBuilder::new().mode( 0o700 ).create( folder ) {
		Err( error ) if error.kind() != ErrorKind::AlreadyExists => {
			return Err( error ).with_context( || folder.display().to_string() );
		}
		_ => {}
	}
	// Of the folder itself, so that a symlink is not judged by what it points at.
	let found = fs::symlink_metadata( folder )?;
	let own = found.uid() == rustix::process::getuid().as_raw();
	if !found.is_dir() || found.mode() & 0o077 != 0 || !own {
		bail!(
			"others can enter {}, and with it act as the owner. Remove it and start again" ,
			folder.display()
		);
	}
	Ok( () )
}

/// Asks the running host for a link for its owner, and has it end every session first if
/// `signs_out` says so, and forget the owner's codes if `resets` does.
///
/// # Errors
///
/// If the host is not running or could not make one.
pub fn owner_link( folder: &Path , signs_out: bool , resets: bool ) -> Result<Link> {
	let mut line = OWNER_LINK.to_owned();
	for ( word , is_there ) in [ ( SIGN_OUT , signs_out ) , ( RESET_2FA , resets ) ] {
		if is_there {
			line = format!( "{line} {word}" );
		}
	}
	let Json::Object( made ) = ask( folder , &line , PATIENCE )? else {
		bail!( "the host could not make a link. Its log says why" );
	};
	Ok( Link { address: text( &made , "link" )? , ends: text( &made , "expires_at" )?.parse()? } )
}

/// Asks the running host for a link that gives somebody new an account in an instance.
///
/// # Errors
///
/// If the host is not running, or with why there can be none.
pub fn invite( folder: &Path , instance: &str , role: Option<&str> ) -> Result<Link> {
	let what =
		Json::object( [ ( "instance" , instance.into() ) , ( "role" , role.map( str::to_owned ).into() ) ] );
	let made = ask_for( folder , &format!( "{INVITE} {what}" ) )?;
	Ok( Link { address: text( &made , "link" )? , ends: text( &made , "expires_at" )?.parse()? } )
}

/// Asks the running host for a new key for the portal.
///
/// # Errors
///
/// If the host is not running or not set up, or a key cannot work for so many days.
#[ cfg( feature = "portal" ) ]
pub fn portal_connect( folder: &Path , days: u64 , lets_in: bool ) -> Result<String> {
	let what = Json::object( [ ( "days" , days.into() ) , ( "lets_in" , lets_in.into() ) ] );
	text( &ask_for( folder , &format!( "{PORTAL_CONNECT} {what}" ) )? , "key" )
}

/// Has the running host set the owner list aside, or put the other one back.
///
/// # Errors
///
/// If the host is not running, or there is no such list.
pub fn start_over( folder: &Path , is_back: bool ) -> Result<()> {
	ask_for( folder , if is_back { START_OVER_BACK } else { START_OVER } ).map( drop )
}

/// Has the running host end its maintenance, and says whether there was any.
///
/// # Errors
///
/// If the host is not running.
pub fn end_maintenance( folder: &Path ) -> Result<bool> {
	let answer = ask_for( folder , END_MAINTENANCE )?;
	Ok( answer.get( "was_there" ) == Some( &Json::Bool( true ) ) )
}

/// What moves to another place in the running host: the state of each move and whose it is.
///
/// # Errors
///
/// If the host is not running.
pub fn carries( folder: &Path ) -> Result<Vec<String>> {
	texts( &ask_for( folder , CARRIES )? , "carries" )
}

/// Has the running host add an app from the text of its `config.yaml`.
///
/// # Errors
///
/// If the host is not running, or with everything that is wrong in the file.
pub fn add_app( folder: &Path , file: &str ) -> Result<Added> {
	let line = format!( "{ADD_APP} {}" , Json::from( file ) );
	if line.len() as u64 >= LONGEST_LINE {
		bail!( "the file is too large for an app's settings" );
	}
	let Json::Object( answer ) = ask( folder , &line , PATIENCE )? else {
		bail!( "the host could not add the app. Its log says why" );
	};
	if answer.contains_key( "problems" ) {
		bail!(
			"nothing was changed, because the file is wrong:\n  {}" ,
			texts( &answer , "problems" )?.join( "\n  " )
		);
	}
	Ok( Added {
		name: text( &answer , "name" )? ,
		slug: text( &answer , "slug" )? ,
		address: match answer.get( "address" ) {
			Some( Json::Text( address ) ) => Some( address.clone() ) ,
			_ => None ,
		} ,
		replaced: answer.get( "replaced" ) == Some( &Json::Bool( true ) ) ,
		collections: texts( &answer , "collections" )? ,
	})
}

/// Has the running host build the image of a lambda, and waits for the end of that.
///
/// # Errors
///
/// If the host is not running. Why there is no image is in the report.
pub fn build( folder: &Path , lambda: &str , is_fresh: bool ) -> Result<Report> {
	let line = format!( "{} {}" , if is_fresh { BUILD_FRESH } else { BUILD } , Json::from( lambda ) );
	let Json::Object( answer ) = ask( folder , &line , BUILD_PATIENCE )? else {
		bail!( "the host gave no answer. It may have stopped, and its log can say more" );
	};
	Ok( Report {
		image: None ,
		problem: match answer.get( "problem" ) {
			Some( Json::Text( problem ) ) => Some( problem.clone() ) ,
			_ => None ,
		} ,
		log: text( &answer , "log" )? ,
		refused: texts( &answer , "refused" )? ,
		took: Duration::from_millis( number( &answer , "took" )? ) ,
	})
}

/// How far the releases of all repos are.
#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub struct Status {
	/// Whether the look that was meant is done.
	pub is_done: bool ,
	pub repos: Vec<RepoStatus> ,
}

#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub struct RepoStatus {
	pub name: String ,
	/// The newest commit that the host has.
	pub commit: Option<String> ,
	/// Why it cannot be read.
	pub problem: Option<String> ,
	pub parts: Vec<PartStatus> ,
}

/// A page or a lambda.
#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub struct PartStatus {
	pub name: String ,
	pub state: String ,
	pub reason: Option<String> ,
}

impl RepoStatus {
	/// Whether something in it is not as its newest commit wants it.
	#[ must_use ]
	pub fn has_failed( &self ) -> bool {
		self.problem.is_some()
			|| self.parts.iter().any( |part| matches!( part.state.as_str() , "failed" | "waiting" ) )
	}
}

/// Has the running host look at every repo now, and gives the number of that look.
///
/// # Errors
///
/// If the host is not running.
pub fn look( folder: &Path ) -> Result<u64> {
	let Json::Object( answer ) = ask( folder , LOOK , PATIENCE )? else {
		return Err( other_version( LOOK ) );
	};
	number( &answer , "look" )
}

/// Asks the running host how far its releases are.
///
/// # Errors
///
/// If the host is not running.
pub fn releases( folder: &Path , look: u64 ) -> Result<Status> {
	let Json::Object( answer ) = ask( folder , &format!( "{RELEASES} {look}" ) , PATIENCE )? else {
		return Err( other_version( RELEASES ) );
	};
	let repos = objects( &answer , "repos" )?.into_iter().map( |repo| {
		let parts = objects( repo , "parts" )?.into_iter().map( |part| {
			let reason = maybe( part , "reason" );
			Ok( PartStatus { name: text( part , "name" )? , state: text( part , "state" )? , reason } )
		});
		Ok( RepoStatus {
			name: text( repo , "name" )? ,
			commit: maybe( repo , "commit" ) ,
			problem: maybe( repo , "problem" ) ,
			parts: parts.collect::<Result<_>>()? ,
		})
	});
	let is_done = answer.get( "done" ) == Some( &Json::Bool( true ) );
	Ok( Status { is_done , repos: repos.collect::<Result<_>>()? } )
}

/// Has the running host add a repo to its settings.
///
/// # Errors
///
/// If the host is not running, or with the reason why it cannot be added.
pub fn add_repo( folder: &Path , name: &str , address: &str , token: Option<&Hidden> ) -> Result<()> {
	let what = Json::object( [
		( "name" , name.into() ) ,
		( "address" , address.into() ) ,
		( "token" , token.map( |token| token.reveal().to_owned() ).into() ) ,
	]);
	// Getting it can take a while.
	ask_for( folder , &format!( "{ADD_REPO} {what}" ) ).map( drop )
}

/// Has the running host go back to an earlier version of a page or a lambda. Gives the commit of
/// that, and what else went live together with the one that was live.
///
/// # Errors
///
/// As `add_repo`.
pub fn go_back( folder: &Path , name: &str , commit: Option<&str> ) -> Result<( String , Vec<String> )> {
	let what = Json::object( [ ( "name" , name.into() ) , ( "commit" , commit.map( str::to_owned ).into() ) ] );
	let answer = ask_for( folder , &format!( "{GO_BACK} {what}" ) )?;
	Ok( ( text( &answer , "commit" )? , texts( &answer , "others" )? ) )
}

/// Has a page or a lambda take new commits again.
///
/// # Errors
///
/// As `add_repo`.
pub fn follow( folder: &Path , name: &str ) -> Result<()> {
	ask_for( folder , &format!( "{FOLLOW} {}" , Json::from( name ) ) ).map( drop )
}

/// Has the running host take new keys for its backups, which count once their code is typed in.
///
/// # Errors
///
/// If the host is not running.
pub fn new_keys( folder: &Path , public: &Public ) -> Result<()> {
	let [ backup , report , code ] = public.parts();
	let what = Json::object( [
		( "backup" , backup.into() ) ,
		( "report" , report.into() ) ,
		( "code" , code.into() ) ,
	]);
	ask_for( folder , &format!( "{NEW_KEYS} {what}" ) ).map( drop )
}

/// Asks the running host what there is of backups, as the screen shows it.
///
/// # Errors
///
/// If the host is not running.
pub fn backups( folder: &Path ) -> Result<Json> {
	Ok( Json::Object( ask_for( folder , BACKUPS )? ) )
}

/// Asks the running host what to do next for the backups, and where they go.
///
/// # Errors
///
/// If the host is not running, or cannot tell.
pub fn backup_next( folder: &Path ) -> Result<( Next , String )> {
	let answer = ask_for( folder , BACKUP_NEXT )?;
	let next = match text( &answer , "do" )?.as_str() {
		"send" => Next::Send( text( &answer , "name" )? , number( &answer , "size" )? ) ,
		"delete" => Next::Delete( text( &answer , "name" )? ) ,
		"list" => Next::List ,
		_ => Next::Nothing ,
	};
	Ok( ( next , text( &answer , "to" )? ) )
}

/// Says that as an answer.
#[ must_use ]
pub fn say_next( next: Next , to: &str ) -> Json {
	let ( what , name , size ) = match next {
		Next::Nothing => ( "nothing" , None , 0 ) ,
		Next::Send( name , size ) => ( "send" , Some( name ) , size ) ,
		Next::Delete( name ) => ( "delete" , Some( name ) , 0 ) ,
		Next::List => ( "list" , None , 0 ) ,
	};
	Json::object( [
		( "do" , what.into() ) ,
		( "name" , name.into() ) ,
		( "size" , size.into() ) ,
		( "to" , to.into() ) ,
	])
}

/// Reads a file for the backups from the running host.
///
/// # Errors
///
/// If the host is not running or does not have it, and if not all of it came. Then it must not
/// count.
pub fn backup_read( folder: &Path , name: &str , out: &mut dyn Write ) -> Result<()> {
	read_all( folder , &format!( "{BACKUP_READ} {}" , Json::from( name ) ) , out )
}

/// Has the running host make an export of this, and writes it to `out`.
///
/// # Errors
///
/// As `backup_read`.
pub fn export( folder: &Path , wanted: &[ &str ] , phrase: &str , out: &mut dyn Write ) -> Result<()> {
	// What is wrong here is said before anything is asked.
	Wanted::read( wanted.iter().copied() )?;
	let what = Json::object( [
		( "what" , wanted.iter().map( |one| ( *one ).to_owned() ).collect::<Vec<_>>().into() ) ,
		( "passphrase" , phrase.into() ) ,
	]);
	read_all( folder , &format!( "{EXPORT} {what}" ) , out )
}

/// Has the running host gather the app with this slug for a container of its own, and writes that
/// folder to `out` as a tar file.
///
/// # Errors
///
/// As `backup_read`.
pub fn pack( folder: &Path , app: &str , out: &mut dyn Write ) -> Result<()> {
	read_all( folder , &format!( "{PACK} {}" , Json::from( app ) ) , out )
}

/// Brings an export to the running host, and gives its ID and what is in it.
///
/// # Errors
///
/// If the host is not running, or it does not open.
pub fn import( folder: &Path , phrase: &str , from: &mut dyn io::Read ) -> Result<( String , String )> {
	let stream = send( folder , &format!( "{IMPORT} {}" , Json::from( phrase ) ) , BUILD_PATIENCE )?;
	stream.set_write_timeout( Some( SEND_PATIENCE ) )?;
	let mut back = BufReader::new( &stream );
	let mut answer = || -> Result<Object> {
		let mut line = String::new();
		( &mut back ).take( LONGEST_ANSWER ).read_line( &mut line )?;
		match Json::parse( line.as_bytes() ) {
			Ok( Json::Object( answer ) ) => match maybe( &answer , "problem" ) {
				Some( problem ) => bail!( problem ) ,
				None => Ok( answer ) ,
			} ,
			_ => bail!( "the host broke off. Its log can say more" ) ,
		}
	};
	answer()?;
	// If the host has had enough of it, its answer says why.
	let copied = io::copy( from , &mut &stream );
	let ended = stream.shutdown( Shutdown::Write );
	let said = answer()?;
	copied?;
	ended?;
	Ok( ( text( &said , "id" )? , text( &said , "said" )? ) )
}

/// Has the running host take in what `import` brought, and gives what it says about that. `app` is
/// `skip`, `add` or `replace`, and `slug` goes with `add`.
///
/// # Errors
///
/// If the host is not running, or not all of it can be taken.
pub fn take_import(
	folder: &Path ,
	id: &str ,
	app: Option<&str> ,
	slug: Option<&str> ,
) -> Result<String> {
	let what = Json::object( [
		( "id" , id.into() ) ,
		( "app" , app.map( str::to_owned ).into() ) ,
		( "slug" , slug.map( str::to_owned ).into() ) ,
	]);
	text( &ask_for( folder , &format!( "{TAKE_IMPORT} {what}" ) )? , "said" )
}

/// Has the running host forget what `import` brought.
///
/// # Errors
///
/// If the host is not running, or is taking it in.
pub fn drop_import( folder: &Path , id: &str ) -> Result<()> {
	ask_for( folder , &format!( "{DROP_IMPORT} {}" , Json::from( id ) ) ).map( drop )
}

/// Reads something with its size before it and an answer after it.
fn read_all( folder: &Path , line: &str , out: &mut dyn Write ) -> Result<()> {
	let stream = send( folder , line , SEND_PATIENCE )?;
	let mut from = BufReader::with_capacity( 256 * 1024 , stream );
	let mut line = || -> Result<Object> {
		let mut line = String::new();
		( &mut from ).take( LONGEST_ANSWER ).read_line( &mut line )?;
		match Json::parse( line.as_bytes() ) {
			Ok( Json::Object( answer ) ) => match maybe( &answer , "problem" ) {
				Some( problem ) => bail!( problem ) ,
				None => Ok( answer ) ,
			} ,
			_ => bail!( "the host broke off. Its log can say more" ) ,
		}
	};
	let size = number( &line()? , "size" )?;
	let copied = io::copy( &mut ( &mut from ).take( size ) , out )?;
	if copied < size {
		bail!( "the host broke off after {copied} of {size} bytes. Its log can say more" );
	}
	let mut end = String::new();
	( &mut from ).take( LONGEST_ANSWER ).read_line( &mut end )?;
	match Json::parse( end.as_bytes() ) {
		Ok( Json::Object( answer ) ) if maybe( &answer , "problem" ).is_none() => Ok( out.flush()? ) ,
		_ => bail!( "the host could not read all of it. Its log can say more" ) ,
	}
}

/// Tells the running host what is there now under the name of something that was sent or deleted.
///
/// # Errors
///
/// If the host is not running, or that is not what has to be there.
pub fn backup_done( folder: &Path , name: &str , said: &str ) -> Result<()> {
	let what = Json::object( [ ( "name" , name.into() ) , ( "said" , said.into() ) ] );
	ask_for( folder , &format!( "{BACKUP_DONE} {what}" ) ).map( drop )
}

/// Tells the running host everything that is there.
///
/// # Errors
///
/// If the host is not running or cannot read the list.
pub fn backup_listed( folder: &Path , said: &str ) -> Result<()> {
	ask_for( folder , &format!( "{BACKUP_LISTED} {}" , Json::from( said ) ) ).map( drop )
}

/// Tells the running host why a backup did not go on.
///
/// # Errors
///
/// If the host is not running.
pub fn backup_failed( folder: &Path , said: &str ) -> Result<()> {
	ask_for( folder , &format!( "{BACKUP_FAILED} {}" , Json::from( said ) ) ).map( drop )
}

/// Has the running host write a copy to its own disk, and gives its size.
///
/// # Errors
///
/// If the host is not running, or it did not work.
pub fn backup_local( folder: &Path ) -> Result<u64> {
	number( &ask_for( folder , BACKUP_LOCAL )? , "size" )
}

/// Has the running host do its part of an update, and gives what it says about it.
///
/// # Errors
///
/// If the host is not running, or with what does not work.
pub fn update( folder: &Path , step: &Step ) -> Result<String> {
	let line = match step {
		Step::StopSoon => STOP_SOON.to_owned() ,
		Step::Close => CLOSE.to_owned() ,
		Step::TryLive => TRY_LIVE.to_owned() ,
		Step::Open => OPEN.to_owned() ,
		Step::WentBack( why ) => format!( "{WENT_BACK} {}" , Json::from( why.as_str() ) ) ,
	};
	text( &ask_for( folder , &line )? , "said" )
}

/// Asks for something that can take long, and that the host can refuse.
fn ask_for( folder: &Path , line: &str ) -> Result<Object> {
	let Json::Object( answer ) = ask( folder , line , BUILD_PATIENCE )? else {
		bail!( "the host gave no answer. It may have stopped, and its log can say more" );
	};
	match maybe( &answer , "problem" ) {
		Some( problem ) => bail!( problem ) ,
		None => Ok( answer ) ,
	}
}

/// Sends one line to the running host and reads the one it answers with.
fn ask( folder: &Path , line: &str , patience: Duration ) -> Result<Json> {
	let stream = send( folder , line , patience )?;
	let mut answer = String::new();
	BufReader::new( stream.take( LONGEST_ANSWER ) ).read_line( &mut answer )?;
	Ok( Json::parse( answer.as_bytes() ).unwrap_or( Json::Null ) )
}

fn send( folder: &Path , line: &str , patience: Duration ) -> Result<UnixStream> {
	let mut stream = match UnixStream::connect( folder.join( SOCKET ) ) {
		Err( error )
			if matches!( error.kind() , ErrorKind::NotFound | ErrorKind::ConnectionRefused ) =>
		{
			bail!( "the host is not running. Start it first" )
		}
		other => other.context( "the host's control socket" )? ,
	};
	stream.set_read_timeout( Some( patience ) )?;
	stream.set_write_timeout( Some( PATIENCE ) )?;
	writeln!( stream , "{line}" )?;
	Ok( stream )
}

fn other_version( name: &str ) -> anyhow::Error {
	anyhow!( "the host gave no {name}. It may be of another version than this command" )
}

fn text( answer: &Object , name: &str ) -> Result<String> {
	match answer.get( name ) {
		Some( Json::Text( text ) ) => Ok( text.clone() ) ,
		_ => Err( other_version( name ) ) ,
	}
}

fn maybe( answer: &Object , name: &str ) -> Option<String> {
	match answer.get( name ) {
		Some( Json::Text( text ) ) => Some( text.clone() ) ,
		_ => None ,
	}
}

fn objects<'a>( answer: &'a Object , name: &str ) -> Result<Vec<&'a Object>> {
	let Some( Json::List( list ) ) = answer.get( name ) else { return Err( other_version( name ) ) };
	let objects = list.iter().map( |one| match one {
		Json::Object( object ) => Ok( object ) ,
		_ => Err( other_version( name ) ) ,
	});
	objects.collect()
}

fn number( answer: &Object , name: &str ) -> Result<u64> {
	match answer.get( name ) {
		Some( Json::Number( digits ) ) => digits.parse().map_err( |_| other_version( name ) ) ,
		_ => Err( other_version( name ) ) ,
	}
}

fn texts( answer: &Object , name: &str ) -> Result<Vec<String>> {
	let Some( Json::List( list ) ) = answer.get( name ) else { return Err( other_version( name ) ) };
	let texts = list.iter().map( |one| match one {
		Json::Text( text ) => Ok( text.clone() ) ,
		_ => Err( other_version( name ) ) ,
	});
	texts.collect()
}

#[ cfg( test ) ]
mod tests {
	use std::os::unix::fs::symlink;

	use tempfile::TempDir;

	use super::*;

	/// The path of a socket has to be short, and the usual folder for temporary
	/// files on macOS is not.
	fn short_folder() -> TempDir {
		tempfile::Builder::new().prefix( "host-test-" ).tempdir_in( "/tmp" ).unwrap()
	}

	fn mode( path: &Path ) -> u32 {
		fs::metadata( path ).unwrap().mode() & 0o777
	}

	fn status( look: u64 ) -> Json {
		let repo = |problem: Option<String> , state: &str| {
			let part =
				[ ( "name" , "a".into() ) , ( "state" , state.into() ) , ( "reason" , "a reason".into() ) ];
			Json::object( [
				( "name" , "tools".into() ) ,
				( "commit" , Json::Null ) ,
				( "problem" , problem.into() ) ,
				( "parts" , Json::List( vec![ Json::object( part ) ] ) ) ,
			])
		};
		let repos = vec![
			repo( Some( "gone".to_owned() ) , "live" ) ,
			repo( None , "live" ) ,
			repo( None , "failed" ) ,
		];
		Json::object( [ ( "done" , ( look < 8 ).into() ) , ( "repos" , Json::List( repos ) ) ] )
	}

	#[ test ]
	fn commands_over_the_socket() {
		let short = short_folder();
		let folder = short.path().join( "control" );
		let not_running = |folder: &Path| {
			let error = owner_link( folder , false , false ).unwrap_err().to_string();
			assert!( error.contains( "not running" ) , "{error}" );
		};
		not_running( &folder );
		let want = Link {
			address: "https://lambda.example.com/_host/sign-in#link=a".to_owned() ,
			ends: "2026-12-22T12:00:00Z".parse().unwrap() ,
		};
		let broken = Arc::new( AtomicBool::new( false ) );
		let ( go , waits ) = std::sync::mpsc::channel();
		let waits = std::sync::Mutex::new( waits );
		let ( made , fails ) = ( want.clone() , Arc::clone( &broken ) );
		let control = listen( &folder , move |command| match command {
			_ if fails.load( Ordering::Acquire ) => Err( anyhow!( "private" ) ) ,
			Command::OwnerLink { .. } => Ok( made.clone().into() ) ,
			Command::Invite { instance , role } => {
				if instance == "none" {
					return Ok( Json::object( [ ( "problem" , "there is none".into() ) ] ) );
				}
				let address = format!( "{instance} {role:?}" );
				Ok( Link { address , ends: made.ends }.into() )
			}
			#[ cfg( feature = "portal" ) ]
			Command::PortalConnect { days , lets_in } => {
				Ok( Json::object( [ ( "key" , format!( "{days} {lets_in}" ).into() ) ] ) )
			}
			Command::StartOver { is_back } => {
				let problem = is_back.then( || "there is none".to_owned() );
				Ok( Json::object( [ ( "problem" , problem.into() ) ] ) )
			}
			Command::AddApp( file ) if file == "wrong" => {
				Ok( Json::object( [ ( "problems" , vec![ "line 1: a" , "line 2: b" ].into() ) ] ) )
			}
			Command::AddApp( file ) => {
				let collections = vec![ "home/cards".to_owned() ];
				Ok( Added {
					name: file ,
					slug: "todo".to_owned() ,
					address: None ,
					replaced: true ,
					collections ,
				}
				.into() )
			}
			Command::Look => Ok( Json::object( [ ( "look" , 7_u64.into() ) ] ) ) ,
			Command::NewKeys( public ) => {
				Ok( Json::object( [ ( "problem" , public.parts()[ 2 ].to_owned().into() ) ] ) )
			}
			Command::Backups => Ok( Json::object( [ ( "to" , "drive".into() ) ] ) ) ,
			Command::BackupNext => Ok( say_next( Next::Send( "files/a".to_owned() , 5 ) , "a place:" ) ) ,
			// One is whole, one breaks off, and one fails at its end.
			Command::BackupRead { name , to } => {
				let mut to = to.writer();
				if name == "unknown" {
					return Ok( Json::object( [ ( "problem" , "there is none".into() ) ] ) );
				}
				writeln!( to , "{{\"size\":5}}" )?;
				to.write_all( if name == "short" { b"abc" } else { b"a\nb\0c" } )?;
				anyhow::ensure!( name == "whole" , "it broke off" );
				Ok( Json::object( [ ( "problem" , Json::Null ) ] ) )
			}
			Command::BackupDone { name , said } => {
				Ok( Json::object( [ ( "problem" , format!( "{name} {}" , said.len() ).into() ) ] ) )
			}
			Command::BackupListed( said ) | Command::BackupFailed( said ) => {
				assert!( said.starts_with( "[\n" ) );
				Ok( Json::object( [] ) )
			}
			Command::Export { wanted , phrase , to } => {
				let problem = Json::object( [ ( "problem" , "there is none".into() ) ] );
				if wanted.app.as_deref() != Some( "todo" ) {
					return Ok( problem );
				}
				let mut to = to.writer();
				write!( to , "{{\"size\":{}}}\n{}" , phrase.reveal().len() , phrase.reveal() )?;
				Ok( Json::object( [] ) )
			}
			Command::Pack { app , to } => {
				let mut to = to.writer();
				write!( to , "{{\"size\":{}}}\n{app}" , app.len() )?;
				Ok( Json::object( [] ) )
			}
			Command::Import { phrase , from } => {
				writeln!( from.writer() , "{{}}" )?;
				let mut all = Vec::new();
				from.reader().read_to_end( &mut all )?;
				let said = format!( "{} {}" , phrase.reveal() , all.len() );
				Ok( Json::object( [ ( "id" , "7".into() ) , ( "said" , said.into() ) ] ) )
			}
			Command::TakeImport { for_app , .. } => {
				Ok( Json::object( [ ( "said" , format!( "{for_app:?}" ).into() ) ] ) )
			}
			Command::EndMaintenance => Ok( Json::object( [ ( "was_there" , true.into() ) ] ) ) ,
			Command::Carries => {
				Ok( Json::object( [ ( "carries" , vec![ "waiting Kim".to_owned() ].into() ) ] ) )
			}
			Command::DropImport( id ) => Ok( Json::object( [ ( "problem" , id.to_string().into() ) ] ) ) ,
			Command::BackupLocal => Ok( Json::object( [ ( "size" , 0_u64.into() ) ] ) ) ,
			Command::Update( Step::TryLive ) => {
				Ok( Json::object( [ ( "problem" , "it is broken".into() ) ] ) )
			}
			Command::Update( step ) => Ok( Json::object( [ ( "said" , format!( "{step:?}" ).into() ) ] ) ) ,
			Command::Releases( look ) => Ok( status( look ) ) ,
			Command::AddRepo { name , address , token } => Ok( Json::object( [ (
				"problem" ,
				format!( "{name} {address} {}" , token.unwrap().reveal() ).into() ,
			)])) ,
			Command::Order( Order::Follow { name } ) => {
				assert_eq!( name , "a/pages/b" );
				Ok( Json::object( [] ) )
			}
			Command::Order( Order::GoBack { name , commit } ) => {
				Ok( Json::object( [ ( "commit" , commit.into() ) , ( "others" , vec![ name ].into() ) ] ) )
			}
			Command::Order( Order::Build { name: lambda , is_fresh } ) => {
				waits.lock().unwrap().recv().unwrap();
				let problem = Some( format!( "{lambda} {is_fresh}" ) );
				let ( log , refused ) = ( "a\n\"b\"".repeat( 100_000 ) , vec![ "c".to_owned() ] );
				Ok( Report {
					image: None ,
					problem ,
					log ,
					refused ,
					took: Duration::from_millis( 5 ) ,
				}
				.into() )
			}
		})
		.unwrap();
		assert_eq!( ( mode( &folder ) , mode( &folder.join( SOCKET ) ) ) , ( 0o700 , 0o600 ) );
		assert_eq!( owner_link( &folder , false , false ).unwrap() , want );
		assert_eq!( invite( &folder , "Lab" , None ).unwrap().address , "Lab None" );
		let asked = invite( &folder , "The Lab" , Some( "viewer" ) ).unwrap();
		assert_eq!( asked.address , "The Lab Some(\"viewer\")" );
		assert!( invite( &folder , "none" , None ).unwrap_err().to_string().contains( "none" ) );
		// A file with several lines is still one line on the socket.
		let file = "name: Todo\npages:\n  /: \"a\"\n";
		let added = add_app( &folder , file ).unwrap();
		assert_eq!( ( added.name.as_str() , added.replaced ) , ( file , true ) );
		assert_eq!( added.collections , [ "home/cards" ] );
		start_over( &folder , false ).unwrap();
		assert_eq!( start_over( &folder , true ).unwrap_err().to_string() , "there is none" );
		#[ cfg( feature = "portal" ) ]
		assert_eq!( portal_connect( &folder , 90 , true ).unwrap() , "90 true" );
		let wrong = add_app( &folder , "wrong" ).unwrap_err().to_string();
		assert!( wrong.ends_with( ":\n  line 1: a\n  line 2: b" ) , "{wrong}" );
		assert!( add_app( &folder , &"a".repeat( 1_000_000 ) ).is_err() );
		assert_eq!( look( &folder ).unwrap() , 7 );

		let mut out = Vec::new();
		export( &folder , &[ "todo" ] , "secret" , &mut out ).unwrap();
		assert_eq!( out , b"secret" );
		assert!( export( &folder , &[ "none" ] , "secret" , &mut out ).is_err() );
		let mut packed = Vec::new();
		pack( &folder , "todo" , &mut packed ).unwrap();
		assert_eq!( packed , b"todo" );
		assert!( export( &folder , &[ "file:a" ] , "secret" , &mut out ).is_err() );
		let bytes = vec![ b'\n'; 3_000_000 ];
		let brought = import( &folder , "a b" , &mut &bytes[ .. ] ).unwrap();
		assert_eq!( brought , ( "7".to_owned() , "a b 3000000".to_owned() ) );
		let id = Uuid( [ 7; 16 ] ).to_string();
		for ( app , slug , said ) in [
			( None , None , "None" ) ,
			( Some( "skip" ) , None , "Some(Skip)" ) ,
			( Some( "add" ) , Some( "b" ) , "Some(Add(Some(\"b\")))" ) ,
			( Some( "replace" ) , None , "Some(Replace)" ) ,
		] {
			assert_eq!( take_import( &folder , &id , app , slug ).unwrap() , said );
		}
		assert!( end_maintenance( &folder ).unwrap() );
		assert_eq!( carries( &folder ).unwrap() , [ "waiting Kim" ] );
		assert_eq!( drop_import( &folder , &id ).unwrap_err().to_string() , id );
		let keys = crate::backup::keys::Saved::new( crate::encryption::Key::random() );
		assert_eq!( new_keys( &folder , &keys.public() ).unwrap_err().to_string() , keys.code() );
		assert_eq!( backups( &folder ).unwrap().to_string() , r#"{"to":"drive"}"# );
		let next = ( Next::Send( "files/a".to_owned() , 5 ) , "a place:".to_owned() );
		assert_eq!( backup_next( &folder ).unwrap() , next );
		let mut out = Vec::new();
		backup_read( &folder , "whole" , &mut out ).unwrap();
		assert_eq!( out , b"a\nb\0c" );
		for name in [ "short" , "broken" , "unknown" ] {
			assert!( backup_read( &folder , name , &mut Vec::new() ).is_err() , "{name}" );
		}
		let list = format!( "[\n{}]" , "{\"Path\":\"files/a\"},\n".repeat( 100_000 ) );
		let said = backup_done( &folder , "files/a" , &list ).unwrap_err().to_string();
		assert_eq!( said , format!( "files/a {}" , list.len() ) );
		backup_listed( &folder , &list ).unwrap();
		backup_failed( &folder , &list ).unwrap();
		assert_eq!( backup_local( &folder ).unwrap() , 0 );
		let refused = update( &folder , &Step::TryLive ).unwrap_err();
		assert_eq!( refused.to_string() , "it is broken" );
		let back = Step::WentBack( "two\nlines".to_owned() );
		for step in [ Step::StopSoon , Step::Close , Step::Open , back ] {
			assert_eq!( update( &folder , &step ).unwrap() , format!( "{step:?}" ) );
		}
		let found = releases( &folder , 7 ).unwrap();
		assert!( found.is_done && !releases( &folder , 8 ).unwrap().is_done );
		assert_eq!(
			found.repos.iter().map( RepoStatus::has_failed ).collect::<Vec<_>>() ,
			[ true , false , true ]
		);
		assert_eq!( found.repos[ 2 ].parts[ 0 ].reason.as_deref() , Some( "a reason" ) );
		let token = Hidden::new( "secret".to_owned() );
		let refused =
			add_repo( &folder , "tools" , "https://a.example/b" , Some( &token ) ).unwrap_err();
		assert_eq!( refused.to_string() , "tools https://a.example/b secret" );
		follow( &folder , "a/pages/b" ).unwrap();
		let went = go_back( &folder , "a/pages/b" , Some( "abc" ) ).unwrap();
		assert_eq!( went , ( "abc".to_owned() , vec![ "a/pages/b".to_owned() ] ) );
		// Others are answered during a build.
		thread::scope( |scope| {
			let building = scope.spawn( || build( &folder , "a/lambdas/b" , true ).unwrap() );
			thread::sleep( Duration::from_millis( 100 ) );
			assert_eq!( owner_link( &folder , false , false ).unwrap() , want );
			go.send( () ).unwrap();
			let report = building.join().unwrap();
			assert_eq!( report.problem.as_deref() , Some( "a/lambdas/b true" ) );
			assert_eq!( ( report.log.len() , report.refused.len() ) , ( 500_000 , 1 ) );
			assert_eq!( report.took , Duration::from_millis( 5 ) );
		});
		// Something else on the socket gets nothing, and does not stop it.
		let mut other = UnixStream::connect( folder.join( SOCKET ) ).unwrap();
		other.write_all( b"other\n" ).unwrap();
		let mut text = String::new();
		other.read_to_string( &mut text ).unwrap();
		assert_eq!( text , "" );
		broken.store( true , Ordering::Release );
		assert!( !owner_link( &folder , false , false ).unwrap_err().to_string().contains( "private" ) );
		assert!( !add_app( &folder , file ).unwrap_err().to_string().contains( "private" ) );
		drop( control );
		assert!( !folder.join( SOCKET ).exists() );
		not_running( &folder );
	}

	#[ test ]
	fn a_socket_left_behind_is_no_problem() {
		let folder = short_folder();
		fs::set_permissions( folder.path() , Permissions::from_mode( 0o700 ) ).unwrap();
		fs::write( folder.path().join( SOCKET ) , "" ).unwrap();
		assert!( owner_link( folder.path() , false , false ).is_err() );
		drop( listen( folder.path() , |_| Err( anyhow!( "no" ) ) ).unwrap() );
	}

	#[ test ]
	fn a_folder_that_others_can_enter_is_refused() {
		let folder = short_folder();
		let refused = |folder: &Path , says: &str| {
			let error = listen( folder , |_| Err( anyhow!( "no" ) ) ).unwrap_err().to_string();
			assert!( error.contains( says ) , "{error}" );
		};
		fs::set_permissions( folder.path() , Permissions::from_mode( 0o755 ) ).unwrap();
		refused( folder.path() , "others can enter" );
		fs::set_permissions( folder.path() , Permissions::from_mode( 0o700 ) ).unwrap();
		let other = short_folder();
		let link = other.path().join( "link" );
		symlink( folder.path() , &link ).unwrap();
		refused( &link , "others can enter" );
		refused( &folder.path().join( "a".repeat( 100 ) ) , "shorter" );
	}
}
