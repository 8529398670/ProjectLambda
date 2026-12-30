//! The webhooks of repos. One only says that there may be something new, so nothing in it is
//! used. The host then looks for itself. And the addresses where other services send something to
//! a lambda.

use std::sync::{ Arc , PoisonError , Weak };
use std::time::{ Duration , Instant };

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use http_body_util::{ BodyExt as _ , LengthLimitError , Limited };
use hyper::body::{ Bytes , Incoming };
use hyper::header::{ ALLOW , CONTENT_LENGTH , CONTENT_TYPE , RETRY_AFTER };
use hyper::http::HeaderValue;
use hyper::{ HeaderMap , Method , Request , StatusCode };
use jiff::Timestamp;
use tokio::sync::Semaphore;
use tokio::task::spawn_blocking;
use tokio::time::timeout;

use super::headers::INCOMING_PREFIX;
use super::{ FOR_ONE_HOOK , FOR_ONE_THAT_WAITS , Response , Server , plain , text };
use crate::encryption::{ HookCheck , Uuid };
use crate::hooks::incoming::Said;
use crate::json::{ Json , Object };
use crate::log;
use crate::releases::Engine;
use crate::room::{ Held , Part , Share };
use crate::wire::Failure;

const PREFIX: &str = "/_host/hooks/repo/";
/// Where GitHub puts the signature.
const SIGNATURE: &str = "x-hub-signature-256";
/// The most that GitHub sends, in bytes.
const LARGEST: usize = 25 * 1024 * 1024;
const LONGEST: Duration = Duration::from_secs( 20 );

/// The repo that an address is for.
pub( super ) fn repo_of( path: &str ) -> Option<&str> {
	path.strip_prefix( PREFIX )
}

/// Has a repo looked at, if whoever asks knows its secret.
pub( super ) async fn answer( engine: &Engine , repo: &str , request: Request<Incoming> ) -> Response {
	if *request.method() != Method::POST {
		return plain( StatusCode::METHOD_NOT_ALLOWED );
	}
	let signature = request.headers().get( SIGNATURE ).and_then( |value| value.to_str().ok() );
	let signature = signature.unwrap_or_default().to_owned();
	// The same answer at the same time for a repo that is not there, so that nobody finds out their names.
	let refused =
		|| text( StatusCode::FORBIDDEN , "There is no such webhook, or its secret is another one." );
	let secret = engine.hook_secret( repo );
	let mut check = HookCheck::new( secret.as_ref().map_or( "" , |secret| secret.reveal() ) );
	let mut body = request.into_body();
	let mut size = 0;
	let read = async {
		while let Some( frame ) = body.frame().await {
			let Ok( frame ) = frame else { return false };
			if let Some( part ) = frame.data_ref() {
				size += part.len();
				if size > LARGEST {
					return false;
				}
				check.add( part );
			}
		}
		true
	};
	if !timeout( LONGEST , read ).await.unwrap_or( false ) {
		return plain( StatusCode::BAD_REQUEST );
	}
	if !check.matches( &signature ) || secret.is_none() {
		return refused();
	}
	engine.hurry( repo );
	text( StatusCode::ACCEPTED , "The host looks at the repo now." )
}

/// The least time between two tries, for a service that comes when there is no room.
const AGAIN: Duration = Duration::from_secs( 30 );
/// How long a lambda has whose answer somebody waits for. Cloudflare waits longer than this.
const LONGEST_ANSWER: Duration = Duration::from_secs( 25 );
/// How many wrong addresses one visitor can try in a minute.
const WRONG_LIMIT: u32 = 30;

/// Headers that say something of the way to the host, or of somebody who is signed in, and nothing
/// of what was sent.
const LEFT_OUT: [ &str; 6 ] =
	[ "cookie" , "cdn-loop" , "true-client-ip" , "x-forwarded-for" , "x-forwarded-proto" , "x-real-ip" ];

pub( super ) fn is_incoming( path: &str ) -> bool {
	path.starts_with( INCOMING_PREFIX )
}

/// The headers that a lambda gets. One that is there more than once is joined.
fn headers_of( headers: &HeaderMap ) -> Object {
	let mut found = Object::new();
	for name in headers.keys() {
		let text = name.as_str();
		if LEFT_OUT.contains( &text ) || text.starts_with( "cf-" ) {
			continue;
		}
		let all = headers.get_all( name ).iter();
		let all: Vec<_> = all.map( |value| String::from_utf8_lossy( value.as_bytes() ) ).collect();
		found.insert( text.to_owned() , all.join( ", " ).into() );
	}
	found
}

/// Reads a body of a known largest size. There is none if it is larger, or does not come.
async fn read_body( body: Incoming , most: u64 ) -> Result<Vec<u8> , StatusCode> {
	let most = usize::try_from( most ).unwrap_or( usize::MAX );
	let read = Limited::new( body , most ).collect();
	match timeout( LONGEST , read ).await {
		Ok( Ok( body ) ) => Ok( body.to_bytes().to_vec() ) ,
		Ok( Err( error ) ) if error.is::<LengthLimitError>() => Err( StatusCode::PAYLOAD_TOO_LARGE ) ,
		_ => Err( StatusCode::BAD_REQUEST ) ,
	}
}

fn later( status: StatusCode , wait: Duration ) -> Response {
	let mut response = plain( status );
	response.headers_mut().insert( RETRY_AFTER , wait.as_secs().max( 1 ).into() );
	response
}

/// The answer when a lambda did not run, or gave nothing that can be passed on.
fn refused( error: &anyhow::Error ) -> Response {
	match error.downcast_ref::<Failure>() {
		Some( failure ) if matches!( failure.status , 429 | 503 | 507 ) => {
			let wait = failure.retry_after.map_or( AGAIN , Duration::from_secs );
			later( StatusCode::SERVICE_UNAVAILABLE , wait )
		}
		Some( _ ) => plain( StatusCode::INTERNAL_SERVER_ERROR ) ,
		// Such as a disk that did not work for a moment.
		None => later( StatusCode::SERVICE_UNAVAILABLE , AGAIN ) ,
	}
}

/// The most that one webhook takes of the memory for all of them, in bytes: one request of the largest
/// size.
const MOST_OF_ONE: usize = 40 * 1000 * 1000;

/// What one webhook has while requests of it are open.
pub( super ) struct OfHook {
	turns: Arc<Semaphore> ,
	part: Part ,
}

impl Server {
	/// The turns and the memory of one webhook.
	fn own_of( &self , id: Uuid , waits: bool ) -> Arc<OfHook> {
		let mut all = self.each_hook.lock().unwrap_or_else( PoisonError::into_inner );
		if let Some( own ) = all.get( &id ).and_then( Weak::upgrade ) {
			return own;
		}
		all.retain( |_ , one| one.strong_count() > 0 );
		let turns =
			Arc::new( Semaphore::new( if waits { FOR_ONE_THAT_WAITS } else { FOR_ONE_HOOK } ) );
		let own = Arc::new( OfHook { turns , part: self.hook_part.of_most( MOST_OF_ONE ) } );
		all.insert( id , Arc::downgrade( &own ) );
		own
	}

	/// Gives a lambda what another service sent. Nothing of the address is ever in a log.
	pub( super ) async fn take_hook(
		&self ,
		visitor: &str ,
		path: &str ,
		request: Request<Incoming> ,
	) -> Response {
		let Some( hooks ) = self.incoming.clone() else { return plain( StatusCode::NOT_FOUND ) };
		let allowed = [ Method::GET , Method::POST , Method::PUT , Method::PATCH , Method::DELETE ];
		if !allowed.contains( request.method() ) {
			let mut response = plain( StatusCode::METHOD_NOT_ALLOWED );
			let all = HeaderValue::from_static( "GET, POST, PUT, PATCH, DELETE" );
			response.headers_mut().insert( ALLOW , all );
			return response;
		}
		let Ok( Ok( turn ) ) = timeout( LONGEST , self.hook_turns.acquire() ).await else {
			return later( StatusCode::SERVICE_UNAVAILABLE , AGAIN );
		};
		let ( all , address ) = ( Arc::clone( &hooks ) , path[ INCOMING_PREFIX.len().. ].to_owned() );
		let known = match spawn_blocking( move || all.find( &address ) ).await {
			Ok( Ok( Some( known ) ) ) => known ,
			Ok( Ok( None ) ) => {
				return match self.limits.take(
					"hooks.wrong" ,
					visitor ,
					WRONG_LIMIT ,
					Instant::now() ,
				) {
					Some( wait ) => later( StatusCode::TOO_MANY_REQUESTS , wait ) ,
					None => plain( StatusCode::NOT_FOUND ) ,
				};
			}
			_ => return later( StatusCode::SERVICE_UNAVAILABLE , AGAIN ) ,
		};
		// Nobody has a turn while a body comes, which can be slow.
		drop( turn );
		let ( id , rate ) = ( known.id.to_string() , known.hook.per_minute );
		if let Some( wait ) = self.limits.take( "hooks" , &id , rate , Instant::now() ) {
			return later( StatusCode::TOO_MANY_REQUESTS , wait );
		}
		let own = self.own_of( known.id , known.hook.waits );
		let Ok( Ok( own_turn ) ) = timeout( LONGEST , Arc::clone( &own.turns ).acquire_owned() ).await
		else {
			return later( StatusCode::SERVICE_UNAVAILABLE , AGAIN );
		};
		let ( parts , body ) = request.into_parts();
		// As it came, as text for the lambda, and as what is saved.
		let mut held = Held::within( Share::Known , Some( own.part.clone() ) );
		let sent =
			parts.headers.get( CONTENT_LENGTH ).and_then( |size| size.to_str().ok()?.parse().ok() );
		let size = known.hook.size.min( sent.unwrap_or( u64::MAX ) );
		if !held.grow( usize::try_from( size * 4 ).unwrap_or( usize::MAX ) ) {
			return later( StatusCode::SERVICE_UNAVAILABLE , AGAIN );
		}
		let body = match read_body( body , known.hook.size ).await {
			Ok( body ) => body ,
			Err( status ) => return plain( status ) ,
		};
		let input = Json::object( [
			( "method" , parts.method.as_str().into() ) ,
			( "headers" , Json::Object( headers_of( &parts.headers ) ) ) ,
			( "query" , parts.uri.query().unwrap_or_default().into() ) ,
			( "body" , STANDARD.encode( body ).into() ) ,
		]);
		let turns = if known.hook.waits { &self.answer_turns } else { &self.hook_turns };
		let Ok( Ok( turn ) ) = timeout( LONGEST , Arc::clone( turns ).acquire_owned() ).await else {
			return later( StatusCode::SERVICE_UNAVAILABLE , AGAIN );
		};
		let done = spawn_blocking( move || {
			// It goes on when whoever sent it hangs up, and has its place until it is done.
			let _held = ( held , own , own_turn , turn );
			if known.hook.waits {
				let longest = Timestamp::now() + LONGEST_ANSWER;
				return hooks.ask( &known , &input , longest ).map( Some );
			}
			hooks.take( &known , &input ).map( |()| None )
		});
		match done.await {
			Ok( Ok( None ) ) => text( StatusCode::OK , "" ) ,
			Ok( Ok( Some( said ) ) ) => say( said ) ,
			Ok( Err( error ) ) => {
				if error.downcast_ref::<Failure>().is_none() {
					log!( "[error] a webhook: {error:#}" );
				}
				refused( &error )
			}
			Err( _ ) => plain( StatusCode::INTERNAL_SERVER_ERROR ) ,
		}
	}
}

/// Passes on what a lambda says.
fn say( said: Said ) -> Response {
	let ( status , kind ) = ( StatusCode::from_u16( said.status ) , HeaderValue::from_str( &said.kind ) );
	let ( Ok( status ) , Ok( kind ) ) = ( status , kind ) else {
		return plain( StatusCode::INTERNAL_SERVER_ERROR );
	};
	let mut response = Response::new( Bytes::from( said.body ).into() );
	*response.status_mut() = status;
	response.headers_mut().insert( CONTENT_TYPE , kind );
	response
}
