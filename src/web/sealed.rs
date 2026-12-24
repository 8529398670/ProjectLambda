//! The addresses of the sealed connection. What is inside it is decided in
//! `connection`.

use std::sync::atomic::{ AtomicBool , Ordering };
use std::sync::{ Arc , OnceLock };
use std::time::Duration;

use bytes::Bytes;
use hyper::Request;
use hyper::body::Incoming;
use hyper::header::{ CONTENT_TYPE , HeaderValue , ORIGIN , USER_AGENT };
use tokio::task::spawn_blocking;

use super::api::Copies;
use super::body::Body;
use super::{ Response , Server , api };
use crate::connection::{ Answer , Outside };
use crate::encryption::BODY_GROWS;
use crate::log;
use crate::room::{ Held , HeldBytes , Seat , Share };
use crate::wire::{ Failure , Site };

pub const KEY_PATH: &str = "/_host/key";
pub const CONNECT_PATH: &str = "/_host/connect";
pub const SEALED_PATH: &str = "/_host/sealed";
/// The same, with a piece of a file after the message.
pub const BYTES_PATH: &str = "/_host/sealed-bytes";

const BYTES: &str = "application/octet-stream";

/// How many bytes say how long the message before a piece is.
const LENGTH: usize = 4;

/// More than what opens a connection needs.
const CONNECT_LIMIT: u64 = 4096;

/// How much more than the biggest request is still read: what sealing adds, and room
/// to say in a sealed answer that a request is too big. The shell knows the size and
/// does not send one.
const SEALED_ROOM: u64 = 128 * 1024;

impl Server {
	pub( super ) fn host_key( &self ) -> Response {
		bytes( self.connections.public().as_bytes().to_vec() )
	}

	/// Makes a connection. Nothing here is secret yet, so a refusal is a plain
	/// envelope.
	pub( super ) async fn connect(
		self: Arc<Self> ,
		site: &str ,
		request: Request<Incoming> ,
	) -> Response {
		// It takes no more than the headers can.
		let limit = async |_: &[ u8 ]| ( CONNECT_LIMIT , None );
		let ( parts , body , _held ) = match api::take( request , BYTES , Copies::Two , limit ).await {
			Ok( taken ) => taken ,
			Err( response ) => return *response ,
		};
		if api::text_of( &parts.headers , &ORIGIN ).as_deref() != Some( site ) {
			return api::failed( Failure::wrong_origin() );
		}
		// It is a millisecond of pure work, so it does not wait with the others.
		match spawn_blocking( move || self.connections.connect( &body ) ).await {
			Ok( Ok( answer ) ) => bytes( answer ) ,
			Ok( Err( failure ) ) => api::failed( failure ) ,
			Err( error ) => {
				log!( "[error] a connection was not made: {error}" );
				api::failed( Failure::host_failed() )
			}
		}
	}

	/// Answers a sealed message. The HTTP status says nothing about what is in it.
	///
	/// At one of the two addresses a piece of a file can come with it, and with its answer. The
	/// length of the message is in front then, in four bytes. The piece is sealed for whoever can
	/// open the file, so the connection does not seal it again.
	pub( super ) async fn sealed(
		self: Arc<Self> ,
		visitor: String ,
		wait: Option<Duration> ,
		site: Site ,
		request: Request<Incoming> ,
	) -> Response {
		let ( server , cookie , at ) =
			( Arc::clone( &self ) , self.read_cookie( request.headers() ) , site.clone() );
		let ( is_known , one ) = ( AtomicBool::new( true ) , OnceLock::new() );
		let has_bytes = request.uri().path() == BYTES_PATH;
		let copies = if has_bytes { Copies::One } else { Copies::Two };
		let piece = self.settings.piece_size + BODY_GROWS as u64;
		let limit = async |start: &[ u8 ]| {
			let start = start[ if has_bytes { LENGTH } else { 0 }.. ].to_vec();
			let found =
				spawn_blocking( move || server.connections.size_for( &start , &cookie , &at ) );
			let found = found.await.ok().flatten();
			is_known.store( found.is_some() , Ordering::Relaxed );
			let ( size , share , found ) = found.unwrap_or( ( 0 , Share::Strangers , None ) );
			let ( size , share ) = match found {
				Some( _ ) if has_bytes => ( size + piece , Share::Files ) ,
				_ => ( size , share ) ,
			};
			let known = found.map( |session| self.one_of( session ) );
			let held = Held::within( share , known.as_ref().map( |known| known.part.clone() ) );
			let _ = one.set( known );
			( size + SEALED_ROOM , Some( held ) )
		};
		let ( parts , body , held ) = match api::take( request , BYTES , copies , limit ).await {
			Ok( taken ) => taken ,
			// The shell makes a new connection and sends the same again, however big it is.
			Err( _ ) if !is_known.load( Ordering::Relaxed ) => return ended() ,
			Err( response ) => return *response ,
		};
		if !is_known.load( Ordering::Relaxed ) {
			return ended();
		}
		let ( body , beside ) = if has_bytes {
			let Some( ( body , beside ) ) = split( body ) else { return ended() };
			( body , Some( beside ) )
		} else {
			( body , None )
		};
		let one = one.into_inner().flatten();
		let turn = match one.clone() {
			Some( one ) => Some( self.turn_of( one ).await ) ,
			None => None ,
		};
		let seat = Seat::of( turn );
		let outside = Outside {
			site ,
			beside ,
			origin: api::text_of( &parts.headers , &ORIGIN ) ,
			cookie: self.read_cookie( &parts.headers ) ,
			browser: api::text_of( &parts.headers , &USER_AGENT ).unwrap_or_default() ,
			wait ,
			take_try: Some( self.count_tries( visitor ) ) ,
			part: one.map( |one| one.part ) ,
			seat: seat.clone() ,
		};
		let server = Arc::clone( &self );
		match spawn_blocking( move || {
			let _held = held;
			let answer = server.connections.answer( &body , outside );
			seat.leave();
			answer
		} )
		.await
		{
			Ok( Answer::Sealed { body , set_cookie , held , piece } ) => {
				let mut response = if has_bytes {
					let length = u32::try_from( body.len() ).unwrap_or( u32::MAX ).to_be_bytes();
					let body = Bytes::from_owner( HeldBytes { bytes: body , held } );
					let piece = piece.map( Bytes::from_owner ).unwrap_or_default();
					bytes_of( Body::of( [ Bytes::copy_from_slice( &length ) , body , piece ] ) )
				} else {
					bytes_held( body , held )
				};
				self.give_cookie( &mut response , set_cookie.as_deref() );
				response
			}
			Ok( Answer::Ended ) => ended() ,
			Err( error ) => {
				log!( "[error] a sealed call ended without an answer: {error}" );
				api::failed( Failure::host_failed() )
			}
		}
	}
}

/// Takes the message and the piece after it apart.
fn split( mut body: Vec<u8> ) -> Option<( Vec<u8> , Vec<u8> )> {
	let ( length , rest ) = body.split_first_chunk::<LENGTH>()?;
	let length = usize::try_from( u32::from_be_bytes( *length ) ).ok()?;
	let message = rest.get( ..length )?.to_vec();
	// The piece moves to the front, so that it is not in memory twice.
	drop( body.drain( ..LENGTH + length ) );
	Some( ( message , body ) )
}

fn ended() -> Response {
	let mut response = api::failed( Failure::connection_ended() );
	*response.status_mut() = hyper::StatusCode::OK;
	response
}

fn bytes( body: Vec<u8> ) -> Response {
	bytes_held( body , None )
}

fn bytes_held( body: Vec<u8> , held: Option<Held> ) -> Response {
	bytes_of( api::body_of( body , held ) )
}

fn bytes_of( body: Body ) -> Response {
	let mut response = Response::new( body );
	response.headers_mut().insert( CONTENT_TYPE , HeaderValue::from_static( BYTES ) );
	response
}
