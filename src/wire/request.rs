use std::time::Duration;

use jiff::Timestamp;

use serde::{ Deserialize , Serialize };

use super::Failure;
use super::registry::{ Input , is_verb_name };
use crate::actions::About;
use crate::encryption::Uuid;
use crate::json::{ Json , NO_ROOM , Object };
use crate::room::{ Held , Part , Seat , Share };

/// The way a request came in.
#[ derive( Clone , Copy , Debug , PartialEq , Eq ) ]
#[ cfg_attr( test , derive( Default ) ) ]
pub enum Came {
	/// Straight from a test of what is behind the connection.
	#[ cfg( test ) ]
	#[ default ]
	Directly ,
	/// Through a sealed connection, with the session whose device opened it.
	Sealed( Option<Uuid> ) ,
	/// Through one that somebody opened with an API key. Only such a key is good there.
	Script ,
	/// Over plain HTTP, where whatever carries it can read it.
	Plain ,
	/// The same with a good API key in its header.
	Keyed ,
	/// A tool that Claude called with a connector's key, and the only app that it is about. Without
	/// one it is about the host itself.
	Claude( Option<Uuid> ) ,
	/// Where only lambdas can, and from which sandbox if that is known. Then nothing but a
	/// call key is good.
	FromLambda( Option<Uuid> ) ,
}

/// One of the host's addresses: its own, or that of one app.
#[ derive( Clone , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
pub struct Site {
	/// As a browser writes it in `Origin`.
	pub address: String ,
	/// The app whose own address it is. At the host's own there is none.
	pub app: Option<Uuid> ,
}

impl Site {
	/// The host's own address, where every app is that has none.
	#[ must_use ]
	pub fn main( address: String ) -> Self {
		Self { address , app: None }
	}

	/// The same address, if it is that of an app.
	#[ must_use ]
	pub fn of_app( &self ) -> Option<&Self> {
		self.app.map( |_| self )
	}
}

/// A request as it arrived, with what the way it came says about it. The
/// dispatcher knows nothing else about HTTP.
pub struct Sent {
	pub body: Vec<u8> ,
	/// What came with it and is not JSON. There is nothing if the way it came has no place for
	/// that.
	pub beside: Option<Vec<u8>> ,
	pub came: Came ,
	/// The hash of the sealed connection it came through, if it did.
	pub handshake: Option<[ u8; 32 ]> ,
	/// Where it was sent to. Its address is the only good Origin.
	pub site: Site ,
	/// The key from an `Authorization` header.
	pub bearer: Option<String> ,
	/// The sign-in cookie, or nothing.
	pub cookie: String ,
	/// What the browser says about where it came from.
	pub origin: Option<String> ,
	/// What was in an `Idempotency-Key` header.
	pub idempotency_key: Option<String> ,
	/// What the browser calls itself, or nothing.
	pub browser: String ,
	/// Where it came from, as far as requests are counted by that.
	pub visitor: String ,
	/// Uses up one of the visitor's tries at a sign-in link. It gives how long to
	/// wait if there is none left. It is missing where nothing is counted.
	pub take_try: Option<Box<dyn Fn() -> Option<Duration> + Send>> ,
	/// What the memory for it counts toward, besides its share.
	pub part: Option<Part> ,
	/// What it takes from the others while it is worked on.
	pub seat: Seat ,
	/// Whether more can follow after the answer.
	pub can_follow: bool ,
}

#[ cfg( test ) ]
impl Default for Sent {
	fn default() -> Self {
		Self {
			body: Vec::new() ,
			beside: None ,
			came: Came::default() ,
			handshake: None ,
			site: Site::main( "https://lambda.example.com".to_owned() ) ,
			bearer: None ,
			cookie: String::new() ,
			origin: None ,
			idempotency_key: None ,
			browser: String::new() ,
			visitor: String::new() ,
			take_try: None ,
			part: None ,
			seat: Seat::default() ,
			can_follow: false ,
		}
	}
}

pub( super ) struct Request {
	pub verb: String ,
	pub input: Input ,
	pub key: Option<String> ,
	/// The account that it is for, if its key has several.
	pub account: Option<Uuid> ,
	/// The same for a repeat of the same request.
	pub idempotency_key: Option<String> ,
	pub csrf: String ,
	pub action_id: Uuid ,
	pub about: About ,
	pub deadline: Option<Timestamp> ,
	/// The memory that it needs.
	_held: Held ,
}

/// Checks everything about a request that does not depend on its verb. The ID is
/// always one to answer with: the caller's if it could be read.
pub( super ) fn read( sent: &Sent ) -> ( Uuid , Result<Request , Failure> ) {
	let made = Uuid::random();
	let share = match sent.came {
		Came::Sealed( None ) | Came::Plain => Share::Strangers ,
		_ => Share::Known ,
	};
	let ( mut fields , held ) =
		match Json::parse_request( &sent.body , Held::within( share , sent.part.clone() ) ) {
			Ok( ( Json::Object( fields ) , held ) ) => ( fields , held ) ,
			Ok( _ ) => return ( made , Err( Failure::bad_request( "The request is not an object." ) ) ) ,
			Err( problem ) => return ( made , Err( not_read( problem ) ) ) ,
		};
	match take_id( &mut fields , "request_id" ) {
		Ok( id ) => ( id.unwrap_or( made ) , read_fields( sent , fields , held ) ) ,
		Err( failure ) => ( made , Err( failure ) ) ,
	}
}

/// The answer to a request that was not read.
#[ must_use ]
pub fn not_read( problem: &str ) -> Failure {
	if problem == NO_ROOM { Failure::no_room() } else { Failure::bad_request( problem ) }
}

fn read_fields( sent: &Sent , mut fields: Object , held: Held ) -> Result<Request , Failure> {
	let ( action_id , about ) = take_action( &mut fields , &sent.browser )?;
	let verb = take_text( &mut fields , "verb" )?
		.filter( |verb| is_verb_name( verb ) )
		.ok_or_else( || Failure::bad_request( "verb must be a name such as docs.get." ) )?;
	let key = one_of( take_text( &mut fields , "key" )? , sent.bearer.as_ref() )?;
	let account = take_id( &mut fields , "account" )?;
	let idempotency_key =
		one_of( take_text( &mut fields , "idempotency_key" )? , sent.idempotency_key.as_ref() )?;
	let csrf = take_text( &mut fields , "csrf" )?.unwrap_or_default();
	let deadline = take_text( &mut fields , "deadline" )?.map( |text| read_time( &text ) ).transpose()?;
	let input = match fields.remove( "input" ) {
		None | Some( Json::Null ) => Input::default() ,
		Some( Json::Object( input ) ) => Input( input ) ,
		Some( _ ) => return Err( Failure::bad_request( "input must be an object." ) ) ,
	};
	Ok( Request {
		verb ,
		input ,
		key ,
		account ,
		idempotency_key ,
		csrf ,
		action_id ,
		about ,
		deadline ,
		_held: held ,
	})
}

/// Takes what a request says of the action that it belongs to.
pub( super ) fn take_action( fields: &mut Object , browser: &str ) -> Result<( Uuid , About ) , Failure> {
	let action_id = take_id( fields , "action_id" )?.unwrap_or_else( Uuid::random );
	let about = About {
		part_of: take_id( fields , "part_of" )? ,
		view: take_text( fields , "view" )?.unwrap_or_default() ,
		label: take_text( fields , "label" )? ,
		undoes: None ,
		through: None ,
		browser: browser.to_owned() ,
	};
	Ok( ( action_id , about.cut() ) )
}

/// Takes a key from the body or from its header. Both can be there if they are the same.
fn one_of( field: Option<String> , header: Option<&String> ) -> Result<Option<String> , Failure> {
	match ( field , header ) {
		( Some( one ) , Some( other ) ) if one != *other => {
			Err( Failure::bad_request( "The request has two different keys." ) )
		}
		( one , other ) => Ok( one.or_else( || other.cloned() ) ) ,
	}
}

/// Reads an optional text. A null is the same as leaving it out.
fn take_text( fields: &mut Object , name: &str ) -> Result<Option<String> , Failure> {
	match fields.remove( name ) {
		None | Some( Json::Null ) => Ok( None ) ,
		Some( Json::Text( text ) ) => Ok( Some( text ) ) ,
		Some( _ ) => Err( Failure::bad_request( &format!( "{name} must be a text." ) ) ) ,
	}
}

fn take_id( fields: &mut Object , name: &str ) -> Result<Option<Uuid> , Failure> {
	let parse = |text: String| {
		text.parse()
			.map_err( |_| Failure::bad_request( &format!( "{name} must be a UUID in lowercase." ) ) )
	};
	take_text( fields , name )?.map( parse ).transpose()
}

/// Reads an RFC 3339 time in UTC. The parser takes more ways to write a time than
/// that, so the shape is checked here.
fn read_time( text: &str ) -> Result<Timestamp , Failure> {
	let start = text.strip_suffix( 'Z' ).or_else( || text.strip_suffix( "+00:00" ) );
	let shaped = start.is_some_and( |start| {
		start.len() >= 19
			&& start.bytes().enumerate().all( |( at , byte )| match at {
				4 | 7 => byte == b'-' ,
				10 => byte == b'T' ,
				13 | 16 => byte == b':' ,
				19 => byte == b'.' ,
				_ => byte.is_ascii_digit() ,
			})
	});
	text.parse().ok().filter( |_| shaped ).ok_or_else( || {
		Failure::bad_request( "deadline must be a time in UTC such as 2026-12-22T17:00:30Z." )
	})
}
