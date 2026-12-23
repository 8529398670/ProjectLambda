//! The address where running lambdas reach the host. It takes the same requests as
//! the public one, but only with a call key, and nobody is counted.

use std::net::SocketAddr;
use std::sync::Arc;

use tokio::net::TcpListener;
use tokio::sync::Semaphore;

use super::{ FOR_LAMBDAS , api , plain , serve };
use crate::room::{ Held , Part , Share };
use crate::wire::{ Came , Dispatcher , Sent , Site };

/// The whole address that lambdas are told, for a listener at `place`.
#[ must_use ]
pub fn address_for_lambdas( place: SocketAddr ) -> String {
	format!( "http://{place}{}" , api::PATH )
}

/// Answers lambdas until `stop` ends, and then waits for open requests to finish.
pub async fn serve_lambdas(
	listener: TcpListener ,
	dispatcher: Arc<Dispatcher> ,
	call_size: u64 ,
	stop: impl Future<Output = ()> ,
) {
	let ( turns , part ) = ( Arc::new( Semaphore::new( FOR_LAMBDAS ) ) , Part::default() );
	let answer = move |_ , request: hyper::Request<hyper::body::Incoming>| {
		let ( dispatcher , turns , part ) =
			( Arc::clone( &dispatcher ) , Arc::clone( &turns ) , part.clone() );
		async move {
			if request.uri().path() != api::PATH {
				return plain( hyper::StatusCode::NOT_FOUND );
			}
			let limit = async |_: &[ u8 ]| {
				( call_size , Some( Held::within( Share::Known , Some( part.clone() ) ) ) )
			};
			let ( parts , body , held ) = match api::take( request , api::JSON , limit ).await {
				Ok( taken ) => taken ,
				Err( response ) => return *response ,
			};
			let sent = Sent {
				body ,
				bearer: api::bearer( &parts.headers ) ,
				origin: api::text_of( &parts.headers , &hyper::header::ORIGIN ) ,
				idempotency: parts.headers.contains_key( "Idempotency-Key" ) ,
				came: Came::FromLambda ,
				handshake: None ,
				// It is no site, so nothing that names one can be right.
				site: Site::main( String::new() ) ,
				cookie: String::new() ,
				browser: String::new() ,
				take_try: None ,
				part: Some( part.clone() ) ,
			};
			let turn = turns.acquire_owned().await.expect( "it is never closed" );
			api::send( api::dispatch( &dispatcher , sent , Some( ( turn , held ) ) ).await )
		}
	};
	serve( listener , stop , answer ).await;
}
