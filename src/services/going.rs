//! The way to a service and back, and what the host asks a service itself.

use std::collections::BTreeSet;
use std::io::Write as _;
use std::process::{ Command , Stdio };

use anyhow::{ Context as _ , Result };
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use jiff::{ SignedDuration , Timestamp };

use super::record::Token;
use crate::config::{ Hidden , SignIn };
use crate::encryption::{ Uuid , random , sha256 };
use crate::json::{ Json , Object };
use crate::log;
use crate::notices::quoted;

/// How long somebody can take at the service.
pub( super ) const LASTS: SignedDuration = SignedDuration::from_mins( 10 );

/// Where every service leads back to.
pub( super ) const BACK: &str = "/_host/connected";

/// How long the host waits for a service, in seconds.
const PATIENCE: &str = "20";
/// The largest answer of a service, in bytes.
const LARGEST: &str = "100000";

/// Somebody who is at a service right now.
pub( super ) struct Started {
	/// It only counts in the browser that it began in.
	pub session: Uuid ,
	pub account: Uuid ,
	pub app: Option<Uuid> ,
	pub service: String ,
	pub wants: BTreeSet<String> ,
	/// What only the host knows of this one time, so that a code is no use to anybody else.
	pub verifier: Hidden ,
	/// Where the person came from.
	pub view: String ,
	pub until: Timestamp ,
}

/// A secret for one time, which can be in an address.
pub( super ) fn new_secret() -> String {
	URL_SAFE_NO_PAD.encode( random::<32>() )
}

/// Writes a text for the query of an address.
fn coded( text: &str , out: &mut String ) {
	for byte in text.bytes() {
		if byte.is_ascii_alphanumeric() || b"-._~".contains( &byte ) {
			out.push( char::from( byte ) );
		} else {
			out.push_str( &format!( "%{byte:02X}" ) );
		}
	}
}

/// The address that the browser goes to.
pub( super ) fn address_of(
	sign_in: &SignIn ,
	back: &str ,
	state: &str ,
	verifier: &str ,
	wants: &BTreeSet<String> ,
) -> String {
	let challenge = URL_SAFE_NO_PAD.encode( sha256( verifier.as_bytes() ) );
	let scope = wants.iter().map( String::as_str ).collect::<Vec<_>>().join( " " );
	let own = [
		( "response_type" , "code" ) ,
		( "client_id" , &sign_in.client_id ) ,
		( "redirect_uri" , back ) ,
		( "scope" , &scope ) ,
		( "state" , state ) ,
		( "code_challenge" , &challenge ) ,
		( "code_challenge_method" , "S256" ) ,
	];
	let more = sign_in.more.iter().map( |( name , value )| ( name.as_str() , value.as_str() ) );
	let mut address = sign_in.address.clone();
	let mut sign = if address.contains( '?' ) { '&' } else { '?' };
	for ( name , value ) in own.into_iter().chain( more ) {
		address.push( sign );
		coded( name , &mut address );
		address.push( '=' );
		coded( value , &mut address );
		sign = '&';
	}
	address
}

/// Why there is no token.
#[ derive( Clone , Copy , Debug , PartialEq , Eq ) ]
pub( super ) enum Wrong {
	/// The service does not take what it was given, and never will.
	Refused ,
	/// The service is away, or does not take the host itself. Later it can work.
	Away ,
}

/// What a service gave.
pub( super ) struct Answer {
	access: Hidden ,
	pub renews: Option<Hidden> ,
	lasts: Option<i64> ,
	/// What it allowed, if it says that.
	pub can: Option<BTreeSet<String>> ,
}

impl Answer {
	pub fn token( &self , now: Timestamp ) -> Token {
		let lasts =
			self.lasts.map( |lasts| SignedDuration::from_secs( lasts.clamp( 0 , 100_000_000 ) ) );
		Token { access: self.access.clone() , until: lasts.map( |lasts| now + lasts ) }
	}
}

/// Asks a service for tokens.
pub( super ) fn ask( sign_in: &SignIn , fields: &[ ( &str , &str ) ] ) -> Result<Answer , Wrong> {
	let ( status , body ) = post( sign_in , &sign_in.tokens , fields ).map_err( |error| {
		log!( "[services] {}: {error:#}" , sign_in.tokens );
		Wrong::Away
	})?;
	let said = match Json::parse( &body ) {
		Ok( Json::Object( said ) ) => said ,
		_ => Object::new() ,
	};
	if let Some( given ) = read( &said ).filter( |_| ( 200..300 ).contains( &status ) ) {
		return Ok( given );
	}
	// Only a plain word of it, because the rest can say anything.
	let word = text( &said , "error" ).unwrap_or_default();
	let word: String = word
		.chars()
		.filter( |sign| sign.is_ascii_alphanumeric() || *sign == '_' )
		.take( 40 )
		.collect();
	log!( "[services] {} answered with {status} {word}" , sign_in.tokens );
	Err( if word == "invalid_grant" { Wrong::Refused } else { Wrong::Away } )
}

/// Tells a service that a token is not needed any more. Nothing depends on it.
pub( super ) fn revoke( sign_in: &SignIn , token: &str ) {
	let Some( address ) = &sign_in.revoke else { return };
	if let Err( error ) = post( sign_in , address , &[ ( "token" , token ) ] ) {
		log!( "[services] {address}: {error:#}" );
	}
}

fn text( said: &Object , name: &str ) -> Option<String> {
	match said.get( name ) {
		Some( Json::Text( text ) ) if !text.is_empty() => Some( text.clone() ) ,
		_ => None ,
	}
}

fn read( said: &Object ) -> Option<Answer> {
	let access = text( said , "access_token" )?;
	// It goes into a header.
	if !crate::config::is_token( &access ) {
		return None;
	}
	let lasts = said.get( "expires_in" ).and_then( |lasts| lasts.plain().parse::<f64>().ok() );
	let can = text( said , "scope" );
	Some( Answer {
		access: Hidden::new( access ) ,
		renews: text( said , "refresh_token" ).map( Hidden::new ) ,
		lasts: lasts.map( |lasts| lasts as i64 ) ,
		// Some put commas between them.
		can: can.map( |can| {
			can.split( [ ' ' , ',' ] ).filter( |one| !one.is_empty() ).map( str::to_owned ).collect()
		}) ,
	})
}

/// Sends a form, and gives the status and what came back. The owner wrote the address, so it is
/// not looked at where that is.
fn post( sign_in: &SignIn , address: &str , fields: &[ ( &str , &str ) ] ) -> Result<( u16 , Vec<u8> )> {
	// The settings come through stdin, so that nobody sees them in the list of programs.
	let mut settings = format!( "url = {}\n" , quoted( address ) );
	let host = [
		( "client_id" , sign_in.client_id.as_str() ) ,
		( "client_secret" , sign_in.client_secret.reveal() ) ,
	];
	for ( name , value ) in fields.iter().chain( &host ).filter( |( _ , value )| !value.is_empty() ) {
		settings.push_str( &format!( "data-urlencode = {}\n" , quoted( &format!( "{name}={value}" ) ) ) );
	}
	let mut child = Command::new( "curl" )
		.args( [ "--disable" , "--config" , "-" , "--silent" , "--max-time" , PATIENCE ] )
		.args( [ "--noproxy" , "*" , "--max-redirs" , "0" , "--proto" , "=https,http" ] )
		.args( [ "--max-filesize" , LARGEST , "--header" , "Accept: application/json" ] )
		.args( [ "--write-out" , "\n%{http_code}" ] )
		.stdin( Stdio::piped() )
		.stdout( Stdio::piped() )
		.stderr( Stdio::null() )
		.spawn()
		.context( "curl" )?;
	let mut input = child.stdin.take().context( "the input of curl" )?;
	input.write_all( settings.as_bytes() )?;
	drop( input );
	let done = child.wait_with_output()?;
	let mut body = done.stdout;
	let end = body.iter().rposition( |byte| *byte == b'\n' ).context( "it cannot be reached" )?;
	let status = String::from_utf8_lossy( &body[ end + 1.. ] ).trim().parse().unwrap_or( 0 );
	anyhow::ensure!( done.status.success() && status != 0 , "it cannot be reached" );
	body.truncate( end );
	Ok( ( status , body ) )
}
