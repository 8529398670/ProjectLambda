//! The requests that a lambda starts. Each is a task on a thread of its own, so it goes on while
//! the lambda calculates.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{ Context as _ , Result , anyhow , bail };
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use bytes::Bytes;
use http_body_util::{ BodyExt as _ , Full , Limited };
use hyper::body::Incoming;
use hyper::header::{
	AUTHORIZATION , CONTENT_LENGTH , CONTENT_TYPE , COOKIE , HeaderMap , HeaderName , HeaderValue ,
	LOCATION , RANGE , USER_AGENT ,
};
use hyper::{ Method , Request , Response , StatusCode };
use serde::Deserialize;
use serde_json::value::RawValue;
use serde_json::{ Map , Value , json };
use tokio::sync::{ Semaphore , SemaphorePermit };
use url::Url;

use crate::answers::{ Answers , Ended , Held , Signals };
use crate::input::Call;
use crate::net::{ NOT_ALLOWED , Net , is_events , refusal };

/// How many requests are on their way at the same time, and how many more can be because the
/// lambda waits for one of them. The runner lets 64 through each of the two doors.
const AT_ONCE: usize = 32;

/// How often a request is sent on to another address.
const MOST_MOVES: usize = 10;

/// The largest part that the lambda gets of something that is long.
const LARGEST_PART: usize = 64 * 1024;

/// The longest that a lambda can sleep at once.
const LONGEST_SLEEP: u64 = 7 * 24 * 60 * 60 * 1000;

pub struct Requests {
	pub answers: Arc<Answers> ,
	net: Net ,
	room: Semaphore ,
}

/// One that the lambda has just started.
pub struct Started {
	id: u32 ,
	signals: Arc<Signals> ,
	call: Arc<Call> ,
	sent: Held ,
}

/// Why there is no answer, as the host would say it.
struct Failure {
	status: u16 ,
	code: &'static str ,
	message: String ,
}

impl Failure {
	fn bad( message: impl Into<String> ) -> Self {
		Self { status: 400 , code: "bad_request" , message: message.into() }
	}

	fn envelope( &self ) -> Bytes {
		let error = json!( { "code": self.code , "message": self.message } );
		json!( { "status": self.status , "error": error } ).to_string().into()
	}
}

impl Started {
	/// Notes a request, which the thread of the requests then does.
	pub fn new( answers: &Answers , call: Arc<Call> , sent: Held ) -> Result<Self , Ended> {
		let ( id , signals ) = answers.open()?;
		Ok( Self { id , signals , call , sent } )
	}

	pub fn id( &self ) -> u32 {
		self.id
	}
}

impl Requests {
	pub fn new( answers: Arc<Answers> , net: Net ) -> Self {
		Self { answers , net , room: Semaphore::new( AT_ONCE ) }
	}

	/// Does one request, until its answer is read or nobody wants it.
	pub async fn run( self: Arc<Self> , started: Started ) {
		let Started { id , signals , call , sent } = started;
		let work = async {
			if let Err( failure ) = self.answer( id , &signals , &call , sent ).await {
				self.answers.add( id , failure.envelope() );
			}
		};
		tokio::select! {
			() = work => {}
			() = signals.stopped.notified() => {}
		}
		self.answers.finish( id );
	}

	async fn answer(
		&self ,
		id: u32 ,
		signals: &Signals ,
		call: &Call ,
		sent: Held ,
	) -> Result<() , Failure> {
		let end = sent.bytes.iter().position( |byte| *byte == b'\n' ).unwrap_or( sent.bytes.len() );
		let line: BTreeMap<String , Box<RawValue>> = serde_json::from_slice( &sent.bytes[ ..end ] )
			.map_err( |error| {
				Failure::bad( format!( "The request is not a line of JSON: {error}." ) )
			})?;
		let beside = sent.bytes.slice( ( end + 1 ).min( sent.bytes.len() ).. );
		let verb: String = line
			.get( "verb" )
			.and_then( |verb| serde_json::from_str( verb.get() ).ok() )
			.ok_or_else( || Failure::bad( "The request has no verb." ) )?;
		let input = || line.get( "input" ).map_or( "{}" , |input| input.get() );
		if verb == "sleep" {
			let Sleep { ms } = read( input() )?;
			tokio::time::sleep( Duration::from_millis( ms.min( LONGEST_SLEEP ) ) ).await;
			self.answers.add( id , Bytes::from_static( b"{\"status\":200,\"result\":{}}" ) );
			return Ok( () );
		}
		let room = self.enter( signals ).await;
		if verb == "fetch" {
			return self.fetch( id , signals , read( input() )? , beside ).await;
		}
		let lost = |_| Failure {
			status: 500 ,
			code: "host_unreachable" ,
			message: "The host did not answer.".to_owned() ,
		};
		let ( request , is_long ) = match verb.as_str() {
			"files.read" => ( read_file( call , &read( input() )? ) , true ) ,
			"files.write" => ( write_file( call , input() , beside ) , false ) ,
			_ => ( post( call , line ) , false ) ,
		};
		let request = request.map_err( |error| Failure::bad( format!( "{error:#}." ) ) )?;
		let response = self.net.host( &call.address , request ).await.map_err( lost )?;
		if is_long && response.status().is_success() {
			let about = about_file( &response );
			self.answers.add( id , about );
			return self.pass_on( id , signals , response ).await.map_err( lost );
		}
		if is_events( &response ) {
			// It can stay for days, so it takes the place of none that ends.
			drop( room );
			self.answers.add( id , Bytes::from_static( b"{\"status\":200,\"result\":{}}" ) );
			return self.pass_on( id , signals , response ).await.map_err( lost );
		}
		let whole =
			Limited::new( response.into_body() , self.answers.memory.room() ).collect().await;
		match whole {
			Ok( whole ) => drop( self.answers.add( id , whole.to_bytes() ) ) ,
			Err( error ) if error.is::<http_body_util::LengthLimitError>() => {
				self.answers.end( Ended::OutOfMemory );
			}
			Err( _ ) => return Err( lost( anyhow!( "it was cut short" ) ) ) ,
		}
		Ok( () )
	}

	/// Waits for a place among those that are on their way. One that the lambda waits for needs
	/// none, because the others can be waiting for the lambda.
	async fn enter( &self , signals: &Signals ) -> Option<SemaphorePermit<'_>> {
		tokio::select! {
			biased;
			room = self.room.acquire() => room.ok() ,
			() = signals.wanted.notified() => None ,
		}
	}

	/// Gives the lambda what comes, part by part, and the next one only when it has read the last.
	async fn pass_on(
		&self ,
		id: u32 ,
		signals: &Signals ,
		response: Response<Incoming> ,
	) -> Result<()> {
		let mut body = response.into_body();
		while let Some( frame ) = body.frame().await {
			let Ok( mut bytes ) = frame?.into_data() else { continue };
			while !bytes.is_empty() {
				while !self.answers.is_read( id ) {
					signals.read.notified().await;
				}
				let part = bytes.split_to( bytes.len().min( LARGEST_PART ) );
				if !self.answers.add( id , part ) {
					return Ok( () );
				}
			}
		}
		Ok( () )
	}

	/// Asks another site, and follows it to other addresses as a browser does.
	async fn fetch(
		&self ,
		id: u32 ,
		signals: &Signals ,
		asked: Fetch ,
		mut body: Bytes ,
	) -> Result<() , Failure> {
		let Fetch { url , method , headers , redirect } = asked;
		let bad = |what: &str| Failure::bad( format!( "{what}." ) );
		let mut url = Url::parse( &url ).map_err( |_| bad( "The url is not a whole address" ) )?;
		let mut method: Method = method
			.unwrap_or_else( || "GET".to_owned() )
			.to_ascii_uppercase()
			.parse()
			.map_err( |_| bad( "The method is none" ) )?;
		let mut headers = headers_of( headers ).map_err( |error| bad( &format!( "{error:#}" ) ) )?;
		let mut moves = 0;
		let response = loop {
			if !matches!( url.scheme() , "http" | "https" ) {
				return Err( bad( "The url has to begin with https:// or http://" ) );
			}
			let response = self.ask( &url , &method , &headers , &body ).await?;
			let to = response.headers().get( LOCATION ).and_then( |to| to.to_str().ok() );
			let status = response.status();
			let follows = matches!( status.as_u16() , 301 | 302 | 303 | 307 | 308 );
			let Some( to ) = to.filter( |_| follows && redirect != Redirect::Manual ) else {
				break response;
			};
			moves += 1;
			if moves > MOST_MOVES {
				return Err( failed( "it leads from one address to the next without an end" ) );
			}
			let next =
				url.join( to ).map_err( |_| failed( "it leads to something that is no address" ) )?;
			if next.origin() != url.origin() {
				// They are for the first site only.
				for name in [ AUTHORIZATION , COOKIE ] {
					headers.remove( name );
				}
			}
			let is_form = matches!( status , StatusCode::MOVED_PERMANENTLY | StatusCode::FOUND )
				&& method == Method::POST;
			if is_form || ( status == StatusCode::SEE_OTHER && method != Method::HEAD ) {
				( method , body ) = ( Method::GET , Bytes::new() );
				headers.remove( CONTENT_TYPE );
			}
			url = next;
		};
		let mut named: Map<String , Value> = Map::new();
		for ( name , value ) in response.headers() {
			let value = String::from_utf8_lossy( value.as_bytes() );
			match named.get_mut( name.as_str() ) {
				Some( Value::String( all ) ) => {
					all.push_str( ", " );
					all.push_str( &value );
				}
				_ => drop( named.insert( name.as_str().to_owned() , value.into() ) ) ,
			}
		}
		let result = json!( { "status": response.status().as_u16() , "url": url.as_str() , "headers": named } );
		self.answers.add( id , json!( { "status": 200 , "result": result } ).to_string().into() );
		if self.pass_on( id , signals , response ).await.is_err() {
			// The lambda has the beginning, so an error can only come as the last part.
			return Err( failed( "its answer was cut short" ) );
		}
		Ok( () )
	}

	async fn ask(
		&self ,
		url: &Url ,
		method: &Method ,
		headers: &HeaderMap ,
		body: &Bytes ,
	) -> Result<Response<Incoming> , Failure> {
		let path = match url.query() {
			Some( query ) => format!( "{}?{query}" , url.path() ) ,
			None => url.path().to_owned() ,
		};
		let request = Request::builder().method( method ).uri( path ).body( Full::new( body.clone() ) );
		let mut request = request.map_err( |_| Failure::bad( "The url cannot be asked for." ) )?;
		*request.headers_mut() = headers.clone();
		let refused = |text: &str| Failure {
			status: 403 ,
			code: NOT_ALLOWED ,
			message: text.trim_start_matches( NOT_ALLOWED ).trim_start_matches( ": " ).to_owned() ,
		};
		match self.net.site( url , request ).await {
			Ok( response ) => match refusal( &response ) {
				Some( text ) if text.starts_with( NOT_ALLOWED ) => Err( refused( &text ) ) ,
				_ => Ok( response ) ,
			} ,
			Err( error ) => {
				let text = format!( "{error:#}" );
				Err( if text.starts_with( NOT_ALLOWED ) { refused( &text ) } else { failed( &text ) } )
			}
		}
	}
}

fn failed( why: &str ) -> Failure {
	Failure {
		status: 502 ,
		code: "site_failed" ,
		message: format!( "The site did not answer: {why}." ) ,
	}
}

fn read<'a , T: Deserialize<'a>>( input: &'a str ) -> Result<T , Failure> {
	serde_json::from_str( input )
		.map_err( |error| Failure::bad( format!( "The input is wrong: {error}." ) ) )
}

#[ derive( Deserialize ) ]
struct Sleep {
	ms: u64 ,
}

#[ derive( Deserialize ) ]
struct Fetch {
	url: String ,
	method: Option<String> ,
	#[ serde( default ) ]
	headers: Map<String , Value> ,
	#[ serde( default ) ]
	redirect: Redirect ,
}

#[ derive( Default , PartialEq , Eq , Deserialize ) ]
#[ serde( rename_all = "snake_case" ) ]
enum Redirect {
	#[ default ]
	Follow ,
	/// The lambda gets the answer that leads elsewhere.
	Manual ,
}

#[ derive( Deserialize ) ]
struct ReadFile {
	file: String ,
	size: Option<String> ,
	/// The first byte, and how many.
	from: Option<u64> ,
	length: Option<u64> ,
}

fn headers_of( given: Map<String , Value> ) -> Result<HeaderMap> {
	let mut headers = HeaderMap::new();
	headers.insert( USER_AGENT , HeaderValue::from_static( "ProjectLambda" ) );
	for ( name , value ) in given {
		let Value::String( value ) = value else { bail!( "The header {name} is not a text" ) };
		let key: HeaderName =
			name.parse().with_context( || format!( "{name:?} cannot be a header" ) )?;
		let value = value
			.parse()
			.with_context( || format!( "The header {name} has a value that it cannot have" ) )?;
		headers.insert( key , value );
	}
	// These are about the connection, which is not the lambda's.
	for name in
		[ "host" , "connection" , "content-length" , "transfer-encoding" , "upgrade" , "te" , "trailer" ]
	{
		headers.remove( name );
	}
	Ok( headers )
}

/// Any other verb, as every caller sends it. The key and the two IDs are added here.
fn post( call: &Call , mut line: BTreeMap<String , Box<RawValue>> ) -> Result<Request<Full<Bytes>>> {
	for ( name , value ) in
		[ ( "key" , &call.key ) , ( "request_id" , &call.request_id ) , ( "action_id" , &call.action_id ) ]
	{
		// One that stays has no action, and each thing it does is one of its own.
		if !value.is_empty() {
			line.insert( name.to_owned() , serde_json::value::to_raw_value( value )? );
		}
	}
	let body = Full::from( serde_json::to_vec( &line )? );
	Ok( Request::post( "/_host/api" ).header( CONTENT_TYPE , "application/json" ).body( body )? )
}

fn read_file( call: &Call , asked: &ReadFile ) -> Result<Request<Full<Bytes>>> {
	let is_plain = |text: &str| {
		!text.is_empty() && text.bytes().all( |byte| byte.is_ascii_alphanumeric() || byte == b'-' )
	};
	let size = asked.size.as_deref();
	if !is_plain( &asked.file ) || !size.is_none_or( is_plain ) {
		bail!( "The file is not an ID" );
	}
	let query = size.map_or_else( String::new , |size| format!( "?size={size}" ) );
	let mut request = Request::get( format!( "/_host/file/{}{query}" , asked.file ) )
		.header( AUTHORIZATION , format!( "Bearer {}" , call.key ) );
	if asked.from.is_some() || asked.length.is_some() {
		let from = asked.from.unwrap_or( 0 );
		let to = match asked.length {
			Some( 0 ) => bail!( "The length is 0" ) ,
			Some( length ) => from.saturating_add( length - 1 ).to_string() ,
			None => String::new() ,
		};
		request = request.header( RANGE , format!( "bytes={from}-{to}" ) );
	}
	Ok( request.body( Full::default() )? )
}

fn write_file( call: &Call , about: &str , bytes: Bytes ) -> Result<Request<Full<Bytes>>> {
	Ok( Request::post( "/_host/file" )
		.header( AUTHORIZATION , format!( "Bearer {}" , call.key ) )
		.header( CONTENT_LENGTH , bytes.len() )
		.header( "host-file" , URL_SAFE_NO_PAD.encode( about ) )
		.body( Full::new( bytes ) )? )
}

/// The first part of a file: what its bytes are and how many come.
fn about_file( response: &Response<Incoming> ) -> Bytes {
	let text = |name: HeaderName| {
		response.headers().get( name ).and_then( |value| value.to_str().ok() ).unwrap_or_default()
	};
	let length: u64 = text( CONTENT_LENGTH ).parse().unwrap_or( 0 );
	let result = json!( { "length": length , "type": text( CONTENT_TYPE ) } );
	json!( { "status": response.status().as_u16() , "result": result } ).to_string().into()
}
