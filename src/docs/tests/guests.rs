//! Guests from a linked instance, and what each tick of the link lets them do.

use super::lists::{ Crew , Draft , G , L , manager , member };
use super::*;

const ALL: [ &str; 4 ] = [ "sees" , "shares" , "opens" , "counts" ];

fn get( id: &str ) -> Value {
	json!( { "collection": "boards" , "id": id } )
}

/// Whom somebody finds by their name.
fn finds( crew: &Crew , who: Uuid ) -> Vec<String> {
	let found = crew.on( who , "people.find" , &json!( { "text": "" } ) ).unwrap();
	let items = found[ "items" ].as_array().unwrap().iter();
	let people = items.filter( |one| one[ "kind" ] == "person" );
	people.map( |one| one[ "id" ].as_str().unwrap().to_owned() ).collect()
}

#[ test ]
fn every_tick_counts_at_once() {
	let crew = Crew::new();
	for who in [ OTHER , THREE ] {
		crew.host().people.limit_test_storage( who , 1_000_000 );
	}
	let people = &crew.host().people;
	let here = crew.host().instance.id;
	let home = people.add_test_instance().id;
	let link = people.link_test_instances( here , home , &ALL );
	people.make_test_guest( OTHER , home , link );

	for id in [ "one" , "group" , "all" ] {
		crew.board( ONE , id , &json!( {} ) ).unwrap();
	}
	let group = Draft::first( G , "group" , json!( [ manager( ONE ) , member( OTHER , "change" ) ] ) );
	crew.save_all( ONE , &group , &[] );
	let list = Draft::first( L , "list" , json!( [ manager( ONE ) , member( OTHER , "change" ) ] ) );
	crew.save_all( ONE , &list , &[] );
	let everyone = crate::lists::everyone_of( here );
	let all = json!( [ manager( ONE ) , member( OTHER , "change" ) ] );
	crew.save_all( ONE , &Draft::first( everyone , "group" , all ) , &[] );
	for ( id , list ) in [ ( "one" , L ) , ( "group" , G ) , ( "all" , everyone ) ] {
		let to = json!( { "collection": "boards" , "id": id , "list": list.to_string() } );
		crew.on( ONE , "docs.move" , &to ).unwrap();
	}
	let can = || [ "one" , "group" , "all" ].map( |id| crew.can( OTHER , id ) );
	assert_eq!( can() , [ "change"; 3 ] );
	assert!( finds( &crew , OTHER ).contains( &ONE.to_string() ) );
	assert!( finds( &crew , ONE ).contains( &OTHER.to_string() ) );

	// Not everyone any more, and nothing else changes.
	people.link_test_instances( here , home , &ALL[ ..3 ] );
	assert_eq!( can() , [ "change" , "change" , "" ] );
	people.link_test_instances( here , home , &ALL );
	assert_eq!( can() , [ "change"; 3 ] );

	// Nothing that is shared, whichever way it was. What they own stays theirs.
	crew.board( OTHER , "own" , &json!( {} ) ).unwrap();
	people.link_test_instances( here , home , &[ "sees" , "opens" ] );
	assert_eq!( can() , [ ""; 3 ] );
	assert_eq!( crew.can( OTHER , "own" ) , "change" );
	people.link_test_instances( here , home , &ALL );
	assert_eq!( can() , [ "change"; 3 ] );

	// They do not find each other, but a name on the same list is still there.
	people.link_test_instances( here , home , &[ "opens" ] );
	assert_eq!( finds( &crew , OTHER ) , [ OTHER.to_string() ] );
	assert!( !finds( &crew , ONE ).contains( &OTHER.to_string() ) );

	// At the end the place is paused, and linking again brings all of it back.
	people.link_test_instances( here , home , &[ "ended" ] );
	assert!( people.member_in( OTHER ).unwrap().is_over );
	// Nothing of theirs is thrown away for that.
	assert!( people.removed_from( &crew.host().instance ).unwrap().is_empty() );
	assert!( people.gone_from( &crew.host().instance ).unwrap().iter().any( |one| one.0 == OTHER ) );
	let sealed = [ L , G ].map( |list| {
		crew.host()
			.instance
			.database
			.view( |tx| crate::lists::test_has_key( tx , list , OTHER ) )
			.unwrap()
	});
	assert_eq!( sealed , [ true; 2 ] );
	people.link_test_instances( here , home , &ALL );
	assert!( !people.member_in( OTHER ).unwrap().is_over );
	assert_eq!( can() , [ "change"; 3 ] );
	assert!( crew.on( THREE , "docs.get" , &get( "one" ) ).is_err() );
}

#[ test ]
fn the_ends_of_a_chain_learn_nothing_of_each_other() {
	let crew = Crew::new();
	let people = &crew.host().people;
	let middle = crew.host().instance.id;
	let [ left , right ] = [ (); 2 ].map( |()| people.add_test_instance().id );
	let [ lea , rob ] = [ (); 2 ].map( |()| Uuid::random() );
	people.add_test_member( lea , left );
	people.add_test_member( rob , right );
	people.link_test_instances( left , middle , &ALL );
	people.link_test_instances( middle , right , &ALL );

	let guests = people.test_guests_in( middle );
	assert_eq!( guests.len() , 2 );
	let of = |home: Uuid| guests.iter().find( |one| one.1 == home ).unwrap().0;
	let ( leas , robs ) = ( of( lea ) , of( rob ) );
	assert!( people.hidden_from( leas ).unwrap().contains( &robs ) );
	assert!( people.hidden_from( robs ).unwrap().contains( &leas ) );
	assert!( !people.hidden_from( leas ).unwrap().contains( &OTHER ) );
	// A guest is never a guest further on.
	for end in [ left , right ] {
		let all = people.test_guests_in( end );
		assert!(
			all.iter().all( |one| one.1 != leas && one.1 != robs && one.1 != lea && one.1 != rob )
		);
		assert!( all.iter().any( |one| one.1 == OTHER ) );
	}
	// Doing it again makes nobody twice, and whoever is gone from home is out.
	people.settle_links().unwrap();
	assert_eq!( people.test_guests_in( middle ) , guests );
	people.remove_test_account( lea );
	// Also before the links are settled.
	assert!( !people.test_lets_open( leas ) );
	assert!( people.test_lets_open( robs ) );
	people.settle_links().unwrap();
	let after = people.test_guests_in( middle );
	assert_eq!( after.iter().filter( |one| one.2 ).map( |one| one.0 ).collect::<Vec<_>>() , [ robs ] );
}
