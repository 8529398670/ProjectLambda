//! What happens if the same is taken back twice, and that nobody waits for what is cleared away.

use std::time::Duration;

use jiff::Timestamp;
use serde_json::{ Value , json };

use super::undo::send_in;
use super::{ GB , Host , dispatcher };
use crate::actions;
use crate::docs::Limits;
use crate::encryption::Uuid;
use crate::store::{ ACTION_NOTES , ACTION_PARTS , ACTIONS_OF_DOC };

fn host_of( batch: u64 ) -> Host {
	let mut host = Host::new();
	let limits = Limits { doc: 1_000_000 , call: 5_000_000 , batch , piece: 1000 };
	let ending = ( &host.given , &host.ending );
	host.dispatcher = dispatcher( &host.folder , &host.people , host.instance.id , ending , GB , limits );
	host
}

fn new_action() -> Value {
	json!( { "action_id": Uuid::random().to_string() , "view": "/" } )
}

/// Makes cards, and gives the moment before each of them got five more.
fn changed( host: &Host , cards: &[ &str ] ) -> Value {
	for id in cards {
		host.card( id , &json!( { "n": 0 , "l": [ "x" , "y" ] } ) );
	}
	let first = new_action();
	let set = json!( { "collection": "boards" , "data": { "t": 1 } } );
	send_in( host , "docs.create" , &set , &first ).unwrap();
	let more = new_action();
	for id in cards {
		let add = json!( { "collection": "cards" , "id": id , "field": "n" , "by": 5 } );
		send_in( host , "docs.add_to_number" , &add , &more ).unwrap();
		let remove =
			json!( { "collection": "cards" , "id": id , "field": "l" , "items": [ "x" ] } );
		send_in( host , "docs.remove_from_list" , &remove , &more ).unwrap();
	}
	json!( { "action": first[ "action_id" ] } )
}

/// Both have looked for what there is to do before one of them can save.
#[ test ]
fn going_back_twice_at_once_is_going_back_once() {
	for other in [ "actions.go_back" , "actions.undo" ] {
		let host = host_of( 100 );
		let back = changed( &host , &[ "a" ] );
		let input = if other == "actions.undo" { json!( {} ) } else { back.clone() };
		std::thread::scope( |scope| {
			let busy = scope.spawn( || {
				let wait = |_: &_| {
					std::thread::sleep( Duration::from_millis( 700 ) );
					Ok( () )
				};
				host.instance.database.update( wait ).unwrap();
			});
			std::thread::sleep( Duration::from_millis( 100 ) );
			let one = scope.spawn( || host.send( other , &input ) );
			std::thread::sleep( Duration::from_millis( 100 ) );
			let two = scope.spawn( || host.send( "actions.go_back" , &back ) );
			busy.join().unwrap();
			two.join().unwrap().unwrap();
			// An undo finds something else to undo than it was asked for.
			let one = one.join().unwrap();
			assert!( one.is_ok() || one.unwrap_err().code == "changed" , "{other}" );
		});
		assert_eq!( host.data( "a" ) , json!( { "n": 0 , "l": [ "x" , "y" ] } ) , "{other}" );
	}
}

/// It takes a step for each doc here, and somebody else is done with all of them in between.
#[ test ]
fn going_back_goes_on_with_what_was_taken_back_meanwhile() {
	let host = host_of( 1 );
	let back = changed( &host , &[ "a" , "b" , "c" ] );
	let step = |cursor: &Value| {
		let mut input = back.clone();
		input[ "cursor" ] = cursor.clone();
		host.send( "actions.go_back" , &input ).unwrap()[ "next" ].clone()
	};
	let slow = step( &Value::Null );
	assert!( slow.is_string() );
	let all_of = |mut next: Value| {
		while next.is_string() {
			next = step( &next );
		}
	};
	all_of( step( &Value::Null ) );
	all_of( slow );
	for id in [ "a" , "b" , "c" ] {
		assert_eq!( host.data( id ) , json!( { "n": 0 , "l": [ "x" , "y" ] } ) , "{id}" );
	}
}

/// The ID of an undo comes from whoever asks, and does not make one action of many.
#[ test ]
fn an_undo_that_is_over_does_not_go_on() {
	let host = host_of( 100 );
	changed( &host , &[ "a" , "b" ] );
	let ids = [ new_action() , new_action() ];
	for _ in 0..5 {
		for ( verb , id , n ) in [ ( "actions.undo" , &ids[ 0 ] , 0 ) , ( "actions.redo" , &ids[ 1 ] , 5 ) ] {
			let done = send_in( &host , verb , &json!( {} ) , id ).unwrap();
			assert_eq!( done[ "more" ] , false );
			assert_eq!( host.data( "a" )[ "n" ] , n );
			let by: Uuid = done[ "by" ].as_str().unwrap().parse().unwrap();
			let action =
				host.instance.database.view( |tx| actions::find( tx , by ) ).unwrap().unwrap();
			assert_eq!( action.parts , 2 , "{verb}" );
		}
	}
}

/// What one transaction does not forget is not there for anybody, and goes in others.
#[ test ]
fn a_doc_with_many_changes_is_forgotten_in_steps() {
	let host = host_of( 500 );
	let make = new_action();
	let other = json!( { "collection": "cards" , "id": "b" , "data": { "n": 0 } } );
	send_in( &host , "docs.create" , &other , &make ).unwrap();
	host.card( "a" , &json!( { "n": 0 } ) );
	let mine = new_action();
	for call in 0..9 {
		let set = |at: u64| {
			json!( { "verb": "docs.set" , "input": {
			"collection": "cards" , "id": "a" , "fields": { "n": call * 500 + at + 1 } } } )
		};
		let changes: Vec<_> = ( 0..500 ).map( set ).collect();
		send_in( &host , "docs.batch" , &json!( { "changes": changes } ) , &mine ).unwrap();
	}
	let change = json!( { "collection": "cards" , "id": "b" , "fields": { "n": 1 } } );
	send_in( &host , "docs.set" , &change , &mine ).unwrap();
	let a = json!( { "collection": "cards" , "id": "a" } );
	host.send( "docs.delete" , &a ).unwrap();
	host.send( "docs.purge" , &a ).unwrap();
	let count = || {
		let count =
			|tx: &crate::store::Tx| Ok( tx.places( ACTION_PARTS , &[] , None , usize::MAX )?.len() );
		host.instance.database.view( count ).unwrap()
	};
	let before = count();
	assert!( ( 2000..4000 ).contains( &before ) , "{before}" );
	// Only what else was done is taken back.
	let done = host.send( "actions.undo" , &json!( {} ) ).unwrap();
	assert_eq!( done[ "changed" ].as_array().unwrap().len() , 1 , "{done}" );
	assert_eq!( host.data( "b" ) , json!( { "n": 0 } ) );
	actions::forget_rest( &host.instance.database ).unwrap();
	assert_eq!( count() , 3 );
	for bucket in [ ACTION_NOTES , ACTIONS_OF_DOC ] {
		let all = host.instance.database.view( |tx| tx.places( bucket , &[] , None , usize::MAX ) );
		assert_eq!( all.unwrap().len() , 3 , "{}" , bucket.name() );
	}
	host.send( "actions.redo" , &json!( {} ) ).unwrap();
	assert_eq!( host.data( "b" ) , json!( { "n": 1 } ) );
}

/// An undo looks once at the actions of which nothing is left, and finds what comes into them since.
#[ test ]
fn an_empty_action_counts_again_once_something_is_in_it() {
	let host = host_of( 500 );
	for id in [ "a" , "b" ] {
		host.card( id , &json!( { "n": 0 } ) );
	}
	let ( first , mine ) = ( new_action() , new_action() );
	let set =
		|id: &str , n: u64| json!( { "collection": "cards" , "id": id , "fields": { "n": n } } );
	send_in( &host , "docs.set" , &set( "b" , 1 ) , &first ).unwrap();
	let changes: Vec<_> =
		( 1..=500 ).map( |n| json!( { "verb": "docs.set" , "input": set( "a" , n ) } ) ).collect();
	for _ in 0..5 {
		send_in( &host , "docs.batch" , &json!( { "changes": changes } ) , &mine ).unwrap();
	}
	let a = json!( { "collection": "cards" , "id": "a" } );
	host.send( "docs.delete" , &a ).unwrap();
	host.send( "docs.purge" , &a ).unwrap();
	let empty = actions::Empty::default();
	let next = || {
		let look = |tx: &crate::store::Tx| {
			let ( app , undo ) = ( Uuid( [ 0; 16 ] ) , actions::Direction::Undo );
			actions::next( tx , super::ONE , app , None , undo , &empty )
		};
		host.instance.database.view( look ).unwrap().unwrap().0.to_string()
	};
	let id_of = |action: &Value| action[ "action_id" ].as_str().unwrap().to_owned();
	assert_eq!( [ next() , next() ] , [ id_of( &first ) , id_of( &first ) ] );
	send_in( &host , "docs.set" , &set( "b" , 2 ) , &mine ).unwrap();
	assert_eq!( next() , id_of( &mine ) );
}

/// More things that are gone for good than one step takes on.
#[ test ]
fn many_docs_that_are_gone_are_forgotten_in_steps() {
	let host = host_of( 500 );
	let cards = host.instance.collections.find( "cards" ).unwrap().id;
	host.instance
		.database
		.update( |tx| {
			for id in 0..1200_u64 {
				let place = [ b"gone" , cards.as_bytes() , &[ id.to_be_bytes(); 2 ].concat()[ .. ] ];
				tx.put( crate::store::ACTION_NUMBERS , &place.concat() , &9_u64 )?;
			}
			Ok( () )
		})
		.unwrap();
	actions::forget_rest( &host.instance.database ).unwrap();
	let left = |tx: &crate::store::Tx| tx.places( crate::store::ACTION_NUMBERS , b"gone" , None , 9 );
	assert!( host.instance.database.view( left ).unwrap().is_empty() );
}

/// A removed collection goes in steps. If the host stops after the first, it does not come back, and
/// the rest goes the next time.
#[ test ]
fn a_collection_goes_for_good_in_steps() {
	use crate::collections::Collections;
	use crate::store::{ BOX_ENTRIES , BOX_TIMES , BOXES , GONE_EARLY , INSTANCE_BUCKETS };
	let host = host_of( 500 );
	let one = json!( { "verb": "docs.create" , "input": { "collection": "cards" , "data": { "n": 1 } } } );
	host.send( "docs.batch" , &json!( { "changes": vec![ one; 450 ] } ) ).unwrap();
	host.card( "a" , &json!( { "n": 0 } ) );
	let change = json!( { "collection": "cards" , "id": "a" , "fields": { "n": 1 } } );
	host.send( "docs.set" , &change ).unwrap();
	host.card( "b" , &json!( {} ) );
	host.send( "docs.delete" , &json!( { "collection": "cards" , "id": "b" } ) ).unwrap();
	let other = json!( { "collection": "boards" , "id": "z" , "data": { "n": 5 } } );
	host.send( "docs.create" , &other ).unwrap();
	let drop = super::links::open_box( &host , "a" );
	super::links::put_into( &host , drop );
	let ( cards , now ) = ( host.instance.collections.find( "cards" ).unwrap() , Timestamp::now() );
	let ( all , database ) = ( &host.instance.collections , &host.instance.database );
	all.remove( &cards , database , now ).unwrap();
	all.begin_purge( cards.id , database , None , |_| Ok( () ) ).unwrap();
	assert!( all.bring_back( cards.id , database ).unwrap().is_err() );
	host.docs().purge_collection( &host.instance , cards.id , now , None ).unwrap();
	actions::forget_rest( database ).unwrap();
	assert_eq!( Collections::removed( database ).unwrap() , [] );
	database
		.view( |tx| {
			for bucket in INSTANCE_BUCKETS {
				let places = tx.places( bucket , &[] , None , usize::MAX )?;
				let is_of_it =
					|place: &Vec<u8>| place.windows( 16 ).any( |one| one == cards.id.as_bytes() );
				let is_left = bucket != GONE_EARLY && places.iter().any( is_of_it );
				assert!( !is_left , "{}" , bucket.name() );
				let is_of_box = [ BOXES , BOX_ENTRIES , BOX_TIMES ].contains( &bucket );
				assert!( !is_of_box || places.is_empty() , "{}" , bucket.name() );
			}
			Ok( () )
		})
		.unwrap();
	let z = host.send( "docs.get" , &json!( { "collection": "boards" , "id": "z" } ) ).unwrap();
	assert_eq!( z[ "data" ] , json!( { "n": 5 } ) );
}
