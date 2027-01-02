use std::io::Read as _;
use std::net::Shutdown;
use std::thread;
use std::time::Duration;

use flate2::read::GzDecoder;

use super::client::{ Connection , call , get , send };
use super::line::{ Line , opening , send_sealed , with_key };
use super::sealed::is_ended;
use super::sign_in::{ Browser , set_up };
use super::{ HOME , Host , Setup };
use crate::connection::STRANGER_SIZE;
use crate::log::tests::LINES;
use crate::web::{ FILES_LIMIT , GENERAL_LIMIT , check_health };

const SHELL: &str = "default-src 'none'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self'; img-src 'self' data: blob:; font-src 'self'; connect-src 'self'; manifest-src 'self'; frame-src https://lambda.example.com; frame-ancestors 'none'; form-action 'none'; base-uri 'none'";
const OTHER: &str = "default-src 'none'; frame-ancestors 'none'";
const PAGE: &str = "sandbox allow-scripts allow-forms allow-modals; default-src 'none'; script-src FILES LIB; style-src FILES LIB; img-src FILES LIB data: blob:; media-src FILES blob:; font-src FILES LIB; connect-src FILES; worker-src blob:; form-action 'none'; base-uri 'none'; frame-ancestors https://lambda.example.com";

#[ test ]
fn headers_on_every_kind_of_path() {
	let host = Host::start( Setup::Pretended );
	let page = PAGE
		.replace( "FILES" , "https://lambda.example.com/_host/files/abc_-1/" )
		.replace( "LIB" , "https://lambda.example.com/_host/lib/" );
	let features = "camera=(self), microphone=(self), geolocation=(self), payment=(), usb=()";
	// The policy, the features, who may frame it, who may read it, and the cache.
	let shell = [ SHELL , features , "DENY" , "" , "same-origin" , "private, no-store, no-transform" ];
	let other = [ OTHER , "" , "DENY" , "" , "same-origin" , "private, no-store, no-transform" ];
	let page = [ page.as_str() , "" , "" , "*" , "cross-origin" , "private, no-cache, no-transform" ];
	let shell_file = [ OTHER , "" , "DENY" , "" , "same-origin" , "private, no-cache, no-transform" ];
	let library = [ OTHER , "" , "DENY" , "*" , "cross-origin" , "private, no-cache, no-transform" ];
	let mut font = library;
	font[ 5 ] = "private, max-age=31536000, immutable, no-transform";
	for ( path , want ) in [
		( "/" , shell ) ,
		( "/todo" , shell ) ,
		( "/todo/card/k7" , shell ) ,
		( "/_hostile" , shell ) ,
		( "/_HOST/files/abc/x" , shell ) ,
		( "/_host/sign-in" , shell ) ,
		( "/_host/sign-in?a=/_host/lib/" , shell ) ,
		( "/_host/setup" , shell ) ,
		( "/_host/account" , shell ) ,
		( "/_host/pass" , shell ) ,
		( "/_host/shell/js/a.js" , shell_file ) ,
		( "/_host/shell/none.js" , shell_file ) ,
		( "/_host/lib/host.css" , library ) ,
		( "/_host/lib/vendor/fonts/a.woff2?1f" , font ) ,
		( "/_host/files/abc_-1/index.html" , page ) ,
		( "/_host/files/abc_-1/a/b.js" , page ) ,
		( "/_host/files/abc;%20x/a" , other ) ,
		( "/_host/files/abc" , other ) ,
		( "/_host/files//a" , other ) ,
		( "/_host/api" , other ) ,
		( "/_host/health" , other ) ,
		( "/_host/key" , other ) ,
		( "/_host/connect" , other ) ,
		( "/_host/sealed" , other ) ,
		( "/_host" , other ) ,
		( "/_host/" , other ) ,
		( "/_host/nothing" , other ) ,
		( "/_host/sign-in/" , other ) ,
	] {
		let answer = get( &host , path , &[] );
		let names = [
			"Content-Security-Policy" ,
			"Permissions-Policy" ,
			"X-Frame-Options" ,
			"Access-Control-Allow-Origin" ,
			"Cross-Origin-Resource-Policy" ,
			"Cache-Control" ,
		];
		assert_eq!( names.map( |name| answer.header( name ) ) , want , "{path}" );
		for ( name , value ) in [
			( "X-Content-Type-Options" , "nosniff" ) ,
			( "X-Robots-Tag" , "noindex, nofollow" ) ,
			( "Referrer-Policy" , "no-referrer" ) ,
			( "Strict-Transport-Security" , "max-age=31536000" ) ,
			( "Cross-Origin-Embedder-Policy" , "" ) ,
			( "Server" , "" ) ,
		] {
			assert_eq!( answer.header( name ) , value , "{path} {name}" );
		}
	}
}

#[ test ]
fn no_https_promise_in_development() {
	let host = Host::start_with( Setup::Pretended , |settings| {
		settings.address = "http://localhost:7363".to_owned();
		settings.https = false;
	});
	let answer = get( &host , "/" , &[ ( "Host" , "localhost:7363" ) , ( "X-Forwarded-Proto" , "https" ) ] );
	assert_eq!( answer.status , 200 );
	assert_eq!( answer.header( "Strict-Transport-Security" ) , "" );
}

#[ test ]
fn files() {
	let host = Host::start( Setup::New );
	let first = get( &host , "/" , &[] );
	assert_eq!( first.body.len() , 1215 );
	for path in [ "/todo" , "/todo/card/k7" , "/_host/sign-in" , "/_host/setup" , "/_host/account" ] {
		let answer = get( &host , path , &[] );
		assert!( answer.status == 200 && answer.body == first.body , "{path}" );
		assert_eq!( answer.header( "ETag" ) , "" );
		assert_eq!( answer.header( "Content-Type" ) , "text/html; charset=utf-8" );
	}
	for path in [
		"/_host" ,
		"/_host/" ,
		"/_host/nothing" ,
		"/_host/shell/" ,
		"/_host/shell/js" ,
		"/_host/shell/index.html" ,
		"/_host/shell/js/../index.html" ,
		"/_host/lib/none.js" ,
		"/_host/shell/config/language.yaml" ,
		"/_host/files/abc/index.html" ,
	] {
		let answer = get( &host , path , &[] );
		assert_eq!( ( answer.status , answer.text() ) , ( 404 , "Not Found" ) , "{path}" );
	}
	let texts = get( &host , "/_host/shell/language.json" , &[] );
	assert_eq!( texts.text() , r#"{"board.add":"Add"}"# );

	// It is one file, whatever it imports.
	let styles = get( &host , "/_host/lib/host.css" , &[] );
	assert_eq!( styles.text() , "b{src:url(\"vendor/fonts/b.woff2?1f\")}\na{}\n" );

	let path = "/_host/shell/js/a.js";
	let packed = get( &host , path , &[ ( "Accept-Encoding" , "br, gzip" ) ] );
	assert_eq!(
		( packed.header( "Content-Encoding" ) , packed.header( "Vary" ) ) ,
		( "gzip" , "Accept-Encoding" )
	);
	let mut unpacked = String::new();
	GzDecoder::new( packed.body.as_slice() ).read_to_string( &mut unpacked ).unwrap();
	let whole = get( &host , path , &[ ( "Accept-Encoding" , "gzip;q=0" ) , ( "If-None-Match" , "\"a\"" ) ] );
	assert_eq!(
		( whole.status , whole.header( "Content-Encoding" ) , whole.text() ) ,
		( 200 , "" , unpacked.as_str() )
	);
	let tag = packed.header( "ETag" );
	let known = get( &host , path , &[ ( "If-None-Match" , &format!( "\"other\", {tag}" ) ) ] );
	assert_eq!( ( known.status , known.body.len() , known.header( "ETag" ) ) , ( 304 , 0 , tag ) );

	for method in [ "POST" , "PUT" , "OPTIONS" ] {
		let answer = send( &host , method , path , &[] , b"" );
		assert_eq!( ( answer.status , answer.header( "Allow" ) ) , ( 405 , "GET, HEAD" ) );
	}
}

/// A page asks for about 90 files, and people in one house have one address.
#[ test ]
fn files_do_not_use_up_what_an_address_has_for_the_rest() {
	let host = Host::start( Setup::Pretended );
	// All in one connection, because each new one keeps a port of the machine for a while.
	let mut connection = Connection::open( &host );
	let mut ask = |path: &str| {
		let request = format!( "GET {path} HTTP/1.1\r\nHost: lambda.example.com\r\n\r\n" );
		connection.write( request.as_bytes() );
		connection.read().status
	};
	for _ in 0..FILES_LIMIT {
		assert_eq!( ask( "/_host/shell/nothing.js" ) , 404 );
	}
	assert_eq!( ask( "/_host/shell/js/shell.js" ) , 429 );
	assert_eq!( ask( "/_host/lib/host.js" ) , 429 );
	assert_eq!( ask( "/" ) , 200 );
}

#[ test ]
fn a_visitor_is_believed_only_from_the_tunnel() {
	let one = |host: &Host , address: &str| {
		get( host , "/_host/nothing" , &[ ( "CF-Connecting-IP" , address ) ] ).status
	};
	thread::scope( |scope| {
		scope.spawn( || {
			let host = Host::start( Setup::Pretended );
			let line = Line::open( &host , "" , None );
			for _ in 0..GENERAL_LIMIT {
				assert_eq!( one( &host , "203.0.113.9" ) , 404 );
			}
			let answer = get( &host , "/" , &[ ( "CF-Connecting-IP" , "203.0.113.9" ) ] );
			assert_eq!( ( answer.status , answer.text() ) , ( 429 , "Too Many Requests" ) );
			assert_eq!( answer.header( "X-Frame-Options" ) , "DENY" );
			assert!( answer.header( "Retry-After" ).parse::<u32>().unwrap() <= 60 );
			assert_eq!( one( &host , "203.0.113.10" ) , 404 );

			let called = call( &host , &[ ( "CF-Connecting-IP" , "203.0.113.9" ) ] , "{}" );
			let wait = called.envelope()[ "error" ][ "retry_after" ].to_string();
			assert_eq!( called.code() , "too_many_requests" );
			assert_eq!( called.header( "Retry-After" ) , wait );
			let headers = [ ( "CF-Connecting-IP" , "203.0.113.9" ) , ( "Origin" , HOME ) ];
			let body = with_key( r#"{"verb":"host.describe"}"# , "page-key" );
			assert_eq!( line.ask( &host , &headers , &body ).code() , "too_many_requests" );
			assert_eq!( line.ask( &host , &headers[ 1.. ] , &body ).code() , "" );
		});
		scope.spawn( || {
			let host = Host::start_with( Setup::Pretended , |settings| {
				settings.trusted_proxies = vec![ "172.31.27.1".parse().unwrap() ];
			});
			for number in 0..GENERAL_LIMIT {
				assert_eq!( one( &host , &format!( "203.0.113.{}" , number % 200 ) ) , 404 );
			}
			assert_eq!( one( &host , "203.0.113.9" ) , 429 );
		});
		// What is not an address, and other headers, count for the tunnel itself.
		scope.spawn( || {
			let host = Host::start( Setup::Pretended );
			for number in 0..GENERAL_LIMIT / 2 {
				assert_eq!( one( &host , &format!( "no address {number}" ) ) , 404 );
				let other = format!( "203.0.113.{}" , number % 200 );
				get( &host , "/_host/nothing" , &[ ( "X-Forwarded-For" , &other ) ] );
			}
			assert_eq!( one( &host , "" ) , 429 );
		});
	});
}

#[ test ]
fn sizes() {
	const LIMIT: usize = 6_000_000;
	let host = set_up();
	let owner = Browser::signed_in( &host );
	let ask = |body: &str| owner.ask( &host , &[ ( "Origin" , HOME ) ] , body );
	let sized = |size: usize| {
		let ( before , after ) = ( r#"{"verb":"session.me","input":{"a":""# , r#""}}"# );
		format!( "{before}{}{after}" , "a".repeat( size - before.len() - after.len() ) )
	};
	assert_eq!( ask( &sized( LIMIT ) ).code() , "" );
	for size in [ LIMIT + 1 , LIMIT + 60_000 ] {
		let answer = ask( &sized( size ) );
		assert_eq!( answer.code() , "too_big" );
		let details = &answer.envelope()[ "error" ][ "details" ];
		assert_eq!( *details , serde_json::json!( { "limit": LIMIT , "size": size } ) );
	}

	// A small text can need a hundred times as much memory.
	let values = |count: usize| {
		format!( r#"{{"verb":"session.me","input":{{"a":[{}0]}}}}"# , "0,".repeat( count ) )
	};
	assert_eq!( ask( &values( 90_000 ) ).code() , "" );
	assert_eq!( ask( &values( 100_000 ) ).code() , "bad_request" );
}

#[ test ]
fn strangers_get_little_room() {
	const LIMIT: usize = STRANGER_SIZE as usize;
	let host = set_up();
	let sized = |size: usize| {
		let ( before , after ) = ( r#"{"verb":"links.look","input":{"link":""# , r#""}}"# );
		format!( "{before}{}{after}" , "a".repeat( size - before.len() - after.len() ) )
	};
	let stranger = Browser::default();
	let ask = |body: &str| stranger.ask( &host , &[ ( "Origin" , HOME ) ] , body );
	assert_eq!( ask( &sized( LIMIT ) ).code() , "not_found" );
	let answer = ask( &sized( LIMIT + 1 ) );
	assert_eq!( answer.code() , "too_big" );
	let details = &answer.envelope()[ "error" ][ "details" ];
	assert_eq!( *details , serde_json::json!( { "limit": LIMIT , "size": LIMIT + 1 } ) );
	// The same for what comes along with an opening, and for what is not sealed.
	let input = serde_json::json!( { "request": sized( LIMIT + 1 ) } );
	let answer = Line::connect( &host ).ask( &host , &[ ( "Origin" , HOME ) ] , &opening( &input ) );
	assert!( answer.text().contains( "too_big" ) );
	assert_eq!( call( &host , &[] , &sized( LIMIT + 1 ) ).code() , "too_big" );
	// More than that is not even kept until it can be opened, whoever says that it is theirs.
	let line = Line::open( &host , "" , None );
	let ( _ , message ) = line.seal( "{}" );
	let message = [ &message[ ..24 ] , &[ 0; 400_000 ] ].concat();
	assert_eq!( send_sealed( &host , &[] , &message ).code() , "too_big" );
	// For a connection that the host forgot, the shell has to know that it can send it again.
	for headers in [ vec![] , vec![ ( "Cookie" , "__Host-lambda=host.x.y" ) ] ] {
		for start in [ [ 0; 24 ] , [ 7; 24 ] ] {
			let message = [ &start[ .. ] , &[ 0; 400_000 ] ].concat();
			assert!( is_ended( &send_sealed( &host , &headers , &message ) ) );
		}
	}
}

#[ test ]
fn odd_bodies() {
	let host = Host::start( Setup::Pretended );
	let head = "POST /_host/api HTTP/1.1\r\nHost: lambda.example.com\r\nContent-Type: application/json; charset=utf-8\r\nAuthorization: bearer page-key\r\n";
	let describe = r#"{"verb":"host.describe"}"#;
	let mut connection = Connection::open( &host );
	// Without a length, small and then too big, and the connection is still good
	// for the next request after all that.
	let chunked = format!( "{head}Transfer-Encoding: chunked\r\n\r\n" );
	connection.write( format!( "{chunked}18\r\n{describe}\r\n0\r\n\r\n" ).as_bytes() );
	assert_eq!( connection.read().code() , "not_sealed" );
	let big = "a".repeat( 7_000_000 );
	connection.write( format!( "{chunked}{:x}\r\n{big}\r\n0\r\n\r\n" , big.len() ).as_bytes() );
	assert_eq!( connection.read().code() , "too_big" );
	connection.write( format!( "{head}Content-Length: 24\r\n\r\n{describe}" ).as_bytes() );
	assert_eq!( connection.read().code() , "not_sealed" );

	// One that stops halfway.
	connection.write( format!( "{head}Content-Length: 200000\r\n\r\n{{" ).as_bytes() );
	connection.stream().shutdown( Shutdown::Write ).unwrap();
	assert_eq!( connection.read().code() , "bad_request" );
}

#[ test ]
fn long_headers() {
	let host = Host::start( Setup::Pretended );
	let status = |length: usize| {
		let cookie = format!( "other={}" , "a".repeat( length ) );
		let headers = [ ( "Authorization" , "Bearer page-key" ) , ( "Cookie" , &cookie ) ];
		call( &host , &headers , r#"{"verb":"host.describe"}"# ).status
	};
	assert_eq!( ( status( 12_000 ) , status( 20_000 ) ) , ( 403 , 431 ) );
}

#[ test ]
fn a_stop_finishes_open_requests() {
	let mut host = Host::start( Setup::Pretended );
	check_health( host.port ).unwrap();
	let mut idle = Connection::open( &host );
	idle.write( b"GET /_host/health HTTP/1.1\r\nHost: lambda.example.com\r\n\r\n" );
	assert_eq!( idle.read().text() , "ok" );
	let mut slow = Connection::open( &host );
	let line = Line::open( &host , "" , None );
	let ( number , body ) = line.seal( r#"{"verb":"test.slow","key":"page-key"}"# );
	let head = "POST /_host/sealed HTTP/1.1\r\nHost: lambda.example.com\r\nContent-Type: application/octet-stream";
	let head = format!( "{head}\r\nOrigin: {HOME}\r\nContent-Length: {}\r\n\r\n" , body.len() );
	slow.write( &[ head.as_bytes() , &body ].concat() );
	thread::sleep( Duration::from_millis( 100 ) );
	let started = std::time::Instant::now();
	host.stop();
	assert!( started.elapsed() < Duration::from_secs( 2 ) );
	assert_eq!( line.read( number , slow.read() ).envelope()[ "result" ] , "done" );
	assert!( check_health( host.port ).is_err() );
}

/// Nothing that a caller sent, and nothing from inside, reaches the other side or
/// the log.
#[ test ]
fn nothing_private_gets_out() {
	let host = Host::start( Setup::Pretended );
	let line = Line::open( &host , "" , None );
	let mut ids = Vec::new();
	for verb in [ "test.panic" , "test.fail" , "unsaidverb.unsaidverb" , "host.describe" ] {
		let body = format!(
			r#"{{"verb":"{verb}","key":"page-key","csrf":"unsaidcsrf","input":{{"unsaidname":"unsaidvalue"}}}}"#
		);
		let answer = line.ask(
			&host ,
			&[ ( "Origin" , HOME ) , ( "Cookie" , "__Host-lambda=unsaidcookie" ) ] ,
			&body ,
		);
		assert!( !answer.text().contains( "private" ) && !answer.text().contains( "unsaid" ) );
		assert_eq!( answer.code() == "host_failed" , verb.starts_with( "test." ) , "{verb}" );
		ids.push( answer.envelope()[ "request_id" ].as_str().unwrap().to_owned() );
	}
	let lines = LINES.lock().unwrap();
	for id in ids {
		let calls = lines.iter().filter( |line| line.starts_with( &format!( "[call] {id} " ) ) );
		assert_eq!( calls.count() , 1 );
	}
	let shown = lines.iter().any( |line| line.contains( "unsaid" ) || line.contains( "page-key" ) );
	assert!( !shown );
}

#[ test ]
fn files_of_one_version() {
	let host = Host::start( Setup::New );
	let worker = get( &host , "/_host/worker.js" , &[] );
	let version = worker.header( "lambda-version" ).to_owned();
	assert!( worker.text().contains( &format!( "const VERSION = \"{version}\";" ) ) );
	assert!( worker.text().contains( "\"/_host/sign-in\"" ) );
	assert_eq!( worker.header( "Service-Worker-Allowed" ) , "/" );
	let policy = worker.header( "Content-Security-Policy" );
	assert_eq!( policy , "default-src 'none'; connect-src 'self'" );

	let path = "/_host/shell/js/a.js";
	let right = get( &host , &format!( "{path}?v={version}" ) , &[] );
	assert_eq!( right.body , get( &host , path , &[] ).body );
	// A page of another version starts over.
	let wrong = get( &host , &format!( "{path}?v=other" ) , &[] );
	assert_eq!( wrong.text().trim() , "location.reload();" );
	assert_eq!( get( &host , "/_host/lib/host.css?v=other" , &[] ).status , 409 );

	let kept = get( &host , "/_host/shell/kept.json" , &[] );
	let kept: serde_json::Value = serde_json::from_str( kept.text() ).unwrap();
	assert_eq!( kept[ "version" ] , *version );
	assert_eq!( kept[ "files" ][ path ][ 0 ] , right.header( "Content-Type" ) );
	// The reader for codes comes only when it is asked for.
	let reader = "/_host/shell/vendor/zxing_reader.wasm";
	let found = get( &host , &format!( "{reader}?v={version}" ) , &[] );
	assert_eq!( found.header( "Content-Type" ) , "application/wasm" );
	assert!( kept[ "files" ][ reader ].is_null() );
	// Nobody gets the empty page around a kept one from the host.
	assert_eq!( get( &host , "/_host/saved/" , &[] ).status , 404 );
}
