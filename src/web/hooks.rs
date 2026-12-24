//! The webhooks of repos. One only says that there may be something new, so nothing in it is
//! used. The host then looks for itself.

use std::time::Duration;

use http_body_util::BodyExt as _;
use hyper::body::Incoming;
use hyper::{ Method , Request , StatusCode };
use tokio::time::timeout;

use super::{ Response , plain , text };
use crate::encryption::HookCheck;
use crate::releases::Engine;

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
	// The same answer for a repo that is not there, so that nobody finds out their names.
	let refused =
		|| text( StatusCode::FORBIDDEN , "There is no such webhook, or its secret is another one." );
	let Some( secret ) = engine.hook_secret( repo ) else { return refused() };
	let mut check = HookCheck::new( secret.reveal() );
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
	if !check.matches( &signature ) {
		return refused();
	}
	engine.hurry( repo );
	text( StatusCode::ACCEPTED , "The host looks at the repo now." )
}
