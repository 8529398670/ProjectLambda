//! The HTTP side of the host: addresses, headers and rate limits. What a request
//! means is decided elsewhere.

mod api;
mod files;
mod headers;
mod health;
mod lambdas;
mod limits;
#[ cfg( test ) ]
mod tests;

use std::convert::Infallible;
use std::net::{ IpAddr , SocketAddr };
use std::sync::Arc;
use std::time::{ Duration , Instant };

use bytes::Bytes;
use http_body_util::Full;
use hyper::body::Incoming;
use hyper::header::{ ALLOW , CONTENT_TYPE , HeaderValue , RETRY_AFTER };
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{ HeaderMap , Method , Request , StatusCode };
use hyper_util::rt::{ TokioIo , TokioTimer };
use hyper_util::server::graceful::GracefulShutdown;
use tokio::net::TcpListener;
use tokio::task::spawn_blocking;
use tokio::time::{ sleep , timeout };

pub use files::{ Files , OWN_FILES };
pub use health::check_health;
pub use lambdas::{ address_for_lambdas , serve_lambdas };

use crate::apps::Apps;
use crate::config::Settings;
use crate::encryption::Uuid;
use crate::log;
use crate::wire::{ Dispatcher , Failure };
use headers::{ PathKind , kind_of , set_headers };
use limits::{ Limits , visitor_of };

type Response = hyper::Response<Full<Bytes>>;

/// Leaves room for the cookies of other sites on the domain.
const HEADER_LIMIT: usize = 16 * 1024;

/// How long a connection can take to send its headers, and how long it can stay
/// open without a request. Otherwise a few stalled ones hold their sockets until
/// there are none left.
const HEADER_WAIT: Duration = Duration::from_secs( 75 );

/// How long a stop waits for requests to finish. It has to be shorter than what
/// `docker stop` allows.
const DRAIN_WAIT: Duration = Duration::from_secs( 10 );

/// How many threads can wait for the disk or for a lambda at the same time. Each
/// counts as a process in the container, which has a limit on them.
pub const THREADS: usize = 64;

/// How many requests a minute one visitor address gets.
const GENERAL_LIMIT: u32 = 600;

/// Answers every request to the host.
pub struct Server {
     settings: Settings ,
     dispatcher: Arc<Dispatcher> ,
     files: Files ,
     apps: Arc<Apps> ,
     limits: Limits ,
}

impl Server {
     #[ must_use ]
     pub fn new(
          settings: Settings ,
          dispatcher: Arc<Dispatcher> ,
          files: Files ,
          apps: Arc<Apps> ,
     ) -> Self {
          Self { settings , dispatcher , files , apps , limits: Limits::default() }
     }

     /// Answers until `stop` ends, and then waits for open requests to finish.
     pub async fn serve( self: Arc<Self> , listener: TcpListener , stop: impl Future<Output = ()> ) {
          serve( listener , stop , move |peer , request| Arc::clone( &self ).answer( peer , request ) ).await;
     }

     async fn answer( self: Arc<Self> , peer: SocketAddr , request: Request<Incoming> ) -> Response {
          let path = request.uri().path().to_owned();
          let visitor = visitor_of( self.address_of( peer , request.headers() ) );
          let wait = self.limits.take( "general" , &visitor , GENERAL_LIMIT , Instant::now() );
          let is_api = path == api::PATH;
          let mut response = match wait.map( Failure::too_many_requests ) {
               Some( failure ) if is_api => api::failed( failure ) ,
               Some( failure ) => too_many( &failure ) ,
               None if is_api => self.clone().api( visitor , request ).await ,
               None => self.clone().get( &path , &request ).await ,
          };
          set_headers( response.headers_mut() , &path , &self.settings );
          response
     }

     /// Answers everything but the API. None of it changes anything or takes a body.
     async fn get( self: Arc<Self> , path: &str , request: &Request<Incoming> ) -> Response {
          if !matches!( *request.method() , Method::GET | Method::HEAD ) {
               let mut response = plain( StatusCode::METHOD_NOT_ALLOWED );
               response.headers_mut().insert( ALLOW , HeaderValue::from_static( "GET, HEAD" ) );
               return response;
          }
          match kind_of( path ) {
               _ if path == health::PATH => text( StatusCode::OK , "ok" ) ,
               // The same at every address, so an address says nothing about whether
               // there is an app.
               PathKind::ShellPage => self.files.shell_page( request.headers() ) ,
               PathKind::ShellFile | PathKind::Library => self
                    .files
                    .own( path , request.headers() )
                    .unwrap_or_else( || plain( StatusCode::NOT_FOUND ) ) ,
               PathKind::PageFile( start ) => {
                    let name = &path[ start.len().. ];
                    let secret = start.trim_end_matches( '/' ).rsplit( '/' ).next().unwrap_or_default();
                    match self.clone().page_of( secret.to_owned() ).await {
                         Ok( page ) => page
                              .and_then( |page| self.files.of_page( page , name , request.headers() ) )
                              .unwrap_or_else( || plain( StatusCode::NOT_FOUND ) ) ,
                         Err( error ) => {
                              log!( "[error] a page file: {error:#}" );
                              plain( StatusCode::INTERNAL_SERVER_ERROR )
                         }
                    }
               }
               PathKind::Other => plain( StatusCode::NOT_FOUND ) ,
          }
     }

     /// Asks the database whose files a secret opens, away from the threads that
     /// answer everyone.
     async fn page_of( self: Arc<Self> , secret: String ) -> anyhow::Result<Option<Uuid>> {
          spawn_blocking( move || self.apps.page_of_secret( &secret ) ).await?
     }

     /// The visitor's own address, which is believed only from the tunnel.
     fn address_of( &self , peer: SocketAddr , headers: &HeaderMap ) -> IpAddr {
          let peer = peer.ip().to_canonical();
          let trusted = self.settings.trusted_proxies.iter().any( |proxy| proxy.contains( peer ) );
          let said = || headers.get( "CF-Connecting-IP" )?.to_str().ok()?.trim().parse().ok();
          if trusted { said().unwrap_or( peer ) } else { peer }
     }
}

/// Answers every request of a listener until `stop` ends, and then waits for open
/// ones to finish.
async fn serve<Answer>(
     listener: TcpListener ,
     stop: impl Future<Output = ()> ,
     answer: impl Fn( SocketAddr , Request<Incoming> ) -> Answer + Clone + Send + 'static ,
) where
     Answer: Future<Output = Response> + Send + 'static ,
{
     let mut http = http1::Builder::new();
     http.timer( TokioTimer::new() ).header_read_timeout( HEADER_WAIT ).max_header_size( HEADER_LIMIT );
     let connections = GracefulShutdown::new();
     tokio::pin!( stop );
     loop {
          let accepted = tokio::select! {
               () = &mut stop => break ,
               accepted = listener.accept() => accepted ,
          };
          let ( stream , peer ) = match accepted {
               Ok( accepted ) => accepted ,
               Err( error ) => {
                    // Such as too many open files. The next one may work.
                    log!( "[error] a connection could not be taken: {error}" );
                    sleep( Duration::from_millis( 100 ) ).await;
                    continue;
               }
          };
          // It only makes answers faster, so it does not matter if it fails.
          let _ = stream.set_nodelay( true );
          let answer = answer.clone();
          let service = service_fn( move |request| {
               let answered = answer( peer , request );
               async move { Ok::<_ , Infallible>( answered.await ) }
          } );
          let connection = connections.watch( http.serve_connection( TokioIo::new( stream ) , service ) );
          // A connection that breaks is the other side's business.
          tokio::spawn( async move { drop( connection.await ) } );
     }
     drop( listener );
     if timeout( DRAIN_WAIT , connections.shutdown() ).await.is_err() {
          log!( "[stop] some requests were still open" );
     }
}

fn text( status: StatusCode , body: &'static str ) -> Response {
     let mut response = Response::new( Full::new( Bytes::from_static( body.as_bytes() ) ) );
     *response.status_mut() = status;
     let kind = HeaderValue::from_static( "text/plain; charset=utf-8" );
     response.headers_mut().insert( CONTENT_TYPE , kind );
     response
}

/// Answers with the plain name of a status.
fn plain( status: StatusCode ) -> Response {
     text( status , status.canonical_reason().unwrap_or_default() )
}

fn too_many( failure: &Failure ) -> Response {
     let mut response = plain( StatusCode::TOO_MANY_REQUESTS );
     set_retry( response.headers_mut() , failure );
     response
}

fn set_retry( headers: &mut HeaderMap , failure: &Failure ) {
     if let Some( seconds ) = failure.retry_after {
          headers.insert( RETRY_AFTER , seconds.into() );
     }
}
