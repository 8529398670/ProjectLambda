//! Somebody moves to another instance, with their docs, while they go on working.

use std::sync::atomic::{ AtomicBool , Ordering };
use std::thread;
use std::time::{ Duration , Instant };

use serde_json::{ Value , json };

use super::accounts::{ Someone , with_two };
use super::{ Host , Uuid };
use crate::carry::State;

fn good( answer: &Value ) -> &Value {
	assert_eq!( answer[ "error" ] , Value::Null , "{answer}" );
	&answer[ "result" ]
}

fn code( answer: &Value ) -> &str {
	answer[ "error" ][ "code" ].as_str().unwrap_or_default()
}

fn account( host: &Host , owner: &Someone , name: &str ) -> String {
	let list = owner.shell( host , "everyone.list" , &json!( { "search": name } ) );
	good( &list )[ "items" ][ 0 ][ "places" ][ 0 ][ "account" ].as_str().unwrap().to_owned()
}

/// Waits until no move is left.
fn all_moved( host: &Host , owner: &Someone ) {
	let until = Instant::now() + Duration::from_secs( 30 );
	loop {
		let list = owner.shell( host , "carry.list" , &json!( {} ) );
		let items = good( &list )[ "items" ].as_array().unwrap().clone();
		if items.is_empty() {
			return;
		}
		// One that was stopped says so until it goes on.
		let problem = items[ 0 ][ "problem" ].as_str().unwrap_or( "stopped for a test" );
		assert!( problem == "stopped for a test" && Instant::now() < until , "{items:?}" );
		thread::sleep( Duration::from_millis( 20 ) );
	}
}

/// The titles that an account has in an instance, straight from its database.
fn titles( host: &Host , instance: Uuid , account: &str ) -> Vec<String> {
	let instance = host.people.instance( instance ).unwrap();
	crate::docs::titles_of( &instance , "cards" , account.parse().unwrap() )
}

#[ test ]
fn somebody_moves_while_they_write() {
	let ( host , owner , kim ) = with_two();
	let home = *host.people.instance_names().values().next().unwrap();
	let far = host.people.add_test_instance().id;
	let id = account( &host , &owner , "Kim" );
	let create = |title: &str| {
		kim.page(
			&host ,
			"docs.create" ,
			&json!( { "collection": "cards" , "data": { "title": title } } ) ,
		)
	};
	for n in 0..250 {
		good( &create( &format!( "before {n}" ) ) );
	}
	let theirs = json!( { "collection": "cards" , "data": { "title": "of the owner" } } );
	good( &owner.page( &host , "docs.create" , &theirs ) );

	let mut input = json!( { "account": id , "to": far.to_string() , "role": "user" } );
	assert_eq!( code( &kim.shell( &host , "carry.plan" , &input ) ) , "not_allowed" );
	let plan = owner.shell( &host , "carry.plan" , &input );
	let plan = good( &plan ).clone();
	assert_eq!( plan[ "docs" ] , json!( [ { "collection": "cards" , "host": 250 , "browser": 0 } ] ) );
	assert_eq!( ( &plan[ "missing" ] , &plan[ "is_new" ] ) , ( &json!( [ "cards" ] ) , &json!( true ) ) );
	input[ "into" ] = plan[ "into" ].clone();
	input[ "preview" ] = "another".into();
	assert_eq!( code( &owner.shell( &host , "carry.start" , &input ) ) , "changed" );
	input[ "preview" ] = plan[ "preview" ].clone();

	// Whatever was answered as saved is there afterwards.
	let ( is_over , mut saved ) = ( AtomicBool::new( false ) , Vec::new() );
	thread::scope( |scope| {
		let writer = scope.spawn( || {
			let mut saved = Vec::new();
			for n in 0.. {
				let title = format!( "meanwhile {n}" );
				let answer = create( &title );
				match code( &answer ) {
					"" => saved.push( title ) ,
					"moving" => assert!( answer[ "error" ][ "message" ].is_string() ) ,
					_ => break ,
				}
				if is_over.load( Ordering::Relaxed ) {
					break;
				}
			}
			saved
		});
		good( &owner.shell( &host , "carry.start" , &input ) );
		assert_eq!( code( &owner.shell( &host , "carry.start" , &input ) ) , "is_moving" );
		all_moved( &host , &owner );
		is_over.store( true , Ordering::Relaxed );
		saved = writer.join().unwrap();
	});
	let into = plan[ "into" ].as_str().unwrap();
	let mut there = titles( &host , far , into );
	let mut want: Vec<_> = ( 0..250 ).map( |n| format!( "before {n}" ) ).chain( saved ).collect();
	there.sort();
	want.sort();
	assert_eq!( there , want );
	assert_eq!( titles( &host , home , &id ) , Vec::<String>::new() );

	// Their old place is over, and the new one is the only one.
	assert_eq!(
		code( &kim.page( &host , "docs.list" , &json!( { "collection": "cards" } ) ) ) ,
		"key_expired"
	);
	let look = owner.shell( &host , "everyone.look" , &json!( { "account": into } ) );
	assert_eq!( good( &look )[ "name" ] , "Kim" , "{look}" );
	assert_eq!(
		code( &owner.shell( &host , "everyone.look" , &json!( { "account": id } ) ) ) ,
		"not_found"
	);
}

/// Begins to move Kim, and gives the account that they get.
fn begin( host: &Host , owner: &Someone , id: &str , far: Uuid ) -> String {
	let mut input = json!( { "account": id , "to": far.to_string() , "role": "user" } );
	let plan = owner.shell( host , "carry.plan" , &input );
	let plan = good( &plan );
	( input[ "into" ] , input[ "preview" ] ) = ( plan[ "into" ].clone() , plan[ "preview" ].clone() );
	good( &owner.shell( host , "carry.start" , &input ) );
	plan[ "into" ].as_str().unwrap().to_owned()
}

/// Waits until the only move has stopped, and gives it.
fn stopped( host: &Host , owner: &Someone ) -> Value {
	let until = Instant::now() + Duration::from_secs( 20 );
	loop {
		let list = owner.shell( host , "carry.list" , &json!( {} ) );
		let first = good( &list )[ "items" ][ 0 ].clone();
		if first[ "problem" ].is_string() {
			return first;
		}
		assert!( Instant::now() < until , "{first}" );
		thread::sleep( Duration::from_millis( 20 ) );
	}
}

#[ test ]
fn it_goes_on_from_every_state() {
	for state in [ State::Copying , State::CatchingUp , State::Switched , State::Clearing ] {
		let ( host , owner , kim ) = with_two();
		let home = *host.people.instance_names().values().next().unwrap();
		let far = host.people.add_test_instance().id;
		let id = account( &host , &owner , "Kim" );
		for n in 0..30 {
			let card =
				json!( { "collection": "cards" , "data": { "title": format!( "card {n}" ) } } );
			good( &kim.page( &host , "docs.create" , &card ) );
		}
		host.carrying.stop_at( Some( state ) );
		let into = begin( &host , &owner , &id , far );
		let found = stopped( &host , &owner );
		assert_eq!( found[ "state" ] , state.name() );
		// In each of them, the docs count in one place.
		let is_there = [ State::Switched , State::Clearing ].contains( &state );
		let list = kim.page( &host , "docs.list" , &json!( { "collection": "cards" } ) );
		assert_eq!( code( &list ) , if is_there { "key_expired" } else { "" } , "{state:?}" );
		let stop = owner.shell( &host , "carry.stop" , &json!( { "id": found[ "id" ] } ) );
		if is_there {
			assert_eq!( code( &stop ) , "not_possible" );
			host.carrying.stop_at( None );
			host.carrying.go_on().unwrap();
		} else {
			// Nothing is left of one that is given up, and it can begin again.
			good( &stop );
			assert_eq!( titles( &host , far , &into ).len() , 0 );
			assert_eq!( titles( &host , home , &id ).len() , 30 );
			let card = json!( { "collection": "cards" , "data": { "title": "after it" } } );
			good( &kim.page( &host , "docs.create" , &card ) );
			host.carrying.stop_at( None );
			assert_ne!( begin( &host , &owner , &id , far ) , into );
		}
		all_moved( &host , &owner );
		assert_eq!( titles( &host , home , &id ).len() , 0 , "{state:?}" );
		let list = owner.shell( &host , "everyone.list" , &json!( { "search": "Kim" } ) );
		let places = &good( &list )[ "items" ][ 0 ][ "places" ];
		assert_eq!( places.as_array().unwrap().len() , 1 );
		let now = places[ 0 ][ "account" ].as_str().unwrap();
		assert_eq!( titles( &host , far , now ).len() , if is_there { 30 } else { 31 } , "{state:?}" );
	}
}

#[ test ]
fn what_begins_in_a_new_collection_goes_along() {
	let ( host , owner , mut kim ) = with_two();
	let home = *host.people.instance_names().values().next().unwrap();
	let far = host.people.add_test_instance().id;
	let id = account( &host , &owner , "Kim" );
	let create = |kim: &Someone , collection: &str| {
		let input = json!( { "collection": collection , "data": { "title": "one" } } );
		good( &kim.page( &host , "docs.create" , &input ) );
	};
	create( &kim , "cards" );
	host.carrying.stop_at( Some( State::CatchingUp ) );
	let into = begin( &host , &owner , &id , far );
	stopped( &host , &owner );
	kim.open( &host , "/test/reports" );
	create( &kim , "reports" );
	host.carrying.stop_at( None );
	host.carrying.go_on().unwrap();
	all_moved( &host , &owner );
	let count = |instance: Uuid , account: &str , name: &str| {
		let instance = host.people.instance( instance ).unwrap();
		crate::docs::titles_of( &instance , name , account.parse().unwrap() ).len()
	};
	assert_eq!( ( count( far , &into , "cards" ) , count( far , &into , "reports" ) ) , ( 1 , 1 ) );
	assert_eq!( count( home , &id , "reports" ) , 0 );
}
