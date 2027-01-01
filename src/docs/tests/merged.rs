//! Accounts that were merged. One stands for the other, and no list and no doc names it.

use super::lists::{ Crew , Draft , L , M , manager , member , name_of };
use super::sealed::{ A , B };
use super::*;
use crate::lists::{ self , Sight };
use crate::store::{ LIST_NUMBERS , STANDS , WriteTx };

const C: Uuid = Uuid( [ 12; 16 ] );
const D: Uuid = Uuid( [ 13; 16 ] );
const ALL: [ ( Uuid , u64 ); 3 ] = [ ( ONE , 2 ) , ( OTHER , 2 ) , ( THREE , 2 ) ];

/// Has `THREE` stand for `OTHER`, or ends that.
fn stand( crew: &Crew , more: &Value ) {
	crew.host()
		.instance
		.database
		.update( |tx| {
			let at = tx.get::<u64>( LIST_NUMBERS , b"joined" )?.unwrap_or( 0 ) + 1;
			tx.put( LIST_NUMBERS , b"joined" , &at )?;
			let mut one = json!( { "into": THREE , "at": at } );
			one.as_object_mut().unwrap().extend( more.as_object().unwrap().clone() );
			let place = [ OTHER.as_bytes() , THREE.as_bytes() ].concat();
			tx.replace( STANDS , &place , &one )
		})
		.unwrap();
}

/// A doc of `OTHER` alone, one on a list where both are, and one on a list that `OTHER` manages.
fn before() -> ( Crew , Draft , Draft ) {
	let crew = Crew::new();
	let members = json!( [ manager( ONE ) , member( OTHER , "change" ) , member( THREE , "read" ) ] );
	let both = Draft::first( L , "list" , members );
	crew.save( ONE , &both , &ALL ).unwrap();
	let theirs = Draft::first( M , "list" , json!( [ manager( OTHER ) , member( ONE , "read" ) ] ) );
	crew.save( OTHER , &theirs , &ALL[ ..2 ] ).unwrap();
	crew.put( OTHER , "own" , A , 1 , None ).unwrap();
	crew.put( ONE , "both" , B , 1 , Some( &both ) ).unwrap();
	crew.put( OTHER , "theirs" , C , 1 , Some( &theirs ) ).unwrap();
	crew.put( THREE , "mine" , D , 1 , None ).unwrap();
	( crew , both , theirs )
}

fn get( crew: &Crew , by: Uuid , id: &str ) -> Value {
	crew.host()
		.send_as( name_of( by ) , "docs.get" , &json!( { "collection": "cards" , "id": id } ) )
		.unwrap()
}

#[ test ]
fn one_account_has_what_another_one_had() {
	let ( crew , both , theirs ) = before();
	let sees = || [ "own" , "both" , "theirs" , "mine" ].map( |id| crew.sees( THREE , id ) );
	assert_eq!( sees() , [ false , true , false , true ] );
	let ( .. , at ) = crew.news( THREE , "" );
	assert_eq!( crew.news( THREE , &at ).0 , [ ""; 0 ] );

	stand( &crew , &json!( {} ) );
	assert_eq!( sees() , [ true; 4 ] );
	// A tab that was open gets all of it, and then nothing more.
	let ( mut items , _ , at ) = crew.news( THREE , &at );
	items.sort();
	assert_eq!( items , [ "both1" , "mine1" , "own1" , "theirs1" ] );
	assert_eq!( crew.news( THREE , &at ).0 , [ ""; 0 ] );
	// It is shown as their own, with who signed it.
	let own = get( &crew , THREE , "own" );
	assert_eq!(
		( &own[ "owner" ] , &own[ "by" ] ) ,
		( &json!( THREE.to_string() ) , &json!( OTHER.to_string() ) )
	);
	// The secrets that were sealed for the other one come too.
	assert_eq!( crew.read( THREE , M )[ "keys" ][ 0 ][ "member" ] , json!( OTHER.to_string() ) );

	// The lesser of two rights counts, and what only the other one had is theirs as it was.
	assert_eq!( code( crew.put( THREE , "both" , B , 2 , Some( &both ) ) ) , "read_only" );
	crew.put( THREE , "theirs" , C , 2 , Some( &theirs ) ).unwrap();
	crew.put( THREE , "own" , A , 2 , None ).unwrap();
	assert_eq!( get( &crew , THREE , "own" )[ "side" ] , json!( OTHER.to_string() ) );
	// Nobody else hears of any of it, and nobody else gets more.
	assert_eq!( get( &crew , ONE , "theirs" )[ "by" ] , json!( THREE.to_string() ) );
	assert!( !crew.sees( ONE , "own" ) );

	// The one that stays changes a list that the other one managed.
	let next = theirs.next( json!( [ manager( OTHER ) , member( ONE , "change" ) ] ) , false );
	assert_eq!( code( crew.save( ONE , &next , &[] ) ) , "not_allowed" );
	crew.save( THREE , &next , &[] ).unwrap();
	assert_eq!(
		code( crew.save( THREE , &both.next( json!( [ manager( ONE ) ] ) , false ) , &[] ) ) ,
		"not_allowed"
	);
}

#[ test ]
fn the_greater_right_if_it_was_picked() {
	let ( crew , both , _ ) = before();
	stand( &crew , &json!( { "takes_more": true } ) );
	crew.put( THREE , "both" , B , 2 , Some( &both ) ).unwrap();
}

#[ test ]
fn whoever_managed_a_list_alone_goes_on() {
	let crew = Crew::new();
	let first = Draft::first( L , "list" , json!( [ manager( OTHER ) , member( THREE , "read" ) ] ) );
	crew.save( OTHER , &first , &ALL[ 1.. ] ).unwrap();
	crew.put( OTHER , "a" , A , 1 , Some( &first ) ).unwrap();
	stand( &crew , &json!( {} ) );
	crew.put( THREE , "a" , A , 2 , Some( &first ) ).unwrap();
	crew.save( THREE , &first.next( json!( [ manager( OTHER ) ] ) , true ) , &[ ( OTHER , 2 ) ] ).unwrap();
	assert!( crew.sees( THREE , "a" ) );
}

#[ test ]
fn nothing_is_left_once_it_is_taken_apart() {
	let ( crew , both , theirs ) = before();
	stand( &crew , &json!( {} ) );
	let ( .. , at ) = crew.news( THREE , "" );
	stand( &crew , &json!( { "is_over": true } ) );
	let sees = || [ "own" , "both" , "theirs" , "mine" ].map( |id| crew.sees( THREE , id ) );
	assert_eq!( sees() , [ false , true , false , true ] );
	// The tab begins anew, and what is not among it is gone there.
	let ( mut items , _ , at ) = crew.news( THREE , &at );
	items.sort();
	assert_eq!( items , [ "both1" , "mine1" ] );
	assert_eq!( crew.news( THREE , &at ).0 , [ ""; 0 ] );
	assert_eq!( code( crew.put( THREE , "theirs" , C , 2 , Some( &theirs ) ) ) , "not_found" );
	assert_eq!( code( crew.put( THREE , "both" , B , 2 , Some( &both ) ) ) , "read_only" );
	assert_eq!( crew.read( THREE , M ) , Value::Null );
	// The other one has all of it as before.
	let theirs = [ "own" , "both" , "theirs" , "mine" ].map( |id| crew.sees( OTHER , id ) );
	assert_eq!( theirs , [ true , true , true , false ] );
}

#[ test ]
fn what_is_stored_counts_for_the_one_that_stays() {
	let ( crew , .. ) = before();
	let size = |account| {
		let found = crew.host().instance.database.view( |tx| size_of_docs( tx , account ) );
		found.unwrap().0
	};
	let ( mine , theirs ) = ( size( THREE ) , size( OTHER ) );
	stand( &crew , &json!( {} ) );
	assert_eq!( size( THREE ) , mine + theirs );
	let is_own =
		|by| crew.host().instance.database.view( |tx| Sight::new( tx , by ).is_own( OTHER ) ).unwrap();
	assert_eq!( [ ONE , THREE ].map( is_own ) , [ false , true ] );
}

#[ test ]
fn what_came_with_an_account_goes_back_with_it() {
	let ( crew , .. ) = before();
	let change = |work: &dyn Fn( &WriteTx ) -> anyhow::Result<()>| {
		crew.host().instance.database.update( work ).unwrap();
	};
	// OTHER becomes ONE, and then ONE becomes THREE.
	change( &|tx| lists::stand_for( tx , OTHER , ONE , false ) );
	assert!( crew.sees( ONE , "own" ) );
	change( &|tx| lists::stand_for( tx , ONE , THREE , false ) );
	assert_eq!( [ "own" , "theirs" ].map( |id| crew.sees( THREE , id ) ) , [ true; 2 ] );
	// Doing it again changes nothing.
	let ( .. , at ) = crew.news( THREE , "" );
	change( &|tx| lists::stand_for( tx , ONE , THREE , false ) );
	assert_eq!( crew.news( THREE , &at ).0 , [ ""; 0 ] );

	change( &|tx| lists::stand_apart( tx , ONE , THREE ) );
	assert_eq!( [ "own" , "mine" ].map( |id| crew.sees( THREE , id ) ) , [ false , true ] );
	assert!( crew.sees( ONE , "own" ) );
	change( &|tx| lists::stand_apart( tx , OTHER , ONE ) );
	assert!( !crew.sees( ONE , "own" ) );
	assert!( crew.sees( OTHER , "own" ) );
}
