//! The addresses of the sealed connection. What is inside it is decided in
//! `connection`.

use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use http_body_util::Full;
use hyper::Request;
use hyper::body::Incoming;
use hyper::header::{ CONTENT_TYPE , HeaderValue , ORIGIN , USER_AGENT };
use tokio::task::spawn_blocking;

use super::{ Response , Server , api };
use crate::connection::{ Answer , Outside };
use crate::encryption::Uuid;
use crate::log;
use crate::wire::{ Envelope , Failure };

pub const KEY_PATH: &str = "/_host/key";
pub const CONNECT_PATH: &str = "/_host/connect";
pub const SEALED_PATH: &str = "/_host/sealed";

const BYTES: &str = "application/octet-stream";

/// More than what opens a connection needs.
const CONNECT_LIMIT: u64 = 4096;

/// How much more than the biggest request is still read: what sealing adds, and room
/// to say in a sealed answer that a request is too big. The shell knows the size and
/// does not send one.
const SEALED_ROOM: u64 = 64 * 1024;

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
		let ( parts , body ) = match api::take( request , BYTES , CONNECT_LIMIT ).await {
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
		address: String ,
		request: Request<Incoming> ,
	) -> Response {
		let limit = self.settings.call_size + SEALED_ROOM;
		let ( parts , body ) = match api::take( request , BYTES , limit ).await {
			Ok( taken ) => taken ,
			Err( response ) => return *response ,
		};
		let outside = Outside {
			address ,
			origin: api::text_of( &parts.headers , &ORIGIN ) ,
			cookie: self.read_cookie( &parts.headers ) ,
			browser: api::text_of( &parts.headers , &USER_AGENT ).unwrap_or_default() ,
			wait ,
			take_try: Some( self.count_tries( visitor ) ) ,
		};
		let server = Arc::clone( &self );
		match spawn_blocking( move || server.connections.answer( &body , outside ) ).await {
			Ok( Answer::Sealed { body , set_cookie } ) => {
				let mut response = bytes( body );
				self.give_cookie( &mut response , set_cookie.as_deref() );
				response
			}
			Ok( Answer::Ended ) => {
				let envelope = Envelope::failed( Uuid::random() , Failure::connection_ended() );
				let mut response = api::send( &envelope );
				*response.status_mut() = hyper::StatusCode::OK;
				response
			}
			Err( error ) => {
				log!( "[error] a sealed call ended without an answer: {error}" );
				api::failed( Failure::host_failed() )
			}
		}
	}
}

fn bytes( body: Vec<u8> ) -> Response {
	let mut response = Response::new( Full::new( Bytes::from( body ) ) );
	response.headers_mut().insert( CONTENT_TYPE , HeaderValue::from_static( BYTES ) );
	response
}
