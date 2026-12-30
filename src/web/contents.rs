//! The contents of files for lambdas and API keys. These get them open, whole or a part of them,
//! and send those of a new file as they are. Neither is ever whole in memory.

use std::io;
use std::ops::Range;
use std::sync::Arc;
use std::time::{ Duration , Instant };

use anyhow::Result;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use bytes::Bytes;
use http_body_util::BodyExt as _;
use hyper::body::{ Body as _ , Incoming };
use hyper::header::{
	ACCEPT_RANGES , CONNECTION , CONTENT_DISPOSITION , CONTENT_RANGE , CONTENT_TYPE , ETAG , HeaderMap ,
	HeaderName , HeaderValue , IF_RANGE , RANGE ,
};
use hyper::{ Method , StatusCode };
use tokio::sync::mpsc::{ Sender , channel };
use tokio::task::spawn_blocking;
use tokio::time::{ sleep , timeout };

use super::body::Body;
use super::{ Response , api };
use crate::attached::{ FileReader , FileWriter };
use crate::json::Json;
use crate::log;
use crate::room::{ Asker , Held , HeldBytes , Share };
use crate::wire::{ Beside , Envelope , Failure };

/// Where the contents of a new file go.
pub const PATH: &str = "/_host/file";
/// What is known of a file: JSON in Base64url, because a name can have any letters.
const ABOUT: HeaderName = HeaderName::from_static( "host-file" );

/// How long a lambda can leave either way without doing anything.
pub( super ) const LONGEST_REST: Duration = Duration::from_secs( 10 * 60 );
/// How long it waits for memory that others have.
const LONGEST_WAIT: Duration = Duration::from_secs( 60 );

/// How much of what arrives is collected before it goes to a thread that can write.
const AT_ONCE: usize = 512 * 1024;
/// How much of a file that is refused is still read, so that the lambda gets the answer.
const DRAIN_LIMIT: u64 = 100 * 1000 * 1000;

/// What a request for a file asks for, as a verb and its input.
pub fn asked(
	method: &Method ,
	path: &str ,
	query: Option<&str> ,
	headers: &HeaderMap ,
) -> Option<Result<Json , Failure>> {
	let in_query = |name: &str| {
		let mut parts = query.into_iter().flat_map( |query| query.split( '&' ) );
		parts.find_map( |part| part.strip_prefix( name )?.strip_prefix( '=' ) )
	};
	// An API key can have several accounts.
	let account = in_query( "account" ).map( |account| ( "account" , account.into() ) );
	let request = |verb: &str , input: Json| {
		let parts = [ ( "verb" , verb.into() ) , ( "input" , input ) ];
		Json::object( parts.into_iter().chain( account.clone() ) )
	};
	if let Some( id ) = path.strip_prefix( PATH ).and_then( |rest| rest.strip_prefix( '/' ) ) {
		if *method != Method::GET {
			return None;
		}
		let copy = in_query( "size" ).map( |copy| ( "copy" , copy.into() ) );
		let input = Json::object( [ ( "file" , id.into() ) ].into_iter().chain( copy ) );
		return Some( Ok( request( "files.read" , input ) ) );
	}
	if path != PATH || *method != Method::POST {
		return None;
	}
	let about = headers.get( ABOUT ).and_then( |value| URL_SAFE_NO_PAD.decode( value.as_bytes() ).ok() );
	let about = about.and_then( |raw| Json::parse( &raw ).ok() );
	Some( match about {
		Some( input @ Json::Object( _ ) ) => Ok( request( "files.start" , input ) ) ,
		_ => {
			let message = "The header Host-File must have a JSON object in Base64url.";
			Err( Failure::bad_request( message ) )
		}
	})
}

/// Sends what the reader in an answer opens. Its memory counts for `asker`, or for the account.
pub fn send( mut envelope: Envelope , headers: &HeaderMap , asker: Option<Asker> ) -> Response {
	let Some( Beside::Reader( reader ) ) = envelope.beside.take() else {
		return api::send( envelope );
	};
	let about = envelope.outcome.as_ref().map( Json::to_string ).unwrap_or_default();
	let id = match &envelope.outcome {
		Ok( Json::Object( about ) ) => about.get( "id" ) ,
		_ => None ,
	};
	let id = if let Some( Json::Text( id ) ) = id { id } else { "" };
	// What is in a file never changes, so its ID says it all.
	let tag = format!( "\"{id}\"" );
	let size = reader.size();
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
	let asker = asker.unwrap_or_else( || reader.asker() );
	if left > 0 {
		tokio::spawn( read( Arc::from( reader ) , range , sender , asker ) );
	}
	let mut response = Response::new( Body::Stream { pieces , left } );
	*response.status_mut() = status;
	let headers = response.headers_mut();
	let mut set = |name , value: String| {
		headers.insert( name , HeaderValue::try_from( value ).expect( "every value is plain text" ) );
	};
	set( ABOUT , URL_SAFE_NO_PAD.encode( about ) );
	set( ACCEPT_RANGES , "bytes".to_owned() );
	set( CONTENT_TYPE , "application/octet-stream".to_owned() );
	set( CONTENT_DISPOSITION , "attachment".to_owned() );
	set( ETAG , tag );
	if let Some( place ) = place {
		set( CONTENT_RANGE , place );
	}
	response
}

#[ derive( Debug , PartialEq , Eq ) ]
enum Wanted {
	All ,
	Part( Range<u64> ) ,
	/// None of what was asked for is in the file.
	Nothing ,
}

/// Which part of a file a request wants, and the status for that.
pub fn range_of( headers: &HeaderMap , tag: &str , size: u64 ) -> ( StatusCode , Range<u64> ) {
	let is_same = headers.get( IF_RANGE ).is_none_or( |wanted| wanted.as_bytes() == tag.as_bytes() );
	let wanted = headers.get( RANGE ).filter( |_| is_same ).and_then( |range| range.to_str().ok() );
	match wanted.map_or( Wanted::All , |range| read_range( range , size ) ) {
		Wanted::All => ( StatusCode::OK , 0..size ) ,
		Wanted::Part( range ) => ( StatusCode::PARTIAL_CONTENT , range ) ,
		Wanted::Nothing => ( StatusCode::RANGE_NOT_SATISFIABLE , 0..0 ) ,
	}
}

/// Reads one range. Of several, or of anything else, the whole file is a right answer too.
fn read_range( text: &str , size: u64 ) -> Wanted {
	let Some( ( first , last ) ) = text.strip_prefix( "bytes=" ).and_then( |rest| rest.split_once( '-' ) )
	else {
		return Wanted::All;
	};
	let number = |text: &str| {
		let is_number = !text.is_empty() && text.bytes().all( |byte| byte.is_ascii_digit() );
		// One with too many digits is past every end.
		is_number.then( || text.parse().unwrap_or( u64::MAX ) )
	};
	let range = match ( number( first.trim() ) , number( last.trim() ) ) {
		( Some( first ) , Some( last ) ) if first <= last => first..last.saturating_add( 1 ).min( size ) ,
		( Some( first ) , None ) if last.trim().is_empty() => first..size ,
		( None , Some( last ) ) if first.trim().is_empty() => size.saturating_sub( last )..size ,
		_ => return Wanted::All ,
	};
	if range.start < range.end { Wanted::Part( range ) } else { Wanted::Nothing }
}

/// Takes memory for files, and waits a while if others have it, or if this one has too much already.
async fn room_for( bytes: u64 , asker: Asker ) -> Option<Held> {
	let bytes = usize::try_from( bytes ).ok()?;
	let ends = Instant::now() + LONGEST_WAIT;
	loop {
		let mut held = Held::of_one( Share::Files , None , asker );
		if held.grow( bytes ) {
			return Some( held );
		}
		if Instant::now() >= ends {
			return None;
		}
		sleep( Duration::from_millis( 20 ) ).await;
	}
}

/// Opens one piece after the other, as fast as the lambda takes them.
async fn read(
	reader: Arc<FileReader> ,
	range: Range<u64> ,
	sender: Sender<io::Result<Bytes>> ,
	asker: Asker ,
) {
	let size = reader.piece();
	for number in range.start / size..range.end.div_ceil( size ) {
		// The next piece is read only when there is a place for it.
		let Ok( Ok( place ) ) = timeout( LONGEST_REST , sender.reserve() ).await else { return };
		let start = number * size;
		// Sealed and open at the same time.
		let Some( mut held ) = room_for( 2 * size.min( reader.size() - start ) , asker ).await else {
			return;
		};
		let from = Arc::clone( &reader );
		let bytes = match spawn_blocking( move || from.read( number ) ).await {
			Ok( Ok( bytes ) ) => bytes ,
			Ok( Err( error ) ) => {
				if error.downcast_ref::<Failure>().is_none() {
					log!( "[error] a file for a lambda: {error:#}" );
				}
				return;
			}
			Err( error ) => return log!( "[error] a file for a lambda: {error}" ) ,
		};
		held.shrink( bytes.len() );
		let at = |place: u64| usize::try_from( place.saturating_sub( start ) ).unwrap_or( usize::MAX );
		let part = at( range.start )..at( range.end ).min( bytes.len() );
		let bytes = Bytes::from_owner( HeldBytes { bytes , held: Some( held ) } );
		place.send( Ok( bytes.slice( part ) ) );
	}
}

/// Takes the contents of a new file, if the answer has something that wants them.
pub async fn take( mut envelope: Envelope , mut body: Incoming , asker: Option<Asker> ) -> Response {
	let request_id = envelope.request_id;
	let Some( Beside::Writer( writer ) ) = envelope.beside.take() else {
		return refuse( api::send( envelope ) , &mut body ).await;
	};
	let asker = asker.unwrap_or_else( || writer.asker() );
	// It goes on to its end even if nobody waits for the answer, so that a file that is cut
	// off is removed.
	let work = tokio::spawn( async move {
		let written = write( writer , &mut body , asker ).await;
		( written , body )
	});
	let ( outcome , mut body ) = match work.await {
		Ok( ( Ok( done ) , body ) ) => ( Ok( done ) , body ) ,
		Ok( ( Err( error ) , body ) ) => {
			let failure = error.downcast().unwrap_or_else( |error| {
				log!( "[error] {request_id} {error:#}" );
				Failure::host_failed()
			});
			( Err( failure ) , body )
		}
		Err( error ) => {
			log!( "[error] {request_id} {error}" );
			return api::failed( Failure::host_failed() );
		}
	};
	let is_good = outcome.is_ok();
	let envelope = Envelope {
		request_id ,
		outcome ,
		set_cookie: None ,
		held: None ,
		beside: None ,
		is_job: false ,
	};
	let response = api::send( envelope );
	if is_good { response } else { refuse( response , &mut body ).await }
}

async fn write( mut writer: Box<FileWriter> , body: &mut Incoming , asker: Asker ) -> Result<Json> {
	// One piece open and the same one sealed.
	let room = room_for( 2 * writer.piece() + 2 * AT_ONCE as u64 , asker ).await;
	let Some( _held ) = room else {
		return spawn_blocking( move || {
			drop( writer );
			Err( Failure::no_room().into() )
		})
		.await?;
	};
	let mut waiting = Vec::new();
	loop {
		let frame = timeout( LONGEST_REST , body.frame() ).await;
		let is_end = matches!( frame , Ok( None ) );
		match frame {
			Ok( None ) => {}
			Ok( Some( Ok( frame ) ) ) => {
				waiting.extend_from_slice( &frame.into_data().unwrap_or_default() );
				if waiting.len() < AT_ONCE {
					continue;
				}
			}
			_ => {
				spawn_blocking( move || drop( writer ) ).await?;
				return Err( Failure::bad_request( "The file did not arrive whole." ).into() );
			}
		}
		let bytes = std::mem::take( &mut waiting );
		// Whatever fails in there drops the writer there too, which waits for the disk.
		let written = move || writer.push( &bytes ).map( |()| writer );
		writer = spawn_blocking( written ).await??;
		if is_end {
			return spawn_blocking( move || writer.finish() ).await?;
		}
	}
}

/// Reads on for a while, so that a lambda that still sends gets the answer.
async fn refuse( mut response: Response , body: &mut Incoming ) -> Response {
	let read = async {
		let mut size = 0;
		while size < DRAIN_LIMIT
			&& let Some( Ok( frame ) ) = body.frame().await
		{
			size += frame.data_ref().map_or( 0 , |data| data.len() as u64 );
		}
	};
	drop( timeout( LONGEST_WAIT , read ).await );
	if !body.is_end_stream() {
		response.headers_mut().insert( CONNECTION , HeaderValue::from_static( "close" ) );
	}
	response
}

/// Whether a path is one of files.
pub fn is_file( path: &str ) -> bool {
	path == PATH || path.strip_prefix( PATH ).is_some_and( |rest| rest.starts_with( '/' ) )
}

#[ cfg( test ) ]
mod tests {
	use super::*;

	#[ test ]
	fn ranges() {
		for ( text , wanted ) in [
			( "bytes=0-0" , Wanted::Part( 0..1 ) ) ,
			( "bytes=2-5" , Wanted::Part( 2..6 ) ) ,
			( "bytes=2-" , Wanted::Part( 2..10 ) ) ,
			( "bytes=-3" , Wanted::Part( 7..10 ) ) ,
			( "bytes=-30" , Wanted::Part( 0..10 ) ) ,
			( "bytes=9-99999999999999999999999" , Wanted::Part( 9..10 ) ) ,
			( "bytes=10-" , Wanted::Nothing ) ,
			( "bytes=10-12" , Wanted::Nothing ) ,
			( "bytes=-0" , Wanted::Nothing ) ,
			( "bytes=5-2" , Wanted::All ) ,
			( "bytes=-" , Wanted::All ) ,
			( "bytes=1-2,4-5" , Wanted::All ) ,
			( "bytes=a-b" , Wanted::All ) ,
			( "bytes=+1-2" , Wanted::All ) ,
			( "lines=1-2" , Wanted::All ) ,
			( "" , Wanted::All ) ,
		] {
			assert_eq!( read_range( text , 10 ) , wanted , "{text}" );
		}
		assert_eq!( read_range( "bytes=0-" , 0 ) , Wanted::Nothing );
	}
}
