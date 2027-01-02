use std::sync::Arc;
use std::thread;
use std::time::{ Duration , Instant };

use jiff::Timestamp;
use serde_json::{ Value , json };

use super::client::{ Answer , send_from };
use super::line::with_key;
use super::sign_in::{ Browser , with_app };
use super::{ HOME , Host , link_folder , runtime };
use crate::encryption::Uuid;
use crate::log::tests::LINES;
use crate::outside::Outside;
use crate::store::DOC_META;
use crate::web::{ ForLambdas , serve_lambdas };
use crate::wire::Reach;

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
		self.through( "lambdas/docs" , requests )
	}

	/// The same with another lambda that does what `docs` does.
	fn through( &self , lambda: &str , requests: &Value ) -> ( Vec<Value> , Value ) {
		let mut answer = self.call( lambda , &json!( { "requests": requests } ) ).envelope();
		assert_eq!( answer[ "error" ] , Value::Null , "{lambda}" );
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
	assert_eq!( context[ "address" ] , *page.host.for_lambdas );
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
	let ( folder , variables ) = if link_folder().is_some() {
		let proxies = [ "HTTPS_PROXY" , "HTTP_PROXY" , "LANG" , "NO_PROXY" , "PATH" , "TMPDIR" ];
		let small = [ "http_proxy" , "https_proxy" , "no_proxy" ];
		( "lambda" , [ &[ "HOME" ] , &proxies[ .. ] , &small ].concat() )
	} else {
		( "code" , vec![ "PATH" , "TMPDIR" ] )
	};
	let around =
		json!( { "folder": folder , "variables": variables , "temporary": [] , "lines": 1 } );
	assert_eq!( result[ "around" ] , around );

	// Its key ended with it.
	let key = format!( "Bearer {}" , context[ "key" ].as_str().unwrap() );
	let body = json!( { "verb": "host.describe" } ).to_string();
	let headers = [ ( "Content-Type" , "application/json" ) , ( "Authorization" , &*key ) ];
	let late = page.host.send_as_lambda( "POST" , "/_host/api" , &headers , body.as_bytes() );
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
	let ask = |headers: &[ ( &str , &str ) ] , verb: &str| {
		let mut all = vec![ ( "Content-Type" , "application/json" ) ];
		all.extend( headers );
		let body = json!( { "verb": verb , "input": { "link": "x" } } ).to_string();
		page.host.send_as_lambda( "POST" , "/_host/api" , &all , body.as_bytes() )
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
	// A verb of pages alone.
	assert_eq!(
		ask( &[ ( "Authorization" , "Bearer lambda-key" ) ] , "docs.changes" ).code() ,
		"not_allowed"
	);
	for path in [ "/" , "/_host/health" , "/test" ] {
		assert_eq!( page.host.send_as_lambda( "GET" , path , &[] , b"" ).status , 404 , "{path}" );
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
	]);
	let ( answers , context ) = page.through_lambda( &requests );
	let codes: Vec<_> =
		answers.iter().map( |answer| answer[ "error" ][ "code" ].as_str().unwrap_or( "" ) ).collect();
	assert_eq!( codes , [ "" , "" , "" , "not_listed" , "not_listed" , "not_listed" , "" ] );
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

/// What differs from one call to the next, such as an ID or a time, in place of which it says so.
fn steady( value: &mut Value ) {
	match value {
		Value::String( text ) if text.parse::<Uuid>().is_ok() => *text = "an ID".to_owned() ,
		Value::String( text ) if text.parse::<Timestamp>().is_ok() => *text = "a time".to_owned() ,
		Value::Array( all ) => all.iter_mut().for_each( steady ) ,
		Value::Object( all ) => all.values_mut().for_each( steady ) ,
		_ => {}
	}
}

/// A program, WebAssembly and JavaScript ask for the same, and the host answers each alike.
#[ test ]
fn every_kind_of_lambda_gets_the_same_answers() {
	let one = |verb: &str , input: Value| json!( { "verb": verb , "input": input } );
	let card = |rest: Value| {
		let mut input = json!( { "collection": "cards" , "id": "a" } );
		input.as_object_mut().unwrap().extend( rest.as_object().unwrap().clone() );
		input
	};
	let locked =
		|verb: &str , input: Value| json!( { "verb": verb , "input": input , "with_lock": true } );
	let requests = json!( [
		one( "docs.create" , card( json!( { "data": { "title": "Käse \u{1f9c0}" , "count": 1 , "list": [] } } ) ) ) ,
		one( "docs.create" , card( json!( { "data": {} } ) ) ) ,
		one( "docs.get" , card( json!( {} ) ) ) ,
		one( "docs.set" , card( json!( { "fields": { "title": "b" } , "base_revision": 1 } ) ) ) ,
		one( "docs.set" , card( json!( { "fields": { "title": "c" } , "base_revision": 1 } ) ) ) ,
		one( "docs.add_to_number" , card( json!( { "field": "count" , "by": 2.5 } ) ) ) ,
		one( "docs.add_to_list" , card( json!( { "field": "list" , "items": [ "x" , "y" ] } ) ) ) ,
		one( "docs.remove_from_list" , card( json!( { "field": "list" , "items": [ "x" ] } ) ) ) ,
		one( "docs.remove" , card( json!( { "fields": [ "title" ] } ) ) ) ,
		one( "docs.batch" , json!( { "changes": [
			one( "docs.replace" , card( json!( { "data": { "count": 9 } } ) ) ) ,
			one( "docs.create" , json!( { "collection": "notes" , "id": "n" , "data": { "a": null } } ) ) ,
		]})) ,
		one( "docs.list" , json!( { "collection": "cards" , "limit": 1 } ) ) ,
		one( "docs.query" , json!( { "collection": "cards" , "where": { "count": 9 } } ) ) ,
		one( "docs.delete" , card( json!( {} ) ) ) ,
		one( "docs.trash" , json!( { "collection": "cards" } ) ) ,
		one( "docs.restore" , card( json!( {} ) ) ) ,
		one( "docs.get" , json!( { "collection": "boards" , "id": "a" } ) ) ,
		one( "locks.take" , json!( { "collection": "cards" , "name": "all" , "wait": 0 } ) ) ,
		locked( "docs.set" , card( json!( { "fields": { "title": "locked" } } ) ) ) ,
		locked( "locks.release" , json!( { "collection": "cards" , "name": "all" } ) ) ,
		one( "secrets.get" , json!( { "name": "shop" } ) ) ,
		one( "secrets.get" , json!( { "name": "other" } ) ) ,
		one( "people.me" , json!( {} ) ) ,
		one( "host.describe" , json!( {} ) ) ,
		one( "logs.write" , json!( { "level": "info" , "message": "one line" } ) ) ,
		one( "lambdas.call" , json!( { "lambda": "lambdas/echo" } ) ) ,
		one( "no.verb" , json!( {} ) ) ,
		{ "sleep": 0.01 } ,
	]);
	let all = [ "docs" , "docs-wasm" , "docs-js" ].map( |name| {
		let page = Page::open();
		let ( answers , mut context ) = page.through( &format!( "lambdas/{name}" ) , &requests );
		assert_eq!( answers.len() , 26 , "{name}" );
		// How the host is reached is not for the code that runs here.
		for key in [ "address" , "key" ] {
			let had = context.as_object_mut().unwrap().remove( key );
			assert_eq!( had.is_some() , name == "docs" , "{name} {key}" );
		}
		context[ "lambda" ].take();
		let answers = answers.into_iter().map( |mut answer| {
			let mut half = json!( { "result": answer[ "result" ].take() , "error": answer[ "error" ].take() , "status": answer[ "status" ] } );
			steady( &mut half );
			half
		});
		let answers: Vec<_> = answers.collect();
		steady( &mut context );
		( answers , context )
	});
	let works = all[ 0 ].0.iter().filter( |answer| answer[ "status" ] == 200 ).count();
	assert!( works >= 18 , "{:#?}" , all[ 0 ].0 );
	for other in &all[ 1.. ] {
		for ( at , ( want , got ) ) in all[ 0 ].0.iter().zip( &other.0 ).enumerate() {
			assert_eq!( got , want , "{}" , requests[ at ] );
		}
		assert_eq!( other.1 , all[ 0 ].1 );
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
	});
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
		for answer in waiting.map( |one| one.join().unwrap() ) {
			assert_eq!( error( &answer ) , ( 429 , "too_busy".into() , "host".into() ) );
			assert!( answer.envelope()[ "error" ][ "retry_after" ].is_number() );
		}
		for answer in first.map( |one| one.join().unwrap() ) {
			assert_eq!( error( &answer ) , ( 500 , "timed_out".into() , "lambda".into() ) );
		}
	});
	assert!( started.elapsed() < Duration::from_secs( 5 ) );

	// With a turn, a deadline before the lambda's own limit counts too.
	let started = Instant::now();
	short[ "deadline" ] = ( Timestamp::now() + Duration::from_millis( 500 ) ).to_string().into();
	assert_eq!( error( &page.send( &short ) ).2 , "lambda" );
	assert!( started.elapsed() < Duration::from_millis( 990 ) , "{:?}" , started.elapsed() );
}

/// Each call gets a line of its own, and the sandbox stays for the next one of the same person.
#[ test ]
fn a_warm_lambda() {
	let page = Page::open();
	let call = |input: Value| page.call( "lambdas/counter" , &input );
	let told = |answer: &Answer| {
		let result = &answer.envelope()[ "result" ];
		( result[ "own" ].as_str().unwrap().to_owned() , result[ "calls" ].as_u64().unwrap() )
	};
	let first = call( json!( {} ) );
	let ( own , calls ) = told( &first );
	assert_eq!( calls , 1 );
	let second = call( json!( {} ) );
	assert_eq!( told( &second ) , ( own.clone() , 2 ) );
	let key = |answer: &Answer| answer.envelope()[ "result" ][ "context" ][ "key" ].clone();
	assert_ne!( key( &first ) , key( &second ) );

	// While it is busy another one works.
	thread::scope( |scope| {
		let slow = scope.spawn( || told( &call( json!( { "sleep": 1 } ) ) ) );
		thread::sleep( Duration::from_millis( 300 ) );
		assert_ne!( told( &call( json!( {} ) ) ).0 , own );
		assert_eq!( slow.join().unwrap() , ( own.clone() , 3 ) );
	});

	// One that ends, or says more than its answer, gets no more calls.
	for bad in [ json!( { "exit": 0 } ) , json!( { "exit": 3 } ) ] {
		assert_eq!( error( &call( bad ) ).1 , "lambda_failed" );
	}
	let ( own , _ ) = told( &call( json!( { "twice": true } ) ) );
	thread::sleep( Duration::from_millis( 300 ) );
	let ( other , calls ) = told( &call( json!( {} ) ) );
	assert_ne!( other , own );
	assert_eq!( calls , 1 );
}

/// The runner says from which sandbox a request is. A key that got out of its own is no use.
#[ test ]
fn a_key_from_another_sandbox() {
	let page = Page::open();
	let folder = tempfile::TempDir::new().unwrap();
	let _inside = runtime().enter();
	let pass = link::Pass::random().unwrap();
	let door = ForLambdas::at_socket(
		folder.path() ,
		pass.clone() ,
		Outside::new( Arc::default() , Vec::new() , Arc::default() ) ,
	)
	.unwrap();
	runtime().spawn( serve_lambdas(
		door ,
		page.host.dispatcher.clone() ,
		6_000_000 ,
		std::future::pending() ,
	));
	let people = &page.host.people;
	let member = |( name , id ): ( &String , &Uuid )| ( name.clone() , *id );
	let ( _ , instance ) = people.instance_names().iter().map( member ).next().unwrap();
	let account = people.accounts_of_instance( instance ).unwrap()[ 0 ].0;
	let reach = Reach::nothing( instance , account );
	let ( own , other ) = ( Uuid::random() , Uuid::random() );
	let key = people.new_call_key( own , reach );
	let socket = folder.path().join( link::HOST_SOCKET );
	let ask = |from: Uuid| {
		let bearer = format!( "Bearer {}" , &*key.reveal() );
		let headers = [ ( "Content-Type" , "application/json" ) , ( "Authorization" , &*bearer ) ];
		let body = json!( { "verb": "host.describe" } ).to_string();
		send_from( from , &pass , &socket , "POST" , "/_host/api" , &headers , body.as_bytes() ).code()
	};
	assert_eq!( ask( own ) , "" );
	assert_eq!( ask( other ) , "key_expired" );
	assert_eq!( ask( own ) , "" );
}

/// A lambda in a virtual machine has no other way out than the proxy.
#[ test ]
#[ ignore = "only tests/sandbox.sh has virtual machines, and processes do not use the proxy" ]
fn a_lambda_that_asks_other_sites() {
	let page = Page::open();
	assert!( link_folder().is_some() );
	let addresses = [
		( "http://example.com/a" , 200 , "OK" ) ,
		( "http://example.com/redirect" , 403 , "private.example.com is not in allowed_hosts" ) ,
		( "http://evil.example.org/" , 403 , "evil.example.org is not in allowed_hosts" ) ,
		( "https://evil.example.org/" , 0 , "evil.example.org is not in allowed_hosts" ) ,
		( "http://private.example.net/" , 403 , "private.example.net has a private address" ) ,
		( "http://machine.example.net/" , 403 , "machine.example.net has a private address" ) ,
	];
	let input = json!( { "addresses": addresses.map( |( address , .. )| address ) } );
	let answer = page.call( "lambdas/out" , &input ).envelope();
	for ( ( address , status , says ) , found ) in
		addresses.iter().zip( answer[ "result" ].as_array().unwrap() )
	{
		assert_eq!( found[ 0 ] , *status , "{address}: {found}" );
		assert!( found[ 1 ].as_str().unwrap().contains( says ) , "{address}: {found}" );
	}
	// Each of the four sites is in the log once.
	let id = answer[ "request_id" ].as_str().unwrap();
	let lines = LINES.lock().unwrap();
	let start = format!( "[outside] {id} site_not_allowed: " );
	assert_eq!( lines.iter().filter( |line| line.starts_with( &start ) ).count() , 4 , "{lines:?}" );
	drop( lines );

	// One in JavaScript goes through the same proxy, and is told the same.
	let answer = page.call( "lambdas/out-js" , &input ).envelope();
	for ( ( address , status , says ) , found ) in
		addresses.iter().zip( answer[ "result" ].as_array().unwrap() )
	{
		assert_eq!( found[ 0 ] == 200 , *status == 200 , "{address}: {found}" );
		let text = found[ 1 ].as_str().unwrap();
		assert!( *status == 200 || text.contains( says ) , "{address}: {found}" );
	}
}

/// `tests/sandbox.sh` kills the runner when the file is there, and starts it again.
#[ test ]
#[ ignore = "only tests/sandbox.sh can do its part" ]
fn a_runner_that_is_killed() {
	let page = Page::open();
	let now = link_folder().expect( "a runner" ).join( "kill-now" );
	let long = json!( { "sleep": 20 } );
	thread::scope( |scope| {
		let running = scope.spawn( || page.call( "lambdas/counter" , &long ) );
		thread::sleep( Duration::from_secs( 2 ) );
		std::fs::write( &now , "" ).unwrap();
		assert_eq!( error( &running.join().unwrap() ) , ( 500 , "sandbox_ended".into() , "host".into() ) );
	});
	let killed = Instant::now();
	loop {
		let answer = page.call( "lambdas/counter" , &json!( {} ) );
		if answer.status == 200 {
			break;
		}
		assert_eq!( error( &answer ) , ( 503 , "no_sandbox".into() , "host".into() ) );
		assert!( killed.elapsed() < Duration::from_secs( 40 ) , "it never came back" );
		thread::sleep( Duration::from_secs( 1 ) );
	}
}
