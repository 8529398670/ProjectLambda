//! What each address of a host answers.

use serde_json::json;

use super::client::{ get , send };
use super::line::{ Line , opening };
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
