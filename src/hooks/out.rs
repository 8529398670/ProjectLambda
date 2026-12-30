//! The way out for one message: the address is looked up and checked here, and curl then goes to
//! exactly those that were checked. Nothing at home can be reached, unless the owner allowed it.

use std::io::Write as _;
use std::net::{ IpAddr , ToSocketAddrs as _ };
use std::process::Stdio;
use std::sync::Arc;

use anyhow::{ Context as _ , Result };

use crate::config::Network;
use crate::curl;
use crate::notices::quoted;
use crate::outside::{ Home , is_public };

/// In seconds.
const PATIENCE: &str = "20";

/// What came of one try.
#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub enum Answer {
	Taken ,
	/// It wants nothing more.
	Gone ,
	/// It does not want this message, which says nothing of any other.
	Refused( String ) ,
	Failed( String ) ,
}

impl Answer {
	pub( super ) fn wrong( &self ) -> Option<String> {
		match self {
			Self::Taken => None ,
			Self::Gone => Some( "it answered with 410".to_owned() ) ,
			Self::Refused( why ) | Self::Failed( why ) => Some( why.clone() ) ,
		}
	}
}

/// What sends, so that tests can stand in for the internet.
pub trait Send: std::marker::Send + Sync {
	fn send( &self , address: &str , private: &[ Network ] , headers: &[ String ] , body: &str ) -> Answer;
}

/// The host and the port of an address that a webhook can have.
pub( super ) fn read_address( address: &str ) -> Result<( String , u16 ) , &'static str> {
	const WRONG: &str = "must be one with https://, a name and no user or fragment";
	let rest = address.strip_prefix( "https://" ).ok_or( WRONG )?;
	read_rest( rest , 443 ).ok_or( WRONG )
}

fn read_rest( rest: &str , usual: u16 ) -> Option<( String , u16 )> {
	let is_good = |byte: u8| byte.is_ascii_graphic() && !b"\\\"<>#`{}|^".contains( &byte );
	if rest.len() > 2000 || !rest.bytes().all( is_good ) {
		return None;
	}
	let place = rest.split( [ '/' , '?' ] ).next()?;
	let ( host , port ) = match place.strip_prefix( '[' ) {
		// An IPv6 address.
		Some( inside ) => {
			let ( host , after ) = inside.split_once( ']' )?;
			host.parse::<std::net::Ipv6Addr>().ok()?;
			( host.to_owned() , after.strip_prefix( ':' ).or( after.is_empty().then_some( "" ) )? )
		}
		None => {
			let ( host , port ) = place.split_once( ':' ).unwrap_or( ( place , "" ) );
			let good = |byte: u8| byte.is_ascii_alphanumeric() || b"-.".contains( &byte );
			if host.is_empty() || !host.bytes().all( good ) || host.starts_with( [ '-' , '.' ] ) {
				return None;
			}
			( host.to_ascii_lowercase() , port )
		}
	};
	let port = if port.is_empty() { usual } else { port.parse().ok().filter( |port| *port > 0 )? };
	Some( ( host , port ) )
}

/// Looks an address up. All that it has must be allowed, or else it can be another one the next
/// moment.
fn look_up( host: &str , port: u16 , private: &[ Network ] , home: &Home ) -> Result<Vec<IpAddr> , String> {
	let found = ( host , port ).to_socket_addrs().map_err( |_| format!( "{host} is not known" ) )?;
	let all: Vec<_> = found.map( |one| one.ip() ).collect();
	let is_allowed = |address: &IpAddr| {
		is_public( *address ) && !home.has( *address )
			|| private.iter().any( |one| one.contains( *address ) )
	};
	if !all.iter().all( is_allowed ) {
		return Err( format!(
			"{host} has a private address, and sandboxes.private_addresses does not allow it"
		));
	}
	if all.is_empty() { Err( format!( "{host} is not known" ) ) } else { Ok( all ) }
}

/// Goes out with curl.
pub struct Curl {
	/// Public addresses that belong to where the host is.
	home: Arc<Home> ,
	/// Whether it goes without encryption too, which only tests do.
	is_open: bool ,
}

/// One that goes without encryption too, for a server of a test.
#[ cfg( test ) ]
pub( crate ) fn for_tests() -> Curl {
	Curl { home: Arc::default() , is_open: true }
}

impl Curl {
	#[ must_use ]
	pub fn new( home: Arc<Home> ) -> Self {
		Self { home , is_open: false }
	}

	fn try_send(
		&self ,
		address: &str ,
		private: &[ Network ] ,
		headers: &[ String ] ,
		body: &str ,
	) -> Result<Answer> {
		let found = match address.strip_prefix( "http://" ).filter( |_| self.is_open ) {
			Some( rest ) => read_rest( rest , 80 ).ok_or( "is no address" ) ,
			None => read_address( address ) ,
		};
		let ( host , port ) = match found {
			Ok( found ) => found ,
			Err( wrong ) => return Ok( Answer::Failed( format!( "its address {wrong}" ) ) ) ,
		};
		let to = match look_up( &host , port , private , &self.home ) {
			Ok( to ) => to ,
			Err( wrong ) => return Ok( Answer::Failed( wrong ) ) ,
		};
		// The settings come through a pipe, so that nobody sees them in the list of programs.
		let mut settings = format!( "url = {}\n" , quoted( address ) );
		let mut line = |name: &str , value: &str| {
			settings.push_str( &format!( "{name} = {}\n" , quoted( value ) ) );
		};
		// It tries one after the other, so an address of a kind that this machine cannot reach is
		// no problem.
		let to =
			to.iter().map( |to| if to.is_ipv6() { format!( "[{to}]" ) } else { to.to_string() } );
		let to = to.collect::<Vec<_>>().join( "," );
		let shown = if host.contains( ':' ) { format!( "[{host}]" ) } else { host };
		line( "resolve" , &format!( "{shown}:{port}:{to}" ) );
		for header in headers {
			line( "header" , header );
		}
		// The body comes through stdin as it is, because it was signed. A text in the settings has a
		// largest size and cannot have every sign. With --silent curl writes nothing on stderr, so the
		// settings come in there.
		let ( reader , mut writer ) = std::io::pipe()?;
		let mut child = curl::command( PATIENCE )
			// It follows no other address by itself, and takes no proxy from its surroundings.
			.args( [ "--config" , "/dev/fd/2" ] )
			.args( [ "--data-binary" , "@-" ] )
			.args( [ "--noproxy" , "*" , "--max-redirs" , "0" ] )
			.args( [ "--proto" , if self.is_open { "=https,http" } else { "=https" } ] )
			.args( [ "--output" , "/dev/null" , "--write-out" , "%{http_code}" ] )
			.stdin( Stdio::piped() )
			.stdout( Stdio::piped() )
			.stderr( reader )
			.spawn()
			.context( "curl" )?;
		let mut input = child.stdin.take().context( "the input of curl" )?;
		let given = writer
			.write_all( settings.as_bytes() )
			.map( |()| drop( writer ) )
			.and_then( |()| input.write_all( body.as_bytes() ) );
		drop( input );
		let ( _ , answer ) = curl::finish( child , curl::MOST )?;
		given?;
		Ok( match String::from_utf8_lossy( &answer ).trim().parse::<u16>().unwrap_or( 0 ) {
			200..=299 => Answer::Taken ,
			0 => Answer::Failed( "it cannot be reached".to_owned() ) ,
			410 => Answer::Gone ,
			status @ 300..=399 => Answer::Failed( format!(
				"it answered with {status}, and no other address is followed"
			)) ,
			// These two are about how busy it is.
			status @ 400..=499 if ![ 408 , 429 ].contains( &status ) => {
				Answer::Refused( format!( "it answered with {status}" ) )
			}
			status => Answer::Failed( format!( "it answered with {status}" ) ) ,
		})
	}
}

impl Send for Curl {
	fn send( &self , address: &str , private: &[ Network ] , headers: &[ String ] , body: &str ) -> Answer {
		self.try_send( address , private , headers , body )
			.unwrap_or_else( |error| Answer::Failed( format!( "{error:#}" ) ) )
	}
}
