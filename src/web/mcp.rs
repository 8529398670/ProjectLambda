//! The addresses of the connectors for Claude.

use std::sync::Arc;

use bytes::Bytes;
use hyper::body::Incoming;
use hyper::header::{ ALLOW , AUTHORIZATION , CONTENT_TYPE , HeaderName , HeaderValue , ORIGIN };
use hyper::{ HeaderMap , Method , Request , StatusCode };

use super::api::{ Copies , JSON , failed , take , text_of };
use super::body::Body;
use super::{ Response , Server };
use crate::mcp::{ Answer , Asked , Mcp };
use crate::room::{ Held , Share };
use crate::wire::{ Failure , Site };

const API_KEY: HeaderName = HeaderName::from_static( "x-api-key" );
const VERSION: HeaderName = HeaderName::from_static( "mcp-protocol-version" );
const METHOD: HeaderName = HeaderName::from_static( "mcp-method" );
const NAME: HeaderName = HeaderName::from_static( "mcp-name" );

impl Server {
	pub( super ) async fn claude(
		self: Arc<Self> ,
		mcp: &Arc<Mcp> ,
		slug: Option<&str> ,
		( visitor , site ): ( String , Site ) ,
		request: Request<Incoming> ,
	) -> Response {
		let headers = request.headers();
		// Claude sends none. A page on another site could send one with a key that it got somehow.
		if text_of( headers , &ORIGIN ).is_some_and( |origin| origin != site.address ) {
			return failed( Failure::wrong_origin() );
		}
		if request.method() != Method::POST {
			let mut response = failed( Failure::not_post() );
			response.headers_mut().insert( ALLOW , HeaderValue::from_static( "POST" ) );
			return response;
		}
		let key = match key_of( headers ) {
			Ok( Some( key ) ) => key ,
			Ok( None ) => return failed( Failure::key_ended() ) ,
			Err( failure ) => return failed( failure ) ,
		};
		let opened = match mcp.look( &key , slug ).await {
			Ok( opened ) => opened ,
			Err( failure ) => {
				let wait = self.count_tries( visitor )();
				return failed( wait.map_or( failure , Failure::too_many_requests ) );
			}
		};
		let most = self.settings.call_size;
		let limit = async |_: &[ u8 ]| ( most , Some( Held::of( Share::Known ) ) );
		let ( parts , body , _held ) = match take( request , JSON , Copies::Two , limit ).await {
			Ok( taken ) => taken ,
			Err( response ) => return *response ,
		};
		let header = |name: &HeaderName| text_of( &parts.headers , name );
		let asked = Asked {
			key ,
			site ,
			visitor ,
			version: header( &VERSION ) ,
			method: header( &METHOD ) ,
			name: header( &NAME ) ,
			body ,
			held: Held::of( Share::Known ) ,
		};
		let Answer( status , said ) = mcp.answer( opened , asked ).await;
		let has_body = said.is_some();
		let body = said.map( |said| said.to_string().into_bytes() ).unwrap_or_default();
		let mut response = Response::new( Body::from( Bytes::from( body ) ) );
		*response.status_mut() =
			StatusCode::from_u16( status ).unwrap_or( StatusCode::INTERNAL_SERVER_ERROR );
		if has_body {
			response.headers_mut().insert( CONTENT_TYPE , HeaderValue::from_static( JSON ) );
		}
		response
	}
}

/// The key, from the header that Claude has a field for, or from the one that others use. Both can be
/// there if they are the same.
fn key_of( headers: &HeaderMap ) -> Result<Option<String> , Failure> {
	let open = |text: String| {
		let bare =
			text.split_once( ' ' ).filter( |( scheme , _ )| scheme.eq_ignore_ascii_case( "Bearer" ) );
		bare.map_or( text.as_str() , |( _ , key )| key ).trim().to_owned()
	};
	let found = [ AUTHORIZATION , API_KEY ].map( |name| text_of( headers , &name ).map( open ) );
	match found {
		[ Some( one ) , Some( other ) ] if one != other => {
			Err( Failure::bad_request( "The request has two different keys." ) )
		}
		[ one , other ] => Ok( one.or( other ) ) ,
	}
}
