use std::sync::Arc;
use std::time::{ Duration , Instant };

use bytes::Bytes;
use http_body_util::BodyExt as _;
use hyper::body::{ Body as _ , Incoming };
use hyper::header::{
	ALLOW , AUTHORIZATION , CONNECTION , CONTENT_TYPE , COOKIE , HeaderName , HeaderValue , ORIGIN ,
	SET_COOKIE , USER_AGENT ,
};
use hyper::http::request::Parts;
use hyper::{ HeaderMap , Method , Request , StatusCode };
use tokio::task::spawn_blocking;
use tokio::time::timeout;

use super::body::Body;
use super::{ One , Response , Server , contents , set_retry };
use crate::connection::{ PLACE_SIZE , STRANGER_SIZE };
use crate::encryption::Uuid;
use crate::log;
use crate::room::{ Held , HeldBytes , Seat , Share };
use crate::wire::{ Came , Cookie , Dispatcher , Envelope , Failure , Sent , Site };

pub const PATH: &str = "/_host/api";
/// The same key as in the body of a request.
pub( super ) const IDEMPOTENCY_KEY: HeaderName = HeaderName::from_static( "idempotency-key" );
pub( super ) const JSON: &str = "application/json";

/// How long a body can take to arrive.
const BODY_WAIT: Duration = Duration::from_secs( 60 );

/// How much of a body that is too big is still read, so that the other side
/// finishes sending and gets the answer. Cloudflare stops at the same size.
const DRAIN_LIMIT: u64 = 100 * 1000 * 1000;

/// The longest that browsers keep a cookie: 400 days.
const COOKIE_LASTS: u32 = 400 * 24 * 60 * 60;

impl Server {
	/// Turns an HTTP request into one for the dispatcher, and its envelope back into
	/// HTTP.
	pub( super ) async fn api(
		self: Arc<Self> ,
		visitor: String ,
		site: Site ,
		request: Request<Incoming> ,
	) -> Response {
		// Whatever else says who sends it is refused here, so nobody but a script needs more.
		let one = self.whose_key( request.headers() ).await;
		let ( came , most , share ) = if one.is_some() {
			( Came::Keyed , self.settings.call_size , Share::Known )
		} else {
			( Came::Plain , self.settings.call_size.min( STRANGER_SIZE ) , Share::Strangers )
		};
		let part = one.as_ref().map( |one| one.part.clone() );
		let limit = async |_: &[ u8 ]| ( most , Some( Held::within( share , part ) ) );
		let ( parts , body , held ) = match take( request , JSON , Copies::Two , limit ).await {
			Ok( taken ) => taken ,
			Err( response ) => return *response ,
		};
		let seat = Seat::in_all( &self.turns_of( one.as_ref() ) ).await;
		let part = one.map( |one| one.part );
		let sent = Sent { part , seat , ..self.sent( body , came , visitor , site , &parts.headers ) };
		let envelope = dispatch( &self.dispatcher , sent , held ).await;
		let set_cookie = envelope.set_cookie.clone();
		let mut response = send( envelope );
		self.give_cookie( &mut response , set_cookie.as_ref() );
		response
	}

	/// Sends or takes the contents of a file for a script. Nobody without a key gets this far.
	pub( super ) async fn file(
		self: Arc<Self> ,
		visitor: String ,
		site: Site ,
		request: Request<Incoming> ,
	) -> Response {
		let ( path , query ) = ( request.uri().path() , request.uri().query() );
		let body = match contents::asked( request.method() , path , query , request.headers() ) {
			None => return failed( Failure::not_post() ) ,
			Some( Err( failure ) ) => return failed( failure ) ,
			Some( Ok( asked ) ) => asked.to_string().into_bytes() ,
		};
		let is_new = request.method() == Method::POST;
		let one = self.whose_key( request.headers() ).await;
		let came = if one.is_some() { Came::Keyed } else { Came::Plain };
		let asker = one.as_ref().map( |one| one.asker );
		let ( parts , contents ) = request.into_parts();
		let sent = Sent {
			beside: Some( Vec::new() ) ,
			seat: Seat::in_all( &self.turns_of( one.as_ref() ) ).await ,
			part: one.map( |one| one.part ) ,
			..self.sent( body , came , visitor , site , &parts.headers )
		};
		let envelope = dispatch( &self.dispatcher , sent , () ).await;
		if is_new {
			contents::take( envelope , contents , asker ).await
		} else {
			contents::send( envelope , &parts.headers , asker )
		}
	}

	fn sent(
		self: &Arc<Self> ,
		body: Vec<u8> ,
		came: Came ,
		visitor: String ,
		site: Site ,
		headers: &HeaderMap ,
	) -> Sent {
		Sent {
			body ,
			beside: None ,
			came ,
			handshake: None ,
			site ,
			bearer: bearer( headers ) ,
			cookie: self.read_cookie( headers ) ,
			origin: text_of( headers , &ORIGIN ) ,
			idempotency_key: text_of( headers , &IDEMPOTENCY_KEY ) ,
			browser: text_of( headers , &USER_AGENT ).unwrap_or_default() ,
			visitor: visitor.clone() ,
			take_try: Some( self.count_tries( visitor ) ) ,
			part: None ,
			seat: Seat::default() ,
			can_follow: false ,
		}
	}

	/// What there is for the API key in the header of a request, if it is a good one and nothing is
	/// there that a browser adds.
	async fn whose_key( &self , headers: &HeaderMap ) -> Option<One> {
		let key = bearer( headers ).filter( |_| self.read_cookie( headers ).is_empty() )?;
		self.one_with( key ).await
	}

	/// What there is for a good API key.
	pub( super ) async fn one_with( &self , key: String ) -> Option<One> {
		let dispatcher = Arc::clone( &self.dispatcher );
		let whose = spawn_blocking( move || dispatcher.whose_key( &key ) ).await.ok()??;
		Some( self.one_of( whose ) )
	}

	/// Counts the tries at a sign-in link of one visitor.
	pub( super ) fn count_tries(
		self: &Arc<Self> ,
		visitor: String ,
	) -> Box<dyn Fn() -> Option<Duration> + Send> {
		let counter = Arc::clone( self );
		Box::new( move || {
			let most = counter.settings.sign_in_tries;
			counter.limits.take( "links" , &visitor , most , Instant::now() )
		})
	}

	pub( super ) fn give_cookie( &self , response: &mut Response , cookie: Option<&Cookie> ) {
		if let Some( cookie ) = cookie {
			let value = HeaderValue::from_str( &write_cookie( self.settings.https , cookie ) );
			response.headers_mut().insert( SET_COOKIE , value.expect( "a cookie is plain text" ) );
		}
	}

	pub( super ) fn read_cookie( &self , headers: &HeaderMap ) -> String {
		let name = cookie_name( self.settings.https );
		headers
			.get_all( COOKIE )
			.into_iter()
			.filter_map( |line| line.to_str().ok() )
			.flat_map( |line| line.split( ';' ) )
			.filter_map( |cookie| cookie.trim().split_once( '=' ) )
			.find( |( found , _ )| *found == name )
			.map( |( _ , value )| value.to_owned() )
			.unwrap_or_default()
	}
}

/// How many bytes of a body are there before its limit is decided.
const START: usize = PLACE_SIZE + 4;

/// The biggest body, and what its memory is counted with. The smallest are not counted.
pub( super ) type Limit = ( u64 , Option<Held> );

/// How often a body is in memory while it is worked on.
#[ derive( Clone , Copy , Debug ) ]
pub( super ) enum Copies {
	/// Nobody opens most of it.
	One = 1 ,
	/// As it came, and once it is opened.
	Two = 2 ,
}

/// Reads a POST with one kind of body, or gives the answer to one that is not good. `limit`
/// gets how the body starts. The body can be used as long as its memory is held.
pub( super ) async fn take(
	request: Request<Incoming> ,
	wanted: &str ,
	copies: Copies ,
	limit: impl AsyncFnOnce( &[ u8 ] ) -> Limit ,
) -> Result<( Parts , Vec<u8> , Option<Held> ) , Box<Response>> {
	// A browser asks with OPTIONS before it sends JSON to another site. That gets
	// the same refusal as any other method, so the browser stops there.
	if request.method() != Method::POST {
		let mut response = failed( Failure::not_post() );
		response.headers_mut().insert( ALLOW , HeaderValue::from_static( "POST" ) );
		return Err( response.into() );
	}
	let kind = text_of( request.headers() , &CONTENT_TYPE ).unwrap_or_default();
	let kind = kind.split( ';' ).next().unwrap_or_default().trim();
	if !kind.eq_ignore_ascii_case( wanted ) {
		let message = format!( "The request must be {wanted}." );
		return Err( failed( Failure::bad_request( &message ) ).into() );
	}
	let ( parts , body ) = request.into_parts();
	match read_body( body , copies , limit ).await {
		Ok( ( body , held ) ) => Ok( ( parts , body , held ) ) ,
		Err( Unread { failure , hang_up } ) => {
			let mut response = failed( failure );
			if hang_up {
				response.headers_mut().insert( CONNECTION , HeaderValue::from_static( "close" ) );
			}
			Err( response.into() )
		}
	}
}

/// Lets the dispatcher answer, away from the threads that answer everyone. The turn is over
/// and the memory given back when the thread is free, also if nobody waits for the answer any
/// more.
pub( super ) async fn dispatch(
	dispatcher: &Arc<Dispatcher> ,
	sent: Sent ,
	turn: impl Send + 'static ,
) -> Envelope {
	let dispatcher = Arc::clone( dispatcher );
	let answer = move || {
		let _turn = turn;
		dispatcher.answer( sent )
	};
	spawn_blocking( answer ).await.unwrap_or_else( |error| {
		// The dispatcher catches every panic of a verb, so this is one of its own.
		log!( "[error] a call ended without an answer: {error}" );
		Envelope::failed( Uuid::random() , Failure::host_failed() )
	})
}

struct Unread {
	failure: Failure ,
	/// Whether the other side may still be sending.
	hang_up: bool ,
}

/// Reads a body of at most `limit` bytes, as it was sent: a compressed one is not
/// unpacked, because it could be of any size inside.
async fn read_body(
	mut body: Incoming ,
	copies: Copies ,
	limit: impl AsyncFnOnce( &[ u8 ] ) -> Limit ,
) -> Result<( Vec<u8> , Option<Held> ) , Unread> {
	let cut = || Unread {
		failure: Failure::bad_request( "The request did not arrive whole." ) ,
		hang_up: true ,
	};
	let declared = body.size_hint().exact().unwrap_or( 0 );
	let read = async {
		let mut whole = Vec::new();
		let mut size = 0;
		let ( mut held , mut has_room ) = ( None::<Held> , true );
		let ( mut decide , mut limit ) = ( Some( limit ) , u64::MAX );
		while let Some( frame ) = body.frame().await {
			let Ok( data ) = frame.map_err( |_| cut() )?.into_data() else { continue };
			size += data.len() as u64;
			if has_room && size <= limit {
				whole.extend_from_slice( &data );
			}
			let mut more = data.len();
			if whole.len() >= START
				&& let Some( decide ) = decide.take()
			{
				let ( most , counted ) = decide( &whole ).await;
				( limit , held , more ) = ( most , counted , whole.len() );
			}
			if let Some( held ) = &mut held {
				has_room = has_room && ( size > limit || held.grow( copies as usize * more ) );
			}
			if !has_room || size > limit {
				( whole , held ) = ( Vec::new() , None );
			}
			if size >= DRAIN_LIMIT {
				break;
			}
		}
		if size > limit {
			let failure = Failure::too_big( limit , size.max( declared ) );
			return Err( Unread { failure , hang_up: size >= DRAIN_LIMIT } );
		}
		if !has_room {
			let failure = Failure::too_many_requests( Duration::from_secs( 1 ) );
			return Err( Unread { failure , hang_up: size >= DRAIN_LIMIT } );
		}
		Ok( ( whole , held ) )
	};
	timeout( BODY_WAIT , read ).await.unwrap_or_else( |_| Err( cut() ) )
}

/// A header's first line. What is not text in it is replaced, so that it is still
/// there and does not match anything.
pub( super ) fn text_of( headers: &HeaderMap , name: &HeaderName ) -> Option<String> {
	headers.get( name ).map( |value| String::from_utf8_lossy( value.as_bytes() ).into_owned() )
}

pub( super ) fn bearer( headers: &HeaderMap ) -> Option<String> {
	let text = text_of( headers , &AUTHORIZATION )?;
	let ( scheme , key ) = text.split_once( ' ' )?;
	scheme.eq_ignore_ascii_case( "Bearer" ).then( || key.trim().to_owned() )
}

/// The `__Host-` prefix makes a browser take the cookie only over HTTPS and from this
/// host itself. Browsers refuse that over plain HTTP.
fn cookie_name( https: bool ) -> &'static str {
	if https { "__Host-lambda" } else { "lambda" }
}

/// Writes the header that gives a browser its sign-in cookie, or removes it if there
/// is no value. One that does not stay goes when the browser is closed.
pub( super ) fn write_cookie( https: bool , Cookie { value , stays }: &Cookie ) -> String {
	let name = cookie_name( https );
	let secure = if https { " Secure;" } else { "" };
	let lasts = match ( value.is_empty() , stays ) {
		( true , _ ) => "; Max-Age=0".to_owned() ,
		( false , true ) => format!( "; Max-Age={COOKIE_LASTS}" ) ,
		( false , false ) => String::new() ,
	};
	format!( "{name}={value}; Path=/;{secure} HttpOnly; SameSite=Lax{lasts}" )
}

/// Makes a body that holds its memory until it is sent.
pub( super ) fn body_of( bytes: Vec<u8> , held: Option<Held> ) -> Body {
	Bytes::from_owner( HeldBytes { bytes , held } ).into()
}

pub( super ) fn send( mut envelope: Envelope ) -> Response {
	let held = envelope.held.take();
	let mut response = Response::new( body_of( envelope.write().into_bytes() , held ) );
	*response.status_mut() =
		StatusCode::from_u16( envelope.status() ).unwrap_or( StatusCode::INTERNAL_SERVER_ERROR );
	let headers = response.headers_mut();
	headers.insert( CONTENT_TYPE , HeaderValue::from_static( "application/json" ) );
	if let Err( failure ) = &envelope.outcome {
		set_retry( headers , failure );
	}
	response
}

/// Answers a request that never reached the dispatcher.
pub( super ) fn failed( failure: Failure ) -> Response {
	send( Envelope::failed( Uuid::random() , failure ) )
}
