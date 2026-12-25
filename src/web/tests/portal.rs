//! What the portal of a packed app can do with its key, and what ends with it.

use serde_json::{ Value , json };

use super::client::{ Answer , send };
use super::sign_in::{ Browser , link , secret_of , set_up };
use super::{ HOME , Host , Setup };
use crate::encryption::Key;
use crate::store::{ HOST_BUCKETS , PORTAL };

const SIGN_IN: &str = "/api/portal/owner-login-link";
const ROTATE: &str = "/api/keys/self/rotate";

fn ask( host: &Host , method: &str , path: &str , key: &str ) -> Answer {
	send( host , method , path , &[ ( "Authorization" , &format!( "Bearer {key}" ) ) ] , b"" )
}

fn read( answer: &Answer ) -> Value {
	assert_eq!( answer.header( "Content-Type" ) , "application/json" );
	serde_json::from_slice( &answer.body ).unwrap()
}

/// The status and the code of a refusal.
fn refusal( answer: &Answer ) -> ( u16 , String ) {
	( answer.status , read( answer )[ "code" ].as_str().unwrap().to_owned() )
}

fn refused( status: u16 , code: &str ) -> ( u16 , String ) {
	( status , code.to_owned() )
}

fn is_signed_in( host: &Host , browser: &Browser ) -> bool {
	browser.without_line().send( host , HOME , "session.me" , &json!( {} ) ).status == 200
}

/// Has the portal sign a browser in.
fn come_in( host: &Host , key: &str ) -> Browser {
	let made = read( &ask( host , "POST" , SIGN_IN , key ) );
	Browser::signed_in_with( host , secret_of( made[ "login_path" ].as_str().unwrap() ) )
}

fn connect( host: &Host , owner: &Browser , lets_in: bool ) -> String {
	let input = json!( { "days": 30 , "lets_in": lets_in } );
	let made = owner.send( host , HOME , "portal.connect" , &input ).envelope();
	made[ "result" ][ "key" ].as_str().unwrap().to_owned()
}

#[ test ]
fn the_key_opens_only_the_contract() {
	let host = set_up();
	let owner = Browser::signed_in( &host );
	assert_eq!( read( &send( &host , "GET" , "/api/health" , &[] , b"" ) ) , json!( { "ok": true } ) );
	let unknown = refused( 401 , "not_authenticated" );
	for path in [ "/api/me" , "/api/admin/users" , "/api/other" ] {
		assert_eq!( refusal( &send( &host , "GET" , path , &[] , b"" ) ) , unknown , "{path}" );
	}

	let key = connect( &host , &owner , false );
	let me = read( &ask( &host , "GET" , "/api/me" , &key ) );
	let capabilities =
		json!( [ "service_accounts" , "key_grants" , "error_codes" , "key_rotation" , "owner_sign_in" ] );
	assert_eq!( ( &me[ "contract" ] , &me[ "capabilities" ] ) , ( &json!( 4 ) , &capabilities ) );
	assert_eq!( ( &me[ "role" ] , &me[ "kind" ] ) , ( &json!( "admin" ) , &json!( "service" ) ) );
	assert_eq!( ( &me[ "owner" ] , &me[ "key" ][ "may_sign_in" ] ) , ( &json!( false ) , &json!( false ) ) );

	let users = |query: &str| read( &ask( &host , "GET" , &format!( "/api/admin/users{query}" ) , &key ) );
	let names = |page: &Value| {
		let rows = page[ "users" ].as_array().unwrap();
		rows.iter()
			.map( |row| row[ "display_name" ].as_str().unwrap().to_owned() )
			.collect::<Vec<_>>()
	};
	assert_eq!( names( &users( "" ) ) , [ "Sam" , "ProjectPortal" ] );
	let first = users( "?limit=1" );
	assert_eq!( ( names( &first ) , &first[ "next" ] ) , ( vec![ "Sam".to_owned() ] , &json!( 1 ) ) );
	let second = users( "?limit=1&offset=1" );
	assert_eq!( ( &second[ "next" ] , &second[ "total" ] ) , ( &Value::Null , &json!( 2 ) ) );
	assert_eq!( names( &users( "?q=s%61m" ) ) , [ "Sam" ] );

	assert_eq!( refusal( &ask( &host , "POST" , SIGN_IN , &key ) ) , refused( 403 , "forbidden" ) );
	for ( method , path ) in
		[ ( "GET" , "/api/other" ) , ( "GET" , ROTATE ) , ( "DELETE" , "/api/me" ) , ( "POST" , "/api/me" ) ]
	{
		let answer = ask( &host , method , path , &key );
		assert_eq!( refusal( &answer ) , refused( 404 , "not_found" ) , "{method} {path}" );
	}
	// It is no key for anything else, and no cookie.
	let mut browser = Browser::default();
	browser.cookie.clone_from( &key );
	assert!( !is_signed_in( &host , &browser ) );
	let shown = owner.send( &host , HOME , "portal.show" , &json!( {} ) ).envelope();
	assert!( !shown.to_string().contains( &key ) && shown[ "result" ][ "ends" ].is_string() );
}

#[ test ]
fn a_rotated_key_goes_on_under_another_secret() {
	let host = set_up();
	let old = connect( &host , &Browser::signed_in( &host ) , true );
	let about = |key: &str| read( &ask( &host , "GET" , "/api/me" , key ) )[ "key" ].clone();
	let before = about( &old );
	let new = read( &ask( &host , "POST" , ROTATE , &old ) );
	let new = new[ "credential" ].as_str().unwrap();
	assert_eq!( about( new ) , before );
	assert_eq!( refusal( &ask( &host , "GET" , "/api/me" , &old ) ).0 , 401 );
	assert_eq!( refusal( &ask( &host , "POST" , ROTATE , &old ) ).0 , 401 );
	assert_eq!( ask( &host , "POST" , SIGN_IN , new ).status , 200 );
}

#[ test ]
fn the_portal_signs_the_owner_in_without_docs() {
	let host = set_up();
	let owner = Browser::signed_in( &host );
	let key = connect( &host , &owner , true );
	let made = read( &ask( &host , "POST" , SIGN_IN , &key ) );
	assert_eq!( ( &made[ "user_id" ] , &made[ "max_uses" ] ) , ( &json!( 1 ) , &json!( 1 ) ) );
	assert!( ( 800..=900 ).contains( &made[ "expires_in_seconds" ].as_u64().unwrap() ) );
	let path = made[ "login_path" ].as_str().unwrap();
	let ( start , _ ) = path.split_once( '#' ).unwrap();
	let there = send( &host , "GET" , start , &[] , b"" );
	assert_eq!( ( there.status , there.header( "Location" ) ) , ( 303 , "/_host/sign-in" ) );
	let input = json!( { "link": secret_of( path ) } );
	let look = Browser::default().send( &host , HOME , "links.look" , &input ).envelope();
	assert_eq!( look[ "result" ][ "opens_docs" ] , Value::Null );

	let visitor = Browser::signed_in_with( &host , secret_of( path ) );
	assert!( is_signed_in( &host , &visitor ) );
	let again = Browser::default().send( &host , HOME , "links.use" , &input );
	assert_eq!( again.code() , "not_found" );

	// Links that wait end when the owner does not want it any more.
	let waits = read( &ask( &host , "POST" , SIGN_IN , &key ) );
	owner.send( &host , HOME , "portal.let_in" , &json!( { "on": false } ) ).envelope();
	let input = json!( { "link": secret_of( waits[ "login_path" ].as_str().unwrap() ) } );
	assert_eq!( Browser::default().send( &host , HOME , "links.use" , &input ).code() , "not_found" );
	assert_eq!( refusal( &ask( &host , "POST" , SIGN_IN , &key ) ) , refused( 403 , "forbidden" ) );
	assert_eq!( ask( &host , "GET" , "/api/me" , &key ).status , 200 );
}

#[ test ]
fn what_came_from_the_key_ends_with_it() {
	let host = set_up();
	let owner = Browser::signed_in( &host );
	let key = connect( &host , &owner , true );
	let visitor = come_in( &host , &key );
	let waits = read( &ask( &host , "POST" , SIGN_IN , &key ) );
	let next = connect( &host , &owner , true );
	assert!( !is_signed_in( &host , &visitor ) && is_signed_in( &host , &owner ) );
	let input = json!( { "link": secret_of( waits[ "login_path" ].as_str().unwrap() ) } );
	assert_eq!( Browser::default().send( &host , HOME , "links.use" , &input ).code() , "not_found" );
	assert_eq!( refusal( &ask( &host , "GET" , "/api/me" , &key ) ).0 , 401 );

	// Whoever came in with the key can disconnect, and stays. The others do not.
	let ( one , other ) = ( come_in( &host , &next ) , come_in( &host , &next ) );
	one.send( &host , HOME , "portal.disconnect" , &json!( {} ) ).envelope();
	assert!( is_signed_in( &host , &one ) && !is_signed_in( &host , &other ) );
	assert_eq!( refusal( &ask( &host , "GET" , "/api/me" , &next ) ).0 , 401 );

	let last = host.portal.connect( 1 , true , None ).unwrap().unwrap();
	host.people.end_all_sessions().unwrap();
	assert_eq!( refusal( &ask( &host , "GET" , "/api/me" , &last ) ).0 , 401 );
}

#[ test ]
fn a_key_needs_an_owner_and_ends() {
	let host = Host::start( Setup::New );
	assert!( host.portal.connect( 30 , true , None ).unwrap().is_err() );
	// Not before the setup is done either: whoever used a link then could finish it.
	Browser::signed_in_with( &host , &link( &host ) );
	assert!( host.portal.connect( 30 , true , None ).unwrap().is_err() );

	let host = set_up();
	for days in [ 0 , 366 , u64::MAX ] {
		assert!( host.portal.connect( days , true , None ).unwrap().is_err() , "{days}" );
	}
	let key = host.portal.connect( 1 , true , None ).unwrap().unwrap();
	assert_eq!( ask( &host , "GET" , "/api/me" , &key ).status , 200 );
	host.people
		.database()
		.update( |tx| {
			let mut record: Value = tx.get( PORTAL , b"key" )?.unwrap();
			record[ "ends" ] = json!( "2026-01-01T00:00:00Z" );
			tx.put( PORTAL , b"key" , &record )
		} )
		.unwrap();
	assert_eq!( refusal( &ask( &host , "GET" , "/api/me" , &key ) ).0 , 401 );
}

#[ test ]
fn a_lost_owner_list_ends_the_key() {
	let host = set_up();
	assert!( HOST_BUCKETS.contains( &PORTAL ) );
	let key = host.portal.connect( 30 , true , None ).unwrap().unwrap();
	let other = format!( "{}{}" , &key[ ..key.len() - 4 ] , "AAAA" );
	assert_eq!( refusal( &ask( &host , "GET" , "/api/me" , &other ) ).0 , 401 );
	let wrong = format!( "portal.{}" , Key::random().to_hex() );
	assert_eq!( refusal( &ask( &host , "GET" , "/api/me" , &wrong ) ).0 , 401 );
	host.people.database().update( |tx| crate::portal::end( tx , None ) ).unwrap();
	assert_eq!( refusal( &ask( &host , "GET" , "/api/me" , &key ) ).0 , 401 );
}
