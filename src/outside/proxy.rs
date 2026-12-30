//! The HTTP side of the proxy. A client asks for a page with its whole address, or for a tunnel
//! with `CONNECT`. What goes through a tunnel is looked at too: its first bytes have to be TLS
//! for the same site, or else it is plain HTTP, and then every request in it is checked.

use std::convert::Infallible;
use std::io::Cursor;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use http_body_util::{ Either , Full };
use hyper::body::Incoming;
use hyper::ext::ReasonPhrase;
use hyper::header::{
	CONNECTION , CONTENT_LENGTH , CONTENT_TYPE , HOST , HeaderName , HeaderValue , TRANSFER_ENCODING ,
	UPGRADE ,
};
use hyper::http::uri::{ Authority , PathAndQuery };
use hyper::service::service_fn;
use hyper::upgrade::on as upgraded;
use hyper::{ HeaderMap , Method , Request , Response , StatusCode , Uri , Version , client , server };
use hyper_util::rt::{ TokioIo , TokioTimer };
use tokio::io::{ AsyncRead , AsyncReadExt as _ , AsyncWrite , AsyncWriteExt as _ , copy , join , split };
use tokio::sync::{ OwnedSemaphorePermit , Semaphore };
use tokio::time::timeout;

use super::exits::Way;
use super::hello::{ FIRST_BYTE , Hello , read };
use super::hosts::read_port;
use super::meter::Metered;
use super::{ Outside , Target };
use crate::config::is_host_name;
use crate::encryption::Uuid;

type Body = Either<Full<Bytes> , Incoming>;

/// How long a client can take to say what it wants, on a new connection and in a tunnel.
const FIRST_WAIT: Duration = Duration::from_secs( 75 );

/// The most bytes of headers, and of the first message in a tunnel.
const MOST_HEADERS: usize = 64 * 1024;
const MOST_HELLO: usize = 32 * 1024;

/// What is only about one connection, and so not for the next one. `Connection` can name more.
const OF_CONNECTION: [ &str; 10 ] = [
	"connection" ,
	"expect" ,
	"keep-alive" ,
	"proxy-authenticate" ,
	"proxy-authorization" ,
	"proxy-connection" ,
	"te" ,
	"trailer" ,
	"transfer-encoding" ,
	"upgrade" ,
];

/// Why a request goes nowhere.
#[ derive( Debug ) ]
pub struct Refusal {
	status: StatusCode ,
	text: String ,
	/// Whether the owner should know, because a setting decided it.
	is_told: bool ,
}

impl Refusal {
	pub fn new( status: StatusCode , text: String ) -> Self {
		Self { status , text , is_told: false }
	}

	pub fn told( text: String ) -> Self {
		Self { status: StatusCode::FORBIDDEN , text , is_told: true }
	}

	fn bad( text: &str ) -> Self {
		Self::new( StatusCode::BAD_REQUEST , text.to_owned() )
	}
}

/// One connection of a sandbox.
#[ derive( Clone ) ]
struct Client {
	outside: Arc<Outside> ,
	from: Uuid ,
	/// The tunnel that its requests are in. All of them have to be for that site.
	tunnel: Option<Target> ,
	/// Its place among all connections and among those of its sandbox, which it has until the last part
	/// of it is over.
	place: Option<Arc<( OwnedSemaphorePermit , Option<OwnedSemaphorePermit> )>> ,
}

impl Outside {
	/// Answers one connection until it ends. `from` is the sandbox that it comes from.
	pub async fn serve(
		self: Arc<Self> ,
		stream: impl AsyncRead + AsyncWrite + Unpin + Send + 'static ,
		from: Uuid ,
	) {
		let way = self.exits.find( from );
		let own = way.map( |way| Arc::clone( &way.all ).try_acquire_owned() ).transpose();
		let place = own.and_then( |own| Ok( ( Arc::clone( &self.open ).try_acquire_owned()? , own ) ) );
		let place = place.ok().map( Arc::new );
		Client { outside: self , from , tunnel: None , place }.serve( stream ).await;
	}
}

impl Client {
	// The answer to a request can be another connection to serve, so its type would hold itself.
	fn serve(
		self ,
		stream: impl AsyncRead + AsyncWrite + Unpin + Send + 'static ,
	) -> Pin<Box<dyn Future<Output = ()> + Send>> {
		let mut http = server::conn::http1::Builder::new();
		http.timer( TokioTimer::new() )
			.header_read_timeout( FIRST_WAIT )
			.max_header_size( MOST_HEADERS );
		// Without a place, it gets one answer that says so.
		http.keep_alive( self.place.is_some() );
		let service = service_fn( move |request| {
			let client = self.clone();
			async move { Ok::<_ , Infallible>( client.answer( request ).await ) }
		});
		let connection = http.serve_connection( TokioIo::new( stream ) , service ).with_upgrades();
		// One that breaks is the other side's business.
		Box::pin( async move { drop( connection.await ) } )
	}

	async fn answer( &self , request: Request<Incoming> ) -> Response<Body> {
		self.pass_on( request ).await.unwrap_or_else( |refusal| {
			if refusal.is_told {
				self.outside.exits.refused( self.from , &refusal.text );
			}
			let mut response = Response::new( Either::Left( Full::from( refusal.text.clone() ) ) );
			*response.status_mut() = refusal.status;
			let kind = HeaderValue::from_static( "text/plain; charset=utf-8" );
			response.headers_mut().insert( CONTENT_TYPE , kind );
			// Most programs show this line and nothing else when they get no tunnel.
			if let Ok( reason ) = ReasonPhrase::try_from( refusal.text ) {
				response.extensions_mut().insert( reason );
			}
			response
		})
	}

	async fn pass_on( &self , mut request: Request<Incoming> ) -> Result<Response<Body> , Refusal> {
		if self.place.is_none() {
			let text = "too many connections are open to other sites".to_owned();
			return Err( Refusal::new( StatusCode::SERVICE_UNAVAILABLE , text ) );
		}
		let target = self.target_of( &request )?;
		let way = self.check( &target )?;
		let place = match way.open.clone().map( Semaphore::try_acquire_owned ) {
			None => None ,
			Some( Ok( place ) ) => Some( place ) ,
			Some( Err( _ ) ) => {
				let text = "this lambda has too many connections open".to_owned();
				return Err( Refusal::new( StatusCode::SERVICE_UNAVAILABLE , text ) );
			}
		};
		let stream = Metered::new( self.outside.connect( &target ).await? , way , place );
		if request.method() != Method::CONNECT {
			return self.forward( request , &target , stream ).await;
		}
		let inside = upgraded( &mut request );
		let client = Self { tunnel: Some( target ) , ..self.clone() };
		tokio::spawn( async move {
			if let Ok( inside ) = inside.await {
				client.dig( TokioIo::new( inside ) , stream ).await;
			}
		});
		Ok( Response::new( Either::Left( Full::default() ) ) )
	}

	/// Finds out where a request wants to go.
	fn target_of( &self , request: &Request<Incoming> ) -> Result<Target , Refusal> {
		let ( uri , is_connect ) = ( request.uri() , request.method() == Method::CONNECT );
		let Some( tunnel ) = &self.tunnel else {
			let whole =
				uri.authority().filter( |_| is_connect || uri.scheme_str() == Some( "http" ) );
			let help = "this is a proxy. It takes CONNECT, and whole addresses with http://";
			let authority = whole.ok_or_else( || Refusal::bad( help ) )?;
			return Target::read( authority , ( !is_connect ).then_some( 80 ) );
		};
		if is_connect {
			return Err( Refusal::bad( "there is no tunnel in a tunnel" ) );
		}
		// Every place that names a site has to name this one.
		let mut names = Vec::new();
		for host in request.headers().get_all( HOST ) {
			let host = host.to_str().ok().and_then( |host| host.parse().ok() );
			names.push( host.ok_or_else( || Refusal::bad( "the Host header is no name" ) )? );
		}
		if names.len() != 1 {
			return Err( Refusal::bad( "a request needs one Host header" ) );
		}
		names.extend( uri.authority().cloned() );
		for name in &names {
			self.is_same(
				tunnel ,
				&Target::read( name , Some( 80 ) )?.to_string() ,
				&tunnel.to_string() ,
			)?;
		}
		Ok( tunnel.clone() )
	}

	/// Checks that what is in a tunnel is for its site.
	fn is_same( &self , tunnel: &Target , found: &str , wanted: &str ) -> Result<() , Refusal> {
		if found == wanted {
			return Ok( () );
		}
		let name = &tunnel.name;
		Err( Refusal::told( format!(
			"site_not_allowed: {found} was asked for in a tunnel to {name}"
		)))
	}

	fn check( &self , target: &Target ) -> Result<Arc<Way> , Refusal> {
		let way = self.outside.exits.find( self.from ).ok_or_else( || {
			Refusal::new( StatusCode::FORBIDDEN , "this sandbox has ended".to_owned() )
		})?;
		let whose = &way.whose;
		if whose.hosts.have( &target.name , target.port ) {
			return Ok( way );
		}
		if whose.hosts.are_any() {
			return Err( Refusal::told( format!(
				"site_not_allowed: {target} has another port than 80 or 443, and {} is any" ,
				whose.list
			)));
		}
		Err( Refusal::told( format!(
			"site_not_allowed: {} is not in {}" ,
			target.to_string().trim_end_matches( ":443" ) ,
			whose.list
		)))
	}

	/// Sends one request on, over a connection of its own.
	async fn forward(
		&self ,
		mut request: Request<Incoming> ,
		target: &Target ,
		stream: Metered ,
	) -> Result<Response<Body> , Refusal> {
		let failed = |_| {
			let text = format!( "{} gave no answer that can be read" , target.name );
			Refusal::new( StatusCode::BAD_GATEWAY , text )
		};
		let ( mut sender , connection ) =
			client::conn::http1::handshake( TokioIo::new( stream ) ).await.map_err( failed )?;
		// It ends with the answer.
		tokio::spawn( connection.with_upgrades() );

		let asks = |headers: &HeaderMap| {
			headers
				.get( UPGRADE )
				.is_some_and( |to| to.as_bytes().eq_ignore_ascii_case( b"websocket" ) )
		};
		// Nothing else is let through, because it could hold requests that nobody checks.
		let inside = asks( request.headers() ).then( || upgraded( &mut request ) );
		let path = request.uri().path_and_query().cloned();
		*request.uri_mut() = Uri::from( path.unwrap_or_else( || PathAndQuery::from_static( "/" ) ) );
		*request.version_mut() = Version::HTTP_11;
		let headers = request.headers_mut();
		if headers.contains_key( TRANSFER_ENCODING ) {
			headers.remove( CONTENT_LENGTH );
		}
		clean( headers );
		let host = HeaderValue::from_str( &target.to_string() );
		headers.insert( HOST , host.map_err( |_| Refusal::bad( "the name is not one of a site" ) )? );
		if inside.is_some() {
			keep_upgrade( headers );
		}
		let mut response = sender.send_request( request ).await.map_err( failed )?;

		let is_open = response.status() == StatusCode::SWITCHING_PROTOCOLS;
		if is_open {
			let Some( inside ) = inside.filter( |_| asks( response.headers() ) ) else {
				let text = format!( "{} changed to something else than WebSocket" , target.name );
				return Err( Refusal::new( StatusCode::BAD_GATEWAY , text ) );
			};
			let ( there , place ) = ( upgraded( &mut response ) , self.place.clone() );
			tokio::spawn( async move {
				if let ( Ok( inside ) , Ok( there ) ) = tokio::join!( inside , there ) {
					splice( TokioIo::new( inside ) , TokioIo::new( there ) ).await;
				}
				drop( place );
			});
		}
		clean( response.headers_mut() );
		if is_open {
			keep_upgrade( response.headers_mut() );
		}
		Ok( response.map( Either::Right ) )
	}

	/// Joins the two sides of a tunnel once its first bytes are good.
	async fn dig(
		self ,
		mut inside: impl AsyncRead + AsyncWrite + Unpin + Send + 'static ,
		mut there: Metered ,
	) {
		let Some( target ) = &self.tunnel else { return };
		let mut first = Vec::new();
		let reading = async {
			loop {
				// A client that leaves has said nothing.
				if !matches!( inside.read_buf( &mut first ).await , Ok( 1.. ) ) {
					return None;
				}
				if first[ 0 ] != FIRST_BYTE {
					return Some( None );
				}
				match read( &first ) {
					Hello::More if first.len() < MOST_HELLO => {}
					Hello::For( name ) => return Some( Some( name ) ) ,
					Hello::More | Hello::Wrong => {
						return Some( Some( "something without a name".to_owned() ) );
					}
				}
			}
		};
		let Ok( Some( name ) ) = timeout( FIRST_WAIT , reading ).await else { return };
		let Some( name ) = name else {
			drop( there );
			let ( reader , writer ) = split( inside );
			return self.serve( join( Cursor::new( first ).chain( reader ) , writer ) ).await;
		};
		// There is no answer that a client of TLS could read, so it only sees the end.
		if let Err( refusal ) = self.is_same( target , &name , &target.name ) {
			return self.outside.exits.refused( self.from , &refusal.text );
		}
		if there.write_all( &first ).await.is_ok() {
			splice( inside , there ).await;
		}
	}
}

impl Target {
	/// Reads the part of an address with the name and the port. Without a `usual` port, there
	/// has to be one.
	fn read( authority: &Authority , usual: Option<u16> ) -> Result<Self , Refusal> {
		let ( name , port ) = match authority.as_str().rsplit_once( ':' ) {
			None => ( authority.as_str() , usual ) ,
			Some( ( name , port ) ) => ( name , read_port( port ) ) ,
		};
		let name = name.to_ascii_lowercase();
		// This also refuses every way to write an address in place of a name.
		if !is_host_name( &name ) {
			return Err( Refusal::told(
				"site_not_allowed: only the name of a site is allowed, and no address"
					.to_owned() ,
			));
		}
		let port = port.ok_or_else( || Refusal::bad( "a port is missing, or it is none" ) )?;
		Ok( Self { name , port } )
	}
}

/// As in a `Host` header.
impl std::fmt::Display for Target {
	fn fmt( &self , out: &mut std::fmt::Formatter<'_> ) -> std::fmt::Result {
		match self.port {
			80 => out.write_str( &self.name ) ,
			port => write!( out , "{}:{port}" , self.name ) ,
		}
	}
}

/// Takes out the headers that are only about the connection they came on.
fn clean( headers: &mut HeaderMap ) {
	let named: Vec<HeaderName> = headers
		.get_all( CONNECTION )
		.iter()
		.filter_map( |value| value.to_str().ok() )
		.flat_map( |value| value.split( ',' ) )
		.filter_map( |name| name.trim().parse().ok() )
		.collect();
	named.iter().for_each( |name| drop( headers.remove( name ) ) );
	OF_CONNECTION.iter().for_each( |name| drop( headers.remove( *name ) ) );
}

fn keep_upgrade( headers: &mut HeaderMap ) {
	headers.insert( CONNECTION , HeaderValue::from_static( "upgrade" ) );
	headers.insert( UPGRADE , HeaderValue::from_static( "websocket" ) );
}

/// Passes bytes on in both directions until one of the two sides has ended. The program in the
/// sandbox closes both at once too, so there is nothing to wait for after that.
async fn splice(
	inside: impl AsyncRead + AsyncWrite + Unpin ,
	there: impl AsyncRead + AsyncWrite + Unpin ,
) {
	let ( ( mut from_inside , mut to_inside ) , ( mut from_there , mut to_there ) ) =
		( split( inside ) , split( there ) );
	tokio::select! {
		_ = copy( &mut from_inside , &mut to_there ) => {}
		_ = copy( &mut from_there , &mut to_inside ) => {}
	}
	let _ = tokio::join!( to_inside.shutdown() , to_there.shutdown() );
}
