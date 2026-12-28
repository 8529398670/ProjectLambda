//! What each address of a host answers.

use serde_json::{ Value , json };

use super::client::{ get , send };
use super::line::{ Line , opening };
use super::sign_in::{ Browser , finish };
use super::{ HOME , Host , Setup };

const TODO: &str = "https://todo.example.org";

fn with_todo() -> Host {
	let host = Host::start( Setup::Pretended );
	let text = format!( "name: Todo\naddress: {TODO}\npages: {{/: test/pages/start}}\n" );
	host.apps.add( &text ).unwrap().unwrap();
	host
}

#[ test ]
fn only_known_names_are_answered() {
	let host = with_todo();
	for ( name , want ) in [
		( "lambda.example.com" , 200 ) ,
		( "LAMBDA.Example.com" , 200 ) ,
		( "lambda.example.com:443" , 200 ) ,
		( "todo.example.org" , 200 ) ,
		( "Todo.example.org" , 200 ) ,
		( "lambda.example.com:80" , 404 ) ,
		( "lambda.example.com." , 404 ) ,
		( "other.example.com" , 404 ) ,
		( "127.0.0.1" , 404 ) ,
		( "x" , 404 ) ,
	] {
		let at = [ ( "Host" , name ) ];
		assert_eq!( get( &host , "/" , &at ).status , want , "{name}" );
		assert_eq!( get( &host , "/_host/key" , &at ).status , want , "{name}" );
		assert_eq!( get( &host , "/_host/health" , &at ).text() , "ok" , "{name}" );
	}
	let twice = [ ( "Host" , "lambda.example.com" ) , ( "Host" , "todo.example.org" ) ];
	assert_eq!( get( &host , "/" , &twice ).status , 404 );
	for path in [ "/_host/api" , "/_host/connect" , "/_host/sealed" ] {
		let answer = send( &host , "POST" , path , &[ ( "Host" , "other.example.com" ) ] , b"{}" );
		assert_eq!( ( answer.status , answer.text() ) , ( 404 , "Not Found" ) , "{path}" );
	}
}

#[ test ]
fn an_app_has_only_what_its_shell_needs() {
	let host = with_todo();
	let at = [ ( "Host" , "todo.example.org" ) ];
	for path in [ "/" , "/card/k7" , "/todo" , "/_host/sign-in" , "/_host/pass" ] {
		let answer = get( &host , path , &at );
		assert_eq!( answer.status , 200 , "{path}" );
		let policy = answer.header( "Content-Security-Policy" );
		assert!( policy.contains( &format!( "frame-src {TODO};" ) ) , "{path}: {policy}" );
		assert!( !policy.contains( HOME ) , "{path}: {policy}" );
	}
	for path in [ "/_host/setup" , "/_host/account" , "/_host/api" , "/_host" , "/_host/nothing" ] {
		assert_eq!( get( &host , path , &at ).status , 404 , "{path}" );
	}
	let api = [ at[ 0 ] , ( "Content-Type" , "application/json" ) , ( "Origin" , TODO ) ];
	let describe = br#"{"verb":"host.describe"}"#;
	assert_eq!( send( &host , "POST" , "/_host/api" , &api , describe ).status , 405 );

	let page = get( &host , "/_host/files/abc/index.html" , &at );
	let policy = page.header( "Content-Security-Policy" );
	assert!( policy.contains( &format!( "script-src {TODO}/_host/files/abc/ {TODO}/_host/lib/;" ) ) );
	assert!( policy.contains( &format!( "frame-ancestors {TODO}" ) ) , "{policy}" );
}

#[ test ]
fn a_connection_there_says_where_the_host_is() {
	let host = with_todo();
	let ask = |name: &str , origin: &str| {
		let headers = [ ( "Host" , name ) , ( "Origin" , origin ) ];
		Line::connect_from( &host , &headers )
			.map( |line| line.ask( &host , &headers , &opening( &json!( {} ) ) ).envelope() )
	};
	let there = ask( "todo.example.org" , TODO ).unwrap();
	assert_eq!( there[ "result" ][ "main" ] , HOME );
	let here = ask( "lambda.example.com" , HOME ).unwrap();
	assert_eq!( here[ "result" ].get( "main" ) , None );
	assert!( ask( "todo.example.org" , HOME ).is_none() , "another address is another site" );
	assert!( ask( "lambda.example.com" , TODO ).is_none() );
}

#[ test ]
fn the_icon_of_a_home_screen() {
	let host = finish( Host::start( Setup::New ) );
	let read = |path: &str , at: &str| -> Value {
		let answer = get( &host , path , &[ ( "Host" , at ) ] );
		assert_eq!( answer.header( "Content-Type" ) , "application/manifest+json" );
		assert!( answer.header( "Cache-Control" ).contains( "no-store" ) );
		serde_json::from_str( answer.text() ).unwrap()
	};
	let plain = read( "/_host/manifest.json" , "lambda.example.com" );
	assert_eq!( ( &plain[ "name" ] , &plain[ "start_url" ] ) , ( &json!( "Lambda" ) , &json!( "/" ) ) );
	let own = get( &host , "/_host/icon.png" , &[ ( "Host" , "lambda.example.com" ) ] );
	assert_eq!( ( own.header( "Content-Type" ) , own.body.len() ) , ( "image/png" , 4 ) );

	let owner = Browser::signed_in( &host );
	let picture = json!( { "picture": "iVBORw0KGgoAAAA=" } );
	let made = owner.send( &host , HOME , "session.new_icon" , &picture ).envelope();
	let start = made[ "result" ][ "start" ].as_str().unwrap();
	let with_start = read( &format!( "/_host/manifest.json?start={start}" ) , "lambda.example.com" );
	assert_eq!( with_start[ "start_url" ] , format!( "/_host/sign-in#start={start}" ) );
	let icon = with_start[ "icons" ][ 0 ][ "src" ].as_str().unwrap();
	let answer = get( &host , icon , &[ ( "Host" , "lambda.example.com" ) ] );
	assert_eq!( ( answer.header( "Content-Type" ) , answer.body.len() ) , ( "image/png" , 11 ) );
	// One that is wrong is as if there were none.
	let wrong = format!( "{}x" , &start[ ..start.len() - 1 ] );
	for bad in [ &wrong , "\"},{" , "" ] {
		let bad = bad.replace( '"' , "%22" ).replace( '{' , "%7b" ).replace( '}' , "%7d" );
		assert_eq!(
			read( &format!( "/_host/manifest.json?start={bad}" ) , "lambda.example.com" ) ,
			plain
		);
	}

	// An app with its own address has its own name, and nothing of the host's.
	let text = format!( "name: Todo\naddress: {TODO}\npages: {{/: test/pages/start}}\n" );
	host.apps.add( &text ).unwrap().unwrap();
	let there = read( &format!( "/_host/manifest.json?start={start}" ) , "todo.example.org" );
	assert_eq!( ( &there[ "name" ] , &there[ "start_url" ] ) , ( &json!( "Todo" ) , &json!( "/" ) ) );
}
