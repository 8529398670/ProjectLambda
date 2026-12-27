//! Changes that waited in a browser.

use jiff::{ SignedDuration , Timestamp };

use super::*;
use crate::store::{ ONCE , ONCE_TIMES };

const ONE_CHANGE: &str = "00000000-0000-4000-8000-000000000001";

fn count( by: u64 ) -> Value {
	json!( { "verb": "docs.add_to_number" , "input": { "collection": "cards" , "id": "a" , "field": "n" , "by": by } } )
}

fn once( id: &str , age: Option<u64> , changes: &Value ) -> Value {
	json!( { "once": { "id": id , "age": age } , "changes": changes } )
}

fn id( number: u32 ) -> String {
	format!( "00000000-0000-4000-8000-{number:012}" )
}

#[ test ]
fn nothing_is_saved_twice() {
	let host = Host::new();
	host.card( "a" , &json!( { "n": 0 } ) );
	let now = Some( 0 );
	let ask = |host: &Host| code( host.send( "docs.batch" , &once( ONE_CHANGE , now , &json!( [] ) ) ) );
	assert_eq!( ask( &host ) , "" );
	// One that fails is not noted.
	let fails = json!( [ count( 1 ) , { "verb": "docs.delete" , "input": { "collection": "cards" , "id": "none" } } ] );
	assert_eq!( code( host.send( "docs.batch" , &once( ONE_CHANGE , None , &fails ) ) ) , "not_found" );
	assert_eq!( ask( &host ) , "" );

	host.send( "docs.batch" , &once( ONE_CHANGE , None , &json!( [ count( 1 ) ] ) ) ).unwrap();
	let host = host.reopen();
	assert_eq!( ask( &host ) , "already_saved" );
	let again = once( ONE_CHANGE , now , &json!( [ count( 1 ) ] ) );
	assert_eq!( code( host.send( "docs.batch" , &again ) ) , "already_saved" );
	assert_eq!( host.data( "a" ) , json!( { "n": 1 } ) );
	// Somebody else has IDs of their own.
	let other = once( ONE_CHANGE , now , &json!( [] ) );
	assert_eq!( code( host.send_as( "page other" , "docs.batch" , &other ) ) , "" );

	// Many tries at once are one.
	let done = thread::scope( |scope| {
		let send = || host.send( "docs.batch" , &once( &id( 2 ) , now , &json!( [ count( 1 ) ] ) ) );
		let all: Vec<_> = ( 0..8 ).map( |_| scope.spawn( send ) ).collect();
		all.into_iter().map( |one| one.join().unwrap() ).filter( Result::is_ok ).count()
	} );
	assert_eq!( ( done , host.data( "a" ) ) , ( 1 , json!( { "n": 2 } ) ) );

	for wrong in [
		json!( "a" ) ,
		json!( {} ) ,
		json!( { "id": "a" } ) ,
		json!( { "id": ONE_CHANGE , "age": "old" } ) ,
	] {
		let input = json!( { "once": wrong , "changes": [] } );
		assert_eq!( code( host.send( "docs.batch" , &input ) ) , "bad_input" , "{input}" );
	}
	let input = once( ONE_CHANGE , None , &json!( [] ) );
	for verb in [ "docs.batch" , "docs.waited" ] {
		assert_eq!( code( host.send_as( "lambda one" , verb , &input ) ) , "not_allowed" );
	}
}

#[ test ]
fn after_a_long_time_nobody_can_tell() {
	let host = Host::new();
	host.card( "a" , &json!( { "n": 0 } ) );
	let long_ago = Timestamp::now() - SignedDuration::from_hours( 91 * 24 );
	let late = once( ONE_CHANGE , Some( 91 * 24 * 60 * 60 ) , &json!( [ count( 1 ) ] ) );
	assert_eq!( code( host.send( "docs.batch" , &late ) ) , "cannot_tell" );
	let latest = once( ONE_CHANGE , Some( u64::from( u32::MAX ) * 1_000 ) , &json!( [] ) );
	assert_eq!( code( host.send( "docs.batch" , &latest ) ) , "cannot_tell" );
	assert_eq!( host.data( "a" ) , json!( { "n": 0 } ) );

	// What is that old goes when others come.
	let size = |bucket| host.instance.database.view( |tx| Ok( tx.all::<()>( bucket )?.len() ) ).unwrap();
	let place = [ [ 7; 16 ] , [ 8; 16 ] ].concat();
	let time = long_ago.as_millisecond().to_be_bytes();
	host.instance
		.database
		.update( |tx| {
			tx.put( ONCE , &place , &() )?;
			tx.put( ONCE_TIMES , &[ &time[ .. ] , &place ].concat() , &() )
		} )
		.unwrap();
	assert_eq!( ( size( ONCE ) , size( ONCE_TIMES ) ) , ( 1 , 1 ) );
	host.send( "docs.batch" , &once( &id( 2 ) , None , &json!( [ count( 1 ) ] ) ) ).unwrap();
	assert_eq!( ( size( ONCE ) , size( ONCE_TIMES ) ) , ( 1 , 1 ) );
	assert!( host.instance.database.view( |tx| tx.get::<()>( ONCE , &place ) ).unwrap().is_none() );
}

#[ test ]
fn many_that_waited_come_together() {
	let host = Host::new();
	host.card( "a" , &json!( { "n": 0 } ) );
	host.card( "b" , &json!( { "n": 0 } ) );
	let batch = |number: u32 , changes: Value| {
		let mut batch = once( &id( number ) , None , &changes );
		batch[ "action_id" ] = id( 100 + number ).into();
		batch[ "view" ] = "/list".into();
		batch[ "label" ] = format!( "change {number}" ).into();
		batch
	};
	let old = json!( { "collection": "cards" , "id": "b" , "fields": { "x": 1 } , "base_revision": 7 } );
	// It would fit, but was made on top of the one before.
	let next = json!( { "collection": "cards" , "id": "b" , "fields": { "x": 2 } , "base_revision": 1 } );
	let batches = json!( [
		batch( 1 , json!( [ count( 1 ) ] ) ) ,
		batch( 2 , json!( [ { "verb": "docs.set" , "input": old } ] ) ) ,
		batch( 1 , json!( [ count( 1 ) ] ) ) ,
		batch( 4 , json!( [ { "verb": "docs.set" , "input": next } ] ) ) ,
	] );
	let answer = host.send( "docs.waited" , &json!( { "batches": batches } ) ).unwrap();
	let items = answer[ "items" ].as_array().unwrap();
	assert_eq!( items[ 0 ][ "results" ][ 0 ][ "value" ] , 1 , "{answer}" );
	assert_eq!(
		( &items[ 1 ][ "error" ][ "code" ] , &items[ 1 ][ "status" ] ) ,
		( &json!( "changed" ) , &json!( 412 ) )
	);
	assert_eq!( items[ 1 ][ "error" ][ "details" ][ "index" ] , 0 );
	assert_eq!( items[ 2 ][ "error" ][ "code" ] , "already_saved" );
	assert_eq!( items[ 3 ][ "error" ][ "code" ] , "changed" );
	assert_eq!( host.data( "b" ) , json!( { "n": 0 } ) );
	let batches = json!( [ batch( 3 , json!( [ count( 5 ) , count( 5 ) ] ) ) ] );
	let answer = host.send( "docs.waited" , &json!( { "batches": batches } ) ).unwrap();
	assert_eq!( answer[ "items" ][ 0 ][ "results" ].as_array().unwrap().len() , 2 );
	assert_eq!( host.data( "a" ) , json!( { "n": 11 } ) );

	// Each is an action of its own, with what it says of itself.
	let next = || host.send( "actions.next" , &json!( { "direction": "undo" } ) ).unwrap();
	assert_eq!( ( &next()[ "label" ] , &next()[ "action" ] ) , ( &json!( "change 3" ) , &json!( id( 103 ) ) ) );
	while host.send( "actions.undo" , &json!( {} ) ).unwrap()[ "more" ] == true {}
	assert_eq!( host.data( "a" ) , json!( { "n": 1 } ) );
	assert_eq!( next()[ "label" ] , "change 1" );

	let many: Vec<_> = ( 0..51 ).map( |at| batch( 10 + at , json!( [] ) ) ).collect();
	assert_eq!( code( host.send( "docs.waited" , &json!( { "batches": many } ) ) ) , "too_big" );
	assert_eq!( code( host.send( "docs.waited" , &json!( { "batches": [ 1 ] } ) ) ) , "bad_input" );
}
