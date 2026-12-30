//! The addresses of the connectors for Claude.

use std::sync::Arc;

use hyper::body::Incoming;
use hyper::header::{ ALLOW , AUTHORIZATION , CONTENT_TYPE , HeaderName , HeaderValue , ORIGIN };
use hyper::{ HeaderMap , Method , Request , StatusCode };

use super::api::{ Copies , JSON , body_of , failed , take , text_of };
use super::{ Response , Server };
use crate::mcp::{ Answer , Asked , Mcp };
use crate::room::{ Held , Share };
use crate::wire::{ Failure , Site };

/// An answer of this many bytes goes out even if there is no room, because what it tells can have
/// happened. Only a file is larger.
const SMALL: usize = 256 * 1024;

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
		// It can have been stopped since then.
		let Some( one ) = self.one_with( key.clone() ).await else {
			return failed( Failure::key_ended() );
		};
		let known = Held::within( Share::Known , Some( one.part.clone() ) );
		let limit = async |_: &[ u8 ]| ( most , Some( known ) );
		let ( parts , body , held ) = match take( request , JSON , Copies::Two , limit ).await {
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
			// What is read out of the body counts on top of it, for as long as Claude's call goes on.
			held: held.unwrap_or_else( || Held::of( Share::Known ) ) ,
			part: one.part.clone() ,
			turns: self.turns_of( Some( &one ) ) ,
		};
		let Answer { status , said , held } = mcp.answer( opened , asked ).await;
		let has_body = said.is_some();
		let body = said.map( |said| said.to_string().into_bytes() ).unwrap_or_default();
		// From here on only the text of it is there.
		drop( held );
		let mut held = Held::of( Share::Answers );
		let has_room = held.grow( body.len() ) && held.count_for( one.asker );
		if !has_room && body.len() > SMALL {
			return failed( Failure::no_room() );
		}
		let mut response = Response::new( body_of( body , Some( held ) ) );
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
