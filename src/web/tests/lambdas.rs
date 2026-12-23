use std::thread;
use std::time::{ Duration , Instant };

use jiff::Timestamp;
use serde_json::{ Value , json };

use super::client::{ Answer , send_to };
use super::line::with_key;
use super::sign_in::{ Browser , with_app };
use super::{ HOME , Host };
use crate::log::tests::LINES;
use crate::store::DOC_META;

const ACTION: &str = "c1a7a1de-0d0b-4a53-8a53-1d1f3b1f0f77";

/// The test app's first page, opened.
struct Page {
	host: Host ,
	browser: Browser ,
	key: String ,
}

impl Page {
	fn open() -> Self {
		let host = with_app();
		let input = json!( { "path": "/test" } );
		let browser = Browser::signed_in( &host );
		let opened = browser.send( &host , HOME , "session.open_page" , &input );
		let key = opened.envelope()[ "result" ][ "key" ].as_str().unwrap().to_owned();
		Self { host , browser , key }
	}

	fn send( &self , body: &Value ) -> Answer {
		let body = with_key( &body.to_string() , &self.key );
		self.browser.ask( &self.host , &[ ( "Origin" , HOME ) ] , &body )
	}

	fn call( &self , lambda: &str , input: &Value ) -> Answer {
		let input = json!( { "lambda": lambda , "input": input } );
		self.send( &json!( { "verb": "lambdas.call" , "input": input , "action_id": ACTION } ) )
	}

	/// Lets the lambda `docs` send requests, and gives the answers and its context.
	fn through_lambda( &self , requests: &Value ) -> ( Vec<Value> , Value ) {
		let mut answer = self.call( "lambdas/docs" , &json!( { "requests": requests } ) ).envelope();
		let mut result = answer[ "result" ].take();
		let answers = result[ "answers" ].take();
		( answers.as_array().unwrap().clone() , result[ "context" ].take() )
	}
}

/// The status, the code and the source of an error.
fn error( answer: &Answer ) -> ( u16 , String , String ) {
	let error = &answer.envelope()[ "error" ];
	let text = |name: &str| error[ name ].as_str().unwrap().to_owned();
	( answer.status , text( "code" ) , text( "source" ) )
}

#[ test ]
fn what_a_lambda_gets() {
	let page = Page::open();
	let before = Timestamp::now();
	let envelope = page.call( "test/lambdas/echo" , &json!( { "a": [ 1 , "é\n" ] } ) ).envelope();
	let result = &envelope[ "result" ];
	assert_eq!( result[ "input" ] , json!( { "a": [ 1 , "é\n" ] } ) );
	let context = &result[ "context" ];
	let names: Vec<_> = context.as_object().unwrap().keys().map( String::as_str ).collect();
	let want =
		[ "action_id" , "address" , "caller" , "deadline" , "instance" , "key" , "lambda" , "request_id" ];
	assert_eq!( names , want );
	assert_eq!( context[ "lambda" ] , "test/lambdas/echo" );
	assert_eq!(
		( &context[ "request_id" ] , &context[ "action_id" ] ) ,
		( &envelope[ "request_id" ] , &json!( ACTION ) )
	);
	let address = format!( "http://127.0.0.1:{}/_host/api" , page.host.lambda_port );
	assert_eq!( context[ "address" ] , *address );
	assert_eq!(
		( &context[ "caller" ][ "name" ] , &context[ "caller" ][ "role" ] ) ,
		( &json!( "Sam" ) , &json!( "owner" ) )
	);
	assert_eq!(
		( &context[ "instance" ][ "name" ] , &context[ "instance" ][ "short_name" ] ) ,
		( &json!( "Home" ) , &json!( "home" ) )
	);
	let deadline: Timestamp = context[ "deadline" ].as_str().unwrap().parse().unwrap();
	let left = Duration::try_from( deadline.duration_since( before ) ).unwrap();
	assert!( ( Duration::from_secs( 29 )..Duration::from_secs( 35 ) ).contains( &left ) , "{left:?}" );
	// macOS adds one that begins with "__", which the lambda leaves out.
	let around = json!( {
		"folder": "echo" , "variables": [ "PATH" , "TMPDIR" ] , "temporary": [] , "lines": 1 ,
	} );
	assert_eq!( result[ "around" ] , around );

	// Its key ended with it.
	let key = format!( "Bearer {}" , context[ "key" ].as_str().unwrap() );
	let body = json!( { "verb": "host.describe" } ).to_string();
	let headers = [ ( "Content-Type" , "application/json" ) , ( "Authorization" , &*key ) ];
	let late = send_to( page.host.lambda_port , "POST" , "/_host/api" , &headers , body.as_bytes() );
	assert_eq!( late.code() , "key_expired" );

	// Without input it is an empty object, and it can be any other value.
	let none =
		page.send( &json!( { "verb": "lambdas.call" , "input": { "lambda": "lambdas/echo" } } ) );
	assert_eq!( none.envelope()[ "result" ][ "input" ] , json!( {} ) );
	assert_eq!( page.call( "lambdas/echo" , &json!( [ 1 ] ) ).envelope()[ "result" ][ "input" ] , json!( [ 1 ] ) );
	let page = Page { key: context[ "key" ].as_str().unwrap().to_owned() , ..page };
	assert_eq!( page.send( &json!( { "verb": "host.describe" } ) ).code() , "key_expired" );
}

#[ test ]
fn the_port_for_lambdas_takes_only_their_keys() {
	let page = Page::open();
	let port = page.host.lambda_port;
	let ask = |headers: &[ ( &str , &str ) ] , verb: &str| {
		let mut all = vec![ ( "Content-Type" , "application/json" ) ];
		all.extend( headers );
		let body = json!( { "verb": verb , "input": { "link": "x" } } ).to_string();
		send_to( port , "POST" , "/_host/api" , &all , body.as_bytes() )
	};
	let owner = Browser::signed_in( &page.host );
	let cookie = format!( "__Host-lambda={}" , owner.cookie );
	for verb in [ "links.look" , "links.use" , "session.me" , "host.describe" ] {
		assert_eq!( ask( &[ ( "Cookie" , &cookie ) ] , verb ).code() , "not_signed_in" , "{verb}" );
		// No site is at this address, so a browser cannot be right here.
		assert_eq!( ask( &[ ( "Origin" , HOME ) , ( "Cookie" , &cookie ) ] , verb ).code() , "wrong_origin" );
	}
	let page_key = format!( "Bearer {}" , page.key );
	assert_eq!( ask( &[ ( "Authorization" , &page_key ) ] , "host.describe" ).code() , "not_allowed" );
	assert_eq!( ask( &[ ( "Authorization" , "Bearer lambda-key" ) ] , "host.describe" ).code() , "" );
	// The page's own verb is not one of a lambda.
	assert_eq!(
		ask( &[ ( "Authorization" , "Bearer lambda-key" ) ] , "lambdas.call" ).code() ,
		"not_allowed"
	);
	for path in [ "/" , "/_host/health" , "/test" ] {
		assert_eq!( send_to( port , "GET" , path , &[] , b"" ).status , 404 , "{path}" );
	}
}

#[ test ]
fn what_a_lambda_reaches() {
	let page = Page::open();
	let list = |collection: &str| json!( { "verb": "docs.list" , "input": { "collection": collection } } );
	let create = |collection: &str| {
		let input =
			json!( { "collection": collection , "id": "a" , "data": { "by": "lambda" } } );
		json!( { "verb": "docs.create" , "input": input } )
	};
	let requests = json!( [
		// The page's, the lambda's own, and the one where the lambda may do more.
		create( "cards" ) , create( "notes" ) , create( "reports" ) ,
		list( "boards" ) , { "verb": "docs.create" , "input": { "collection": "boards" , "data": {} } } ,
		{ "verb": "lambdas.call" , "input": { "lambda": "lambdas/echo" } } ,
		{ "verb": "people.me" } ,
	] );
	let ( answers , context ) = page.through_lambda( &requests );
	let codes: Vec<_> =
		answers.iter().map( |answer| answer[ "error" ][ "code" ].as_str().unwrap_or( "" ) ).collect();
	assert_eq!( codes , [ "" , "" , "" , "not_listed" , "not_listed" , "not_allowed" , "" ] );
	assert!( answers.iter().all( |answer| answer[ "request_id" ] == context[ "request_id" ] ) );
	assert_eq!( answers[ 6 ][ "result" ][ "name" ] , "Sam" );

	// The page itself reaches no more than before.
	assert_eq!( page.send( &list( "notes" ) ).code() , "not_listed" );
	let mut other = create( "reports" );
	other[ "input" ][ "id" ] = "b".into();
	assert_eq!( page.send( &other ).code() , "not_allowed" );
	let cards = page.send( &list( "cards" ) ).envelope();
	assert_eq!( cards[ "result" ][ "items" ][ 0 ][ "data" ] , json!( { "by": "lambda" } ) );

	// Each of the three writes has the action of the page's call.
	let instance = context[ "instance" ][ "id" ].as_str().unwrap().parse().unwrap();
	let instance = page.host.people.instance( instance ).unwrap();
	let metas = instance.database.view( |tx| tx.all::<Value>( DOC_META ) ).unwrap();
	assert_eq!( metas.len() , 3 );
	for ( _ , meta ) in metas {
		assert!( meta.to_string().contains( ACTION ) , "{meta}" );
	}
}

#[ test ]
fn ways_to_fail() {
	let page = Page::open();
	let owned = |status , code: &str , source: &str| ( status , code.to_owned() , source.to_owned() );
	let own = r#"{"error": {"code": "no_milk", "message": "None.", "status": 418}}"#;
	for ( input , want ) in [
		( json!( { "stdout": own , "exit": 3 } ) , ( 418 , "no_milk" ) ) ,
		( json!( {} ) , ( 500 , "bad_lambda_answer" ) ) ,
		( json!( { "stdout": "{" } ) , ( 500 , "bad_lambda_answer" ) ) ,
		( json!( { "exit": 1 } ) , ( 500 , "lambda_failed" ) ) ,
		( json!( { "signal": 9 } ) , ( 500 , "lambda_failed" ) ) ,
		( json!( { "stdout_size": 7_000_000 } ) , ( 413 , "too_big" ) ) ,
	] {
		let answer = page.call( "lambdas/play" , &input );
		assert_eq!( error( &answer ) , owned( want.0 , want.1 , "lambda" ) , "{input}" );
	}
	let started = Instant::now();
	let answer = page.call( "lambdas/sleeper" , &json!( {} ) );
	assert_eq!( error( &answer ) , owned( 500 , "timed_out" , "lambda" ) );
	assert!( started.elapsed() >= Duration::from_secs( 1 ) );

	for ( lambda , want ) in [
		( "lambdas/not-listed" , ( 403 , "not_listed" ) ) ,
		( "other/lambdas/echo" , ( 403 , "not_listed" ) ) ,
		( "pages/start" , ( 400 , "bad_input" ) ) ,
		( "../lambdas/echo" , ( 400 , "bad_input" ) ) ,
		( "" , ( 400 , "bad_input" ) ) ,
	] {
		let answer = page.call( lambda , &json!( {} ) );
		assert_eq!( error( &answer ) , owned( want.0 , want.1 , "host" ) , "{lambda}" );
	}
}

#[ test ]
fn stderr_goes_to_the_log() {
	let page = Page::open();
	let stderr = "first of stderr\n\n[start] not\u{1b}[31m the host\n";
	let input =
		json!( { "stdout": "{\"result\": 1}" , "stderr": stderr , "stderr_size": 1_000_000 } );
	let answer = page.call( "lambdas/play" , &input ).envelope();
	assert_eq!( answer[ "result" ] , 1 );
	let id = answer[ "request_id" ].as_str().unwrap();
	let lines = LINES.lock().unwrap();
	let lines: Vec<_> = lines.iter().filter( |line| line.contains( id ) ).collect();
	let start = format!( "[lambda] {id}" );
	assert_eq!( *lines[ 0 ] , format!( "{start} | first of stderr" ) );
	assert_eq!( *lines[ 1 ] , format!( "{start} | [start] not [31m the host" ) );
	assert!( lines[ 2 ].len() < 64_200 && lines[ 2 ].ends_with( "eee" ) );
	assert_eq!( *lines[ 3 ] , format!( "{start} wrote more on stderr, which is left out" ) );
	assert!( lines[ 4 ].starts_with( "[call]" ) && lines.len() == 5 );
}

#[ test ]
fn a_call_that_waits_for_a_page_that_ended() {
	let page = Page::open();
	let sleep = || page.call( "lambdas/sleeper" , &json!( {} ) );
	thread::scope( |scope| {
		let _running = [ (); 4 ].map( |()| scope.spawn( sleep ) );
		thread::sleep( Duration::from_millis( 300 ) );
		let waiting = scope.spawn( sleep );
		thread::sleep( Duration::from_millis( 300 ) );
		page.browser.send( &page.host , HOME , "session.sign_out" , &json!( {} ) );
		assert_eq!( error( &waiting.join().unwrap() ) , ( 401 , "key_expired".into() , "host".into() ) );
	} );
}

#[ test ]
fn many_at_once() {
	let page = Page::open();
	// The first four are stopped after one second. The rest get no turn in time.
	let deadline = Timestamp::now() + Duration::from_millis( 900 );
	let long = json!( { "verb": "lambdas.call" , "input": { "lambda": "lambdas/sleeper" } } );
	let mut short = long.clone();
	short[ "deadline" ] = deadline.to_string().into();
	let started = Instant::now();
	thread::scope( |scope| {
		let first = [ (); 4 ].map( |()| scope.spawn( || page.send( &long ) ) );
		thread::sleep( Duration::from_millis( 300 ) );
		let waiting = [ (); 8 ].map( |()| scope.spawn( || page.send( &short ) ) );
		thread::sleep( Duration::from_millis( 300 ) );
		let refused = page.send( &short );
		assert_eq!( error( &refused ).1 , "too_many_requests" );
		assert!( refused.envelope()[ "error" ][ "retry_after" ].is_number() );
		for answer in waiting.map( |one| one.join().unwrap() ) {
			assert_eq!( error( &answer ) , ( 500 , "timed_out".into() , "host".into() ) );
		}
		for answer in first.map( |one| one.join().unwrap() ) {
			assert_eq!( error( &answer ) , ( 500 , "timed_out".into() , "lambda".into() ) );
		}
	} );
	assert!( started.elapsed() < Duration::from_secs( 5 ) );

	// With a turn, a deadline before the lambda's own limit counts too.
	let started = Instant::now();
	short[ "deadline" ] = ( Timestamp::now() + Duration::from_millis( 500 ) ).to_string().into();
	assert_eq!( error( &page.send( &short ) ).2 , "lambda" );
	assert!( started.elapsed() < Duration::from_millis( 990 ) , "{:?}" , started.elapsed() );
}
