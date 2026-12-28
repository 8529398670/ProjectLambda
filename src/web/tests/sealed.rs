use std::sync::Arc;

use serde_json::{ Value , json };

use super::client::{ Answer , call , get , send };
use super::line::{ Line , ask_as_page , new_device , opening , send_sealed , with_key };
use super::sign_in::{ Browser , link , set_up };
use super::{ HOME , Host , Setup };
use crate::connection::STRANGER_SIZE;
use crate::log::tests::LINES;

const FROM_HOME: &[ ( &str , &str ) ] = &[ ( "Origin" , HOME ) ];

/// What a host says about a message that it cannot place, which anyone in between
/// could say as well.
pub( super ) fn is_ended( answer: &Answer ) -> bool {
	let envelope: Value = serde_json::from_slice( &answer.body ).unwrap_or_default();
	answer.status == 200
		&& answer.header( "Content-Type" ) == "application/json"
		&& envelope[ "error" ][ "code" ] == "connection_ended"
		&& envelope[ "status" ] == 401
}

fn describe() -> String {
	with_key( r#"{"verb":"host.describe"}"# , "page-key" )
}

#[ test ]
fn what_opens_a_connection() {
	let host = Host::start( Setup::Pretended );
	let key = get( &host , "/_host/key" , &[] );
	assert_eq!( ( key.status , key.body.len() ) , ( 200 , 1216 ) );
	let link = host.people.owner_link().unwrap().address;
	let fingerprint = crate::encryption::BoxPublicKey::read( &key.body ).unwrap().fingerprint();
	assert!( link.ends_with( &format!( "&host={fingerprint}" ) ) );

	let bytes = ( "Content-Type" , "application/octet-stream" );
	let connect = |headers: &[ ( &str , &str ) ] , body: &[ u8 ]| {
		send( &host , "POST" , "/_host/connect" , headers , body ).code()
	};
	let mut good = vec![ 1; 1 + 1216 + 1120 ];
	good[ 1..=1216 ].copy_from_slice( &key.body );
	// A script sends no origin, and what it sent is looked at like that of a browser.
	assert_eq!( send( &host , "POST" , "/_host/connect" , &[ bytes ] , &good ).status , 200 );
	assert_eq!( connect( &[ bytes ] , &good[ 1.. ] ) , "bad_request" );
	assert_eq!( connect( &[ bytes , ( "Origin" , "https://example.com" ) ] , &good ) , "wrong_origin" );
	assert_eq!( connect( FROM_HOME , &good ) , "bad_request" );
	for bad in [ &good[ 1.. ] , &good[ ..good.len() - 1 ] , &[ 1 ] , &[ &[ 2 ] , &good[ 1.. ] ].concat() ] {
		assert_eq!( connect( &[ bytes , FROM_HOME[ 0 ] ] , bad ) , "bad_request" );
	}
	assert_eq!( connect( &[ bytes , FROM_HOME[ 0 ] ] , &vec![ 1; 10_000 ] ) , "too_big" );
	for path in [ "/_host/connect" , "/_host/sealed" ] {
		assert_eq!( get( &host , path , &[] ).status , 405 , "{path}" );
	}
}

#[ test ]
fn only_its_first_message_opens_one() {
	let host = Host::start( Setup::Pretended );
	let line = Line::connect( &host );
	assert_eq!( line.ask( &host , FROM_HOME , &describe() ).code() , "bad_request" );
	// It is of no use after that.
	let ( _ , message ) = line.seal( &opening( &json!( {} ) ) );
	assert!( is_ended( &send_sealed( &host , FROM_HOME , &message ) ) );

	// The first request comes beside it, and the same text comes back.
	let line = Line::connect( &host );
	let id = "0b8e7c9e-5a43-4a39-9f0c-0a4b6f1f2c11";
	let first = describe().replacen( '{' , &format!( "{{\"request_id\":\"{id}\"," ) , 1 );
	let answer = line.ask( &host , FROM_HOME , &opening( &json!( { "request": first } ) ) ).envelope();
	let result = &answer[ "result" ];
	assert_eq!(
		( &result[ "signed_in" ] , &result[ "call_size" ] ) ,
		( &json!( false ) , &json!( STRANGER_SIZE ) )
	);
	let inside: Value = serde_json::from_str( result[ "answer" ].as_str().unwrap() ).unwrap();
	assert_eq!( ( &inside[ "request_id" ] , &inside[ "status" ] ) , ( &json!( id ) , &json!( 200 ) ) );
	assert_eq!( line.ask( &host , FROM_HOME , &describe() ).code() , "" );
	assert_eq!( line.ask( &host , FROM_HOME , &opening( &json!( {} ) ) ).code() , "unknown_verb" );
}

#[ test ]
fn changed_repeated_and_mixed_up_messages() {
	let host = Host::start( Setup::Pretended );
	let ( line , other ) = ( Line::open( &host , "" , None ) , Line::open( &host , "" , None ) );
	let ( number , message ) = line.seal( &describe() );
	let ( _ , elsewhere ) = other.seal( &describe() );
	let ended = |message: &[ u8 ]| is_ended( &send_sealed( &host , FROM_HOME , message ) );
	// The connection, the number, the algorithm, the nonce, the text and the tag.
	for at in [ 0 , 15 , 16 , 23 , 24 , 25 , 48 , 49 , 60 , message.len() - 1 ] {
		let mut changed = message.clone();
		changed[ at ] ^= 1;
		assert!( ended( &changed ) , "{at}" );
	}
	assert!( ended( &[ &message[ ..24 ] , &elsewhere[ 24.. ] ].concat() ) );
	assert!( ended( &[ &elsewhere[ ..24 ] , &message[ 24.. ] ].concat() ) );
	for size in [ 1 , 16 , 24 , 25 , 64 , message.len() - 1 ] {
		assert!( ended( &message[ ..size ] ) , "{size}" );
	}
	// None of that has used up the number.
	let answer = send_sealed( &host , FROM_HOME , &message );
	assert_eq!( line.read( number , answer ).code() , "" );
	assert!( ended( &message ) );
}

#[ test ]
fn a_thousand_messages_out_of_order() {
	let host = Host::start( Setup::Pretended );
	let line = Line::open( &host , "" , None );
	let sealed: Vec<_> = ( 0..1000 ).map( |_| line.seal( &describe() ) ).collect();
	for step in 0..1000 {
		// 367 and 1,000 have nothing in common, so this is each of them once.
		let ( number , message ) = &sealed[ step * 367 % 1000 ];
		// Below the general limit of one visitor.
		let visitor = format!( "203.0.113.{}" , step % 200 );
		let headers = [ FROM_HOME[ 0 ] , ( "CF-Connecting-IP" , &*visitor ) ];
		assert_eq!(
			line.read( *number , send_sealed( &host , &headers , message ) ).code() ,
			"" ,
			"{number}"
		);
		if step % 100 == 0 {
			assert!( is_ended( &send_sealed( &host , &headers , message ) ) );
		}
	}
}

#[ test ]
fn a_copied_cookie_opens_nothing() {
	let host = set_up();
	let ( owner , other ) = ( Browser::signed_in( &host ) , Browser::signed_in( &host ) );
	let cookie = owner.cookie_header();
	let me = r#"{"verb":"session.me"}"#;
	let with_cookie = [ FROM_HOME[ 0 ] , ( "Cookie" , &*cookie ) ];

	// Without a signature nobody looks at it, also not later.
	let line = Line::open( &host , &cookie , None );
	assert_eq!( line.ask( &host , &with_cookie , me ).code() , "not_signed_in" );
	// With one of another device, of another connection, or that is none.
	let elsewhere = Line::connect( &host ).sign( owner.device() );
	for wrong in [ None , Some( elsewhere ) , Some( "A".repeat( 86 ) ) , Some( "?".to_owned() ) ] {
		let line = Line::connect( &host );
		let signature = wrong.unwrap_or_else( || line.sign( &new_device().0 ) );
		let first = opening( &json!( { "signature": signature , "request": me } ) );
		assert_eq!( line.ask( &host , &with_cookie , &first ).code() , "bad_signature" );
	}

	// A connection takes no other cookie, and goes on with its own.
	let line = Line::open( &host , &cookie , Some( owner.device() ) );
	let ( number , message ) = line.seal( me );
	for wrong in [ String::new() , other.cookie_header() , cookie.replace( "host." , "host.a" ) ] {
		let answer = send_sealed( &host , &[ FROM_HOME[ 0 ] , ( "Cookie" , &*wrong ) ] , &message );
		assert!( is_ended( &answer ) );
	}
	let answer = line.read( number , send_sealed( &host , &with_cookie , &message ) );
	assert_eq!( answer.envelope()[ "result" ][ "name" ] , "Sam" );

	// Signing out ends it at once.
	let kept = Line::open( &host , &cookie , Some( owner.device() ) );
	let send_big = || {
		let ( _ , message ) = kept.seal( "{}" );
		let message = [ &message[ ..24 ] , &[ 0; 400_000 ] ].concat();
		let answer = send_sealed( &host , &with_cookie , &message );
		if is_ended( &answer ) { "ended".to_owned() } else { answer.code() }
	};
	assert_eq!( send_big() , "ended" );
	let out = json!( { "verb": "session.sign_out" , "csrf": owner.csrf } ).to_string();
	assert_eq!( line.ask( &host , &with_cookie , &out ).code() , "" );
	let ( _ , message ) = line.seal( me );
	assert!( is_ended( &send_sealed( &host , &with_cookie , &message ) ) );
	// Whoever kept another connection of it gets no more room than a stranger.
	assert_eq!( send_big() , "too_big" );
	// The cookie is worth nothing then, so the shell is told that it is signed out.
	let line = Line::connect( &host );
	let first = opening( &json!( { "signature": line.sign( owner.device() ) } ) );
	let answer = line.ask( &host , &with_cookie , &first ).envelope();
	assert_eq!( answer[ "result" ][ "signed_in" ] , false );
}

/// A page key belongs to the browser that opened the page.
#[ test ]
fn a_page_key_on_another_connection() {
	let host = super::sign_in::with_app();
	let ( owner , other ) = ( Browser::signed_in( &host ) , Browser::signed_in( &host ) );
	let opened = owner.send( &host , HOME , "session.open_page" , &json!( { "path": "/test" } ) );
	let key = opened.envelope()[ "result" ][ "key" ].as_str().unwrap().to_owned();
	let body = with_key( r#"{"verb":"host.describe"}"# , &key );
	assert_eq!( owner.ask( &host , FROM_HOME , &body ).code() , "" );
	assert_eq!( other.ask( &host , FROM_HOME , &body ).code() , "key_expired" );
	assert_eq!( Line::open( &host , "" , None ).ask( &host , FROM_HOME , &body ).code() , "key_expired" );
}

#[ test ]
fn what_was_taken_before_a_connection_broke() {
	let host = Host::start( Setup::Pretended );
	let line = Line::open( &host , "" , None );
	let old = line.id();
	assert_eq!( line.ask( &host , FROM_HOME , &describe() ).code() , "" );
	let ( late , message ) = line.seal( &describe() );
	assert_eq!( late , 3 );
	let unknown = "0b8e7c9e-5a43-4a39-9f0c-0a4b6f1f2c11";
	let ask = json!( { "old": [
		{ "connection": old , "numbers": [ 1 , 2 , 3 ] } ,
		{ "connection": unknown , "numbers": [ 1 ] } ,
	]});
	for _ in 0..2 {
		let answer = Line::connect( &host ).ask( &host , FROM_HOME , &opening( &ask ) ).envelope();
		let want = json!( [
			{ "connection": old , "taken": [ 1 , 2 ] } ,
			{ "connection": unknown , "taken": null } ,
		]);
		assert_eq!( answer[ "result" ][ "old" ] , want );
		assert!( answer[ "result" ][ "remembers_ms" ].is_u64() );
		// Whoever held it back cannot bring it in now.
		assert!( is_ended( &send_sealed( &host , FROM_HOME , &message ) ) );
	}
}

#[ test ]
fn nothing_goes_in_the_open() {
	let host = set_up();
	let owner = Browser::signed_in( &host );
	let link = json!( { "verb": "links.look" , "input": { "link": link( &host ) } } ).to_string();
	let cookie = owner.cookie_header();
	let describe = r#"{"verb":"host.describe"}"#;
	for ( headers , body ) in [
		( vec![] , link.as_str() ) ,
		( vec![ ( "Cookie" , &*cookie ) ] , r#"{"verb":"session.me"}"# ) ,
		( vec![ ( "Authorization" , "Bearer page-key" ) ] , describe ) ,
		( vec![] , &with_key( describe , "page-key" ) ) ,
	] {
		let answer = call( &host , &headers , body );
		assert_eq!( ( answer.status , answer.code().as_str() ) , ( 403 , "not_sealed" ) , "{body}" );
	}
}

#[ test ]
fn sealed_answers_to_what_is_refused() {
	let host = Host::start( Setup::Pretended );
	let big = describe().replacen(
		"}" ,
		&format!( ",\"input\":{{\"a\":\"{}\"}}}}" , "a".repeat( 100_000 ) ) ,
		1 ,
	);
	let answer = ask_as_page( &host , &big[ .. ] );
	assert_eq!( ( answer.status , answer.code().as_str() ) , ( 413 , "too_big" ) );
	// So much more than that is not read, so it cannot be opened.
	let line = Line::open( &host , "" , None );
	let ( _ , message ) = line.seal( &describe() );
	let answer = send_sealed( &host , FROM_HOME , &[ &message[ ..24 ] , &[ 0; 7_000_000 ] ].concat() );
	assert_eq!( answer.code() , "too_big" );
	assert!( is_ended( &send_sealed( &host , FROM_HOME , &vec![ 0; 7_000_000 ] ) ) );
	for ( verb , code ) in [ ( "test.panic" , "host_failed" ) , ( "none.none" , "unknown_verb" ) ] {
		let body = with_key( &json!( { "verb": verb } ).to_string() , "page-key" );
		assert_eq!( line.ask( &host , FROM_HOME , &body ).code() , code );
	}
}

#[ test ]
fn an_opening_in_the_log() {
	let host = set_up();
	let owner = Browser::signed_in( &host );
	let line = Line::connect( &host );
	let signature = line.sign( owner.device() );
	let id = "5c0e0f0e-93a5-4a0b-a5f0-3d1c4fd6a001";
	let mut first: Value =
		serde_json::from_str( &opening( &json!( { "signature": signature } ) ) ).unwrap();
	first[ "request_id" ] = id.into();
	line.ask( &host , &[ ( "Cookie" , &owner.cookie_header() ) ] , &first.to_string() );
	let lines = LINES.lock().unwrap();
	let start = format!( "[call] {id} connection.open 200 - " );
	assert!( lines.iter().any( |line| line.starts_with( &start ) ) );
	assert!( !lines.iter().any( |line| line.contains( &signature ) ) );
}

/// Many at once on one connection, as a page with many docs does.
#[ test ]
fn at_the_same_time() {
	let host = Arc::new( Host::start( Setup::Pretended ) );
	let line = Line::open( &host , "" , None );
	std::thread::scope( |scope| {
		for _ in 0..8 {
			scope.spawn( || {
				for _ in 0..20 {
					assert_eq!( line.ask( &host , FROM_HOME , &describe() ).code() , "" );
				}
			});
		}
	});
}
