//! What an admin is told about a doc that somebody cannot open, next to what a real request gets.

use super::lists::{ Crew , Draft , G , L , manager , member };
use super::sealed::{ A , B };
use super::*;
use crate::docs::what_keeps;
use crate::docs::why::Kept;

#[ test ]
fn each_reason_is_what_a_request_finds() {
	let crew = Crew::new();
	let instance = &crew.host().instance;
	let cards = instance.collections.find( "cards" ).unwrap();
	let kept = |who: Uuid , id: &str| {
		let ( owner , kept ) = what_keeps( instance , &cards , id , who ).unwrap().unwrap();
		assert_eq!( owner , ONE );
		assert_eq!( crew.sees( who , id ) , kept.is_none() , "{id}: {kept:?}" );
		kept
	};
	assert!( what_keeps( instance , &cards , "nothing" , ONE ).unwrap().is_none() );

	crew.put( ONE , "own" , B , 1 , None ).unwrap();
	assert_eq!( kept( ONE , "own" ) , None );
	assert_eq!( kept( OTHER , "own" ) , Some( Kept::NotShared ) );

	// One has it, the time of another is over, a third is not on it, and the last has no keys.
	let past = json!( { "account": THREE.to_string() , "can": "read" , "until": "2020-01-01T00:00:00Z" } );
	let on = json!( [ manager( ONE ) , member( OTHER , "read" ) , past , member( FOUR , "read" ) ] );
	let list = Draft::first( L , "list" , on );
	crew.save( ONE , &list , &[ ( ONE , 2 ) , ( OTHER , 2 ) ] ).unwrap();
	crew.put( ONE , "a" , A , 1 , Some( &list ) ).unwrap();
	assert_eq!( kept( OTHER , "a" ) , None );
	assert_eq!( kept( THREE , "a" ) , Some( Kept::ShareEnded ) );
	assert_eq!( kept( FOUR , "a" ) , Some( Kept::NoKey ) );
	let fewer = list.next( json!( [ manager( ONE ) , member( FOUR , "read" ) ] ) , false );
	crew.save( ONE , &fewer , &[] ).unwrap();
	assert_eq!( kept( OTHER , "a" ) , Some( Kept::NotShared ) );

	// The same through a group.
	let group = Draft::first( G , "group" , json!( [ manager( ONE ) , member( FOUR , "read" ) ] ) );
	crew.save( ONE , &group , &[ ( ONE , 2 ) ] ).unwrap();
	let through = fewer
		.next( json!( [ manager( ONE ) , { "group": G.to_string() , "can": "read" } ] ) , false );
	crew.save( ONE , &through , &[ ( G , 1 ) ] ).unwrap();
	assert_eq!( kept( FOUR , "a" ) , Some( Kept::NoKey ) );
	assert_eq!( kept( THREE , "a" ) , Some( Kept::NotShared ) );
}
