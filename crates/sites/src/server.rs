//! Takes the connections of the tunnel and answers what comes.

use std::collections::BTreeMap;
use std::convert::Infallible;
use std::path::PathBuf;
use std::pin::pin;
use std::sync::{ Arc , Mutex };
use std::time::{ Duration , Instant };

use anyhow::Result;
use hyper::body::Incoming;
use hyper::header::{ CONNECTION , HOST , HeaderValue , RETRY_AFTER };
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{ Request , Response , StatusCode };
use hyper_util::rt::{ TokioIo , TokioTimer };
use tokio::net::{ TcpListener , TcpStream };
use tokio::select;
use tokio::signal::unix::{ SignalKind , signal };
use tokio::sync::{ Notify , Semaphore };
use tokio::time::{ interval , sleep };

use crate::answer::{ Body , SLOWEST , Sender , answer , plain };
use crate::limits::{ Pace , Visitors , visitor_of };
use crate::list::Sites;
use crate::patient::{ Patience , Patient };

/// How many connections are open at once. More of them wait.
const CONNECTIONS: usize = 300;
/// How long the head of a request can take, and how long a connection stays with none.
const HEAD_WAIT: Duration = Duration::from_secs( 10 );
const LOOK: Duration = Duration::from_secs( 1 );
const TELL: Duration = Duration::from_secs( 60 * 60 );
/// How long answers have that still go out when it stops.
const LAST: Duration = Duration::from_secs( 5 );

pub struct Settings {
	pub folder: PathBuf ,
	/// In bytes a second.
	pub speed: u64 ,
	/// Of one visitor in a minute.
	pub requests: u32 ,
}

struct Server {
	sites: Arc<Sites> ,
	pace: Arc<Pace> ,
	visitors: Arc<Visitors> ,
	/// How many answers there were of each status. Who came is written down nowhere.
	counts: Mutex<BTreeMap<u16 , u64>> ,
}

pub async fn serve( listener: std::net::TcpListener , settings: Settings ) -> Result<()> {
	let listener = TcpListener::from_std( listener )?;
	let server = Arc::new( Server {
		sites: Arc::new( Sites::open( settings.folder ) ) ,
		pace: Arc::new( Pace::new( settings.speed ) ) ,
		visitors: Arc::new( Visitors::new( settings.requests ) ) ,
		counts: Mutex::default() ,
	});
	let sites = Arc::clone( &server.sites );
	tokio::spawn( async move {
		let mut often = interval( LOOK );
		loop {
			often.tick().await;
			let sites = Arc::clone( &sites );
			let _ = tokio::task::spawn_blocking( move || sites.look() ).await;
		}
	});
	let room = Arc::new( Semaphore::new( CONNECTIONS ) );
	let mut ends = signal( SignalKind::terminate() )?;
	let mut stops = signal( SignalKind::interrupt() )?;
	let mut tells = interval( TELL );
	loop {
		let place = Arc::clone( &room ).acquire_owned();
		let come = async { ( place.await , listener.accept().await ) };
		select! {
			_ = ends.recv() => break ,
			_ = stops.recv() => break ,
			_ = tells.tick() => server.tell() ,
			( place , come ) = come => match come {
				Ok( ( stream , peer ) ) => {
					let server = Arc::clone( &server );
					let peer = peer.ip().to_string();
					tokio::spawn( async move {
						server.connection( stream , peer ).await;
						drop( place );
					});
				}
				Err( error ) => {
					eprintln!( "[sites] a connection was not taken: {error}" );
					sleep( Duration::from_millis( 100 ) ).await;
				}
			} ,
		}
	}
	drop( listener );
	let all = u32::try_from( CONNECTIONS )?;
	let _ = tokio::time::timeout( LAST , room.acquire_many( all ) ).await;
	server.tell();
	Ok( () )
}

impl Server {
	async fn connection( self: Arc<Self> , stream: TcpStream , peer: String ) {
		let stuck = Arc::new( Notify::new() );
		let own = Arc::clone( &stuck );
		let service = service_fn( move |request| {
			let answer = self.request( &request , &peer , Arc::clone( &own ) );
			async { Ok::<_ , Infallible>( answer ) }
		});
		let connection = http1::Builder::new()
			.timer( TokioTimer::new() )
			.header_read_timeout( HEAD_WAIT )
			.max_buf_size( 32 * 1024 )
			.serve_connection(
				TokioIo::new( Patient::new( stream , Patience::new( SLOWEST ) ) ) ,
				service ,
			);
		let connection = pin!( connection );
		select! {
			// Whoever left in the middle is nothing to write down.
			_ = connection => {}
			() = stuck.notified() => {}
		}
	}

	fn request(
		&self ,
		request: &Request<Incoming> ,
		peer: &str ,
		stuck: Arc<Notify> ,
	) -> Response<Body> {
		let headers = request.headers();
		// Only the tunnel gets here, and it says who comes.
		let visitor = headers.get( "cf-connecting-ip" ).and_then( |value| value.to_str().ok() );
		let visitor = visitor_of( visitor.unwrap_or( peer ) );
		let place = self.visitors.take( &visitor , Instant::now() );
		let place = place.and_then( |()| {
			self.visitors.open( &visitor , CONNECTIONS ).ok_or( Duration::from_secs( 1 ) )
		});
		let answer = match place {
			Err( wait ) => {
				let mut refused =
					plain( StatusCode::TOO_MANY_REQUESTS , "That is too much at once.\n" );
				let wait = HeaderValue::from( wait.as_secs() + 1 );
				refused.headers_mut().insert( RETRY_AFTER , wait );
				// A connection that stays would keep its place.
				refused.headers_mut().insert( CONNECTION , HeaderValue::from_static( "close" ) );
				refused
			}
			Ok( open ) => {
				let host = headers.get( HOST ).and_then( |value| value.to_str().ok() );
				let name = host.unwrap_or_default().split( ':' ).next().unwrap_or_default();
				match self.sites.at( &name.to_ascii_lowercase() ) {
					None => plain( StatusCode::NOT_FOUND , "There is nothing here.\n" ) ,
					Some( site ) => {
						let sender = Sender {
							sites: Arc::clone( &self.sites ) ,
							pace: Arc::clone( &self.pace ) ,
							stuck ,
							open: Arc::new( open ) ,
						};
						answer( &site , request.method() , request.uri().path() , headers , sender )
					}
				}
			}
		};
		*self.counts.lock().unwrap().entry( answer.status().as_u16() ).or_default() += 1;
		answer
	}

	/// Writes down how many answers there were.
	fn tell( &self ) {
		let counts = std::mem::take( &mut *self.counts.lock().unwrap() );
		if !counts.is_empty() {
			let counts: Vec<_> =
				counts.iter().map( |( status , count )| format!( "{count} × {status}" ) ).collect();
			println!( "[sites] {}" , counts.join( ", " ) );
		}
	}
}

#[ cfg( test ) ]
mod tests {
	use std::fs;
	use std::io::{ Read as _ , Write as _ };
	use std::net::{ SocketAddr , TcpStream };
	use std::thread;

	use flate2::read::GzDecoder;
	use tempfile::TempDir;

	use super::*;

	const PAGE: &str = "<p>Start</p><!--part:menu--><p>Middle</p><!--part:menu-->";

	struct Running {
		address: SocketAddr ,
		folder: TempDir ,
	}

	struct Answer {
		status: u16 ,
		head: String ,
		body: Vec<u8> ,
	}

	impl Answer {
		fn header( &self , name: &str ) -> &str {
			let found = self.head.lines().filter_map( |line| line.split_once( ": " ) );
			found.into_iter().find( |( one , _ )| *one == name ).map_or( "" , |( _ , value )| value )
		}
	}

	/// The name of a file, made of one digit.
	fn hash( digit: char ) -> String {
		digit.to_string().repeat( 64 )
	}

	/// Puts what comes in chunks together.
	fn whole( mut rest: &[ u8 ] ) -> Vec<u8> {
		let mut all = Vec::new();
		loop {
			let end = rest.windows( 2 ).position( |two| two == b"\r\n" ).unwrap();
			let size =
				usize::from_str_radix( std::str::from_utf8( &rest[ ..end ] ).unwrap() , 16 ).unwrap();
			if size == 0 {
				return all;
			}
			all.extend_from_slice( &rest[ end + 2..end + 2 + size ] );
			rest = &rest[ end + size + 4.. ];
		}
	}

	impl Running {
		fn start( speed: u64 , requests: u32 ) -> Self {
			let folder = tempfile::tempdir().unwrap();
			fs::create_dir( folder.path().join( "files" ) ).unwrap();
			let write = |name: String , bytes: &[ u8 ]| {
				fs::write( folder.path().join( "files" ).join( name ) , bytes ).unwrap()
			};
			write( hash( '1' ) , PAGE.as_bytes() );
			write( hash( '2' ) , b"<nav>One</nav>" );
			write( hash( '3' ) , &[ 7; 300_000 ] );
			write( hash( '4' ) , b"body {}" );
			let mut zip = flate2::write::GzEncoder::new( Vec::new() , flate2::Compression::best() );
			zip.write_all( b"body {}" ).unwrap();
			let zipped = zip.finish().unwrap();
			write( format!( "{}.gz" , hash( '4' ) ) , &zipped );
			let running = Self { address: ( [ 127 , 0 , 0 , 1 ] , 0 ).into() , folder };
			running.list( '2' , 14 , zipped.len() );
			let listener = std::net::TcpListener::bind( running.address ).unwrap();
			listener.set_nonblocking( true ).unwrap();
			let address = listener.local_addr().unwrap();
			let settings =
				Settings { folder: running.folder.path().to_owned() , speed , requests };
			thread::spawn( move || {
				let runtime =
					tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
				runtime.block_on( serve( listener , settings ) ).unwrap();
			});
			Self { address , ..running }
		}

		/// Writes the list, with this file for the menu.
		fn list( &self , menu: char , size: usize , zipped: usize ) {
			let text = format!(
				r#"{{"policy":"default-src 'self'","probe":"here","files":{{
				"index.html":{{"file":"{}","kind":"text/html; charset=utf-8","size":{},"tag":"page{menu}","unlisted":true,
					"marks":[[12,28,"menu"],[41,57,"menu"]]}},
				"big.bin":{{"file":"{}","kind":"application/octet-stream","size":300000,"tag":"big","download":true}},
				"a.css":{{"file":"{}","kind":"text/css; charset=utf-8","size":7,"tag":"css","zipped":{zipped}}},
				"gone.txt":{{"file":"{}","kind":"text/plain","size":7,"tag":"gone"}}}},
				"parts":{{"menu":{{"file":"{}","size":{size}}}}},"redirects":{{"old":"/"}}}}"# ,
				hash( '1' ) ,
				PAGE.len() ,
				hash( '3' ) ,
				hash( '4' ) ,
				hash( '9' ) ,
				hash( menu )
			);
			let new = self.folder.path().join( "new" );
			fs::write( &new , text ).unwrap();
			fs::rename( new , self.folder.path().join( "a.example.json" ) ).unwrap();
		}

		fn ask( &self , first: &str , more: &str ) -> Answer {
			let mut stream = TcpStream::connect( self.address ).unwrap();
			let head = format!(
				"{first} HTTP/1.1\r\nhost: A.example:80\r\nconnection: close\r\n{more}\r\n"
			);
			stream.write_all( head.as_bytes() ).unwrap();
			let mut all = Vec::new();
			let _ = stream.read_to_end( &mut all );
			let end = all.windows( 4 ).position( |four| four == b"\r\n\r\n" ).unwrap();
			let head = String::from_utf8( all[ ..end ].to_vec() ).unwrap();
			let status = head.split( ' ' ).nth( 1 ).unwrap().parse().unwrap();
			let body = all.split_off( end + 4 );
			let is_cut = head.contains( "transfer-encoding: chunked" ) && !body.is_empty();
			Answer { status , body: if is_cut { whole( &body ) } else { body } , head }
		}
	}

	#[ test ]
	fn a_page_with_its_parts() {
		let site = Running::start( 100_000_000 , 1000 );
		let want = "<p>Start</p><nav>One</nav><p>Middle</p><nav>One</nav>";
		let page = site.ask( "GET /" , "" );
		assert_eq!(
			( page.status , String::from_utf8( page.body.clone() ).unwrap() ) ,
			( 200 , want.to_owned() )
		);
		assert_eq!( page.header( "content-length" ) , want.len().to_string() );
		for ( name , value ) in [
			( "content-security-policy" , "default-src 'self'" ) ,
			( "cache-control" , "no-cache, no-transform" ) ,
			( "x-content-type-options" , "nosniff" ) ,
			( "x-robots-tag" , "noindex" ) ,
			( "etag" , "\"page2\"" ) ,
			( "set-cookie" , "" ) ,
		] {
			assert_eq!( page.header( name ) , value , "{}" , page.head );
		}
		let zipped = site.ask( "GET /" , "accept-encoding: br, gzip\r\n" );
		let mut text = String::new();
		GzDecoder::new( &zipped.body[ .. ] ).read_to_string( &mut text ).unwrap();
		assert_eq!( ( text.as_str() , zipped.header( "etag" ) ) , ( want , "\"page2-gz\"" ) );

		for tag in [ "\"page2\"" , "W/\"page2-gz\"" , "\"x\", \"page2\"" ] {
			let known = site.ask( "GET /" , &format!( "if-none-match: {tag}\r\n" ) );
			assert_eq!( ( known.status , known.body.len() ) , ( 304 , 0 ) , "{tag}" );
		}
		// Another menu is another page.
		fs::write( site.folder.path().join( "files" ).join( hash( '5' ) ) , "<nav>Two</nav>!" ).unwrap();
		site.list( '5' , 15 , 1 );
		thread::sleep( Duration::from_millis( 1500 ) );
		let page = site.ask( "GET /index.html" , "if-none-match: \"page2\"\r\n" );
		assert_eq!( ( page.status , page.body.len() ) , ( 200 , want.len() + 2 ) );
	}

	#[ test ]
	fn files_and_pieces_of_them() {
		let site = Running::start( 100_000_000 , 1000 );
		let css = site.ask( "GET /a.css" , "accept-encoding: gzip\r\n" );
		assert_eq!( css.header( "content-encoding" ) , "gzip" );
		let css = site.ask( "GET /a.css" , "accept-encoding: gzip;q=0\r\n" );
		assert_eq!( ( css.header( "content-encoding" ) , &css.body[ .. ] ) , ( "" , &b"body {}"[ .. ] ) );
		let big = site.ask( "GET /big.bin" , "" );
		assert_eq!( ( big.body.len() , big.header( "content-disposition" ) ) , ( 300_000 , "attachment" ) );
		let head = site.ask( "HEAD /big.bin" , "" );
		assert_eq!( ( head.body.len() , head.header( "content-length" ) ) , ( 0 , "300000" ) );
		for ( asked , status , size , said ) in [
			( "bytes=0-9" , 206 , 10 , "bytes 0-9/300000" ) ,
			( "bytes=299990-" , 206 , 10 , "bytes 299990-299999/300000" ) ,
			( "bytes=-5" , 206 , 5 , "bytes 299995-299999/300000" ) ,
			( "bytes=299999-900000" , 206 , 1 , "bytes 299999-299999/300000" ) ,
			( "bytes=300000-" , 416 , 29 , "bytes */300000" ) ,
			( "bytes=5-2" , 416 , 29 , "bytes */300000" ) ,
			( "bytes=0-1,5-6" , 200 , 300_000 , "" ) ,
			( "bytes=18446744073709551615-18446744073709551615" , 416 , 29 , "bytes */300000" ) ,
			( "lines=1-2" , 200 , 300_000 , "" ) ,
		] {
			let part = site.ask( "GET /big.bin" , &format!( "range: {asked}\r\n" ) );
			let got = ( part.status , part.body.len() , part.header( "content-range" ) );
			assert_eq!( got , ( status , size , said ) , "{asked}" );
		}
		let other = site.ask( "GET /big.bin" , "range: bytes=0-9\r\nif-range: \"old\"\r\n" );
		assert_eq!( other.status , 200 );
	}

	#[ test ]
	fn what_is_not_there() {
		let site = Running::start( 100_000_000 , 1000 );
		assert_eq!( site.ask( "GET /.well-known/projectlambda" , "" ).body , b"here" );
		let moved = site.ask( "GET /old" , "" );
		assert_eq!( ( moved.status , moved.header( "location" ) ) , ( 301 , "/" ) );
		for path in [
			"/none" ,
			"/../a.example.json" ,
			"/a.example.json" ,
			"/files/" ,
			"/%2e%2e/%2e%2e/etc/passwd" ,
		] {
			assert_eq!( site.ask( &format!( "GET {path}" ) , "" ).status , 404 , "{path}" );
		}
		let refused = site.ask( "POST /" , "content-length: 0\r\n" );
		assert_eq!( ( refused.status , refused.header( "allow" ) ) , ( 405 , "GET, HEAD" ) );
		// The list has it, and the disk does not. It must not look like an empty file.
		assert!( site.ask( "GET /gone.txt" , "" ).body.is_empty() );
		let mut stream = TcpStream::connect( site.address ).unwrap();
		stream
			.write_all( b"GET / HTTP/1.1\r\nhost: b.example\r\nconnection: close\r\n\r\n" )
			.unwrap();
		let mut text = String::new();
		stream.read_to_string( &mut text ).unwrap();
		assert!( text.starts_with( "HTTP/1.1 404" ) , "{text}" );
	}

	#[ test ]
	fn too_much_of_everything() {
		let site = Running::start( 100_000_000 , 300 );
		let of = |visitor: &str| site.ask( "HEAD /" , &format!( "cf-connecting-ip: {visitor}\r\n" ) );
		let taken = ( 0..400 ).filter( |_| of( "10.0.0.1" ).status == 200 ).count();
		assert_eq!( taken , 300 );
		let refused = of( "10.0.0.1" );
		assert!( ( 1..=61 ).contains( &refused.header( "retry-after" ).parse::<u32>().unwrap() ) );
		assert_eq!( of( "10.0.0.2" ).status , 200 );

		// All places are taken by connections that say nothing. They go, and it goes on.
		let held: Vec<_> = ( 0..250 ).map( |_| TcpStream::connect( site.address ).unwrap() ).collect();
		let start = Instant::now();
		assert_eq!( of( "10.0.0.3" ).status , 200 );
		assert!( start.elapsed() < HEAD_WAIT * 3 , "{:?}" , start.elapsed() );
		drop( held );
	}

	#[ test ]
	fn somebody_slow_is_not_in_the_way() {
		let site = Running::start( 100_000_000 , 1000 );
		let large = vec![ 7; 60_000_000 ];
		fs::write( site.folder.path().join( "files" ).join( hash( '6' ) ) , &large ).unwrap();
		let text = format!(
			r#"{{"policy":"x","files":{{"big.bin":{{"file":"{}","kind":"application/octet-stream",
			"size":60000000,"tag":"big"}}}},"parts":{{}},"redirects":{{}}}}"# ,
			hash( '6' )
		);
		fs::write( site.folder.path().join( "b.example.json" ) , text ).unwrap();
		thread::sleep( Duration::from_millis( 1500 ) );
		let ask =
			"GET /big.bin HTTP/1.1\r\nhost: b.example\r\ncf-connecting-ip: 10.0.0.1\r\n\r\n";
		let slow: Vec<_> = ( 0..CONNECTIONS + 50 )
			.map( |_| {
				let mut stream = TcpStream::connect( site.address ).unwrap();
				stream.write_all( ask.as_bytes() ).unwrap();
				stream
			})
			.collect();
		let start = Instant::now();
		assert_eq!( site.ask( "GET /a.css" , "cf-connecting-ip: 10.0.0.2\r\n" ).status , 200 );
		assert!( start.elapsed() < Duration::from_secs( 5 ) , "{:?}" , start.elapsed() );
		drop( slow );
	}

	#[ test ]
	fn all_answers_share_the_speed() {
		let site = Running::start( 600_000 , 1000 );
		let start = Instant::now();
		thread::scope( |scope| {
			for _ in 0..4 {
				scope.spawn( || assert_eq!( site.ask( "GET /big.bin" , "" ).body.len() , 300_000 ) );
			}
		});
		assert!( start.elapsed() > Duration::from_millis( 1500 ) , "{:?}" , start.elapsed() );
	}
}
