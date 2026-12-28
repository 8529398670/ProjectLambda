//! What a browser needs to put the host, or an app with its own address, on a home screen.

use std::sync::Arc;

use bytes::Bytes;
use hyper::body::Incoming;
use hyper::header::{ CONTENT_TYPE , HeaderValue };
use hyper::{ HeaderMap , Request , StatusCode };
use tokio::task::spawn_blocking;

use super::{ Response , Server , plain };
use crate::json::Json;
use crate::log;
use crate::wire::Site;

pub( super ) const MANIFEST_PATH: &str = "/_host/manifest.json";
pub( super ) const PICTURE_PATH: &str = "/_host/icon.png";
/// The host's own picture, for whoever did not go through the steps.
const OWN_PICTURE: &str = "/_host/shell/icon.png";
/// The name of the host on a home screen.
const NAME: &str = "Lambda";

impl Server {
	/// Answers with the manifest or the picture. After `?start=` can be what `session.new_icon`
	/// gave, and then the icon signs in with it the first time. Neither says whether it still works
	/// to somebody who does not have it.
	pub( super ) async fn icon(
		self: Arc<Self> ,
		path: &str ,
		site: Site ,
		request: &Request<Incoming> ,
	) -> Response {
		let start = request.uri().query().and_then( |query| query.strip_prefix( "start=" ) );
		let start = start.unwrap_or_default().to_owned();
		let ( apps , secret ) = ( Arc::clone( &self.apps ) , start.clone() );
		let found = spawn_blocking( move || apps.icon_at( &site , &secret ) ).await;
		let ( name , picture ) = match found.map_err( anyhow::Error::from ).flatten() {
			Ok( found ) => found ,
			Err( error ) => {
				log!( "[error] the icon of a home screen: {error:#}" );
				return plain( StatusCode::INTERNAL_SERVER_ERROR );
			}
		};
		if path == PICTURE_PATH {
			return picture.map_or_else(
				|| {
					let own = self.files.own( OWN_PICTURE , None , &HeaderMap::new() );
					own.unwrap_or_else( || plain( StatusCode::NOT_FOUND ) )
				} ,
				|picture| with_kind( picture , "image/png" ) ,
			);
		}
		let start = picture.map( |_| start );
		with_kind(
			manifest( name.as_deref().unwrap_or( NAME ) , start.as_deref() ).into_bytes() ,
			"application/manifest+json" ,
		)
	}
}

fn with_kind( body: Vec<u8> , kind: &'static str ) -> Response {
	let mut response = Response::new( Bytes::from( body ).into() );
	response.headers_mut().insert( CONTENT_TYPE , HeaderValue::from_static( kind ) );
	response
}

fn manifest( name: &str , start: Option<&str> ) -> String {
	let ( address , picture ) = match start {
		// Browsers send nothing that is after the #, so later starts do not carry it around.
		Some( start ) => {
			( format!( "/_host/sign-in#start={start}" ) , format!( "{PICTURE_PATH}?start={start}" ) )
		}
		None => ( "/".to_owned() , OWN_PICTURE.to_owned() ) ,
	};
	let picture = Json::object( [
		( "src" , picture.into() ) ,
		( "sizes" , "512x512".into() ) ,
		( "type" , "image/png".into() ) ,
		( "purpose" , "any maskable".into() ) ,
	]);
	Json::object( [
		( "name" , name.into() ) ,
		( "short_name" , name.into() ) ,
		// The same one if it is added again, whatever it starts with.
		( "id" , "/".into() ) ,
		( "start_url" , address.into() ) ,
		( "scope" , "/".into() ) ,
		( "display" , "standalone".into() ) ,
		( "background_color" , "#ffffff".into() ) ,
		( "icons" , Json::List( vec![ picture ] ) ) ,
	])
	.to_string()
}
