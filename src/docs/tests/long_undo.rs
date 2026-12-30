//! How long an undo holds up everybody else.

use std::process::Command;
use std::sync::atomic::{ AtomicBool , Ordering };
use std::sync::{ Mutex , MutexGuard , PoisonError };
use std::time::{ Duration , Instant };

use serde_json::json;

use super::undo::send_in;
use super::{ GB , Host , dispatcher };
use crate::docs::Limits;
use crate::encryption::Uuid;
use crate::wire::Failure;

/// These need so much of the memory for answers that only one of them runs at a time.
fn alone() -> MutexGuard<'static , ()> {
	static ONE: Mutex<()> = Mutex::new( () );
	ONE.lock().unwrap_or_else( PoisonError::into_inner )
}

/// One that takes large docs.
fn large_host() -> Host {
	let mut host = Host::new();
	let limits = Limits { doc: 1_000_000 , call: 5_000_000 , batch: 4 , piece: 1000 };
	let ending = ( &host.given , &host.ending );
	host.dispatcher = dispatcher( &host.folder , &host.people , host.instance.id , ending , GB , limits );
	host
}

/// Gives how long an undo of `times` adds of `count` items took.
fn undo_of( count: usize , times: usize ) -> Duration {
	let host = large_host();
	host.card( "a" , &json!( { "l": [ 1 ] } ) );
	let more = json!( { "action_id": Uuid::random().to_string() , "view": "/" } );
	let on = |items: Vec<u8>| json!( { "collection": "cards" , "id": "a" , "field": "l" , "items": items } );
	for at in 0..times {
		if at > 0 {
			send_in( &host , "docs.remove_from_list" , &on( vec![ 0 ] ) , &more ).unwrap();
		}
		send_in( &host , "docs.add_to_list" , &on( vec![ 0; count ] ) , &more ).unwrap();
	}
	// Something else of the same account, which has its own row of actions, adds one item.
	host.send_as( "key one" , "docs.add_to_list" , &on( vec![ 5 ] ) ).unwrap();
	// Other tests use the same memory. Whoever finds none left asks again.
	let mut start = Instant::now();
	loop {
		match host.send( "actions.undo" , &json!( {} ) ) {
			Err( error ) if error.code == "too_many_requests" => {
				std::thread::sleep( Duration::from_millis( 100 ) );
				start = Instant::now();
			}
			done => {
				done.unwrap();
				return start.elapsed();
			}
		}
	}
}

#[ test ]
fn an_undo_of_many_items_is_quick() {
	let _alone = alone();
	// If each item were looked for in the whole list, nine times as many would take 81 times as long.
	let [ short , long ] = [ 5_000 , 45_000 ].map( |count| undo_of( count , 4 ) );
	assert!( long < short * 40 , "{long:?} after {short:?}" );
}

/// Nobody has to wait for an undo that goes through a large doc thousands of times.
#[ test ]
fn too_many_changes_of_one_doc_are_not_undone() {
	let _alone = alone();
	let host = large_host();
	host.card( "a" , &json!( { "text": "x".repeat( 200_000 ) , "n": 0 } ) );
	let more = json!( { "action_id": Uuid::random().to_string() , "view": "/" } );
	for at in 0..2_600 {
		let set = json!( { "collection": "cards" , "id": "a" , "fields": { "n": at } } );
		send_in( &host , "docs.set" , &set , &more ).unwrap();
	}
	let error = host.send( "actions.undo" , &json!( {} ) ).unwrap_err();
	assert_eq!( error.to_string() , Failure::cannot_undo().to_string() );
}

/// A list of many small items takes far longer than a text of the same size.
#[ test ]
fn too_many_changes_of_a_long_list_are_not_undone() {
	let _alone = alone();
	for ( times , is_undone ) in [ ( 50 , true ) , ( 200 , false ) ] {
		let host = large_host();
		host.card( "a" , &json!( { "l": vec![ 0; 90_000 ] } ) );
		let more = json!( { "action_id": Uuid::random().to_string() , "view": "/" } );
		let add = json!( { "collection": "cards" , "id": "a" , "field": "l" , "items": [ 1 ] } );
		for _ in 0..times {
			send_in( &host , "docs.add_to_list" , &add , &more ).unwrap();
		}
		host.send_as( "key one" , "docs.add_to_list" , &add ).unwrap();
		assert_eq!( host.send( "actions.undo" , &json!( {} ) ).is_ok() , is_undone , "{times}" );
	}
}

/// Whoever looks at an earlier moment goes through the changes as an undo does.
#[ test ]
fn a_look_at_the_past_has_the_same_limit() {
	let _alone = alone();
	for ( times , is_shown ) in [ ( 50 , true ) , ( 200 , false ) ] {
		let host = large_host();
		host.card( "a" , &json!( { "l": vec![ 0; 90_000 ] } ) );
		let first = Uuid::random().to_string();
		let add = json!( { "collection": "cards" , "id": "a" , "field": "l" , "items": [ 1 ] } );
		let of = |id: &str| json!( { "action_id": id , "view": "/" } );
		send_in( &host , "docs.add_to_list" , &add , &of( &first ) ).unwrap();
		let more = Uuid::random().to_string();
		for _ in 0..times {
			send_in( &host , "docs.add_to_list" , &add , &of( &more ) ).unwrap();
		}
		let get = json!( { "collection": "cards" , "id": "a" , "at": first } );
		let looks = [
			( "docs.get" , get , Failure::not_kept() ) ,
			( "docs.list" , json!( { "collection": "cards" , "at": first } ) , Failure::not_kept() ) ,
			( "actions.look_back" , json!( { "action": first } ) , Failure::cannot_undo() ) ,
			( "actions.go_back" , json!( { "action": first } ) , Failure::cannot_undo() ) ,
		];
		for ( verb , input , refusal ) in looks {
			let start = Instant::now();
			let answer = host.send( verb , &input );
			assert!( start.elapsed() < Duration::from_secs( 30 ) , "{verb} {:?}" , start.elapsed() );
			match answer {
				Ok( _ ) => assert!( is_shown , "{verb} {times}" ) ,
				Err( error ) => {
					assert!( !is_shown , "{verb} {times} {error}" );
					assert_eq!( error.to_string() , refusal.to_string() , "{verb}" );
				}
			}
		}
	}
}

/// What this process has in memory, in MB.
fn memory() -> u64 {
	let me = std::process::id().to_string();
	let said = Command::new( "/bin/ps" ).args( [ "-o" , "rss=" , "-p" , &me ] ).output().unwrap();
	String::from_utf8( said.stdout ).unwrap().trim().parse::<u64>().unwrap() / 1000
}

/// The most memory that is used while something runs, above what there was before.
fn most_during( work: impl FnOnce() ) -> u64 {
	let ( before , is_over ) = ( memory() , AtomicBool::new( false ) );
	std::thread::scope( |scope| {
		let sampler = scope.spawn( || {
			let mut most = 0;
			while !is_over.load( Ordering::Relaxed ) {
				most = most.max( memory() );
				std::thread::sleep( Duration::from_millis( 5 ) );
			}
			most
		});
		work();
		is_over.store( true , Ordering::Relaxed );
		sampler.join().unwrap().saturating_sub( before )
	})
}

/// The notes of many changes are never in memory together. It has to run alone, because it looks at
/// the memory of the whole process.
#[ test ]
#[ ignore = "it needs the whole process: scripts/test.sh runs it alone" ]
fn many_large_notes_take_little_memory() {
	let host = large_host();
	host.card( "a" , &json!( { "text": "x".repeat( 900_000 ) , "n": 0 } ) );
	let ( first , more ) = ( Uuid::random().to_string() , Uuid::random().to_string() );
	let of = |id: &str| json!( { "action_id": id , "view": "/" } );
	let set = |at: u8| {
		let text = char::from( b'a' + at % 26 ).to_string().repeat( 900_000 );
		json!( { "collection": "cards" , "id": "a" , "fields": { "text": text } } )
	};
	send_in( &host , "docs.set" , &set( 25 ) , &of( &first ) ).unwrap();
	for at in 0..100 {
		send_in( &host , "docs.set" , &set( at ) , &of( &more ) ).unwrap();
	}
	let get = json!( { "collection": "cards" , "id": "a" , "at": first } );
	let looks = [
		( "actions.next" , json!( { "direction": "undo" } ) ) ,
		( "docs.get" , get ) ,
		( "actions.look_back" , json!( { "action": first } ) ) ,
		( "actions.undo" , json!( {} ) ) ,
	];
	for ( verb , input ) in looks {
		let most = most_during( || drop( host.send( verb , &input ) ) );
		assert!( most < 200 , "{verb} takes {most} MB" );
	}
}

/// One page can go on with the same action for ever. It is taken back in parts then.
#[ test ]
fn an_action_that_goes_on_and_on_becomes_several() {
	let _alone = alone();
	let mut host = Host::new();
	let limits = Limits { doc: 100_000 , call: 5_000_000 , batch: 500 , piece: 1000 };
	let ending = ( &host.given , &host.ending );
	host.dispatcher = dispatcher( &host.folder , &host.people , host.instance.id , ending , GB , limits );
	for at in 0..10 {
		host.card( &format!( "c{at}" ) , &json!( { "n": 0 } ) );
	}
	let more = json!( { "action_id": Uuid::random().to_string() , "view": "/" } );
	let save = |call: usize| {
		let change = |at: usize| {
			let input = json!( { "collection": "cards" , "id": format!( "c{}" , at % 10 ) , "fields": { "n": call } } );
			json!( { "verb": "docs.set" , "input": input } )
		};
		let changes: Vec<_> = ( 0..500 ).map( change ).collect();
		send_in( &host , "docs.batch" , &json!( { "changes": changes } ) , &more ).unwrap();
	};
	let read = || host.send( "docs.get" , &json!( { "collection": "cards" , "id": "c3" } ) ).unwrap();
	let is_now = |n: usize| {
		assert!( read().to_string().contains( &format!( r#""n":{n}"# ) ) , "{n}: {}" , read() )
	};
	// 10,000 changes fill one, 10,000 more the next, and the rest is in a third.
	( 1..=41 ).for_each( save );
	is_now( 41 );
	for left in [ 40 , 20 , 0 ] {
		host.send( "actions.undo" , &json!( {} ) ).unwrap();
		is_now( left );
	}
	for back in [ 20 , 40 , 41 ] {
		host.send( "actions.redo" , &json!( {} ) ).unwrap();
		is_now( back );
	}
}
