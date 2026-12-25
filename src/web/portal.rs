//! The addresses of the portal's contract, which are beside those of the host.

use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use hyper::body::Incoming;
use hyper::header::{ CONTENT_TYPE , HeaderValue , LOCATION };
use hyper::{ Method , Request , StatusCode };
use tokio::task::spawn_blocking;

use super::api::{ JSON , bearer };
use super::{ Response , plain , set_retry };
use crate::log;
use crate::portal::{ Asked , Portal , refused };
use crate::wire::Failure;

/// Where a link of the portal leads.
pub const SIGN_IN: &str = "/login/";

pub( super ) fn is_for_it( path: &str ) -> bool {
	path.starts_with( "/api/" ) || path == SIGN_IN
}

pub( super ) async fn answer(
	portal: &Arc<Portal> ,
	wait: Option<Duration> ,
	request: Request<Incoming> ,
) -> Response {
	let path = request.uri().path().to_owned();
	if path == SIGN_IN {
		// A browser takes along what is after the #.
		let mut response = plain( StatusCode::SEE_OTHER );
		response.headers_mut().insert( LOCATION , HeaderValue::from_static( "/_host/sign-in" ) );
		return response;
	}
	if let Some( wait ) = wait {
		let ( status , body ) =
			refused( 429 , "rate_limited" , "There are too many requests. Try again in a minute." );
		let mut response = send( status , &body.to_string() );
		set_retry( response.headers_mut() , &Failure::too_many_requests( wait ) );
		return response;
	}
	let query = request.uri().query().unwrap_or_default().to_owned();
	let is_post = match *request.method() {
		Method::GET | Method::HEAD => false ,
		Method::POST => true ,
		_ => {
			let ( status , body ) = refused( 404 , "not_found" , "There is nothing here." );
			return send( status , &body.to_string() );
		}
	};
	let ( key , portal ) = ( bearer( request.headers() ) , Arc::clone( portal ) );
	let answered = spawn_blocking( move || {
		portal.answer( Asked { is_post , path: &path , query: &query , key: key.as_deref() } )
	} )
	.await;
	match answered.map_err( anyhow::Error::from ).flatten() {
		Ok( ( status , body ) ) => send( status , &body.to_string() ) ,
		Err( error ) => {
			log!( "[error] the portal: {error:#}" );
			plain( StatusCode::INTERNAL_SERVER_ERROR )
		}
	}
}

fn send( status: u16 , body: &str ) -> Response {
	let mut response = Response::new( Bytes::copy_from_slice( body.as_bytes() ).into() );
	*response.status_mut() = StatusCode::from_u16( status ).expect( "it is one of a few" );
	response.headers_mut().insert( CONTENT_TYPE , HeaderValue::from_static( JSON ) );
	response
}
