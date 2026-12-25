//! Takes the reports of the restore test. It has no way in but this, and signs what it says.

use std::sync::Arc;
use std::time::Duration;

use http_body_util::{ BodyExt as _ , Limited };
use hyper::body::Incoming;
use hyper::{ Method , Request , StatusCode };
use tokio::task::spawn_blocking;
use tokio::time::timeout;

use super::{ Response , plain , text };
use crate::backup::Backups;
use crate::backup::report::LARGEST;
use crate::log;

pub( super ) const PATH: &str = "/_host/tested";
const LONGEST: Duration = Duration::from_secs( 20 );

pub( super ) async fn answer( backups: &Arc<Backups> , request: Request<Incoming> ) -> Response {
	if *request.method() != Method::POST {
		return plain( StatusCode::METHOD_NOT_ALLOWED );
	}
	let body = Limited::new( request.into_body() , LARGEST ).collect();
	let Ok( Ok( body ) ) = timeout( LONGEST , body ).await else {
		return plain( StatusCode::BAD_REQUEST );
	};
	let backups = Arc::clone( backups );
	let taken = spawn_blocking( move || backups.tested( &body.to_bytes() ) ).await;
	match taken.map_err( anyhow::Error::from ).flatten() {
		Ok( () ) => text( StatusCode::OK , "ok" ) ,
		Err( error ) => {
			log!( "[backup] a report of the restore test is not taken: {error:#}" );
			text(
				StatusCode::FORBIDDEN ,
				"This report is not from the restore test of this host, or an old one." ,
			)
		}
	}
}
