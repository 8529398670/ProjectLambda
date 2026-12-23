use std::sync::Arc;
use std::time::{ Duration , Instant };

use bytes::Bytes;
use http_body_util::{ BodyExt as _ , Full };
use hyper::body::{ Body as _ , Incoming };
use hyper::header::{
     ALLOW , AUTHORIZATION , CONNECTION , CONTENT_TYPE , COOKIE , HeaderName , HeaderValue , ORIGIN ,
     SET_COOKIE , USER_AGENT ,
};
use hyper::http::request::Parts;
use hyper::{ HeaderMap , Method , Request , StatusCode };
use tokio::task::spawn_blocking;
use tokio::time::timeout;

use super::{ Response , Server , set_retry };
use crate::encryption::Uuid;
use crate::log;
use crate::wire::{ Dispatcher , Envelope , Failure , Sent };

pub const PATH: &str = "/_host/api";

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
          request: Request<Incoming> ,
     ) -> Response {
          let ( parts , body ) = match take( request , self.settings.call_size ).await {
               Ok( taken ) => taken ,
               Err( response ) => return *response ,
          };
          let counter = Arc::clone( &self );
          let sent = Sent {
               body ,
               bearer: bearer( &parts.headers ) ,
               cookie: self.read_cookie( &parts.headers ) ,
               origin: text_of( &parts.headers , &ORIGIN ) ,
               idempotency: parts.headers.contains_key( "Idempotency-Key" ) ,
               browser: text_of( &parts.headers , &USER_AGENT ).unwrap_or_default() ,
               take_try: Some( Box::new( move || {
                    let most = counter.settings.sign_in_tries;
                    counter.limits.take( "links" , &visitor , most , Instant::now() )
               } ) ) ,
               from_lambda: false ,
          };
          let envelope = dispatch( &self.dispatcher , sent ).await;
          let mut response = send( &envelope );
          if let Some( value ) = &envelope.set_cookie {
               let value = HeaderValue::from_str( &write_cookie( self.settings.https , value ) );
               response.headers_mut().insert( SET_COOKIE , value.expect( "a cookie is plain text" ) );
          }
          response
     }

     fn read_cookie( &self , headers: &HeaderMap ) -> String {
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

/// Reads a request of the API, or gives the answer to one that is not good.
pub( super ) async fn take(
     request: Request<Incoming> ,
     limit: u64 ,
) -> Result<( Parts , Vec<u8> ) , Box<Response>> {
     // A browser asks with OPTIONS before it sends JSON to another site. That gets
     // the same refusal as any other method, so the browser stops there.
     if request.method() != Method::POST {
          let mut response = failed( Failure::not_post() );
          response.headers_mut().insert( ALLOW , HeaderValue::from_static( "POST" ) );
          return Err( response.into() );
     }
     let kind = text_of( request.headers() , &CONTENT_TYPE ).unwrap_or_default();
     let kind = kind.split( ';' ).next().unwrap_or_default().trim();
     if !kind.eq_ignore_ascii_case( "application/json" ) {
          let message = "The request must be application/json.";
          return Err( failed( Failure::bad_request( message ) ).into() );
     }
     let ( parts , body ) = request.into_parts();
     match read_body( body , limit ).await {
          Ok( body ) => Ok( ( parts , body ) ) ,
          Err( Unread { failure , hang_up } ) => {
               let mut response = failed( failure );
               if hang_up {
                    response.headers_mut().insert( CONNECTION , HeaderValue::from_static( "close" ) );
               }
               Err( response.into() )
          }
     }
}

/// Lets the dispatcher answer, away from the threads that answer everyone.
pub( super ) async fn dispatch( dispatcher: &Arc<Dispatcher> , sent: Sent ) -> Envelope {
     let dispatcher = Arc::clone( dispatcher );
     spawn_blocking( move || dispatcher.answer( sent ) ).await.unwrap_or_else( |error| {
          // The dispatcher catches every panic of a verb, so this is one of its own.
          log!( "[error] a call ended without an answer: {error}" );
          Envelope::failed( Uuid::random() , Failure::host_failed() )
     } )
}

struct Unread {
     failure: Failure ,
     /// Whether the other side may still be sending.
     hang_up: bool ,
}

/// Reads a body of at most `limit` bytes, as it was sent: a compressed one is not
/// unpacked, because it could be of any size inside.
async fn read_body( mut body: Incoming , limit: u64 ) -> Result<Vec<u8> , Unread> {
     let cut = || Unread {
          failure: Failure::bad_request( "The request did not arrive whole." ) ,
          hang_up: true ,
     };
     let declared = body.size_hint().exact().unwrap_or( 0 );
     let read = async {
          let mut whole = Vec::new();
          let mut size = 0;
          while let Some( frame ) = body.frame().await {
               let Ok( data ) = frame.map_err( |_| cut() )?.into_data() else { continue };
               size += data.len() as u64;
               if size <= limit {
                    whole.extend_from_slice( &data );
               } else {
                    whole = Vec::new();
               }
               if size >= DRAIN_LIMIT {
                    break;
               }
          }
          if size > limit {
               let failure = Failure::too_big( limit , size.max( declared ) );
               return Err( Unread { failure , hang_up: size >= DRAIN_LIMIT } );
          }
          Ok( whole )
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
/// is no value.
pub( super ) fn write_cookie( https: bool , value: &str ) -> String {
     let name = cookie_name( https );
     let secure = if https { " Secure;" } else { "" };
     let lasts = if value.is_empty() { 0 } else { COOKIE_LASTS };
     format!( "{name}={value}; Path=/;{secure} HttpOnly; SameSite=Lax; Max-Age={lasts}" )
}

pub( super ) fn send( envelope: &Envelope ) -> Response {
     let mut response = Response::new( Full::new( Bytes::from( envelope.write() ) ) );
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
     send( &Envelope::failed( Uuid::random() , failure ) )
}
