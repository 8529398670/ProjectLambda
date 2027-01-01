//! The docs of one person in a file, which somebody on another host gets as their own.

use std::io::Read as _;

use serde_json::{ Value , json };
use tempfile::TempDir;

use super::accounts::{ Someone , with_two };
use super::exporting::{ PHRASE , PLENTY , after , bring , read , wait };
use super::{ Host , Uuid };
use crate::export::{ ForApp , unpack };
use crate::store::{ ACCOUNT_KEYS , HOLDERS , OWNER_RECOVERY , PERSON_HOLDERS , PERSON_RECOVERY };

fn good( answer: &Value ) -> &Value {
	assert_eq!( answer[ "error" ] , Value::Null , "{answer}" );
	&answer[ "result" ]
}

fn account( host: &Host , owner: &Someone , name: &str ) -> Uuid {
	let list = owner.shell( host , "everyone.list" , &json!( { "search": name } ) );
	good( &list )[ "items" ][ 0 ][ "places" ][ 0 ][ "account" ].as_str().unwrap().parse().unwrap()
}

/// Has somebody make the file, and gives what they download.
fn made( host: &Host , by: &Someone , account: Uuid ) -> Vec<u8> {
	let input = json!( { "account": account.to_string() , "passphrase": PHRASE } );
	good( &by.shell( host , "exports.person" , &input ) );
	let mine = || good( &by.shell( host , "exports.mine" , &json!( {} ) ) )[ "items" ][ 0 ].clone();
	wait( || {
		let one = mine();
		assert_eq!( one[ "problem" ] , Value::Null );
		one[ "path" ].is_string()
	});
	let path = mine()[ "path" ].as_str().unwrap().to_owned();
	let ( mut file , _ , name ) = host.moving.find_export( &path ).unwrap().unwrap();
	assert!( name.starts_with( "kim-" ) , "{name}" );
	let mut bytes = Vec::new();
	file.read_to_end( &mut bytes ).unwrap();
	bytes
}

fn titles( host: &Host , account: Uuid , collection: &str ) -> Vec<String> {
	let instance = *host.people.instance_names().values().next().unwrap();
	let instance = host.people.instance( instance ).unwrap();
	let mut titles = crate::docs::titles_of( &instance , collection , account );
	titles.sort();
	titles
}

#[ test ]
fn the_docs_of_one_person_go_to_another_host() {
	let ( host , owner , mut kim ) = with_two();
	let id = account( &host , &owner , "Kim" );
	let create = |one: &Someone , collection: &str , id: &str| {
		let input = json!( { "collection": collection , "id": id , "data": { "title": id } } );
		good( &one.page( &host , "docs.create" , &input ) )[ "uuid" ].clone()
	};
	create( &owner , "cards" , "of-the-owner" );
	create( &kim , "cards" , "one" );
	create( &kim , "cards" , "two" );
	create( &kim , "cards" , "gone" );
	good( &kim.page( &host , "docs.delete" , &json!( { "collection": "cards" , "id": "gone" } ) ) );
	kim.open( &host , "/test/reports" );
	create( &kim , "reports" , "three" );

	let of_owner =
		json!( { "account": account( &host , &owner , "" ).to_string() , "passphrase": PHRASE } );
	if of_owner[ "account" ] != json!( id.to_string() ) {
		let answer = kim.shell( &host , "exports.person" , &of_owner );
		assert_eq!( answer[ "error" ][ "code" ] , "not_allowed" );
	}
	let file = made( &host , &kim , id );
	// The owner has one for anybody, and nobody else sees it.
	assert!( !made( &host , &owner , id ).is_empty() );
	let list = |one: &Someone| {
		let list = one.shell( &host , "exports.mine" , &json!( {} ) );
		good( &list )[ "items" ].as_array().unwrap().len()
	};
	assert_eq!( ( list( &kim ) , list( &owner ) ) , ( 1 , 1 ) );

	// It has nothing of anybody else but what signatures are checked with.
	let folder = TempDir::new().unwrap();
	let stage = unpack( &file[ .. ] , PHRASE , &folder.path().join( "stage" ) , PLENTY ).unwrap();
	assert!( stage.about.owner.names().iter().all( |( one , name )| *one == id || name.is_empty() ) );
	for bucket in [ HOLDERS , OWNER_RECOVERY , ACCOUNT_KEYS , PERSON_HOLDERS , PERSON_RECOVERY ] {
		let found = stage.host.view( |tx| tx.all::<Value>( bucket ) ).unwrap();
		assert_eq!( found.len() , 0 , "{}" , bucket.name() );
	}
	drop( stage );

	let ( there , other , _ ) = with_two();
	let into = account( &there , &other , "Kim" );
	let has = Someone::new( &there , &super::sign_in::link( &there ) );
	let taken = json!( { "collection": "cards" , "id": "two" , "data": { "title": "was here" } } );
	good( &has.page( &there , "docs.create" , &taken ) );
	let import = bring( &there , &file );
	let shown = read( &there.moving.show_import( import , Some( into ) ).unwrap() );
	assert_eq!( shown[ "account" ][ "name" ] , "Kim" );
	assert_eq!( shown[ "into" ] , into.to_string() );
	assert!( shown[ "places" ].as_array().unwrap().len() >= 2 );
	let take = || {
		there.moving.take_for( import , ForApp::Skip , Some( into ) ).unwrap();
		after( &there , import , "taking" )
	};
	let done = take();
	assert_eq!( ( &done[ "state" ] , &done[ "problem" ] ) , ( &json!( "taken" ) , &Value::Null ) );
	assert_eq!( done[ "added" ] , 3 , "{done}" );
	assert_eq!( titles( &there , into , "cards" ) , [ "one" , "two" ] );
	assert_eq!( titles( &there , into , "reports" ) , [ "three" ] );
	// Once more changes nothing.
	assert_eq!( take()[ "added" ] , 3 );
	assert_eq!( titles( &there , into , "cards" ) , [ "one" , "two" ] );
	assert_eq!( there.moving.undo_import( import ).unwrap() , 0 );
	assert_eq!( titles( &there , into , "cards" ) , <[ &str; 0 ]>::default() );
	take();
	assert_eq!( titles( &there , into , "cards" ) , [ "one" , "two" ] );
	assert!( there.moving.take_over( import ).is_err() );
}
