//! Gives an export to a browser, which can go on with it after a break. Its address has a secret
//! that only the owner was given, and the file opens only with its passphrase.

use std::fs::File;
use std::io;
use std::ops::Range;
use std::os::unix::fs::FileExt as _;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use hyper::header::{
	ACCEPT_RANGES , CONTENT_DISPOSITION , CONTENT_RANGE , CONTENT_TYPE , ETAG , HeaderMap , HeaderValue ,
};
use hyper::{ Method , StatusCode };
use tokio::sync::mpsc::{ Sender , channel };
use tokio::task::spawn_blocking;
use tokio::time::timeout;

use super::body::Body;
use super::contents::range_of;
use super::{ Response , plain };
use crate::export::Moving;
use crate::log;

pub use crate::export::PATH;

const AT_ONCE: u64 = 512 * 1024;
/// How long a browser can leave it without taking anything.
const LONGEST_REST: Duration = Duration::from_secs( 10 * 60 );

pub async fn answer(
	moving: &Arc<Moving> ,
	path: &str ,
	method: &Method ,
	headers: &HeaderMap ,
) -> Response {
	let ( moving , asked ) = ( Arc::clone( moving ) , path.to_owned() );
	let found = spawn_blocking( move || moving.find_export( &asked ) ).await;
	let ( file , size , name ) = match found.map_err( anyhow::Error::from ).flatten() {
		Ok( Some( found ) ) => found ,
		Ok( None ) => return plain( StatusCode::NOT_FOUND ) ,
		Err( error ) => {
			log!( "[error] an export: {error:#}" );
			return plain( StatusCode::INTERNAL_SERVER_ERROR );
		}
	};
	// What is at an address never changes.
	let id = path.strip_prefix( PATH ).and_then( |rest| rest.split( '/' ).next() ).unwrap_or_default();
	let tag = format!( "\"{id}\"" );
	let ( status , range ) = range_of( headers , &tag , size );
	let place = match status {
		StatusCode::PARTIAL_CONTENT => {
			Some( format!( "bytes {}-{}/{size}" , range.start , range.end - 1 ) )
		}
		StatusCode::RANGE_NOT_SATISFIABLE => Some( format!( "bytes */{size}" ) ) ,
		_ => None ,
	};
	let ( sender , pieces ) = channel( 1 );
	let left = range.end - range.start;
	let body =
		if *method == Method::HEAD { Body::default() } else { Body::Stream { pieces , left } };
	if left > 0 && *method != Method::HEAD {
		tokio::spawn( read( Arc::new( file ) , range , sender ) );
	}
	let mut response = Response::new( body );
	*response.status_mut() = status;
	let headers = response.headers_mut();
	let mut set = |name , value: String| {
		headers.insert( name , HeaderValue::try_from( value ).expect( "every value is plain text" ) );
	};
	set( ACCEPT_RANGES , "bytes".to_owned() );
	set( CONTENT_TYPE , "application/octet-stream".to_owned() );
	set( CONTENT_DISPOSITION , format!( "attachment; filename=\"{name}\"" ) );
	set( ETAG , tag );
	if let Some( place ) = place {
		set( CONTENT_RANGE , place );
	}
	response
}

async fn read( file: Arc<File> , range: Range<u64> , sender: Sender<io::Result<Bytes>> ) {
	let mut at = range.start;
	while at < range.end {
		let Ok( Ok( place ) ) = timeout( LONGEST_REST , sender.reserve() ).await else { return };
		let ( from , size ) = ( Arc::clone( &file ) , AT_ONCE.min( range.end - at ) );
		let part = spawn_blocking( move || {
			let mut part = vec![ 0; usize::try_from( size ).unwrap_or_default() ];
			from.read_exact_at( &mut part , at ).map( |()| Bytes::from( part ) )
		} );
		let Ok( Ok( part ) ) = part.await else { return };
		place.send( Ok( part ) );
		at += size;
	}
}
