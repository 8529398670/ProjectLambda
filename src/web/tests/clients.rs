//! Apps that run elsewhere: how one gets its key, what the key reaches and from where, and which
//! addresses answer another origin.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::{ Value , json };

use super::HOME;
use super::api_keys::Shell;
use super::client::{ Answer , send };
use super::sign_in::Browser;
use crate::encryption::BoxKey;
use crate::people::roles::Role;
use crate::wire::Kind;

const EXTENSION: &str = "chrome-extension://abcdefghijklmnopabcdefghijklmnop";
const FIREFOX: &str = "moz-extension://2c127fa4-62c7-7e4f-90e5-472b45eecfdc";
const ADD_IN: &str = "https://add.example.org";
const CLIENTS: &str = "\
name: three
slug: three
icon: check
pages: {/: test/pages/one}
clients:
  extension:
    origins: [\"chrome-extension://abcdefghijklmnopabcdefghijklmnop\", moz-extension]
    collections: {a: write, b: read}
    lambdas: [test/lambdas/typed]
  add-in: {origins: [\"https://add.example.org\"], collections: {b: read}}
  uploader: {origins: [program], collections: {a: write}}
";

fn open() -> Shell {
	let shell = Shell::open();
	shell.host.apps.add( CLIENTS ).unwrap().unwrap();
	shell
}

/// Sends as a browser does from there, or as a program.
fn from( shell: &Shell , origin: Option<&str> , key: Option<&str> , body: &Value ) -> Answer {
	let bearer = format!( "Bearer {}" , key.unwrap_or_default() );
	let mut headers = vec![ ( "Content-Type" , "application/json" ) ];
	headers.extend( origin.map( |origin| ( "Origin" , origin ) ) );
	headers.extend( key.map( |_| ( "Authorization" , bearer.as_str() ) ) );
	send( &shell.host , "POST" , "/_host/api" , &headers , body.to_string().as_bytes() )
}

fn read( answer: &Answer ) -> Value {
	serde_json::from_slice( &answer.body ).unwrap()
}

fn code( answer: &Answer ) -> String {
	read( answer )[ "error" ][ "code" ].as_str().unwrap_or_default().to_owned()
}

fn say( shell: &Shell , origin: Option<&str> , verb: &str , input: &Value ) -> Value {
	read( &from( shell , origin , None , &json!( { "verb": verb , "input": input } ) ) )
}

fn wanted( client: &str ) -> Value {
	let public = URL_SAFE_NO_PAD.encode( BoxKey::random().public().as_bytes() );
	json!( { "app": "three" , "client": client , "public": public } )
}

/// Asks for a key, and gives the ID of that.
fn ask( shell: &Shell , origin: Option<&str> , client: &str ) -> String {
	let asked = say( shell , origin , "clients.ask" , &wanted( client ) );
	asked[ "result" ][ "id" ].as_str().unwrap_or_else( || panic!( "{asked}" ) ).to_owned()
}

/// Says yes as the shell does, and gives the key.
fn allow( shell: &Shell , who: &Browser , id: &str ) -> ( String , String ) {
	let look = shell.ask( who , "clients.look" , &json!( { "id": id } ) );
	let account = look[ "result" ][ "accounts" ][ 0 ][ "id" ].clone();
	let made =
		shell.ask( who , "api_keys.make" , &json!( { "client": id , "accounts": [ account ] } ) );
	let text =
		|name: &str| made[ "result" ][ name ].as_str().unwrap_or_else( || panic!( "{made}" ) ).to_owned();
	( text( "id" ) , text( "key" ) )
}

fn list( collection: &str ) -> Value {
	json!( { "verb": "docs.list" , "input": { "collection": collection } } )
}

fn create( collection: &str ) -> Value {
	json!( { "verb": "docs.create" , "input": { "collection": collection , "data": { "x": 1 } } } )
}

#[ test ]
fn a_client_asks_and_gets_its_key_once() {
	let shell = open();
	let origin = Some( EXTENSION );
	let input = wanted( "extension" );
	let id = say( &shell , origin , "clients.ask" , &input )[ "result" ][ "id" ].take();
	// The same again, as after an answer that was lost.
	assert_eq!( say( &shell , origin , "clients.ask" , &input )[ "result" ][ "id" ] , id );
	let id = id.as_str().unwrap().to_owned();
	let on = json!( { "id": id } );
	let take = |origin| say( &shell , origin , "clients.take" , &on );
	assert_eq!( take( origin )[ "result" ] , json!( { "state": "waiting" , "sealed": null } ) );
	// Only from where it was asked.
	for other in [ None , Some( FIREFOX ) , Some( ADD_IN ) ] {
		assert_eq!( take( other )[ "error" ][ "code" ] , "not_found" , "{other:?}" );
	}

	let look = shell.ask( &shell.owner , "clients.look" , &on );
	let result = &look[ "result" ];
	assert_eq!(
		( &result[ "name" ] , &result[ "app" ] , &result[ "origin" ] , &result[ "public" ] ) ,
		( &json!( "extension" ) , &json!( "three" ) , &json!( EXTENSION ) , &input[ "public" ] )
	);
	let app = &result[ "accounts" ][ 0 ][ "apps" ][ 0 ];
	assert_eq!( app[ "collections" ] , json!( { "a": true , "b": false } ) );
	assert_eq!( app[ "lambdas" ] , json!( [ "test/lambdas/typed" ] ) );

	// A sealed key is only taken from who made one for it.
	let sealed = json!( { "id": id , "sealed": "AAAA" } );
	let give = |who: &Browser| shell.ask( who , "clients.give" , &sealed )[ "error" ][ "code" ].take();
	assert_eq!( give( &shell.owner ) , "not_found" );
	allow( &shell , &shell.owner , &id );
	let ( ada , _ ) = shell.person( "Ada" , Role::User );
	assert_eq!( give( &ada ) , "not_found" );
	assert_eq!( take( origin )[ "result" ][ "state" ] , "waiting" );
	assert_eq!( give( &shell.owner ) , Value::Null );
	assert_eq!( take( origin )[ "result" ] , json!( { "state": "allowed" , "sealed": "AAAA" } ) );

	// There is no second yes, by nobody.
	assert_eq!( give( &shell.owner ) , "not_found" );
	for who in [ &shell.owner , &ada ] {
		let account = shell.ask( who , "api_keys.choices" , &json!( {} ) );
		let account = &account[ "result" ][ "accounts" ][ 0 ][ "id" ];
		let input = json!( { "client": id , "accounts": [ account ] } );
		assert_eq!( shell.ask( who , "api_keys.make" , &input )[ "error" ][ "code" ] , "not_found" );
		assert_eq!( shell.ask( who , "clients.look" , &on )[ "error" ][ "code" ] , "not_found" );
		assert_eq!( shell.ask( who , "clients.refuse" , &on )[ "error" ][ "code" ] , "not_found" );
	}
}

#[ test ]
fn a_no_and_ten_minutes_end_it() {
	let shell = open();
	let on = |id: &str| json!( { "id": id } );
	let no = ask( &shell , None , "uploader" );
	assert_eq!( shell.ask( &shell.owner , "clients.refuse" , &on( &no ) )[ "error" ] , Value::Null );
	assert_eq!( say( &shell , None , "clients.take" , &on( &no ) )[ "result" ][ "state" ] , "refused" );
	assert_eq!( shell.ask( &shell.owner , "clients.look" , &on( &no ) )[ "error" ][ "code" ] , "not_found" );

	let late = ask( &shell , None , "uploader" );
	shell.host.clients.end_all();
	assert_eq!( say( &shell , None , "clients.take" , &on( &late ) )[ "error" ][ "code" ] , "not_found" );
	let look = shell.ask( &shell.owner , "clients.look" , &on( &late ) );
	assert_eq!( look[ "error" ][ "code" ] , "not_found" );
}

#[ test ]
fn nobody_asks_who_is_on_no_list() {
	let shell = open();
	let asked = |origin , input: &Value| {
		say( &shell , origin , "clients.ask" , input )[ "error" ][ "code" ]
			.as_str()
			.unwrap_or_default()
			.to_owned()
	};
	assert_eq!( asked( Some( FIREFOX ) , &wanted( "extension" ) ) , "" );
	// Listed, but not for this client.
	assert_eq!( asked( Some( ADD_IN ) , &wanted( "extension" ) ) , "not_found" );
	assert_eq!( asked( None , &wanted( "extension" ) ) , "not_found" );
	assert_eq!( asked( Some( EXTENSION ) , &wanted( "uploader" ) ) , "not_found" );
	assert_eq!( asked( Some( HOME ) , &wanted( "uploader" ) ) , "not_found" );
	assert_eq!( asked( None , &wanted( "nothing" ) ) , "not_found" );
	for origin in [ "https://elsewhere.example" , "null" , "moz-extension://x" , "program" ] {
		assert_eq!( asked( Some( origin ) , &wanted( "extension" ) ) , "wrong_origin" , "{origin}" );
	}
	for ( field , value ) in [ ( "app" , "one" ) , ( "app" , "nowhere" ) , ( "instance" , "nowhere" ) ] {
		let mut input = wanted( "uploader" );
		input[ field ] = value.into();
		assert_eq!( asked( None , &input ) , "not_found" , "{field} {value}" );
	}
	let mut input = wanted( "uploader" );
	input[ "public" ] = "AAAA".into();
	assert_eq!( asked( None , &input ) , "bad_input" );
}

#[ test ]
fn a_key_of_a_client_works_from_its_place_only() {
	let shell = open();
	let ( _ , of_chrome ) = allow( &shell , &shell.owner , &ask( &shell , Some( EXTENSION ) , "extension" ) );
	let ( _ , of_program ) = allow( &shell , &shell.owner , &ask( &shell , None , "uploader" ) );
	let ( _ , plain ) = shell.make( &shell.owner , json!( {} ) );
	for ( name , key , good ) in [
		( "chrome" , &of_chrome , Some( EXTENSION ) ) ,
		( "program" , &of_program , None ) ,
		( "script" , &plain , None ) ,
	] {
		for origin in [
			None ,
			Some( EXTENSION ) ,
			Some( FIREFOX ) ,
			Some( ADD_IN ) ,
			Some( HOME ) ,
			Some( "https://elsewhere.example" ) ,
		] {
			let answer = from( &shell , origin , Some( key ) , &list( "a" ) );
			let is_good = origin == good || ( name == "script" && origin == Some( HOME ) );
			let want = if is_good { "" } else { "wrong_origin" };
			assert_eq!( code( &answer ) , want , "{name} from {origin:?}" );
			let is_listed = [ EXTENSION , FIREFOX , ADD_IN ];
			let told = origin.filter( |origin| is_listed.contains( origin ) ).unwrap_or_default();
			assert_eq!( answer.header( "Access-Control-Allow-Origin" ) , told );
			assert_eq!( answer.header( "Access-Control-Allow-Credentials" ) , "" );
		}
	}
	// A cookie beside it, or alone, gets nobody in.
	let cookie = shell.owner.cookie_header();
	let bearer = format!( "Bearer {of_chrome}" );
	let mut headers = vec![
		( "Content-Type" , "application/json" ) ,
		( "Origin" , EXTENSION ) ,
		( "Cookie" , cookie.as_str() ) ,
	];
	for _ in 0..2 {
		let body = list( "a" ).to_string();
		let answer = send( &shell.host , "POST" , "/_host/api" , &headers , body.as_bytes() );
		assert!( [ "wrong_origin" , "not_sealed" ].contains( &code( &answer ).as_str() ) );
		headers.push( ( "Authorization" , &bearer ) );
	}
}

#[ test ]
fn a_key_of_a_client_reaches_what_its_app_lists_for_it() {
	let shell = open();
	let origin = Some( EXTENSION );
	let ( ada , account ) = shell.person( "Ada" , Role::User );
	let ( id , key ) = allow( &shell , &ada , &ask( &shell , origin , "extension" ) );
	let tell = |body: &Value| code( &from( &shell , origin , Some( &key ) , body ) );
	assert_eq!( ( tell( &create( "a" ) ) , tell( &list( "a" ) ) ) , Default::default() );
	assert_eq!( ( tell( &create( "b" ) ) , tell( &list( "b" ) ) ) , ( "not_allowed".into() , String::new() ) );
	// The app `two` has it, and Ada can open that too.
	assert_eq!( tell( &list( "c" ) ) , "not_listed" );
	let call = |lambda: &str| {
		let input = json!( { "lambda": lambda , "input": { "count": 1 , "requests": [] } } );
		tell( &json!( { "verb": "lambdas.call" , "input": input } ) )
	};
	assert_eq!( call( "test/lambdas/typed" ) , "" );
	assert_eq!( call( "test/lambdas/docs" ) , "not_listed" );
	for verb in shell.host.dispatcher.verbs() {
		let answer = tell( &json!( { "verb": verb.name , "input": {} } ) );
		// These two are for who has none.
		let is_closed = !verb.is_for( Kind::Key ) || verb.name == "releases.list";
		let is_refused =
			[ "key_not_allowed" , "not_sealed" , "wrong_origin" ].contains( &answer.as_str() );
		assert_eq!( is_refused , is_closed , "{}: {answer}" , verb.name );
	}

	// The list of keys says what it is.
	let listed = shell.ask( &ada , "api_keys.list" , &json!( {} ) );
	let one = &listed[ "result" ][ "items" ][ 0 ];
	assert_eq!(
		( &one[ "name" ] , &one[ "is_client" ] , &one[ "origin" ] ) ,
		( &json!( "three · extension" ) , &json!( true ) , &json!( EXTENSION ) )
	);

	// What the person or the app loses, it loses at once.
	shell.host.people.set_test_role( account , Role::Viewer );
	assert_eq!( tell( &create( "a" ) ) , "read_only" );
	shell.host.people.set_test_role( account , Role::User );
	let apps = shell.host.apps.in_instance( shell.home() );
	let three = apps.iter().find( |( _ , name , _ )| name == "three" ).unwrap().0.to_string();
	let save = |change: &dyn Fn( &str ) -> String| {
		let apps = shell.ask( &shell.owner , "apps.all" , &json!( {} ) );
		let mut all =
			apps[ "result" ][ "items" ].as_array().unwrap_or_else( || panic!( "{apps}" ) ).iter();
		let text = all.find( |app| app[ "id" ] == three ).unwrap()[ "text" ].as_str().unwrap();
		let input = json!( { "id": three , "base": text , "text": change( text ) } );
		let saved = shell.ask( &shell.owner , "apps.save" , &input );
		assert_eq!( saved[ "result" ][ "problems" ] , json!( [] ) , "{saved}" );
	};
	save( &|text| text.replace( "{a: write, b: read}" , "{b: read}" ) );
	assert_eq!( ( tell( &list( "a" ) ) , tell( &list( "b" ) ) ) , ( "not_listed".into() , String::new() ) );
	save( &|text| text.replace( "\"chrome-extension://abcdefghijklmnopabcdefghijklmnop\", " , "" ) );
	assert_eq!( tell( &list( "b" ) ) , "wrong_origin" );
	save( &|text| {
		text.replace(
			"  add-in: {origins: [" ,
			"  add-in: {origins: [\"chrome-extension://abcdefghijklmnopabcdefghijklmnop\", " ,
		)
	});
	assert_eq!( tell( &list( "b" ) ) , "key_not_allowed" );
	assert_eq!( shell.ask( &ada , "api_keys.stop" , &json!( { "id": id } ) )[ "error" ] , Value::Null );
	assert_eq!( tell( &list( "b" ) ) , "key_ended" );
}

#[ test ]
fn a_yes_is_for_what_was_asked() {
	let shell = open();
	let id = ask( &shell , None , "uploader" );
	let mine = shell.ask( &shell.owner , "clients.look" , &json!( { "id": id } ) );
	let mine = &mine[ "result" ][ "accounts" ][ 0 ][ "id" ];
	let make = |who: &Browser , more: Value| {
		let mut input = json!( { "client": id , "accounts": [ mine ] } );
		input.as_object_mut().unwrap().extend( more.as_object().unwrap().clone() );
		shell.ask( who , "api_keys.make" , &input )[ "error" ][ "code" ].take()
	};
	for more in [
		json!( { "app": "x" } ) ,
		json!( { "name": "x" } ) ,
		json!( { "ends": "never" } ) ,
		json!( { "lambdas": [] } ) ,
		json!( { "connector": true } ) ,
		json!( { "only_releases": true } ) ,
		json!( { "accounts": [] } ) ,
		json!( { "accounts": [ mine , mine ] } ) ,
	] {
		assert_eq!( make( &shell.owner , more.clone() ) , "bad_input" , "{more}" );
	}
	// With the account of somebody else.
	let ( ada , _ ) = shell.person( "Ada" , Role::Admin );
	assert_eq!( make( &ada , json!( {} ) ) , "bad_input" );
	// None of that used it up.
	assert_eq!( make( &shell.owner , json!( { "collections": { "a": false } } ) ) , Value::Null );
}

#[ test ]
fn only_what_clients_use_answers_another_origin() {
	let shell = open();
	let for_them = [
		"/_host/api" ,
		"/_host/key" ,
		"/_host/connect" ,
		"/_host/sealed" ,
		"/_host/sealed-bytes" ,
		"/_host/sealed-stream" ,
	];
	let others = [
		"/" ,
		"/three" ,
		"/_host/sign-in" ,
		"/_host/allow" ,
		"/_host/file" ,
		"/_host/files/x" ,
		"/_host/hooks/in/x" ,
		"/_host/mcp" ,
		"/_host/health" ,
		"/_host/worker.js" ,
	];
	for path in for_them.into_iter().chain( others ) {
		for ( origin , is_listed ) in [
			( EXTENSION , true ) ,
			( FIREFOX , true ) ,
			( ADD_IN , true ) ,
			( HOME , false ) ,
			( "https://elsewhere.example" , false ) ,
			( "null" , false ) ,
		] {
			let headers = [
				( "Origin" , origin ) ,
				( "Access-Control-Request-Method" , "POST" ) ,
				( "Access-Control-Request-Headers" , "authorization,content-type" ) ,
			];
			let answer = send( &shell.host , "OPTIONS" , path , &headers , b"" );
			let is_open = is_listed && for_them.contains( &path );
			let want = if is_open { origin } else { "" };
			let what = format!( "{path} from {origin}" );
			assert_eq!( answer.header( "Access-Control-Allow-Origin" ) , want , "{what}" );
			assert_eq!( answer.header( "Access-Control-Allow-Credentials" ) , "" , "{what}" );
			assert_eq!( answer.status == 204 , is_open , "{what}: {}" , answer.status );
			assert_eq!( answer.header( "Vary" ).contains( "Origin" ) , is_open , "{what}" );
		}
	}
}

#[ test ]
fn nobody_takes_all_the_places() {
	let shell = open();
	let ask = || say( &shell , None , "clients.ask" , &wanted( "uploader" ) );
	for _ in 0..10 {
		assert_eq!( ask()[ "error" ] , Value::Null );
	}
	assert_eq!( ask()[ "error" ][ "code" ] , "too_many_requests" );
	shell.host.clients.end_all();
	assert_eq!( ask()[ "error" ] , Value::Null );
}

#[ test ]
fn its_schedule_ends_when_the_app_does_not_list_it_any_more() {
	let shell = open();
	let ( _ , key ) = allow( &shell , &shell.owner , &ask( &shell , Some( EXTENSION ) , "extension" ) );
	let input = json!( {
		"name": "Stays" , "lambda": "test/lambdas/typed" , "cron": "* * * * *" ,
		"input": { "count": 1 , "requests": [ create( "a" ) ] } , "collections": { "a": "change" } ,
	});
	let save = json!( { "verb": "schedules.save" , "input": input } );
	let made = read( &from( &shell , Some( EXTENSION ) , Some( &key ) , &save ) );
	let at = made[ "result" ][ "next_at" ].as_str().unwrap_or_else( || panic!( "{made}" ) );
	let at: jiff::Timestamp = at.parse().unwrap();
	let count = || {
		let jobs = shell.ask( &shell.owner , "jobs.list" , &json!( { "limit": 10 } ) );
		jobs[ "result" ][ "items" ].as_array().unwrap().len()
	};
	shell.host.schedules.round( at );
	assert_eq!( count() , 1 );
	std::thread::sleep( std::time::Duration::from_secs( 5 ) );
	let ( without , _ ) = CLIENTS.split_once( "clients:" ).unwrap();
	shell.host.apps.add( without ).unwrap().unwrap();
	shell.host.schedules.round( at + jiff::SignedDuration::from_mins( 2 ) );
	assert_eq!( count() , 1 );
}
