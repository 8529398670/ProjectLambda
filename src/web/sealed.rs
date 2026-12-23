//! The addresses of the sealed connection. What is inside it is decided in
//! `connection`.

use std::sync::atomic::{ AtomicBool , Ordering };
use std::sync::{ Arc , OnceLock };
use std::time::Duration;

use hyper::Request;
use hyper::body::Incoming;
use hyper::header::{ CONTENT_TYPE , HeaderValue , ORIGIN , USER_AGENT };
use tokio::task::spawn_blocking;

use super::{ Response , Server , api };
use crate::connection::{ Answer , Outside };
use crate::log;
use crate::room::{ Held , Seat , Share };
use crate::wire::{ Failure , Site };

pub const KEY_PATH: &str = "/_host/key";
pub const CONNECT_PATH: &str = "/_host/connect";
pub const SEALED_PATH: &str = "/_host/sealed";

const BYTES: &str = "application/octet-stream";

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
		let ( parts , body , _held ) = match api::take( request , BYTES , limit ).await {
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
		let limit = async |start: &[ u8 ]| {
			let start = start.to_vec();
			let found =
				spawn_blocking( move || server.connections.size_for( &start , &cookie , &at ) );
			let found = found.await.ok().flatten();
			is_known.store( found.is_some() , Ordering::Relaxed );
			let ( size , share , found ) = found.unwrap_or( ( 0 , Share::Strangers , None ) );
			let known = found.map( |session| self.one_of( session ) );
			let held = Held::within( share , known.as_ref().map( |known| known.part.clone() ) );
			let _ = one.set( known );
			( size + SEALED_ROOM , Some( held ) )
		};
		let ( parts , body , held ) = match api::take( request , BYTES , limit ).await {
			Ok( taken ) => taken ,
			// The shell makes a new connection and sends the same again, however big it is.
			Err( _ ) if !is_known.load( Ordering::Relaxed ) => return ended() ,
			Err( response ) => return *response ,
		};
		if !is_known.load( Ordering::Relaxed ) {
			return ended();
		}
		let one = one.into_inner().flatten();
		let turn = match one.clone() {
			Some( one ) => Some( self.turn_of( one ).await ) ,
			None => None ,
		};
		let seat = Seat::of( turn );
		let outside = Outside {
			site ,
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
			Ok( Answer::Sealed { body , set_cookie , held } ) => {
				let mut response = bytes_held( body , held );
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

fn ended() -> Response {
	let mut response = api::failed( Failure::connection_ended() );
	*response.status_mut() = hyper::StatusCode::OK;
	response
}

fn bytes( body: Vec<u8> ) -> Response {
	bytes_held( body , None )
}

fn bytes_held( body: Vec<u8> , held: Option<Held> ) -> Response {
	let mut response = Response::new( api::body_of( body , held ) );
	response.headers_mut().insert( CONTENT_TYPE , HeaderValue::from_static( BYTES ) );
	response
}
