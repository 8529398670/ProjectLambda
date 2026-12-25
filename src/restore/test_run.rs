//! The restore test: puts the newest backup back beside itself, looks at everything, and starts a
//! host from it for this machine alone, to see whether it answers.

use std::io::{ Read as _ , Write };
use std::net::{ Ipv4Addr , TcpListener , TcpStream };
use std::path::Path;
use std::process::{ Child , Command , Stdio };
use std::thread::sleep;
use std::time::{ Duration , Instant };
use std::{ env , fs };

use anyhow::{ Context as _ , Result , bail , ensure };

use super::{ Order , Restored , restore , try_data };
use crate::backup::keys::Saved;
use crate::backup::report::Report;
use crate::config;
use crate::encryption::SignKey;
use crate::web::check_health;

/// Where all that is open is while it is looked at, in the folder that this runs in.
const OPENED: &str = "opened";
/// How many of the things that are wrong the report names.
const NAMED: usize = 5;

/// How long the start can take. It opens everything, and there can be much.
const LONGEST: Duration = Duration::from_secs( 120 );
const LOOK_AGAIN: Duration = Duration::from_millis( 200 );

/// Ends the host however this ends.
struct Running( Child );

impl Drop for Running {
	fn drop( &mut self ) {
		let _ = self.0.kill();
		let _ = self.0.wait();
	}
}

/// Removes what is open, however this ends.
struct Opened<'a>( &'a Path );

impl Drop for Opened<'_> {
	fn drop( &mut self ) {
		if let Err( error ) = fs::remove_dir_all( self.0 ) {
			crate::log!( "[error] {} could not be deleted: {error}" , self.0.display() );
		}
	}
}

/// Tests the newest backup in a folder, and gives the signed report and whether it is good.
/// `before` is what getting the backup took.
///
/// # Errors
///
/// If there is no way to test anything. What is wrong with the backup is in the report.
pub fn test(
	from: &Path ,
	keys: &[ Saved ] ,
	before: Duration ,
	out: &mut dyn Write ,
) -> Result<( String , bool )> {
	let started = Instant::now();
	let folder = env::current_dir()?.join( OPENED );
	// What an earlier one left that was ended in the middle.
	if folder.exists() {
		fs::remove_dir_all( &folder )?;
	}
	crate::store::private_folder( &folder )?;
	let opened = Opened( &folder );
	let ( mut backup , mut key ) = ( None , keys.len() - 1 );
	let done = ( || {
		let config_file = folder.join( "config/config.yaml" );
		let data_dir = Some( folder.join( "data" ) );
		let order = Order {
			from ,
			keys ,
			config_file: &config_file ,
			data_dir ,
			day: None ,
			without_missing: false ,
			with_deleted: false ,
		};
		let restored = restore( &order , out )?;
		( backup , key ) = ( Some( restored.backup ) , restored.key );
		look( &folder , &restored , keys , out )
	} )();
	drop( opened );
	ensure!( !folder.exists() , "{} is still there, and open" , folder.display() );
	let problem = done.err().map( |error| format!( "{error:#}" ) );
	if let Some( problem ) = &problem {
		writeln!( out , "{problem}" )?;
	}
	let is_good = problem.is_none();
	let report = Report::new( backup , ( before + started.elapsed() ).as_secs() , problem );
	Ok( ( report.sign( &SignKey::saved( &keys[ key ].report ) )? , is_good ) )
}

fn look( folder: &Path , restored: &Restored , keys: &[ Saved ] , out: &mut dyn Write ) -> Result<()> {
	let found = try_data( &restored.data_dir , keys[ restored.key ].secret.clone() )?;
	writeln!( out , "{} records, {} docs and {} files" , found.records , found.docs , found.files )?;
	if !found.wrong.is_empty() {
		let named = found.wrong.iter().take( NAMED ).cloned().collect::<Vec<_>>().join( "\n" );
		bail!( "{} things are not right:\n{named}" , found.wrong.len() );
	}
	let ( settings , _ ) = config::load_file( &folder.join( "config/config.yaml" ) )?;
	answers( folder , &settings.address )?;
	writeln!( out , "A host with this data answers" )?;
	Ok( () )
}

/// Starts this program once more with what is in the folder, and asks it for the page on which
/// people sign in. It runs no jobs, looks for no versions and calls nobody.
fn answers( folder: &Path , address: &str ) -> Result<()> {
	// Nobody else gets the port in the moment between.
	let port = TcpListener::bind( ( Ipv4Addr::LOCALHOST , 0 ) )?.local_addr()?.port();
	let child = Command::new( env::current_exe()? )
		.args( [ "serve" , "--alone" , &port.to_string() ] )
		.current_dir( folder )
		.stdin( Stdio::null() )
		.stdout( Stdio::null() )
		.spawn()
		.context( "the host cannot be started" )?;
	let mut running = Running( child );
	let started = Instant::now();
	while check_health( port ).is_err() {
		if let Some( status ) = running.0.try_wait()? {
			bail!( "a host with this data ends at once: {status}" );
		}
		ensure!( started.elapsed() < LONGEST , "a host with this data does not answer" );
		sleep( LOOK_AGAIN );
	}
	let host = address.split( "://" ).last().unwrap_or_default();
	let mut stream = TcpStream::connect( ( Ipv4Addr::LOCALHOST , port ) )?;
	stream.set_read_timeout( Some( Duration::from_secs( 10 ) ) )?;
	write!( stream , "GET /_host/sign-in HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n" )?;
	let mut answer = Vec::new();
	stream.read_to_end( &mut answer )?;
	let answer = String::from_utf8_lossy( &answer );
	ensure!(
		answer.starts_with( "HTTP/1.1 200 " ) && answer.contains( "id=\"screen-sign-in\"" ) ,
		"a host with this data does not show the page to sign in"
	);
	Ok( () )
}
