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
use std::io::{ self , BufRead as _ , BufReader , ErrorKind , Read as _ , Write as _ };
use std::os::unix::fs::{ DirBuilderExt as _ , MetadataExt as _ , PermissionsExt as _ };
use std::os::unix::net::{ UnixListener , UnixStream };
use std::path::{ Path , PathBuf };
use std::sync::Arc;
use std::sync::atomic::{ AtomicBool , Ordering };
use std::thread::{ self , JoinHandle };
use std::time::Duration;

use anyhow::{ Context as _ , Result , anyhow , bail };

use crate::apps::Added;
use crate::json::{ Json , Object };
use crate::log;
use crate::people::Link;
use crate::releases::Report;

const SOCKET: &str = "host.sock";
/// What macOS takes for the path of a socket. Linux takes 107.
const LONGEST_PATH: usize = 103;
const OWNER_LINK: &str = "owner-link";
const ADD_APP: &str = "add-app";
const BUILD: &str = "build";
const BUILD_FRESH: &str = "build-fresh";
const PATIENCE: Duration = Duration::from_secs( 10 );
/// A build can wait for memory for an hour, before each time that it runs.
const BUILD_PATIENCE: Duration = Duration::from_secs( 3 * 60 * 60 );
/// More than any app's file has.
const LONGEST_LINE: u64 = 1_000_000;
/// More than any answer has. The log of a build is 1 MB, and JSON can make it longer.
const LONGEST_ANSWER: u64 = 10_000_000;

/// What a command wants from the host.
#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub enum Command {
	/// A sign-in link for the owner.
	OwnerLink ,
	/// Add the app with this `config.yaml`.
	AddApp( String ) ,
	/// Build the image of the lambda with this name.
	Build { lambda: String , is_fresh: bool } ,
}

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
/// If others could reach the socket, or it cannot be made.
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
	private_folder( folder )?;
	remove( &path )?;
	let listener = UnixListener::bind( &path ).with_context( || path.display().to_string() )?;
	fs::set_permissions( &path , Permissions::from_mode( 0o600 ) )?;

	let stop = Arc::new( AtomicBool::new( false ) );
	let ( stopped , run ) = ( Arc::clone( &stop ) , Arc::new( run ) );
	let thread = thread::Builder::new().name( "control".to_owned() ).spawn( move || {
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
	} )?;
	Ok( Control { path , stop , thread: Some( thread ) } )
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
	BufReader::new( ( &stream ).take( LONGEST_LINE ) ).read_line( &mut line )?;
	let ( name , rest ) = line.trim_end().split_once( ' ' ).unwrap_or( ( line.trim_end() , "" ) );
	let command = match ( name , Json::parse( rest.as_bytes() ) ) {
		( OWNER_LINK , _ ) if rest.is_empty() => Command::OwnerLink ,
		( ADD_APP , Ok( Json::Text( file ) ) ) => Command::AddApp( file ) ,
		( BUILD | BUILD_FRESH , Ok( Json::Text( lambda ) ) ) => {
			Command::Build { lambda , is_fresh: name == BUILD_FRESH }
		}
		_ => return Ok( () ) ,
	};
	let ( name , run , is_long ) =
		( name.to_owned() , Arc::clone( run ) , matches!( command , Command::Build { .. } ) );
	let work = move || {
		let made = run( command ).map_err( |error| log!( "[error] {name}: {error:#}" ) );
		writeln!( &stream , "{}" , made.unwrap_or( Json::Null ) )
	};
	if is_long {
		// Whoever asked can have left before it is done.
		return thread::Builder::new().name( "build".to_owned() ).spawn( || drop( work() ) ).map( drop );
	}
	work()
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

/// Asks the running host for a link for its owner.
///
/// # Errors
///
/// If the host is not running or could not make one.
pub fn owner_link( folder: &Path ) -> Result<Link> {
	let Json::Object( made ) = ask( folder , OWNER_LINK , PATIENCE )? else {
		bail!( "the host could not make a link. Its log says why" );
	};
	Ok( Link { address: text( &made , "link" )? , ends: text( &made , "expires_at" )?.parse()? } )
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
	} )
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
		problem: match answer.get( "problem" ) {
			Some( Json::Text( problem ) ) => Some( problem.clone() ) ,
			_ => None ,
		} ,
		log: text( &answer , "log" )? ,
		refused: texts( &answer , "refused" )? ,
		took: Duration::from_millis( number( &answer , "took" )? ) ,
	} )
}

/// Sends one line to the running host and reads the one it answers with.
fn ask( folder: &Path , line: &str , patience: Duration ) -> Result<Json> {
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
	let mut answer = String::new();
	BufReader::new( stream.take( LONGEST_ANSWER ) ).read_line( &mut answer )?;
	Ok( Json::parse( answer.as_bytes() ).unwrap_or( Json::Null ) )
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
	} );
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

	#[ test ]
	fn commands_over_the_socket() {
		let short = short_folder();
		let folder = short.path().join( "control" );
		let not_running = |folder: &Path| {
			let error = owner_link( folder ).unwrap_err().to_string();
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
			Command::OwnerLink => Ok( made.clone().into() ) ,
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
			Command::Build { lambda , is_fresh } => {
				waits.lock().unwrap().recv().unwrap();
				let problem = Some( format!( "{lambda} {is_fresh}" ) );
				let ( log , refused ) = ( "a\n\"b\"".repeat( 100_000 ) , vec![ "c".to_owned() ] );
				Ok( Report { problem , log , refused , took: Duration::from_millis( 5 ) }.into() )
			}
		} )
		.unwrap();
		assert_eq!( ( mode( &folder ) , mode( &folder.join( SOCKET ) ) ) , ( 0o700 , 0o600 ) );
		assert_eq!( owner_link( &folder ).unwrap() , want );
		// A file with several lines is still one line on the socket.
		let file = "name: Todo\npages:\n  /: \"a\"\n";
		let added = add_app( &folder , file ).unwrap();
		assert_eq!( ( added.name.as_str() , added.replaced ) , ( file , true ) );
		assert_eq!( added.collections , [ "home/cards" ] );
		let wrong = add_app( &folder , "wrong" ).unwrap_err().to_string();
		assert!( wrong.ends_with( ":\n  line 1: a\n  line 2: b" ) , "{wrong}" );
		assert!( add_app( &folder , &"a".repeat( 1_000_000 ) ).is_err() );
		// Others are answered during a build.
		thread::scope( |scope| {
			let building = scope.spawn( || build( &folder , "a/lambdas/b" , true ).unwrap() );
			thread::sleep( Duration::from_millis( 100 ) );
			assert_eq!( owner_link( &folder ).unwrap() , want );
			go.send( () ).unwrap();
			let report = building.join().unwrap();
			assert_eq!( report.problem.as_deref() , Some( "a/lambdas/b true" ) );
			assert_eq!( ( report.log.len() , report.refused.len() ) , ( 500_000 , 1 ) );
			assert_eq!( report.took , Duration::from_millis( 5 ) );
		} );
		// Something else on the socket gets nothing, and does not stop it.
		let mut other = UnixStream::connect( folder.join( SOCKET ) ).unwrap();
		other.write_all( b"other\n" ).unwrap();
		let mut text = String::new();
		other.read_to_string( &mut text ).unwrap();
		assert_eq!( text , "" );
		broken.store( true , Ordering::Release );
		assert!( !owner_link( &folder ).unwrap_err().to_string().contains( "private" ) );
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
		assert!( owner_link( folder.path() ).is_err() );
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
