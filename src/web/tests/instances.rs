//! Several accounts and several instances: each of them sees only its own.

use std::path::Path;

use serde_json::{ Value , json };

use super::line::with_key;
use super::sign_in::{ Browser , with_app };
use super::{ HOME , Host };
use crate::encryption::Uuid;

/// Someone at the shell.
pub( super ) struct Shell<'a> {
	host: &'a Host ,
	browser: Browser ,
}

impl Shell<'_> {
	fn ask( &self , verb: &str , input: &Value ) -> Value {
		self.browser.send( self.host , HOME , verb , input ).envelope()
	}

	pub( super ) fn get( &self , verb: &str , input: &Value ) -> Value {
		let answer = self.ask( verb , input );
		assert_eq!( answer[ "status" ] , 200 , "{verb}: {answer}" );
		answer[ "result" ].clone()
	}

	pub( super ) fn page( &self , key: &Value , verb: &str , input: &Value ) -> Value {
		let body = json!( { "verb": verb , "input": input } ).to_string();
		let body = with_key( &body , key.as_str().unwrap() );
		self.browser.ask( self.host , &[ ( "Origin" , HOME ) ] , &body ).envelope()
	}

	pub( super ) fn open( &self , path: &str , account: Option<&str> ) -> Value {
		self.get( "session.open_page" , &json!( { "path": path , "account": account } ) )
	}

	fn account( &self , instance: &Value , name: &str ) -> String {
		let id = Uuid::random().to_string();
		let input = json!( { "id": id , "name": name , "instance": instance } );
		self.get( "accounts.make" , &input );
		id
	}
}

fn code( answer: &Value ) -> &str {
	answer[ "error" ][ "code" ].as_str().unwrap_or_default()
}

/// The host of the browser tests with a second instance, and three accounts of its owner:
/// two at home and one in the lab. All of them have the app.
pub( super ) fn with_three( host: &Host ) -> ( Shell<'_> , [ String; 3 ] , String ) {
	let shell = Shell { host , browser: Browser::signed_in( host ) };
	let home = shell.get( "instances.all" , &json!( {} ) )[ "items" ][ 0 ].clone();
	let app = home[ "apps" ][ 0 ][ "id" ].clone();
	let input = json!( {
		"name": "Lab" , "from": home[ "id" ] , "apps": [ app ] , "collections": [ "cards" , "reports" ] ,
	});
	let made = shell.get( "instances.make" , &input );
	assert_eq!( made[ "left_out" ] , json!( [] ) );
	let lab = made[ "instance" ][ "id" ].clone();
	let first = shell.get( "accounts.list" , &json!( {} ) )[ "items" ][ 0 ][ "id" ].clone();
	let accounts = [
		first.as_str().unwrap().to_owned() ,
		shell.account( &home[ "id" ] , "Play" ) ,
		shell.account( &lab , "Lab" ) ,
	];
	( shell , accounts , lab.as_str().unwrap().to_owned() )
}

#[ test ]
fn each_account_sees_only_its_own() {
	let host = with_app();
	let ( shell , accounts , _ ) = with_three( &host );
	let opened: Vec<_> = accounts.iter().map( |id| shell.open( "/test" , Some( id ) ) ).collect();
	for ( opened , id ) in opened.iter().zip( &accounts ) {
		assert_eq!( opened[ "me" ][ "id" ] , **id );
		let doc = json!( { "collection": "cards" , "id": id , "data": { "title": id } } );
		assert_eq!( code( &shell.page( &opened[ "key" ] , "docs.create" , &doc ) ) , "" );
	}
	// The one in the lab deletes its own, and no other is gone.
	let one = json!( { "collection": "cards" , "id": accounts[ 2 ] } );
	assert_eq!( code( &shell.page( &opened[ 2 ][ "key" ] , "docs.delete" , &one ) ) , "" );
	for ( opened , id ) in opened.iter().zip( &accounts ).take( 2 ) {
		let all = shell.page( &opened[ "key" ] , "docs.list" , &json!( { "collection": "cards" } ) );
		let items = all[ "result" ][ "items" ].as_array().unwrap();
		assert_eq!( items.len() , 1 , "{all}" );
		assert_eq!( items[ 0 ][ "data" ][ "title" ] , **id );
		let trash = shell.page( &opened[ "key" ] , "docs.trash" , &json!( { "collection": "cards" } ) );
		assert_eq!( trash[ "result" ][ "items" ] , json!( [] ) , "{trash}" );
	}
	for ( opened , count ) in opened.iter().zip( [ 1 , 1 , 2 ] ) {
		let done = shell.page( &opened[ "key" ] , "actions.list" , &json!( {} ) );
		assert_eq!( done[ "result" ][ "items" ].as_array().unwrap().len() , count , "{done}" );
	}

	// A job is in the list of the one that started it.
	let call = json!( { "lambda": "test/lambdas/echo" , "input": {} } );
	let started = shell.page( &opened[ 1 ][ "key" ] , "lambdas.start" , &call );
	assert_eq!( code( &started ) , "" , "{started}" );
	for ( opened , count ) in opened.iter().zip( [ 0 , 1 , 0 ] ) {
		let jobs = shell.page( &opened[ "key" ] , "lambdas.jobs" , &json!( {} ) );
		assert_eq!( jobs[ "result" ][ "items" ].as_array().unwrap().len() , count , "{jobs}" );
	}
	let of = |account: &str| shell.get( "jobs.list" , &json!( { "account": account } ) );
	let counts = accounts.each_ref().map( |id| of( id )[ "items" ].as_array().unwrap().len() );
	assert_eq!( counts , [ 0 , 1 , 0 ] );
	assert_eq!( shell.get( "jobs.list" , &json!( {} ) )[ "items" ].as_array().unwrap().len() , 1 );
}

#[ test ]
fn the_right_account_opens() {
	let host = with_app();
	let ( shell , [ first , play , lab ] , _ ) = with_three( &host );
	let id_of = |opened: &Value| opened[ "me" ][ "id" ].as_str().unwrap().to_owned();
	let opened = shell.open( "/test/a" , None );
	assert_eq!( ( id_of( &opened ) , &opened[ "base" ] ) , ( first.clone() , &json!( "/test/~home" ) ) );
	assert_eq!( opened[ "accounts" ].as_array().unwrap().len() , 3 );

	// The last one that was used, but an address that names an instance comes first.
	let app = opened[ "app" ][ "id" ].clone();
	shell.get( "accounts.last" , &json!( { "account": lab , "app": app } ) );
	assert_eq!( id_of( &shell.open( "/test" , None ) ) , lab );
	assert_eq!( id_of( &shell.open( "/test/~home" , None ) ) , first );
	shell.get( "accounts.last" , &json!( { "account": play } ) );
	assert_eq!( id_of( &shell.open( "/test" , None ) ) , lab , "the last one for the app" );
	assert_eq!( id_of( &shell.open( "/test/~home" , None ) ) , play );
	// What a tab asks for counts before that, unless the address leads elsewhere.
	assert_eq!( id_of( &shell.open( "/test" , Some( &first ) ) ) , first );
	assert_eq!( id_of( &shell.open( "/test/~lab" , Some( &first ) ) ) , lab );
	let nobody = Uuid::random().to_string();
	assert_eq!( id_of( &shell.open( "/test" , Some( &nobody ) ) ) , lab );
	let input = json!( { "account": nobody } );
	assert_eq!( code( &shell.ask( "accounts.last" , &input ) ) , "not_found" );

	// Another browser has a last one of its own.
	let other = Shell { host: &host , browser: Browser::signed_in( &host ) };
	assert_eq!( id_of( &other.open( "/test" , None ) ) , first );
}

#[ test ]
fn a_new_name_and_the_old_addresses() {
	let host = with_app();
	let ( shell , [ .. , account ] , lab ) = with_three( &host );
	let rename = |name: &str| {
		let made = shell.get( "instances.rename" , &json!( { "id": lab , "name": name } ) );
		made[ "instance" ][ "short_name" ].as_str().unwrap().to_owned()
	};
	assert_eq!( rename( "Work" ) , "work" );
	for path in [ "/test/~lab" , "/test/~work" ] {
		let opened = shell.open( path , None );
		assert_eq!( opened[ "me" ][ "id" ] , *account );
		assert_eq!( opened[ "base" ] , "/test/~work" );
	}
	// Nothing else gets a name that still leads somewhere.
	let made = shell.get( "instances.make" , &json!( { "name": "Lab" } ) );
	assert_eq!( made[ "instance" ][ "short_name" ] , "lab-2" );
	assert_eq!( rename( "Home" ) , "home-2" );
	assert_eq!( rename( "Lab" ) , "lab" );
	assert_eq!( shell.open( "/test/~work" , None )[ "base" ] , "/test/~lab" );
	// An app can be saved as before, and its file has the name that it had then.
	let apps = shell.get( "apps.all" , &json!( {} ) );
	let app = &apps[ "items" ][ 0 ];
	let input = json!( { "id": app[ "id" ] , "text": app[ "text" ] , "base": app[ "text" ] } );
	assert_eq!( shell.get( "apps.save" , &input )[ "problems" ] , json!( [] ) );

	let host = host.restart( Path::new( "tests/browser/repo" ) );
	let shell = Shell { host: &host , browser: Browser::signed_in( &host ) };
	assert_eq!( shell.open( "/test/~work" , None )[ "base" ] , "/test/~lab" );
}

#[ test ]
fn a_removed_instance_comes_back_whole() {
	let host = with_app();
	let ( shell , [ first , _ , account ] , lab ) = with_three( &host );
	let opened = shell.open( "/test/~lab" , None );
	let key = opened[ "key" ].clone();
	let doc = json!( { "collection": "cards" , "id": "one" , "data": { "title": "Kept" } } );
	assert_eq!( code( &shell.page( &key , "docs.create" , &doc ) ) , "" );
	let one = json!( { "collection": "cards" , "id": "one" } );

	shell.get( "instances.remove" , &json!( { "id": lab } ) );
	assert_eq!( code( &shell.page( &key , "docs.get" , &one ) ) , "key_expired" );
	let gone = shell.ask( "session.open_page" , &json!( { "path": "/test/~lab" } ) );
	assert_eq!( code( &gone ) , "not_found" );
	assert_eq!( shell.open( "/test" , Some( &account ) )[ "me" ][ "id" ] , *first );
	assert_eq!( shell.get( "accounts.list" , &json!( {} ) )[ "items" ].as_array().unwrap().len() , 2 );
	let listed = shell.get( "trash.list" , &json!( {} ) )[ "items" ].clone();
	assert_eq!( ( &listed[ 0 ][ "kind" ] , &listed[ 0 ][ "docs" ] ) , ( &json!( "instance" ) , &json!( 1 ) ) );
	// The app of both can still be changed, and the last one there is stays.
	let app = shell.get( "apps.all" , &json!( {} ) )[ "items" ][ 0 ].clone();
	let input = json!( { "id": app[ "id" ] , "text": app[ "text" ] , "base": app[ "text" ] } );
	assert_eq!( shell.get( "apps.save" , &input )[ "problems" ] , json!( [] ) );
	let home = shell.get( "instances.all" , &json!( {} ) )[ "items" ][ 0 ][ "id" ].clone();
	assert_eq!( code( &shell.ask( "instances.remove" , &json!( { "id": home } ) ) ) , "not_possible" );

	// It is the same after a restart, and then it comes back.
	let host = host.restart( Path::new( "tests/browser/repo" ) );
	let shell = Shell { host: &host , browser: Browser::signed_in( &host ) };
	assert_eq!( shell.get( "instances.all" , &json!( {} ) )[ "items" ].as_array().unwrap().len() , 1 );
	shell.get( "trash.restore" , &json!( { "id": lab } ) );
	let opened = shell.open( "/test/~lab" , None );
	assert_eq!( opened[ "me" ][ "id" ] , *account );
	let doc = shell.page( &opened[ "key" ] , "docs.get" , &one );
	assert_eq!( doc[ "result" ][ "data" ][ "title" ] , "Kept" , "{doc}" );

	// Once it is gone for good, nothing of it is left, and the app goes on in the other one.
	shell.get( "instances.remove" , &json!( { "id": lab } ) );
	shell.get( "trash.purge" , &json!( { "id": lab } ) );
	assert_eq!( shell.open( "/test" , None )[ "base" ] , "/test" );
	let app = shell.get( "apps.all" , &json!( {} ) )[ "items" ][ 0 ].clone();
	assert!( !app[ "text" ].as_str().unwrap().contains( "lab" ) , "{app}" );
	let host = host.restart( Path::new( "tests/browser/repo" ) );
	let shell = Shell { host: &host , browser: Browser::signed_in( &host ) };
	assert_eq!( shell.open( "/test" , None )[ "me" ][ "id" ] , *first );
}
