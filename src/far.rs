//! Asking a host that runs elsewhere, with an API key: `host call`, and what `host check` and
//! `host releases` do with `--with`. All of it goes through a sealed connection, so whatever is
//! in between learns neither the key nor what is asked.

use std::collections::BTreeSet;
use std::fs::File;
use std::io::{ self , IsTerminal as _ , Read as _ , Write };
use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;
use std::process::{ Command , Stdio };
use std::thread::sleep;
use std::time::{ Duration , Instant };

use anyhow::{ Context as _ , Result , bail , ensure };
use zeroize::Zeroizing;

use crate::encryption::{
	BOX_PUBLIC_SIZE , BoxKey , BoxPublicKey , CARRIER_SIZE , ConnectionKeys , Uuid , Way , open_message ,
	seal_message ,
};
use crate::json::{ Json , Object };

/// How long one request can take, in seconds. No call of a lambda takes longer.
const PATIENCE: &str = "150";

/// How long one is sent again that got no answer, or one that will be another a moment later. The
/// host does it only once.
const SHORT: Duration = Duration::from_secs( 30 );

/// How often a host is asked whether a release is done, and for how long.
const LOOK_AGAIN: Duration = Duration::from_secs( 3 );
const LONGEST_RELEASE: Duration = Duration::from_secs( 40 * 60 );

/// The largest file with a key.
const LARGEST: u64 = 10_000;

/// Brings bytes to a path of the host and gives the status and the bytes that came back. Without
/// any, it only asks.
type Carry = Box<dyn Fn( &str , Option<&[ u8 ]> ) -> Result<( u16 , Vec<u8> )>>;

/// A host elsewhere, and the key for it.
pub struct Far {
	fingerprint: String ,
	key: Zeroizing<String> ,
	carry: Carry ,
}

impl Far {
	/// Reads the file that the screen for a new key gives.
	///
	/// # Errors
	///
	/// If others on this machine can read it, or something in it is missing.
	pub fn read( file: &Path ) -> Result<Self> {
		let shown = file.display();
		let mut open = File::open( file ).with_context( || format!( "{shown} cannot be read" ) )?;
		let about = open.metadata()?;
		ensure!( about.is_file() && about.len() <= LARGEST , "{shown} is not a file with a key" );
		if about.permissions().mode() & 0o077 != 0 {
			bail!( "others on this machine can read {shown}. Run: chmod 600 {shown}" );
		}
		let mut raw = Zeroizing::new( Vec::new() );
		open.read_to_end( &mut raw )?;
		let wrong = || format!( "{shown} must have address, fingerprint and key as JSON" );
		let Ok( Json::Object( fields ) ) = Json::parse( &raw ) else { bail!( wrong() ) };
		let text = |name: &str| match fields.get( name ) {
			Some( Json::Text( text ) ) if !text.is_empty() => Ok( text.clone() ) ,
			_ => bail!( wrong() ) ,
		};
		let address = text( "address" )?.trim_end_matches( '/' ).to_owned();
		ensure!(
			address.starts_with( "https://" ) || address.starts_with( "http://" ) ,
			"the address in {shown} must start with https://"
		);
		let carry = move |path: &str , body: Option<&[ u8 ]>| curl( &address , path , body );
		Ok( Self::new( text( "fingerprint" )? , text( "key" )? , Box::new( carry ) ) )
	}

	pub( crate ) fn new( fingerprint: String , key: String , carry: Carry ) -> Self {
		Self { fingerprint , key: Zeroizing::new( key ) , carry }
	}

	/// Uses a verb, and gives the envelope that the host answers with.
	///
	/// # Errors
	///
	/// If the host cannot be reached, or is another one.
	pub fn ask( &self , verb: &str , input: Json , account: Option<&str> ) -> Result<Object> {
		let mut request =
			vec![ ( "verb" , verb.into() ) , ( "input" , input ) , ( "key" , self.key.as_str().into() ) ];
		request.extend( account.map( |account| ( "account" , account.into() ) ) );
		// The host looks at it only if something changes.
		request.push( ( "idempotency_key" , Uuid::random().to_string().into() ) );
		let request = Zeroizing::new( Json::object( request ).to_string() );
		let started = Instant::now();
		let mut pause = Duration::from_millis( 500 );
		loop {
			let outcome = self.once( &request );
			let longest = match &outcome {
				Err( error ) if error.is::<OtherHost>() => None ,
				Err( _ ) => Some( SHORT ) ,
				Ok( envelope ) => {
					envelope.get( "error" ).and_then( |error| passing( text( error , "code" ) ) )
				}
			};
			if longest.is_none_or( |longest| started.elapsed() + pause > longest ) {
				return outcome;
			}
			sleep( pause );
			pause = ( pause * 2 ).min( Duration::from_secs( 5 ) );
		}
	}

	/// Opens a connection and sends the request along with its first message.
	fn once( &self , request: &str ) -> Result<Object> {
		let ( status , raw ) = ( self.carry )( "/_host/key" , None )?;
		let host = ( status == 200 ).then( || BoxPublicKey::read( &raw ).ok() ).flatten();
		let host = host.with_context( || no_host( status ) )?;
		if host.fingerprint() != self.fingerprint {
			return Err( OtherHost.into() );
		}
		let one_time = BoxKey::random();
		let ( carrier , first ) = host.share();
		let sent = [ &[ 1 ] , one_time.public().as_bytes() , &carrier ].concat();
		debug_assert_eq!( sent.len() , 1 + BOX_PUBLIC_SIZE + CARRIER_SIZE );
		let ( status , answered ) = ( self.carry )( "/_host/connect" , Some( &sent ) )?;
		if status != 200 || answered.len() != 16 + CARRIER_SIZE {
			bail!( no_host( status ) );
		}
		let ( id , carrier ) = answered.split_at( 16 );
		let id = Uuid::from_slice( id )?;
		let second = one_time.receive( carrier ).ok().context( "the host did not prove itself" )?;
		let keys = ConnectionKeys::new( &host , &sent , &answered , &first , &second );
		let input =
			Json::object( [ ( "key" , self.key.as_str().into() ) , ( "request" , request.into() ) ] );
		let opening = Json::object( [ ( "verb" , "connection.open".into() ) , ( "input" , input ) ] );
		let opening = Zeroizing::new( opening.to_string() );
		let sealed = seal_message( &keys.to_host , Way::ToHost , id , 1 , opening.as_bytes() );
		let message = [ id.as_bytes() , &1_u64.to_be_bytes()[ .. ] , &sealed ].concat();
		let ( status , answer ) = ( self.carry )( "/_host/sealed" , Some( &message ) )?;
		let answer = open_message( &keys.to_shell , Way::ToShell , id , 1 , &answer );
		let mut envelope = object( &answer.ok().with_context( || no_host( status ) )? )?;
		let Some( Json::Object( mut result ) ) = envelope.remove( "result" ) else {
			return Ok( envelope );
		};
		match result.remove( "answer" ) {
			Some( Json::Text( answer ) ) => object( answer.as_bytes() ) ,
			_ => bail!( "the host gave no answer" ) ,
		}
	}

	/// As `ask`, for whoever only wants the result.
	fn result( &self , verb: &str , input: Json ) -> Result<Json> {
		let mut envelope = self.ask( verb , input , None )?;
		if let Some( error ) = envelope.get( "error" ) {
			bail!( "the host refused: {}" , said( error ) );
		}
		envelope.remove( "result" ).context( "the host gave no result" )
	}

	/// The full names of all lambdas that the host has.
	///
	/// # Errors
	///
	/// As [`Self::ask`], and if the key is not one for releases.
	pub fn lambdas( &self ) -> Result<BTreeSet<String>> {
		let list = self.result( "releases.list" , Json::object( [] ) )?;
		let pieces = items( &list , "pieces" ).filter( |piece| text( piece , "kind" ) == "lambda" );
		Ok( pieces.map( |piece| text( piece , "name" ).to_owned() ).collect() )
	}
}

/// How long it makes sense to ask again after this code. A repeat of what still runs can take as
/// long as the longest call, and an update of the host takes a while.
fn passing( code: &str ) -> Option<Duration> {
	match code {
		"too_many_requests" | "no_room" => Some( SHORT ) ,
		"still_running" => Some( Duration::from_secs( 110 ) ) ,
		"updating" | "stopping" => Some( Duration::from_secs( 180 ) ) ,
		_ => None ,
	}
}

/// The host has another fingerprint than the one in the file.
#[ derive( Debug ) ]
struct OtherHost;

impl std::fmt::Display for OtherHost {
	fn fmt( &self , out: &mut std::fmt::Formatter<'_> ) -> std::fmt::Result {
		out.write_str( "this is not the host with that fingerprint, so nothing was sent to it" )
	}
}

impl std::error::Error for OtherHost {}

fn no_host( status: u16 ) -> String {
	match status {
		0 => "the host cannot be reached".to_owned() ,
		_ => format!( "the answer did not come from the host, and has the status {status}" ) ,
	}
}

/// The host has no TLS of its own, and neither has this. What is secret is sealed already.
fn curl( address: &str , path: &str , body: Option<&[ u8 ]> ) -> Result<( u16 , Vec<u8> )> {
	let mut command = Command::new( "curl" );
	command
		.args( [ "--disable" , "--silent" , "--proto" , "=https,http" , "--max-time" , PATIENCE ] )
		.args( [ "--write-out" , "%{http_code}" ] );
	if body.is_some() {
		command.args( [
			"--header" ,
			"Content-Type: application/octet-stream" ,
			"--header" ,
			"Expect:" ,
		]);
		command.args( [ "--data-binary" , "@-" ] );
	}
	let mut child = command
		.arg( format!( "{address}{path}" ) )
		.stdin( Stdio::piped() )
		.stdout( Stdio::piped() )
		.stderr( Stdio::null() )
		.spawn()
		.context( "curl is needed for this" )?;
	let mut input = child.stdin.take().context( "the input of curl" )?;
	// It can have failed already, which its status says better.
	let _ = input.write_all( body.unwrap_or_default() );
	drop( input );
	let mut answer = child.wait_with_output()?.stdout;
	let status = answer.split_off( answer.len().saturating_sub( 3 ) );
	Ok( ( String::from_utf8_lossy( &status ).parse().unwrap_or( 0 ) , answer ) )
}

fn object( raw: &[ u8 ] ) -> Result<Object> {
	match Json::parse( raw ) {
		Ok( Json::Object( object ) ) => Ok( object ) ,
		_ => bail!( "the answer of the host cannot be read" ) ,
	}
}

fn text<'a>( of: &'a Json , name: &str ) -> &'a str {
	match of {
		Json::Object( fields ) => match fields.get( name ) {
			Some( Json::Text( text ) ) => text ,
			_ => "" ,
		} ,
		_ => "" ,
	}
}

fn items<'a>( of: &'a Json , name: &str ) -> impl Iterator<Item = &'a Json> {
	let found = match of {
		Json::Object( fields ) => match fields.get( name ) {
			Some( Json::List( items ) ) => items.as_slice() ,
			_ => &[] ,
		} ,
		_ => &[] ,
	};
	found.iter()
}

fn said( error: &Json ) -> String {
	format!( "{}: {}" , text( error , "code" ) , text( error , "message" ) )
}

/// Is `host call <verb> --with <file> [--account <id>]`. The input comes from stdin and the
/// result goes to `out`.
///
/// # Errors
///
/// If the host refused it, with its code and what it says.
pub fn call( far: &Far , verb: &str , account: Option<&str> , out: &mut dyn Write ) -> Result<()> {
	let mut raw = Vec::new();
	if !io::stdin().is_terminal() {
		io::stdin().read_to_end( &mut raw )?;
	}
	call_with( far , verb , account , &raw , out )
}

pub( crate ) fn call_with(
	far: &Far ,
	verb: &str ,
	account: Option<&str> ,
	raw: &[ u8 ] ,
	out: &mut dyn Write ,
) -> Result<()> {
	let input = if raw.trim_ascii().is_empty() {
		Json::object( [] )
	} else {
		match Json::parse( raw ) {
			Ok( input @ Json::Object( _ ) ) => input ,
			Ok( _ ) => bail!( "the input must be a JSON object" ) ,
			Err( problem ) => bail!( "the input is not JSON: {problem}" ) ,
		}
	};
	let mut envelope = far.ask( verb , input , account )?;
	if let Some( error ) = envelope.get( "error" ) {
		bail!( said( error ) );
	}
	let answer = envelope.remove( "result" ).or_else( || {
		// One that began a job has its ID in place of a result.
		envelope.remove( "job" ).map( |job| Json::object( [ ( "job" , job ) ] ) )
	});
	writeln!( out , "{}" , answer.unwrap_or( Json::Null ) )?;
	Ok( () )
}

/// Waits until everything of a commit is live on the host, and shows it.
///
/// # Errors
///
/// If something of it failed, or the host never got it.
pub fn wait_for( far: &Far , commit: &str , out: &mut dyn Write ) -> Result<()> {
	let is_commit = commit.len() >= 7 && commit.bytes().all( |byte| byte.is_ascii_hexdigit() );
	ensure!( is_commit , "{commit} is not a commit" );
	let started = Instant::now();
	loop {
		let list = far.result( "releases.list" , Json::object( [] ) )?;
		let found = items( &list , "repos" ).find_map( |repo| {
			let release =
				items( repo , "releases" ).find( |one| text( one , "commit" ).starts_with( commit ) )?;
			( !text( release , "ended" ).is_empty() ).then_some( ( repo , release ) )
		});
		if let Some( ( repo , release ) ) = found {
			return show( repo , release , out );
		}
		if started.elapsed() > LONGEST_RELEASE {
			bail!( "the host is not done with {commit}. Does it follow this repo?" );
		}
		sleep( LOOK_AGAIN );
	}
}

fn show( repo: &Json , release: &Json , out: &mut dyn Write ) -> Result<()> {
	writeln!( out , "{} {}" , text( repo , "name" ) , text( release , "commit" ) )?;
	let mut is_good = true;
	for part in items( release , "parts" ) {
		let ( state , reason ) = ( text( part , "state" ) , text( part , "reason" ) );
		let reason = if reason.is_empty() { String::new() } else { format!( ": {reason}" ) };
		writeln!( out , "  {state:<9}{}{reason}" , text( part , "name" ) )?;
		is_good &= !matches!( state , "failed" | "waiting" );
	}
	ensure!( is_good , "not everything is live" );
	Ok( () )
}
