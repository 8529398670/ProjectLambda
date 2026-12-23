//! The address where running lambdas reach the host. It takes the same requests as
//! the public one, but only with a call key, and nobody is counted.

use std::net::SocketAddr;
use std::sync::Arc;

use tokio::net::TcpListener;

use super::{ api , plain , serve };
use crate::wire::{ Dispatcher , Sent };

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
     let answer = move |_ , request: hyper::Request<hyper::body::Incoming>| {
          let dispatcher = Arc::clone( &dispatcher );
          async move {
               if request.uri().path() != api::PATH {
                    return plain( hyper::StatusCode::NOT_FOUND );
               }
               let ( parts , body ) = match api::take( request , call_size ).await {
                    Ok( taken ) => taken ,
                    Err( response ) => return *response ,
               };
               let sent = Sent {
                    body ,
                    bearer: api::bearer( &parts.headers ) ,
                    origin: api::text_of( &parts.headers , &hyper::header::ORIGIN ) ,
                    idempotency: parts.headers.contains_key( "Idempotency-Key" ) ,
                    from_lambda: true ,
                    ..Sent::default()
               };
               api::send( &api::dispatch( &dispatcher , sent ).await )
          }
     };
     serve( listener , stop , answer ).await;
}
