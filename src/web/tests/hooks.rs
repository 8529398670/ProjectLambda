//! What other services send to the address of a webhook, and the lambda that gets it.

use std::thread::sleep;
use std::time::{ Duration , Instant };

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::{ Value , json };

use super::HOME;
use super::client::{ Answer , send };
use super::jobs::{ Page , code };
use crate::encryption::{ Uuid , hmac_sha256 };
use crate::log::tests::LINES;

/// Everything a page or lambda does with docs, with what it needs.
fn others() -> Vec<Value> {
	let one = |verb: &str , more: Value| {
		let mut input = json!( { "collection": "a" , "id": "there" } );
		input.as_object_mut().unwrap().extend( more.as_object().unwrap().clone() );
		json!( { "verb": verb , "input": input } )
	};
	vec![
		one( "docs.get" , json!( {} ) ) ,
		one( "docs.set" , json!( { "fields": { "x": 2 } } ) ) ,
		one( "docs.replace" , json!( { "data": {} } ) ) ,
		one( "docs.remove" , json!( { "fields": [ "x" ] } ) ) ,
		one( "docs.add_to_number" , json!( { "field": "x" , "by": 1 } ) ) ,
		one( "docs.delete" , json!( {} ) ) ,
		one( "docs.restore" , json!( {} ) ) ,
		one( "docs.copies" , json!( {} ) ) ,
		json!( { "verb": "docs.list" , "input": { "collection": "a" } } ) ,
		json!( { "verb": "docs.query" , "input": { "collection": "a" } } ) ,
		json!( { "verb": "docs.trash" , "input": { "collection": "a" } } ) ,
		json!( { "verb": "docs.changes" , "input": { "collection": "a" , "since": 0 } } ) ,
	]
}

struct Hook {
	page: Page ,
	about: Value ,
	path: String ,
}

impl Hook {
	fn new( more: &Value ) -> Self {
		let page = Page::open();
		let me = page.screen( "accounts.list" , &json!( {} ) )[ "result" ][ "items" ][ 0 ][ "id" ].take();
		let choices = page.screen( "my_schedules.choices" , &json!( { "account": me } ) );
		let app = choices[ "result" ][ "apps" ][ 0 ][ "id" ].clone();
		let about = json!( { "instance": page.home().id.to_string() , "name": "shop" } );
		let mut input = json!( {
			"name": "shop" , "account": me , "app": app , "lambda": "test/lambdas/hook" ,
			"collections": { "a": "change" } ,
		});
		input.as_object_mut().unwrap().extend( more.as_object().unwrap().clone() );
		let made = page.screen( "hooks.save" , &input );
		assert_eq!( code( &made ) , "" , "{made}" );
		assert!( !made.to_string().contains( "/_host/hooks/" ) , "{made}" );
		let mut hook = Self { page , about , path: String::new() };
		hook.path = hook.address( "hooks.address" , &json!( {} ) );
		hook
	}

	fn address( &self , verb: &str , more: &Value ) -> String {
		let mut input = self.about.clone();
		input.as_object_mut().unwrap().extend( more.as_object().unwrap().clone() );
		let given = self.page.screen( verb , &input );
		let address = given[ "result" ][ "address" ].as_str().unwrap_or_else( || panic!( "{given}" ) );
		address.strip_prefix( HOME ).unwrap().to_owned()
	}

	fn send( &self , method: &str , headers: &[ ( &str , &str ) ] , body: &[ u8 ] ) -> Answer {
		send( &self.page.host , method , &self.path , headers , body )
	}

	fn post( &self , body: &Value ) -> Answer {
		self.send( "POST" , &[] , body.to_string().as_bytes() )
	}

	/// What the lambda says that it got, if the webhook waits for it.
	fn told( &self , body: &Value ) -> Value {
		let answer = self.post( body );
		assert_eq!( answer.status , 200 , "{}" , answer.text() );
		serde_json::from_slice( &answer.body ).unwrap()
	}

	/// Waits until there are as many jobs that have finished.
	fn finished( &self , count: usize ) -> Vec<Value> {
		let started = Instant::now();
		loop {
			let jobs = self.page.jobs();
			if jobs.iter().filter( |job| job[ "state" ] == "finished" ).count() == count {
				return jobs;
			}
			assert!( started.elapsed() < Duration::from_secs( 40 ) , "{jobs:?}" );
			sleep( Duration::from_millis( 50 ) );
		}
	}
}

#[ test ]
fn all_that_was_sent_comes_to_the_lambda() {
	let hook = Hook::new( &json!( {} ) );
	let headers = [
		( "X-Event" , "paid" ) ,
		( "X-Tag" , "one" ) ,
		( "X-Tag" , "two" ) ,
		( "Cookie" , "a=1" ) ,
		( "CF-Connecting-IP" , "192.0.2.7" ) ,
		( "X-Forwarded-For" , "192.0.2.7" ) ,
	];
	let path = format!( "{}?a=1&a=%202" , hook.path );
	let answer = send( &hook.page.host , "PUT" , &path , &headers , &[ 0 , 159 , 146 , 150 , 255 ] );
	assert_eq!( ( answer.status , answer.text() ) , ( 200 , "" ) );
	let jobs = hook.finished( 1 );
	let result = hook.page.of_job( "lambdas.result" , jobs[ 0 ][ "id" ].as_str().unwrap() );
	let body = result[ "result" ][ "value" ][ "body" ].as_str().unwrap_or_else( || panic!( "{result}" ) );
	let said: Value = serde_json::from_str( body ).unwrap();
	assert_eq!( said[ "bytes" ] , json!( [ 0 , 159 , 146 , 150 , 255 ] ) );
	assert_eq!(
		( &said[ "sent" ][ "method" ] , &said[ "sent" ][ "query" ] ) ,
		( &json!( "PUT" ) , &json!( "a=1&a=%202" ) )
	);
	let got = &said[ "sent" ][ "headers" ];
	assert_eq!( ( &got[ "x-event" ] , &got[ "x-tag" ] ) , ( &json!( "paid" ) , &json!( "one, two" ) ) );
	assert!( !said.to_string().contains( "192.0.2.7" ) && got[ "cookie" ].is_null() , "{said}" );
	// It does not hear whose webhook it is.
	assert_eq!(
		( &said[ "caller" ][ "role" ] , &said[ "caller" ][ "name" ] ) ,
		( &json!( "webhook" ) , &json!( "" ) )
	);
}

#[ test ]
fn a_service_can_wait_for_the_answer() {
	let hook = Hook::new( &json!( { "waits": true } ) );
	let said = json!( { "status": 404 , "type": "text/html" , "body": "<script>1</script>" } );
	let answer = hook.post( &json!( { "answer": said } ) );
	assert_eq!( ( answer.status , answer.text() ) , ( 404 , "<script>1</script>" ) );
	assert_eq!( answer.header( "Content-Type" ) , "text/html" );
	assert_eq!( answer.header( "X-Content-Type-Options" ) , "nosniff" );
	assert!( answer.header( "Content-Security-Policy" ).starts_with( "sandbox;" ) );
	for wrong in [
		json!( { "status": 502 } ) ,
		json!( { "status": 302 } ) ,
		json!( { "other": 1 } ) ,
		json!( { "type": "a\r\nSet-Cookie: b=1" } ) ,
		json!( [ 1 ] ) ,
	] {
		let answer = hook.post( &json!( { "answer": wrong } ) );
		assert_eq!( ( answer.status , answer.header( "Set-Cookie" ) ) , ( 500 , "" ) , "{wrong}" );
	}
	// The lambda checks who sent it.
	let sign: String =
		hmac_sha256( b"shop" , b"paid" ).iter().map( |byte| format!( "{byte:02x}" ) ).collect();
	for ( signature , status ) in [ ( sign.as_str() , 200 ) , ( "00" , 401 ) ] {
		assert_eq!( hook.send( "POST" , &[ ( "X-Signature" , signature ) ] , b"paid" ).status , status );
	}
	assert!( hook.page.jobs().is_empty() );
}

#[ test ]
fn what_does_not_get_in() {
	let hook = Hook::new( &json!( { "waits": true , "size": 2000 , "per_minute": 6 } ) );
	let host = &hook.page.host;
	for method in [ "OPTIONS" , "TRACE" ] {
		assert_eq!( hook.send( method , &[] , b"" ).status , 405 , "{method}" );
	}
	let id = hook.path.rsplit_once( '.' ).unwrap().0;
	let other =
		format!( "/_host/hooks/in/{}.{}" , Uuid::random() , hook.path.rsplit_once( '.' ).unwrap().1 );
	for path in [ id , &format!( "{id}." ) , &format!( "{id}.wrong" ) , &other , "/_host/hooks/in/" ] {
		assert_eq!( send( host , "POST" , path , &[] , b"" ).status , 404 , "{path}" );
	}
	assert_eq!( hook.send( "POST" , &[] , &[ 1; 2000 ] ).status , 200 );
	assert_eq!( hook.send( "POST" , &[] , &[ 1; 2001 ] ).status , 413 );

	// The old address goes on for a day, or not at all.
	let renew = |hours: u32| hook.address( "hooks.renew" , &json!( { "hours": hours } ) );
	let second = renew( 24 );
	let ask = |path: &str| send( host , "GET" , path , &[] , b"" ).status;
	assert_eq!( ( ask( &hook.path ) , ask( &second ) ) , ( 200 , 200 ) );
	let third = renew( 0 );
	assert_eq!( ( ask( &hook.path ) , ask( &second ) , ask( &third ) ) , ( 404 , 404 , 200 ) );

	// Five came until now, and the sixth is the last one in this minute.
	assert_eq!( ask( &third ) , 200 );
	let refused = send( host , "GET" , &third , &[] , b"" );
	assert_eq!( refused.status , 429 );
	assert!( refused.header( "Retry-After" ).parse::<u32>().unwrap() > 0 );
	// Whoever tries addresses is told to wait too.
	let tried: Vec<_> = ( 0..40 ).map( |_| ask( &format!( "{id}.wrong" ) ) ).collect();
	assert_eq!( ( tried[ 0 ] , tried[ 39 ] ) , ( 404 , 429 ) );
	assert_eq!( code( &hook.page.screen( "hooks.remove" , &hook.about ) ) , "" );
	assert!( [ 404 , 429 ].contains( &ask( &third ) ) );
	let left = hook.page.screen( "hooks.list" , &json!( {} ) );
	assert_eq!( left[ "result" ][ "items" ] , json!( [] ) );
}

#[ test ]
fn the_same_event_many_times_is_one_doc() {
	let hook = Hook::new( &json!( {} ) );
	let made = json!( { "verb": "docs.create" , "input": { "collection": "a" , "id": "event-7" , "data": { "x": 1 } } } );
	for _ in 0..5 {
		assert_eq!( hook.post( &json!( { "steps": [ made ] } ) ).status , 200 );
	}
	hook.finished( 5 );
	let all = hook.page.good( "docs.list" , &json!( { "collection": "a" } ) );
	assert_eq!( all[ "items" ].as_array().unwrap().len() , 1 , "{all}" );
}

#[ test ]
fn many_at_once_all_run_or_are_told_to_come_again() {
	let hook = Hook::new( &json!( { "per_minute": 6000 } ) );
	let mut taken = 0;
	for at in 0..200 {
		let made = json!( { "verb": "docs.create" , "input": { "collection": "a" , "id": format!( "one-{at}" ) , "data": {} } } );
		let answer = hook.post( &json!( { "steps": [ made ] } ) );
		match answer.status {
			200 => taken += 1 ,
			503 => assert!( answer.header( "Retry-After" ).parse::<u32>().unwrap() > 0 ) ,
			other => panic!( "{other}" ) ,
		}
	}
	assert!( taken > 0 );
	let started = Instant::now();
	let count = || {
		let all = hook.page.good( "docs.list" , &json!( { "collection": "a" , "limit": 500 } ) );
		all[ "items" ].as_array().unwrap().len()
	};
	while count() < taken {
		assert!( started.elapsed() < Duration::from_secs( 120 ) , "{} of {taken}" , count() );
		sleep( Duration::from_millis( 200 ) );
	}
	assert_eq!( count() , taken );
}

/// One that can only add cannot do anything else, nor find out what is there.
#[ test ]
fn a_lambda_that_can_only_add() {
	let hook = Hook::new( &json!( { "waits": true , "collections": { "a": "add" } } ) );
	let create = |id: &str , x: u32| json!( { "verb": "docs.create" , "input": { "collection": "a" , "id": id , "data": { "x": x } } } );
	hook.page.good(
		"docs.create" ,
		&json!( { "collection": "a" , "id": "there" , "data": { "x": 1 } } ) ,
	);
	let said = hook.told(
		&json!( { "steps": [ create( "there" , 5 ) , create( "new" , 6 ) , create( "new" , 7 ) ] } ) ,
	);
	let mut shapes: Vec<Vec<String>> = Vec::new();
	for answer in said[ "answers" ].as_array().unwrap() {
		assert_eq!( code( answer ) , "" , "{answer}" );
		assert_eq!( answer[ "result" ][ "revision" ] , 1 );
		shapes.push( answer[ "result" ].as_object().unwrap().keys().cloned().collect() );
	}
	assert!( shapes.iter().all( |shape| *shape == shapes[ 0 ] ) , "{shapes:?}" );
	let read = |id: &str| {
		hook.page.good( "docs.get" , &json!( { "collection": "a" , "id": id } ) )[ "data" ][ "x" ].take()
	};
	assert_eq!( ( read( "there" ) , read( "new" ) ) , ( json!( 1 ) , json!( 6 ) ) );

	let said = hook.told( &json!( { "steps": others() } ) );
	for ( step , answer ) in others().iter().zip( said[ "answers" ].as_array().unwrap() ) {
		let found = code( answer );
		assert!( [ "not_allowed" , "not_listed" , "read_only" ].contains( &found ) , "{step}: {answer}" );
	}
	// What is there and what is not is refused in the same words.
	let mut none = others();
	for step in &mut none {
		if !step[ "input" ][ "id" ].is_null() {
			step[ "input" ][ "id" ] = "not-there".into();
		}
	}
	let other = hook.told( &json!( { "steps": none } ) );
	for ( one , other ) in
		said[ "answers" ].as_array().unwrap().iter().zip( other[ "answers" ].as_array().unwrap() )
	{
		assert_eq!( one[ "error" ] , other[ "error" ] );
	}
	assert_eq!( read( "there" ) , 1 );
}

#[ test ]
fn no_address_and_no_body_in_the_log() {
	let hook = Hook::new( &json!( {} ) );
	hook.send( "POST" , &[ ( "X-Private" , "header-marker" ) ] , b"body-marker" );
	hook.finished( 1 );
	let secret = hook.path.rsplit_once( '.' ).unwrap().1;
	send( &hook.page.host , "POST" , &format!( "{}x" , hook.path ) , &[] , b"" );
	let coded = STANDARD.encode( "body-marker" );
	let lines = LINES.lock().unwrap();
	for private in [ secret , "header-marker" , "body-marker" , coded.as_str() ] {
		assert!( !lines.iter().any( |line| line.contains( private ) ) , "the log has {private}" );
	}
}

/// The settings are in the file of the instance, and the secret is not.
#[ test ]
fn the_file_has_the_settings() {
	let hook = Hook::new( &json!( { "per_minute": 7 } ) );
	let home = hook.page.home();
	let text = std::fs::read_to_string( hook.page.host.people.instance_file( home.id ) ).unwrap();
	assert!( text.contains( "per_minute: 7" ) && text.contains( "test/lambdas/hook" ) , "{text}" );
	assert!( !text.contains( hook.path.rsplit_once( '.' ).unwrap().1 ) , "{text}" );
	let ( _ , read ) = crate::hooks::read( &text ).unwrap();
	assert_eq!( read , *home.hooks() );
	// Off is off at once.
	let mut one = hook.page.screen( "hooks.list" , &json!( {} ) )[ "result" ][ "items" ][ 0 ].take();
	one[ "is_off" ] = true.into();
	let saved = hook.page.screen( "hooks.save" , &one );
	assert_eq!( code( &saved ) , "" , "{saved}" );
	assert_eq!( hook.post( &json!( {} ) ).status , 404 );
}
