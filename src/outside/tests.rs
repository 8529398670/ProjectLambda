use std::collections::HashMap;
use std::io::{ self , BufRead as _ , BufReader , Read as _ , Write as _ };
use std::net::{ IpAddr , SocketAddr };
use std::process::Command;
use std::sync::atomic::{ AtomicUsize , Ordering };
use std::sync::{ Arc , Mutex , OnceLock };
use std::thread;
use std::time::Duration;

use tokio::io::{ AsyncReadExt as _ , AsyncWriteExt as _ , DuplexStream , duplex };
use tokio::net::{ TcpListener , TcpStream };
use tokio::time::{ sleep , timeout };

use super::exits::MOST_OF_ONE;
use super::exits::Telling;
use super::hello::tests::{ hello , records };
use super::{ Exit , Exits , Home , Hosts , MOST_CONNECTIONS , Outside , Soon , Ways , Whose };
use crate::encryption::Uuid;

const PUBLIC: &str = "93.184.216.34";

/// The public address of where the tests are.
const HOME: &str = "93.184.216.99";

/// An internet of the tests' own. Every public address in it is one server on this machine,
/// which sends back what it got.
#[ derive( Default ) ]
pub struct Web {
	reached: Mutex<Vec<SocketAddr>> ,
	looked_up: AtomicUsize ,
}

impl Ways for Web {
	fn look_up( &self , name: &str ) -> Soon<Vec<IpAddr>> {
		let time = self.looked_up.fetch_add( 1 , Ordering::Relaxed );
		let addresses: &[ &str ] = match name.split( '.' ).next().unwrap() {
			"private" => &[ "192.168.1.1" ] ,
			"machine" => &[ "127.0.0.1" , "::1" ] ,
			"mapped" => &[ "::ffff:127.0.0.1" , "::ffff:10.0.0.1" ] ,
			"metadata" => &[ "169.254.169.254" ] ,
			"mixed" => &[ "10.0.0.1" , PUBLIC , "::1" ] ,
			"changes" if time > 0 => &[ "127.0.0.1" ] ,
			"home" => &[ HOME ] ,
			"empty" => &[] ,
			"none" => return Box::pin( async { Err( io::ErrorKind::NotFound.into() ) } ) ,
			_ => &[ PUBLIC ] ,
		};
		let addresses = addresses.iter().map( |one| one.parse().unwrap() ).collect();
		Box::pin( async { Ok( addresses ) } )
	}

	fn connect( &self , to: SocketAddr ) -> Soon<TcpStream> {
		self.reached.lock().unwrap().push( to );
		Box::pin( TcpStream::connect( ( "127.0.0.1" , origin() ) ) )
	}
}

/// The port of that server.
fn origin() -> u16 {
	static PORT: OnceLock<u16> = OnceLock::new();
	*PORT.get_or_init( || {
		let listener = std::net::TcpListener::bind( "127.0.0.1:0" ).unwrap();
		let port = listener.local_addr().unwrap().port();
		thread::spawn( move || {
			for stream in listener.incoming().flatten() {
				thread::spawn( move || drop( answer( stream ) ) );
			}
		});
		port
	})
}

fn answer( stream: std::net::TcpStream ) -> io::Result<()> {
	let ( mut from , mut to ) = ( BufReader::new( stream.try_clone()? ) , stream );
	if from.fill_buf()?.first() == Some( &22 ) {
		// It stands for a site with TLS.
		io::copy( &mut from , &mut to )?;
		return Ok( () );
	}
	let ( mut head , mut size ) = ( String::new() , 0 );
	while !head.ends_with( "\r\n\r\n" ) {
		let mut line = String::new();
		if from.read_line( &mut line )? == 0 {
			return Ok( () );
		}
		if let Some( value ) = line.to_ascii_lowercase().strip_prefix( "content-length:" ) {
			size = value.trim().parse().unwrap();
		}
		head.push_str( &line );
	}
	let path = head.split( ' ' ).nth( 1 ).unwrap();
	if path.ends_with( "changes" ) {
		let kind = path.trim_matches( '/' ).split( '-' ).next().unwrap();
		write!( to , "HTTP/1.1 101 Changes\r\nConnection: upgrade\r\nUpgrade: {kind}\r\n\r\n" )?;
		io::copy( &mut from , &mut to )?;
		return Ok( () );
	}
	if path == "/redirect" {
		let place = "http://private.example.com/";
		write!( to , "HTTP/1.1 302 Found\r\nLocation: {place}\r\nContent-Length: 0\r\n\r\n" )?;
		return Ok( () );
	}
	let mut body = vec![ 0; size ];
	from.read_exact( &mut body )?;
	let sent = head + str::from_utf8( &body ).unwrap();
	let gone = "Connection: X-Gone\r\nX-Gone: 1\r\nX-Stays: 1";
	write!( to , "HTTP/1.1 200 OK\r\n{gone}\r\nContent-Length: {}\r\n\r\n{sent}" , sent.len() )
}

/// A sandbox with its way out.
struct Sandbox {
	outside: Arc<Outside> ,
	web: Arc<Web> ,
	exits: Arc<Exits> ,
	id: Uuid ,
	exit: Option<Exit> ,
	told: Arc<Mutex<Vec<String>>> ,
	_telling: Telling ,
}

impl Sandbox {
	fn new( allowed: &[ &str ] ) -> Self {
		Self::with_private( allowed , &[] )
	}

	fn with_private( allowed: &[ &str ] , private: &[ &str ] ) -> Self {
		let mut hosts = Hosts::default();
		allowed.iter().for_each( |one| hosts.add( one ).unwrap() );
		Self::with( hosts , private , None )
	}

	fn with( hosts: Hosts , private: &[ &str ] , most_loaded: Option<u64> ) -> Self {
		let ( web , exits , id ) =
			( Arc::new( Web::default() ) , Arc::new( Exits::default() ) , Uuid::random() );
		let whose = Arc::new( Whose { most_loaded , ..Whose::lambda( "test/lambdas/out" , hosts ) } );
		let exit = Some( exits.add( id , whose ) );
		let private = private.iter().map( |one| one.parse().unwrap() ).collect();
		let outside =
			Outside::with_ways( Arc::clone( &exits ) , private , Home::at( HOME ) , web.clone() );
		let told = Arc::new( Mutex::new( Vec::new() ) );
		let telling = {
			let told = Arc::clone( &told );
			exits.tell( id , Arc::new( move |text| told.lock().unwrap().push( text.to_owned() ) ) )
		};
		Self { outside , web , exits , id , exit , told , _telling: telling }
	}

	fn connect( &self ) -> Connection {
		let ( here , there ) = duplex( 1000 );
		tokio::spawn( Arc::clone( &self.outside ).serve( there , self.id ) );
		Connection( here )
	}

	async fn ask( &self , request: &str ) -> Answer {
		self.connect().ask( request ).await
	}

	async fn get( &self , address: &str ) -> Answer {
		self.ask( &format!( "GET {address} HTTP/1.1\r\nHost: x\r\n\r\n" ) ).await
	}

	/// Opens a tunnel.
	async fn dig( &self , to: &str ) -> Connection {
		let mut connection = self.connect();
		let answer =
			connection.ask( &format!( "CONNECT {to} HTTP/1.1\r\nHost: {to}\r\n\r\n" ) ).await;
		assert_eq!( answer.status , 200 , "{to}: {}" , answer.body );
		connection
	}

	fn reached( &self ) -> Vec<String> {
		std::mem::take( &mut *self.web.reached.lock().unwrap() )
			.iter()
			.map( ToString::to_string )
			.collect()
	}

	fn told( &self ) -> Vec<String> {
		std::mem::take( &mut *self.told.lock().unwrap() )
	}
}

struct Connection( DuplexStream );

#[ derive( Debug ) ]
struct Answer {
	status: u16 ,
	head: String ,
	body: String ,
}

impl Connection {
	async fn write( &mut self , bytes: &[ u8 ] ) {
		self.0.write_all( bytes ).await.unwrap();
	}

	async fn ask( &mut self , request: &str ) -> Answer {
		self.write( request.as_bytes() ).await;
		let mut head = Vec::new();
		while !head.ends_with( b"\r\n\r\n" ) {
			head.push( self.0.read_u8().await.expect( "an answer" ) );
		}
		let head = String::from_utf8( head ).unwrap();
		let size = head.to_ascii_lowercase();
		let size = size.split( "content-length: " ).nth( 1 );
		let size = size.map_or( 0 , |rest| rest.split( "\r\n" ).next().unwrap().parse().unwrap() );
		let mut body = vec![ 0; size ];
		self.0.read_exact( &mut body ).await.unwrap();
		let status = head.split( ' ' ).nth( 1 ).unwrap().parse().unwrap();
		Answer { status , head , body: String::from_utf8( body ).unwrap() }
	}

	/// What comes before the connection ends.
	async fn rest( &mut self ) -> Vec<u8> {
		let mut rest = Vec::new();
		let reading = self.0.read_to_end( &mut rest );
		// One that breaks has ended too.
		let _ = timeout( Duration::from_secs( 10 ) , reading ).await.expect( "it ends" );
		rest
	}
}

#[ tokio::test ]
async fn a_request_to_a_site_on_the_list() {
	let sandbox = Sandbox::new( &[ "example.com" , "api.example.com:8443" ] );
	// The Host header, and what is only for the proxy, are not passed on.
	let answer = sandbox
		.ask( "POST http://Example.com/a?b=c HTTP/1.1\r\nHost: evil.example.org\r\nHost: two\r\n\
			 Proxy-Authorization: secret\r\nConnection: X-Own, close\r\nX-Own: 1\r\nX-Kept: 1\r\n\
			 Content-Length: 5\r\n\r\nhello" )
		.await;
	assert_eq!( answer.status , 200 );
	let sent = answer.body.to_ascii_lowercase();
	assert!(
		sent.starts_with( "post /a?b=c http/1.1\r\n" ) && sent.ends_with( "\r\n\r\nhello" ) ,
		"{sent}"
	);
	assert!( sent.contains( "\r\nhost: example.com\r\n" ) && sent.contains( "x-kept: 1" ) , "{sent}" );
	for gone in [ "evil" , "two" , "secret" , "x-own" , "connection" ] {
		assert!( !sent.contains( gone ) , "{gone} in {sent}" );
	}
	let head = answer.head.to_ascii_lowercase();
	assert!( head.contains( "x-stays" ) && !head.contains( "x-gone" ) , "{head}" );

	let answer = sandbox.get( "http://api.example.com:8443" ).await;
	assert!( answer.body.starts_with( "GET / HTTP/1.1\r\n" ) , "{}" , answer.body );
	assert!( answer.body.contains( "host: api.example.com:8443\r\n" ) , "{}" , answer.body );
	assert_eq!( sandbox.reached() , [ format!( "{PUBLIC}:80" ) , format!( "{PUBLIC}:8443" ) ] );
	assert!( sandbox.told().is_empty() );
}

/// Of a body that says its size in two ways, only one can count, and for both sides the same.
#[ tokio::test ]
async fn a_body_with_two_sizes() {
	let sandbox = Sandbox::new( &[ "example.com" ] );
	let mut connection = sandbox.connect();
	let hidden = "GET http://evil.example.org/ HTTP/1.1\r\n\r\n";
	let body = format!( "0\r\n\r\n{hidden}" );
	let request = format!(
		"POST http://example.com/ HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked\r\nContent-Length: {}\r\n\r\n{body}" ,
		body.len()
	);
	connection.write( request.as_bytes() ).await;
	let mut back = Vec::new();
	let _ = timeout( Duration::from_millis( 500 ) , connection.0.read_to_end( &mut back ) ).await;
	let back = String::from_utf8( back ).unwrap();
	assert_eq!( sandbox.reached() , [ format!( "{PUBLIC}:80" ) ] );
	assert!( back.starts_with( "HTTP/1.1 200" ) , "{back}" );
	let sent = back.split( "\r\n\r\n" ).nth( 1 ).unwrap().to_ascii_lowercase();
	// The site gets one of the sizes, and never what is hidden.
	assert!( !sent.contains( "content-length" ) && !back.contains( "GET http" ) , "{back}" );
}

#[ tokio::test ]
async fn sites_that_are_not_on_the_list() {
	let sandbox = Sandbox::new( &[ "example.com" ] );
	let refused = "site_not_allowed: evil.example.org is not in allowed_hosts of test/lambdas/out";
	let answer = sandbox.get( "http://evil.example.org/" ).await;
	assert_eq!( ( answer.status , &*answer.body ) , ( 403 , refused ) );
	// Programs show the first line.
	assert!( answer.head.starts_with( &format!( "HTTP/1.1 403 {refused}\r\n" ) ) , "{}" , answer.head );
	let answer = sandbox.ask( "CONNECT evil.example.org:443 HTTP/1.1\r\n\r\n" ).await;
	assert_eq!( ( answer.status , &*answer.body ) , ( 403 , refused ) );
	// Once is enough.
	assert_eq!( sandbox.told() , [ refused ] );

	for ( request , status ) in [
		( "GET http://www.example.com/" , 403 ) ,
		( "GET http://example.com:22/" , 403 ) ,
		( "GET http://example.com@evil.example.org/" , 403 ) ,
		( "GET http://evil.example.org#example.com/" , 403 ) ,
		( "GET http://example.com./" , 403 ) ,
		( "CONNECT example.com:22" , 403 ) ,
		( "CONNECT example.com" , 400 ) ,
		( "CONNECT example.com:" , 400 ) ,
		( "CONNECT example.com:65979" , 400 ) ,
		( "GET http://example.com:65616/" , 400 ) ,
		( "GET https://example.com/" , 400 ) ,
		( "GET ftp://example.com/" , 400 ) ,
		( "GET /" , 400 ) ,
	] {
		let answer =
			sandbox.ask( &format!( "{request} HTTP/1.1\r\nHost: example.com\r\n\r\n" ) ).await;
		assert_eq!( answer.status , status , "{request}: {}" , answer.body );
	}
	assert!( sandbox.reached().is_empty() );
	assert_eq!( sandbox.web.looked_up.load( Ordering::Relaxed ) , 0 , "a name can say something too" );
}

/// Whatever is on the list, an address is no name.
#[ tokio::test ]
async fn addresses_in_place_of_names() {
	let sandbox = Sandbox::with_private( &[ "example.com" ] , &[ "127.0.0.1" ] );
	for address in [
		"127.0.0.1" ,
		"127.1" ,
		"127.0.1" ,
		"2130706433" ,
		"0x7f000001" ,
		"0x7f.0.0.1" ,
		"0177.0.0.1" ,
		"127.0.0.0x1" ,
		"017700000001" ,
		"0" ,
		"localhost" ,
		"LOCALHOST" ,
		"[::1]" ,
		"[::]" ,
		"[::ffff:127.0.0.1]" ,
		"[::ffff:7f00:1]" ,
		"[0:0:0:0:0:0:0:1]" ,
		"93.184.216.34" ,
	] {
		for request in [ format!( "GET http://{address}/" ) , format!( "CONNECT {address}:443" ) ] {
			let answer = sandbox.ask( &format!( "{request} HTTP/1.1\r\nHost: x\r\n\r\n" ) ).await;
			assert_eq!( answer.status , 403 , "{request}: {}" , answer.body );
		}
	}
	assert!( sandbox.reached().is_empty() );
}

#[ tokio::test ]
async fn names_that_lead_inside() {
	let sandbox = Sandbox::new( &[ "*.example.com" ] );
	for name in [ "private" , "machine" , "mapped" , "metadata" ] {
		let answer = sandbox.get( &format!( "http://{name}.example.com/" ) ).await;
		assert_eq!( answer.status , 403 , "{name}" );
		assert!(
			answer.body.contains( "sandboxes.private_addresses" ) && !answer.body.contains( "168" )
		);
		assert_eq!( sandbox.told() , [ answer.body ] );
	}
	for name in [ "none" , "empty" ] {
		assert_eq!( sandbox.get( &format!( "http://{name}.example.com/" ) ).await.status , 502 );
	}
	assert!( sandbox.reached().is_empty() );

	// Only the public one of its addresses is tried.
	assert_eq!( sandbox.get( "http://mixed.example.com/" ).await.status , 200 );
	assert_eq!( sandbox.reached() , [ format!( "{PUBLIC}:80" ) ] );

	// The address that was checked is the one that is used. The next request looks again.
	let sandbox = Sandbox::new( &[ "*.example.com" ] );
	assert_eq!( sandbox.get( "http://changes.example.com/" ).await.status , 200 );
	assert_eq!( sandbox.web.looked_up.load( Ordering::Relaxed ) , 1 );
	assert_eq!( sandbox.get( "http://changes.example.com/" ).await.status , 403 );
	assert_eq!( sandbox.reached() , [ format!( "{PUBLIC}:80" ) ] );
}

#[ tokio::test ]
async fn private_addresses_that_the_owner_allows() {
	let sandbox = Sandbox::with_private( &[ "*.example.com" ] , &[ "192.168.1.1" ] );
	assert_eq!( sandbox.get( "http://private.example.com/" ).await.status , 200 );
	assert_eq!( sandbox.get( "http://machine.example.com/" ).await.status , 403 );
	assert_eq!( sandbox.reached() , [ "192.168.1.1:80" ] );
	// The name has to be on the list all the same.
	let sandbox = Sandbox::with_private( &[ "example.com" ] , &[ "192.168.1.1" ] );
	assert_eq!( sandbox.get( "http://private.example.com/" ).await.status , 403 );
}

#[ tokio::test ]
async fn every_request_on_a_connection() {
	let sandbox = Sandbox::new( &[ "example.com" ] );
	let mut connection = sandbox.connect();
	let ask = |place: &str| format!( "GET {place} HTTP/1.1\r\nHost: example.com\r\n\r\n" );
	assert_eq!( connection.ask( &ask( "http://example.com/" ) ).await.status , 200 );
	assert_eq!( connection.ask( &ask( "http://evil.example.org/" ) ).await.status , 403 );
	// A redirect is for the client to follow, with a request like any other.
	let answer = connection.ask( &ask( "http://example.com/redirect" ) ).await;
	assert_eq!( answer.status , 302 );
	assert_eq!( connection.ask( &ask( "http://private.example.com/" ) ).await.status , 403 );
	assert_eq!( connection.ask( &ask( "http://example.com/" ) ).await.status , 200 );
}

#[ tokio::test ]
async fn a_tunnel_with_tls() {
	let sandbox = Sandbox::new( &[ "example.com" ] );
	let bytes = records( &hello( &[ "example.com" ] ) , 50 );
	let mut tunnel = sandbox.dig( "Example.com:443" ).await;
	// Its first message can come in parts.
	for part in bytes.chunks( 40 ) {
		tunnel.write( part ).await;
		sleep( Duration::from_millis( 1 ) ).await;
	}
	tunnel.write( b"and more" ).await;
	let mut back = vec![ 0; bytes.len() + 8 ];
	tunnel.0.read_exact( &mut back ).await.unwrap();
	assert_eq!( back , [ &bytes[ .. ] , b"and more" ].concat() );
	assert!( sandbox.told().is_empty() );

	for ( bytes , says ) in [
		( records( &hello( &[ "evil.example.org" ] ) , 1000 ) , "evil.example.org was asked for" ) ,
		( records( &hello( &[] ) , 1000 ) , "something without a name" ) ,
		( vec![ 22 , 9 , 9 , 9 , 9 , 9 ] , "something without a name" ) ,
	] {
		let mut tunnel = sandbox.dig( "example.com:443" ).await;
		tunnel.write( &bytes ).await;
		assert!( tunnel.rest().await.is_empty() , "{says}" );
		let told = sandbox.told();
		assert!( told.iter().all( |text| text.contains( says ) ) , "{told:?}" );
	}
}

#[ tokio::test ]
async fn a_tunnel_with_plain_requests() {
	let sandbox = Sandbox::new( &[ "example.com" , "evil.example.org" ] );
	let mut tunnel = sandbox.dig( "example.com:80" ).await;
	for ( request , status ) in [
		( "GET / HTTP/1.1\r\nHost: example.com" , 200 ) ,
		( "GET / HTTP/1.1\r\nHost: EXAMPLE.com:80" , 200 ) ,
		( "GET http://example.com/ HTTP/1.1\r\nHost: example.com" , 200 ) ,
		( "GET / HTTP/1.1\r\nHost: evil.example.org" , 403 ) ,
		( "GET / HTTP/1.1\r\nHost: example.com:8080" , 403 ) ,
		( "GET http://evil.example.org/ HTTP/1.1\r\nHost: example.com" , 403 ) ,
		( "GET / HTTP/1.1\r\nHost: example.com\r\nHost: evil.example.org" , 400 ) ,
		( "GET / HTTP/1.1" , 400 ) ,
		( "CONNECT example.com:443 HTTP/1.1\r\nHost: example.com" , 400 ) ,
		( "GET / HTTP/1.1\r\nHost: example.com" , 200 ) ,
	] {
		let answer = tunnel.ask( &format!( "{request}\r\n\r\n" ) ).await;
		assert_eq!( answer.status , status , "{request}: {}" , answer.body );
	}
	// It is neither of the two, so nothing gets out.
	let before = sandbox.reached().len();
	let mut tunnel = sandbox.dig( "example.com:80" ).await;
	tunnel.write( b"SSH-2.0-client\r\n\r\n" ).await;
	tunnel.rest().await;
	assert_eq!( ( before , sandbox.reached().len() ) , ( 5 , 1 ) );
}

#[ tokio::test ]
async fn websockets() {
	let sandbox = Sandbox::new( &[ "example.com" ] );
	let ask = |place: &str , kind: &str| {
		format!(
			"GET {place} HTTP/1.1\r\nHost: example.com\r\nConnection: Upgrade\r\nUpgrade: {kind}\r\n\r\n"
		)
	};
	let mut plain = sandbox.connect();
	let mut tunnel = sandbox.dig( "example.com:80" ).await;
	for ( connection , place ) in [
		( &mut plain , "http://example.com/websocket-changes" ) ,
		( &mut tunnel , "/websocket-changes" ) ,
	] {
		let answer = connection.ask( &ask( place , "WebSocket" ) ).await;
		assert_eq!( answer.status , 101 , "{}" , answer.body );
		assert!( answer.head.to_ascii_lowercase().contains( "upgrade: websocket\r\n" ) );
		connection.write( b"a frame" ).await;
		let mut back = [ 0; 7 ];
		connection.0.read_exact( &mut back ).await.unwrap();
		assert_eq!( &back , b"a frame" );
	}
	// Nothing else gets a connection of its own, and no site can make one.
	let answer = sandbox.ask( &ask( "http://example.com/" , "h2c" ) ).await;
	assert!( answer.status == 200 && !answer.body.contains( "h2c" ) , "{answer:?}" );
	for ( place , kind ) in [ ( "h2c-changes" , "websocket" ) , ( "websocket-changes" , "h2c" ) ] {
		let answer = sandbox.ask( &ask( &format!( "http://example.com/{place}" ) , kind ) ).await;
		assert_eq!( answer.status , 502 , "{place}" );
	}
}

#[ tokio::test ]
async fn who_gets_out() {
	let mut sandbox = Sandbox::new( &[ "example.com" ] );
	let other = Sandbox::new( &[ "example.org" ] );
	// Another one's list is its own.
	assert_eq!( other.get( "http://example.com/" ).await.status , 403 );
	let mut connection = sandbox.connect();
	let ask = "GET http://example.com/ HTTP/1.1\r\nHost: x\r\n\r\n";
	assert_eq!( connection.ask( ask ).await.status , 200 );
	// Nothing after its end, also not on a connection from before.
	drop( sandbox.exit.take() );
	assert_eq!( connection.ask( ask ).await.status , 403 );
	assert_eq!( sandbox.get( "http://example.com/" ).await.status , 403 );
	assert!( sandbox.exits.find( sandbox.id ).is_none() );
}

#[ tokio::test ]
async fn too_many_connections() {
	let sandbox = Sandbox::new( &[ "example.com" ] );
	let mut open = Vec::new();
	for _ in 0..MOST_OF_ONE {
		open.push( sandbox.dig( "example.com:443" ).await );
	}
	assert_eq!( sandbox.get( "http://example.com/" ).await.status , 503 );
	open.clear();
	let mut tries = 0;
	while sandbox.get( "http://example.com/" ).await.status != 200 {
		tries += 1;
		assert!( tries < 500 , "their places are not free again" );
		sleep( Duration::from_millis( 10 ) ).await;
	}
}

/// Also if it says nothing on them.
#[ tokio::test ]
async fn one_sandbox_leaves_connections_for_the_others() {
	let sandbox = Sandbox::new( &[ "example.com" ] );
	let mut hosts = Hosts::default();
	hosts.add( "example.org" ).unwrap();
	let other = Uuid::random();
	let _exit = sandbox.exits.add( other , Arc::new( Whose::lambda( "other/lambdas/out" , hosts ) ) );
	let _open: Vec<_> = ( 0..2 * MOST_OF_ONE ).map( |_| sandbox.connect() ).collect();
	sleep( Duration::from_millis( 200 ) ).await;
	assert_eq!( sandbox.get( "http://example.com/" ).await.status , 503 );
	let ( here , there ) = duplex( 1000 );
	tokio::spawn( Arc::clone( &sandbox.outside ).serve( there , other ) );
	let answer = Connection( here ).ask( "GET http://example.org/ HTTP/1.1\r\nHost: x\r\n\r\n" ).await;
	assert_ne!( answer.status , 503 , "{}" , answer.body );
}

/// With nothing but the variables that a sandbox has.
#[ tokio::test ]
async fn programs_find_the_way() {
	let sandbox = Sandbox::new( &[ "example.com" ] );
	let listener = TcpListener::bind( "127.0.0.1:0" ).await.unwrap();
	let proxy = format!( "http://{}" , listener.local_addr().unwrap() );
	let ( outside , id ) = ( Arc::clone( &sandbox.outside ) , sandbox.id );
	tokio::spawn( async move {
		while let Ok( ( stream , _ ) ) = listener.accept().await {
			tokio::spawn( Arc::clone( &outside ).serve( stream , id ) );
		}
	});
	let names = [ "HTTP_PROXY" , "HTTPS_PROXY" , "http_proxy" , "https_proxy" ];
	let variables: HashMap<_ , _> = names.into_iter().map( |name| ( name , proxy.clone() ) ).collect();
	let run = async |words: &[ &str ]| {
		let mut command = Command::new( words[ 0 ] );
		command.args( &words[ 1.. ] ).envs( &variables ).env_remove( "NO_PROXY" ).env_remove( "no_proxy" );
		let done = tokio::task::spawn_blocking( move || command.output().unwrap() ).await.unwrap();
		[ done.stdout , done.stderr ].map( |said| String::from_utf8( said ).unwrap() ).concat()
	};
	let python =
		"import sys, urllib.request; print(urllib.request.urlopen(sys.argv[1]).read().decode())";
	for words in [ &[ "curl" , "-sS" ][ .. ] , &[ "python3" , "-c" , python ] ] {
		let to = |place| [ words , &[ place ] ].concat();
		let said = run( &to( "http://example.com/a" ) ).await;
		assert!( said.starts_with( "GET /a HTTP/1.1" ) , "{said}" );
		assert_eq!( sandbox.reached() , [ format!( "{PUBLIC}:80" ) ] );
		// The server cannot do TLS, but their first message got there.
		run( &to( "https://example.com/" ) ).await;
		assert_eq!( sandbox.reached() , [ format!( "{PUBLIC}:443" ) ] );
		assert!( sandbox.told().is_empty() );
		let said = run( &to( "https://evil.example.org/" ) ).await;
		assert!( said.contains( "403" ) , "{said}" );
		assert!(
			words[ 0 ] == "curl" || said.contains( "evil.example.org is not in allowed_hosts" ) ,
			"{said}"
		);
		sandbox.told();
	}
}

/// Bytes of every connection count together, and nothing comes after the last one.
#[ tokio::test ]
async fn a_download_that_is_too_large() {
	let sandbox = Sandbox::with( Hosts::any() , &[] , Some( 1000 ) );
	let is_over = || sandbox.exit.as_ref().unwrap().is_over();
	assert_eq!( sandbox.get( "http://example.com/" ).await.status , 200 );
	let mut tunnel = sandbox.dig( "example.com:443" ).await;
	assert!( !is_over() );
	let body = "a".repeat( 1000 );
	let large = format!(
		"POST http://example.com/ HTTP/1.1\r\nHost: x\r\nContent-Length: 1000\r\n\r\n{body}"
	);
	sandbox.ask( &large ).await;
	assert!( is_over() );
	assert_eq!( sandbox.get( "http://example.com/" ).await.status , 502 );
	tunnel.write( &records( &hello( &[ "example.com" ] ) , 1000 ) ).await;
	assert_eq!( tunnel.rest().await , b"" );
}

/// Every public site and nothing else, with few connections.
#[ tokio::test ]
async fn any_public_site() {
	let sandbox = Sandbox::with( Hosts::any() , &[] , None );
	for name in [ "example.com" , "www.example.org" ] {
		assert_eq!( sandbox.get( &format!( "http://{name}/" ) ).await.status , 200 , "{name}" );
	}
	for ( address , says ) in [
		( "http://example.com:8080/" , "another port than 80 or 443" ) ,
		( "http://example.com:22/" , "another port than 80 or 443" ) ,
		( "http://private.example.com/" , "has a private address" ) ,
		( "http://machine.example.com/" , "has a private address" ) ,
		( "http://metadata.example.com/" , "has a private address" ) ,
		( "http://home.example.com/" , "that belongs to where the host is" ) ,
		( "http://93.184.216.34/" , "and no address" ) ,
		( "http://localhost/" , "and no address" ) ,
	] {
		let answer = sandbox.get( address ).await;
		assert_eq!( answer.status , 403 , "{address}: {}" , answer.body );
		assert!( answer.body.contains( says ) , "{address}: {}" , answer.body );
	}
	sandbox.reached();
	let mut open = Vec::new();
	for _ in 0..MOST_CONNECTIONS {
		open.push( sandbox.dig( "example.com:443" ).await );
	}
	assert_eq!( sandbox.get( "http://example.com/" ).await.status , 503 );
	assert_eq!( sandbox.reached().len() , MOST_CONNECTIONS );
	drop( open.pop() );
	for _ in 0..100 {
		if sandbox.get( "http://example.com/" ).await.status == 200 {
			return;
		}
		sleep( Duration::from_millis( 20 ) ).await;
	}
	panic!( "a place stays taken after its connection ended" );
}

/// The address of the network is refused for sites on a list too, unless the owner allows it.
#[ tokio::test ]
async fn the_address_of_the_host() {
	let address = "http://home.example.com/";
	assert_eq!( Sandbox::new( &[ "home.example.com" ] ).get( address ).await.status , 403 );
	let sandbox = Sandbox::with_private( &[ "home.example.com" ] , &[ HOME ] );
	assert_eq!( sandbox.get( address ).await.status , 200 );
}
