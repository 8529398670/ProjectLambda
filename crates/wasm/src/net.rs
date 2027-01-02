//! How this process reaches the host and other sites. In the runner's container it has two sockets
//! for that and no network: one leads to the host, and one to its proxy, which checks every site.
//! On a Mac it connects to both by itself.

use std::path::PathBuf;
use std::sync::{ Arc , Mutex , PoisonError };

use anyhow::{ Context as _ , Result , bail };
use bytes::Bytes;
use http_body_util::Full;
use hyper::body::Incoming;
use hyper::client::conn::http1::{ SendRequest , handshake };
use hyper::ext::ReasonPhrase;
use hyper::header::{ CONTENT_TYPE , HOST , HeaderValue };
use hyper::{ Request , Response , Uri };
use hyper_util::rt::TokioIo;
use tokio::io::{ AsyncRead , AsyncWrite };
use tokio::net::{ TcpStream , UnixStream };
use tokio_rustls::TlsConnector;
use tokio_rustls::rustls::pki_types::ServerName;
use tokio_rustls::rustls::{ ClientConfig , RootCertStore };
use url::Url;

type Body = Full<Bytes>;

/// What the proxy says of a site that the lambda does not list.
pub const NOT_ALLOWED: &str = "site_not_allowed";

/// How many connections to the host stay open for the next request.
const MOST_IDLE: usize = 4;

/// Any connection.
trait Stream: AsyncRead + AsyncWrite + Send + Unpin {}
impl<T: AsyncRead + AsyncWrite + Send + Unpin> Stream for T {}

/// The sockets that the runner made for this process.
#[ derive( Clone , Debug , Default , PartialEq , Eq ) ]
pub struct Doors {
	pub host: Option<PathBuf> ,
	pub outside: Option<PathBuf> ,
}

pub struct Net {
	doors: Doors ,
	idle: Mutex<Vec<SendRequest<Body>>> ,
	tls: TlsConnector ,
}

impl Net {
	pub fn new( doors: Doors ) -> Result<Self> {
		let roots = RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
		Self::with_roots( doors , roots )
	}

	pub fn with_roots( doors: Doors , roots: RootCertStore ) -> Result<Self> {
		let provider = Arc::new( tokio_rustls::rustls::crypto::aws_lc_rs::default_provider() );
		let config = ClientConfig::builder_with_provider( provider )
			.with_safe_default_protocol_versions()?
			.with_root_certificates( roots )
			.with_no_client_auth();
		Ok( Self { doors , idle: Mutex::default() , tls: TlsConnector::from( Arc::new( config ) ) } )
	}

	/// Sends a request to the host. `address` is where it is if there is no door.
	pub async fn host(
		&self ,
		address: &str ,
		mut request: Request<Body> ,
	) -> Result<Response<Incoming>> {
		request.headers_mut().insert( HOST , HeaderValue::from_static( "127.0.0.1" ) );
		loop {
			let idle = self.idle().pop();
			let Some( mut sender ) = idle else { break };
			if sender.ready().await.is_err() {
				continue;
			}
			// The host can close it at this very moment. Then the request was not sent.
			match sender.try_send_request( request ).await {
				Ok( response ) => {
					self.keep( sender , &response );
					return Ok( response );
				}
				Err( mut error ) => match error.take_message() {
					Some( unsent ) => request = unsent ,
					None => return Err( error.into_error().into() ) ,
				} ,
			}
		}
		let stream: Box<dyn Stream> = match &self.doors.host {
			Some( door ) => Box::new( UnixStream::connect( door ).await? ) ,
			None => {
				let uri: Uri = address.parse().context( "the address of the host" )?;
				let place = uri.authority().context( "the address of the host" )?;
				Box::new( TcpStream::connect( place.as_str() ).await? )
			}
		};
		let mut sender = open( stream ).await?;
		let response = sender.send_request( request ).await?;
		self.keep( sender , &response );
		Ok( response )
	}

	fn idle( &self ) -> std::sync::MutexGuard<'_ , Vec<SendRequest<Body>>> {
		// A panic cannot leave it half changed.
		self.idle.lock().unwrap_or_else( PoisonError::into_inner )
	}

	/// Keeps a connection for the next request, which waits until this answer is read. Events have no
	/// end, so nothing else can come on their connection.
	fn keep( &self , sender: SendRequest<Body> , response: &Response<Incoming> ) {
		if is_events( response ) {
			return;
		}
		let mut idle = self.idle();
		if idle.len() < MOST_IDLE {
			// The one that is used next is the one that was free for longest.
			idle.insert( 0 , sender );
		}
	}

	/// Sends a request to another site. Its address is in `to`, and only the path in the request.
	pub async fn site( &self , to: &Url , mut request: Request<Body> ) -> Result<Response<Incoming>> {
		let name = to.host_str().context( "the address has no name of a site" )?;
		let port = to.port_or_known_default().context( "the address has no port" )?;
		let place = match to.port() {
			Some( port ) => format!( "{name}:{port}" ) ,
			None => name.to_owned() ,
		};
		request.headers_mut().insert( HOST , HeaderValue::from_str( &place )? );
		let is_secret = to.scheme() == "https";
		let stream: Box<dyn Stream> = match &self.doors.outside {
			None => Box::new( TcpStream::connect( ( name , port ) ).await? ) ,
			Some( door ) => {
				let door = Box::new( UnixStream::connect( door ).await? );
				if !is_secret {
					// The proxy takes the whole address.
					*request.uri_mut() = to.as_str().parse()?;
					return Ok( open( door ).await?.send_request( request ).await? );
				}
				tunnel( door , &format!( "{name}:{port}" ) ).await?
			}
		};
		let stream: Box<dyn Stream> = if is_secret {
			let name = ServerName::try_from( name.to_owned() )?;
			Box::new( self.tls.connect( name , stream ).await? )
		} else {
			stream
		};
		Ok( open( stream ).await?.send_request( request ).await? )
	}
}

/// Begins HTTP on a connection, which goes on until its last answer is read.
async fn open( stream: Box<dyn Stream> ) -> Result<SendRequest<Body>> {
	let ( sender , connection ) = handshake( TokioIo::new( stream ) ).await?;
	let connection = connection.with_upgrades();
	tokio::spawn( async move { drop( connection.await ) } );
	Ok( sender )
}

/// Asks the proxy for a way to a site.
async fn tunnel( door: Box<dyn Stream> , place: &str ) -> Result<Box<dyn Stream>> {
	let request = Request::connect( place ).header( HOST , place ).body( Body::default() )?;
	let response = open( door ).await?.send_request( request ).await?;
	if !response.status().is_success() {
		bail!( "{}" , refusal( &response ).unwrap_or_else( || response.status().to_string() ) );
	}
	let stream = hyper::upgrade::on( response ).await?;
	Ok( Box::new( TokioIo::new( stream ) ) )
}

/// What the proxy said in the first line of its answer, which has no other sign of it.
pub fn refusal( response: &Response<Incoming> ) -> Option<String> {
	let reason = response.extensions().get::<ReasonPhrase>()?;
	Some( String::from_utf8_lossy( reason.as_bytes() ).into_owned() )
}

/// Whether an answer goes on with events, for as long as the lambda reads them.
pub fn is_events( response: &Response<Incoming> ) -> bool {
	let text = response.headers().get( CONTENT_TYPE ).and_then( |value| value.to_str().ok() );
	response.status().is_success()
		&& text.is_some_and( |text| text.starts_with( "text/event-stream" ) )
}
