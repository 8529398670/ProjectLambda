//! The HTTP side of the host: addresses, headers and rate limits. What a request
//! means is decided elsewhere.

mod api;
mod body;
mod contents;
mod downloads;
mod files;
mod headers;
mod health;
mod hooks;
mod icon;
mod lambdas;
mod limits;
pub( crate ) use limits::Limits;
mod listener;
mod mcp;
mod patient;
#[ cfg( feature = "portal" ) ]
mod portal;
mod saved;
mod sealed;
mod tested;
#[ cfg( test ) ]
mod tests;

use std::collections::HashMap;
use std::convert::Infallible;
use std::net::{ IpAddr , SocketAddr };
use std::sync::{ Arc , Mutex , PoisonError , Weak };
use std::time::{ Duration , Instant };

use bytes::Bytes;
use hyper::body::Incoming;
use hyper::header::{ ALLOW , CONTENT_TYPE , HOST , HeaderValue , ORIGIN , RETRY_AFTER };
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{ HeaderMap , Method , Request , StatusCode };
use hyper_util::rt::{ TokioIo , TokioTimer };
use hyper_util::server::graceful::GracefulShutdown;
use tokio::net::TcpListener;
use tokio::sync::{ OwnedSemaphorePermit , Semaphore , TryAcquireError };
use tokio::task::spawn_blocking;
use tokio::time::{ sleep , timeout };

#[ cfg( feature = "portal" ) ]
pub( crate ) use files::decode;
pub use files::{ Files , OWN_FILES , own_texts , script_library };
pub( crate ) use headers::INCOMING_PREFIX;
pub use health::check_health;
pub use lambdas::{ ForLambdas , serve_lambdas };
#[ cfg( feature = "portal" ) ]
pub use portal::SIGN_IN as PORTAL_SIGN_IN;

use crate::apps::Apps;
use crate::backup::Backups;
use crate::config::Settings;
use crate::connection::Connections;
use crate::encryption::{ BoxKey , Uuid };
use crate::export::Moving;
use crate::log;
use crate::mcp::{ self as claude , Mcp };
use crate::outside::Hosts;
use crate::releases::Engine;
use crate::room::{ Asker , Part };
use crate::update::Door;
use crate::wire::{ Dispatcher , Failure , SignedIn , Site };
use body::Body;
use files::Page;
use headers::{ PathKind , kind_of , let_client , set_headers };
use limits::visitor_of;
use listener::Listener;
use patient::{ Patience , Patient };

type Response = hyper::Response<Body>;

/// Leaves room for the cookies of other sites on the domain.
const HEADER_LIMIT: usize = 16 * 1024;

/// How long a connection can take to send its headers, and how long it can stay
/// open without a request. Otherwise a few stalled ones hold their sockets until
/// there are none left.
const HEADER_WAIT: Duration = Duration::from_secs( 75 );

/// How long a stop waits for requests to finish. It has to be shorter than what
/// `docker stop` allows.
const DRAIN_WAIT: Duration = Duration::from_secs( 10 );

/// When someone can come again who found the host closed.
const WHILE_CLOSED: Duration = Duration::from_secs( 2 );

/// How many threads can wait for the disk or for a lambda at the same time. Each
/// counts as a process in the container, which has a limit on them.
pub const THREADS: usize = 64;

/// How many of them can answer people who are signed in, and lambdas. The others wait without a
/// thread, so that signing in always has some.
const FOR_KNOWN: usize = 36;
const FOR_LAMBDAS: usize = 12;
/// How many one browser gets of those, and how many all browsers of one person, so that nobody can
/// keep the others from theirs.
const FOR_ONE: usize = 16;
const FOR_PERSON: usize = 32;
/// How many can answer sealed requests of whoever is not signed in, such as people with a link.
const FOR_VISITORS: usize = 6;
/// How many can answer what comes in for webhooks, and how many of those where the answer is that of
/// a lambda, which can take long.
const FOR_HOOKS: usize = 4;
const FOR_ANSWERS: usize = 4;
/// How many requests of one webhook the host reads and answers at once, and for one that waits for
/// its lambda. So whoever knows an address is only in the way of that one.
const FOR_ONE_HOOK: usize = 4;
const FOR_ONE_THAT_WAITS: usize = 2;
const _: () =
	assert!( FOR_KNOWN + FOR_LAMBDAS + FOR_VISITORS + FOR_HOOKS + FOR_ANSWERS + 2 <= THREADS );

/// How many requests a minute one visitor address gets for whoever is not signed in.
const GENERAL_LIMIT: u32 = 600;
/// How many requests a minute one visitor address gets for the files of the shell, the library and
/// pages. The shell alone has about 90 and a browser asks for each when it opens a page, so the
/// general limit would leave a blank page after a few of them. They are in memory and cost little.
const FILES_LIMIT: u32 = 6000;

/// Answers every request to the host.
pub struct Server {
	settings: Settings ,
	dispatcher: Arc<Dispatcher> ,
	connections: Connections ,
	files: Arc<Files> ,
	apps: Arc<Apps> ,
	/// Takes what other services send to lambdas.
	incoming: Option<Arc<crate::hooks::Incoming>> ,
	/// Takes the webhooks of repos.
	engine: Option<Arc<Engine>> ,
	/// Takes the reports of the restore test.
	backups: Option<Arc<Backups>> ,
	/// Answers Claude.
	mcp: Option<Arc<Mcp>> ,
	/// Has the exports that can be downloaded.
	moving: Option<Arc<Moving>> ,
	/// The slug of the only app there is, if this host came with one.
	only_app: Option<String> ,
	#[ cfg( feature = "portal" ) ]
	portal: Option<Arc<crate::portal::Portal>> ,
	/// Nobody gets in while it is closed.
	door: Arc<Door> ,
	limits: Limits ,
	/// For the threads that answer people who are signed in.
	turns: Arc<Semaphore> ,
	visitor_turns: Arc<Semaphore> ,
	hook_turns: Arc<Semaphore> ,
	/// For those that wait for a lambda.
	answer_turns: Arc<Semaphore> ,
	/// What all of them together take of the memory for those who are signed in.
	hook_part: Part ,
	/// Those of each webhook that has requests open.
	each_hook: Mutex<HashMap<Uuid , Weak<hooks::OfHook>>> ,
	/// Of each person and each session that has requests open.
	ones: Mutex<HashMap<Uuid , One>> ,
	/// The streams of each address from which people come with links, and of all of those.
	visitors: Mutex<HashMap<String , Arc<Semaphore>>> ,
	visitor_streams: Arc<Semaphore> ,
}

/// What one browser or API key can use, or one person, so that they are not in the way of the others.
#[ derive( Clone ) ]
struct One {
	/// The person.
	asker: Asker ,
	/// First its own, then those of the person.
	turns: Vec<Arc<Semaphore>> ,
	part: Part ,
	/// The streams that it can have open, in the same order.
	streams: Vec<Arc<Semaphore>> ,
}

impl One {
	fn of_person( person: Uuid ) -> Self {
		Self {
			asker: Asker::of( person ) ,
			turns: vec![ Arc::new( Semaphore::new( FOR_PERSON ) ) ] ,
			part: Part::default() ,
			streams: vec![ Arc::new( Semaphore::new( sealed::MOST_STREAMS_OF_PERSON ) ) ] ,
		}
	}

	/// One browser of a person.
	fn below( &self ) -> Self {
		let mut turns = vec![ Arc::new( Semaphore::new( FOR_ONE ) ) ];
		turns.extend( self.turns.iter().cloned() );
		let mut streams = vec![ Arc::new( Semaphore::new( sealed::MOST_STREAMS ) ) ];
		streams.extend( self.streams.iter().cloned() );
		Self { asker: self.asker , turns , part: self.part.below() , streams }
	}

	fn is_used( &self ) -> bool {
		self.part.is_used()
			|| Arc::strong_count( &self.turns[ 0 ] ) > 1
			|| Arc::strong_count( &self.streams[ 0 ] ) > 1
	}

	/// A place for one more stream, if there is one.
	fn stream( &self ) -> Result<Vec<OwnedSemaphorePermit> , TryAcquireError> {
		self.streams.iter().map( |all| Arc::clone( all ).try_acquire_owned() ).collect()
	}
}

impl Server {
	#[ must_use ]
	pub fn new(
		settings: Settings ,
		dispatcher: Arc<Dispatcher> ,
		key: BoxKey ,
		files: Arc<Files> ,
		apps: Arc<Apps> ,
	) -> Self {
		let main = settings.address.clone();
		let connections =
			Connections::new( key , Arc::clone( &dispatcher ) , main , settings.call_size );
		let turns = Arc::new( Semaphore::new( FOR_KNOWN ) );
		Self {
			settings ,
			dispatcher ,
			connections ,
			files ,
			apps ,
			incoming: None ,
			engine: None ,
			mcp: None ,
			backups: None ,
			moving: None ,
			only_app: None ,
			#[ cfg( feature = "portal" ) ]
			portal: None ,
			door: Arc::default() ,
			limits: Limits::default() ,
			turns ,
			visitor_turns: Arc::new( Semaphore::new( FOR_VISITORS ) ) ,
			hook_turns: Arc::new( Semaphore::new( FOR_HOOKS ) ) ,
			answer_turns: Arc::new( Semaphore::new( FOR_ANSWERS ) ) ,
			hook_part: Part::default() ,
			each_hook: Mutex::default() ,
			ones: Mutex::default() ,
			visitors: Mutex::default() ,
			visitor_streams: Arc::new( Semaphore::new( sealed::MOST_STREAMS_OF_VISITORS ) ) ,
		}
	}

	/// Has webhooks reach the releases.
	#[ must_use ]
	pub fn with_engine( mut self , engine: Arc<Engine> ) -> Self {
		self.engine = Some( engine );
		self
	}

	/// Has incoming webhooks reach their lambdas.
	#[ must_use ]
	pub fn with_hooks( mut self , incoming: Arc<crate::hooks::Incoming> ) -> Self {
		self.incoming = Some( incoming );
		self
	}

	/// Lets Claude in with the keys of connectors.
	#[ must_use ]
	pub fn with_mcp( mut self , mcp: Arc<Mcp> ) -> Self {
		self.mcp = Some( mcp );
		self
	}

	/// Has the reports of the restore test reach the backups.
	#[ must_use ]
	pub fn with_backups( mut self , backups: Arc<Backups> ) -> Self {
		self.backups = Some( backups );
		self
	}

	/// Has exports be downloaded.
	#[ must_use ]
	pub fn with_moving( mut self , moving: Arc<Moving> ) -> Self {
		self.moving = Some( moving );
		self
	}

	/// Has only the addresses of this app and those of the host be there.
	#[ must_use ]
	pub fn with_only_app( mut self , slug: Option<&str> ) -> Self {
		self.only_app = slug.map( str::to_owned );
		self
	}

	/// Has the portal be answered.
	#[ cfg( feature = "portal" ) ]
	#[ must_use ]
	pub fn with_portal( mut self , portal: Arc<crate::portal::Portal> ) -> Self {
		self.portal = Some( portal );
		self
	}

	/// Has an update of the host decide who gets in.
	#[ must_use ]
	pub fn with_door( mut self , door: Arc<Door> ) -> Self {
		self.door = door;
		self
	}

	/// What the requests of this browser or API key use together.
	fn one_of( &self , signed_in: SignedIn ) -> One {
		let mut all = self.ones.lock().unwrap_or_else( PoisonError::into_inner );
		all.retain( |_ , one| one.is_used() );
		let person = all
			.entry( signed_in.person )
			.or_insert_with( || One::of_person( signed_in.person ) )
			.clone();
		all.entry( signed_in.session ).or_insert_with( || person.below() ).clone()
	}

	/// What a request has to wait for before it gets a thread. Without `one` it is of a visitor.
	fn turns_of( &self , one: Option<&One> ) -> Vec<Arc<Semaphore>> {
		// Its own first, or those that wait for it would hold what others need.
		let own = one.map( |one| one.turns.clone() ).unwrap_or_default();
		let all = if one.is_none() { &self.visitor_turns } else { &self.turns };
		own.into_iter().chain( [ Arc::clone( all ) ] ).collect()
	}

	/// Answers until `stop` ends, and then waits for open requests to finish.
	pub async fn serve( self: Arc<Self> , listener: TcpListener , stop: impl Future<Output = ()> ) {
		serve( listener , stop , move |peer , request| Arc::clone( &self ).answer( peer , request ) ).await;
	}

	async fn answer( self: Arc<Self> , peer: SocketAddr , request: Request<Incoming> ) -> Response {
		let path = request.uri().path().to_owned();
		let visitor = visitor_of( self.address_of( peer , request.headers() ) );
		let site = self.site_of( request.headers() );
		let is_known = site.is_some();
		let site = site.unwrap_or_else( || Site::main( self.settings.address.clone() ) );
		let client = self.client_of( &path , &site , request.headers() ).filter( |_| is_known );
		let is_preflight = client.is_some() && request.method() == Method::OPTIONS;
		// Who sends a sealed message is only known once it is read.
		let wait = if sealed::is_sealed( &path ) {
			None
		} else {
			match kind_of( &path , &site ) {
				PathKind::ShellPage | PathKind::Other => self.count_visit( &visitor ) ,
				_ => self.count_file( &visitor ) ,
			}
		};
		// An app's shell has nothing to send there.
		let is_api = path == api::PATH && site.app.is_none();
		// Pages get their files through the sealed connection.
		let is_file = contents::is_file( &path ) && site.app.is_none();
		let connector = claude::app_of( &path ).filter( |_| site.app.is_none() );
		let connector = connector.and_then( |slug| Some( ( self.mcp.clone()? , slug ) ) );
		let inside = self.door.enter();
		let mut response = match wait.map( Failure::too_many_requests ) {
			// Whoever watches the host asks for it by its number.
			_ if !is_known && path != health::PATH => plain( StatusCode::NOT_FOUND ) ,
			// It gives nothing away, and what comes after it is counted.
			_ if is_preflight => nothing() ,
			_ if inside.is_none() && path != health::PATH => {
				self.closed( &path , &site , request.method() )
			}
			// Only a sealed answer is believed there, so it gives one of its own.
			_ if sealed::is_sealed( &path ) => {
				self.clone().sealed( visitor , site.clone() , request ).await
			}
			#[ cfg( feature = "portal" ) ]
			_ if portal::is_for_it( &path ) && site.app.is_none() && self.portal.is_some() => {
				let portal = self.portal.as_ref().expect( "it was just there" );
				portal::answer( portal , wait , request ).await
			}
			Some( failure )
				if is_api || is_file || connector.is_some() || path == sealed::CONNECT_PATH =>
			{
				api::failed( failure )
			}
			Some( failure ) => too_many( &failure ) ,
			None if connector.is_some() => {
				let ( mcp , slug ) = connector.expect( "it was just there" );
				self.clone().claude( &mcp , slug , ( visitor , site.clone() ) , request ).await
			}
			None if is_api => self.clone().api( visitor , site.clone() , request ).await ,
			None if is_file => self.clone().file( visitor , site.clone() , request ).await ,
			None if path == sealed::CONNECT_PATH => self.clone().connect( &site , request ).await ,
			None if path == tested::PATH && site.app.is_none() && self.backups.is_some() => {
				let backups = self.backups.as_ref().expect( "it was just there" );
				tested::answer( backups , request ).await
			}
			None if hooks::is_incoming( &path )
				&& site.app.is_none()
				&& self.incoming.is_some() =>
			{
				self.take_hook( &visitor , &path , request ).await
			}
			None => match ( &self.engine , hooks::repo_of( &path ) ) {
				( Some( engine ) , Some( repo ) ) if site.app.is_none() => {
					hooks::answer( engine , repo , request ).await
				}
				_ => self.clone().get( &path , &site , &request ).await ,
			} ,
		};
		let hosts = response.extensions_mut().remove::<Hosts>().unwrap_or_default();
		set_headers( response.headers_mut() , &path , &site , self.settings.https , &hosts );
		if let Some( origin ) = client {
			let_client( response.headers_mut() , &origin , is_preflight );
		}
		response
	}

	/// Where a request came from, if a client of an app runs there and this address is for those.
	fn client_of( &self , path: &str , site: &Site , headers: &HeaderMap ) -> Option<String> {
		let is_for_them = [ api::PATH , sealed::KEY_PATH , sealed::CONNECT_PATH ].contains( &path )
			|| sealed::is_sealed( path );
		let origin =
			api::text_of( headers , &ORIGIN ).filter( |_| is_for_them && site.app.is_none() )?;
		self.dispatcher.has_client_at( &origin ).then_some( origin )
	}

	/// Counts a request for the address it came from. Those of somebody who is signed in count for
	/// them instead, or one person could use up what everybody in the same house has.
	fn count_visit( &self , visitor: &str ) -> Option<Duration> {
		self.limits.take( "general" , visitor , GENERAL_LIMIT , Instant::now() )
	}

	/// Counts a request for a file, which nobody can be known by.
	fn count_file( &self , visitor: &str ) -> Option<Duration> {
		self.limits.take( "files" , visitor , FILES_LIMIT , Instant::now() )
	}

	/// What everyone gets while another version takes over. A browser that opens a page comes
	/// again by itself.
	fn closed( &self , path: &str , site: &Site , method: &Method ) -> Response {
		let failure = Failure::updating( WHILE_CLOSED );
		if method != Method::GET && method != Method::HEAD {
			return api::failed( failure );
		}
		let mut response = match kind_of( path , site ) {
			PathKind::ShellPage => self.files.closed_page() ,
			_ => plain( StatusCode::SERVICE_UNAVAILABLE ) ,
		};
		set_retry( response.headers_mut() , &failure );
		response
	}

	/// The address that a request was sent to, if it is the host's or that of an app.
	/// Everything that depends on it asks here. The name is believed, because only the
	/// tunnel reaches the port.
	fn site_of( &self , headers: &HeaderMap ) -> Option<Site> {
		let mut names = headers.get_all( HOST ).iter();
		let ( Some( name ) , None ) = ( names.next() , names.next() ) else { return None };
		let name = name.to_str().ok()?.to_ascii_lowercase();
		let ( scheme , port ) =
			if self.settings.https { ( "https" , ":443" ) } else { ( "http" , ":80" ) };
		let address = format!( "{scheme}://{}" , name.strip_suffix( port ).unwrap_or( &name ) );
		if address == self.settings.address {
			return Some( Site::main( address ) );
		}
		self.apps.site_at( &address )
	}

	/// Answers everything but the API. None of it changes anything or takes a body.
	async fn get(
		self: Arc<Self> ,
		path: &str ,
		site: &Site ,
		request: &Request<Incoming> ,
	) -> Response {
		if !matches!( *request.method() , Method::GET | Method::HEAD ) {
			let mut response = plain( StatusCode::METHOD_NOT_ALLOWED );
			response.headers_mut().insert( ALLOW , HeaderValue::from_static( "GET, HEAD" ) );
			return response;
		}
		match kind_of( path , site ) {
			_ if path == health::PATH => text( StatusCode::OK , "ok" ) ,
			// Programs look there for ways to sign in, and must not take the shell for one.
			_ if path.starts_with( "/.well-known/" ) => plain( StatusCode::NOT_FOUND ) ,
			_ if path == sealed::KEY_PATH => self.host_key() ,
			_ if [ icon::MANIFEST_PATH , icon::PICTURE_PATH ].contains( &path ) => {
				self.icon( path , site.clone() , request ).await
			}
			_ if path.starts_with( downloads::PATH ) && site.app.is_none() => match &self.moving {
				Some( moving ) => {
					downloads::answer( moving , path , request.method() , request.headers() ).await
				}
				None => plain( StatusCode::NOT_FOUND ) ,
			} ,
			PathKind::ShellPage if site.app.is_none() && !self.can_be_there( path ) => {
				plain( StatusCode::NOT_FOUND )
			}
			// The same at every address, so an address says nothing about whether
			// there is an app.
			PathKind::ShellPage => self.files.shell_page( request.headers() ) ,
			PathKind::ShellFile | PathKind::Library | PathKind::Worker => self
				.files
				.own( path , request.uri().query() , request.headers() )
				.unwrap_or_else( || plain( StatusCode::NOT_FOUND ) ) ,
			PathKind::PageFile( start ) => {
				let name = &path[ start.len().. ];
				let secret = start.trim_end_matches( '/' ).rsplit( '/' ).next().unwrap_or_default();
				// The page itself, as a browser keeps it. No file has an empty name.
				let is_saved = name.is_empty() && request.uri().query() == Some( "saved" );
				match self.clone().page_of( secret.to_owned() , site.clone() , is_saved ).await {
					Ok( page ) => page
						.and_then( |page| page.answer( name , is_saved , request.headers() ) )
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

	/// Whether the shell has something for an address. Where there is only one app, everyone who
	/// can see the host knows which.
	fn can_be_there( &self , path: &str ) -> bool {
		let first = path.trim_start_matches( '/' ).split( '/' ).next().unwrap_or_default();
		self.only_app.as_ref().is_none_or( |slug| [ "" , "_host" , slug ].contains( &first ) )
	}

	/// Asks the database whose files a secret opens, away from the threads that
	/// answer everyone.
	async fn page_of(
		self: Arc<Self> ,
		secret: String ,
		site: Site ,
		is_saved: bool ,
	) -> anyhow::Result<Option<Arc<Page>>> {
		let find = move || {
			let Some( ( page , version ) ) = self.apps.page_of_secret( &secret , &site )? else {
				return Ok( None );
			};
			let page = self.files.page( version , || self.apps.load( page , version ) )?;
			if is_saved {
				page.save()?;
			}
			Ok( Some( page ) )
		};
		spawn_blocking( find ).await?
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
async fn serve<From: Listener , Answer>(
	listener: From ,
	stop: impl Future<Output = ()> ,
	answer: impl Fn( From::Peer , Request<Incoming> ) -> Answer + Clone + Send + 'static ,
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
		let accepted = match accepted {
			Ok( accepted ) => accepted ,
			Err( error ) => {
				// Such as too many open files. The next one may work.
				log!( "[error] a connection could not be taken: {error}" );
				sleep( Duration::from_millis( 100 ) ).await;
				continue;
			}
		};
		let ( answer , http , watcher ) = ( answer.clone() , http.clone() , connections.watcher() );
		tokio::spawn( async move {
			let greeted = timeout( HEADER_WAIT , From::greet( accepted ) ).await;
			let Ok( Some( ( stream , peer ) ) ) = greeted else { return };
			let patience = Patience::new( From::LEAVES );
			let stream = Patient::new( stream , patience.clone() );
			let service = service_fn( move |request| {
				let ( answered , patience ) = ( answer( peer , request ) , patience.clone() );
				async move {
					let answer = answered.await;
					// Only a piece at a time of a file is in memory.
					let is_file = matches!( answer.body() , Body::Stream { .. } );
					patience.set( if is_file { contents::LONGEST_REST } else { From::LEAVES } );
					Ok::<_ , Infallible>( answer )
				}
			});
			let connection = http.serve_connection( TokioIo::new( stream ) , service );
			// A connection that breaks is the other side's business.
			drop( watcher.watch( connection ).await );
		});
	}
	drop( listener );
	if timeout( DRAIN_WAIT , connections.shutdown() ).await.is_err() {
		log!( "[stop] some requests were still open" );
	}
}

fn text( status: StatusCode , body: &'static str ) -> Response {
	let mut response = Response::new( Bytes::from_static( body.as_bytes() ).into() );
	*response.status_mut() = status;
	let kind = HeaderValue::from_static( "text/plain; charset=utf-8" );
	response.headers_mut().insert( CONTENT_TYPE , kind );
	response
}

/// Answers that all is well, with nothing in it.
fn nothing() -> Response {
	let mut response = Response::new( Bytes::new().into() );
	*response.status_mut() = StatusCode::NO_CONTENT;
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
