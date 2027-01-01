//! What an import brings of API keys and of the history is right in itself, whatever the file says.

use std::cell::RefCell;
use std::collections::{ BTreeMap , BTreeSet , HashMap };
use std::sync::mpsc;

use super::by_key::{ SCRIPT , crew };
use super::lists::Crew;
use super::sealed::A;
use super::*;
use crate::actions::{ self , BUCKETS , LARGEST };
use crate::carry::went::Ways;
use crate::docs::check::{ Found , check_all };
use crate::docs::{ Taking , doc_place , take_actions };
use crate::people::Instance;
use crate::store::{
	ACTION_NUMBERS , ACTIONS , ACTIONS_BY , DOC_IDS , DOC_META , RIGHTS , RIGHTS_LISTS , Tx , WriteTx ,
};

type Kept = ( Value , Value );

fn read( tx: &Tx ) -> anyhow::Result<Kept> {
	let right = tx.get( RIGHTS , SCRIPT.as_bytes() )?.unwrap();
	Ok( ( right , tx.get( RIGHTS_LISTS , ONE.as_bytes() )?.unwrap() ) )
}

/// A copy of the instance, as the file of an export has it.
fn export( crew: &Crew ) -> ( TempDir , Instance ) {
	let here = &crew.host().instance;
	let folder = TempDir::new().unwrap();
	let keys = HostKeys::new( Key::from_hex( &"07".repeat( 32 ) ).unwrap() );
	let there = Instance::at( folder.path() , ( here.id , "x" ) , &keys ).unwrap();
	let copy = |tx: &Tx| tx.write_anew( &there.database , |_ , _| true , |_| Ok( () ) );
	here.database.view( copy ).unwrap();
	( folder , there )
}

fn check( crew: &Crew , instance: &Instance ) -> Found {
	let signers = [ ONE , OTHER ].map( |one| ( ( one , 2 ) , crew.keys[ &one ].public() ) );
	instance
		.database
		.view( |tx| check_all( tx , instance , &HashMap::from( signers ) , &Ways::default() ) )
		.unwrap()
}

fn known() -> BTreeSet<( Uuid , u64 )> {
	BTreeSet::from( [ ( ONE , 2 ) , ( OTHER , 2 ) ] )
}

/// A key made the doc A after it got more. Here is what there was before that, and a file with all of
/// it.
fn older() -> ( Crew , TempDir , Instance ) {
	let ( crew , _ ) = crew();
	let here = &crew.host().instance;
	let cards = here.collections.find( "cards" ).unwrap();
	let reports = here.collections.find( "reports" ).unwrap().id.to_string();
	crew.grant( &json!( { crew.cards_id(): "change" } ) ).unwrap();
	crew.give_script();
	let old = here.database.view( read ).unwrap();
	crew.grant( &json!( { crew.cards_id(): "change" , reports: "change" } ) ).unwrap();
	crew.give_script();
	crew.set_as( "key one" , "a" , 5 ).unwrap();
	let ( folder , there ) = export( &crew );
	let going_back = here.database.update( |tx| {
		tx.replace( RIGHTS , SCRIPT.as_bytes() , &old.0 )?;
		tx.replace( RIGHTS_LISTS , ONE.as_bytes() , &old.1 )?;
		tx.delete( DOC_META , &doc_place( cards.id , A ) )?;
		for ( at , doc ) in tx.all::<Uuid>( DOC_IDS )? {
			if doc == A {
				tx.delete( DOC_IDS , &at )?;
			}
		}
		Ok( () )
	});
	going_back.unwrap();
	( crew , folder , there )
}

fn import( crew: &Crew , there: &Instance ) -> u64 {
	let here = &crew.host().instance;
	let cards = here.collections.find( "cards" ).unwrap();
	let taking = Taking {
		import: Uuid( [ 9; 16 ] ) ,
		from: there ,
		to: here ,
		collection: cards.id ,
		here: Some( cards.id ) ,
		is_same: true ,
		accounts: BTreeSet::from( [ ONE , OTHER ] ) ,
		keys: known() ,
		own: Some( ONE ) ,
		into: None ,
		lists: RefCell::default() ,
	};
	let space = Space::new( crew.host().folder.path() , GB , Arc::new( ProcessRunner::default() ) );
	let settings = Settings {
		data_dir: crew.host().folder.path().to_owned() ,
		space ,
		limits: LIMITS ,
		time: LONGEST ,
	};
	let docs = Docs::new( settings , Arc::clone( &crew.host().people ) );
	docs.take_in( &taking , &cards , |_| Ok( () ) ).unwrap()
}

/// Forgets the history here and takes that of the file.
fn take_history( crew: &Crew , there: &Instance ) {
	let here = &crew.host().instance;
	let forget = here
		.database
		.update( |tx| BUCKETS.iter().try_for_each( |bucket| tx.delete_all( *bucket , &[] ) ) );
	forget.unwrap();
	take_actions( there , here , &known() ).unwrap();
}

/// Otherwise the account could allow no key any more.
#[ test ]
fn a_newer_list_of_rights_comes_with_its_rights() {
	let ( crew , _folder , there ) = older();
	let here = &crew.host().instance;
	let reads = |id| code( crew.card( "key one" , "docs.get" , id , &json!( {} ) ) );
	assert_eq!( reads( "b" ) , "" );
	assert_eq!( import( &crew , &there ) , 1 );
	assert_eq!( here.database.view( read ).unwrap() , there.database.view( read ).unwrap() );
	assert_eq!( check( &crew , here ).wrong , Vec::<String>::new() );
	assert_eq!( ( reads( "a" ) , reads( "b" ) ) , ( String::new() , String::new() ) );
}

#[ test ]
fn a_list_without_one_of_its_rights_stays_out() {
	let ( crew , _folder , there ) = older();
	let here = &crew.host().instance;
	let before = here.database.view( read ).unwrap();
	// The file has the older text of the right with the newer list.
	there.database.update( |tx| tx.replace( RIGHTS , SCRIPT.as_bytes() , &before.0 ) ).unwrap();
	let wrong = check( &crew , &there ).wrong;
	assert!( wrong.iter().any( |one| one.contains( "another text of a right" ) ) , "{wrong:?}" );
	import( &crew , &there );
	assert_eq!( here.database.view( read ).unwrap() , before );
}

#[ test ]
fn a_doc_by_a_right_that_an_unknown_key_signed_stays_out() {
	let ( crew , _folder , there ) = older();
	let forge = there.database.update( |tx| {
		let ( mut right , _ ) = read( tx )?;
		right[ "key_number" ] = json!( 99 );
		tx.put( RIGHTS , SCRIPT.as_bytes() , &right )
	});
	forge.unwrap();
	assert_eq!( import( &crew , &there ) , 0 );
}

#[ test ]
fn numbers_of_actions_are_worked_out_again() {
	let ( crew , _ ) = crew();
	let here = &crew.host().instance;
	crew.seal( ONE , "a" , A , 2 , None );
	let ( _folder , there ) = export( &crew );
	let all = |instance: &Instance| instance.database.view( |tx| tx.all::<Value>( ACTIONS ) ).unwrap();
	let right = all( &there );
	assert!( !right.is_empty() );
	let forge = there.database.update( |tx| {
		for kind in [ "action" , "part" ] {
			tx.replace( ACTION_NUMBERS , kind.as_bytes() , &u64::MAX )?;
		}
		for ( id , mut one ) in tx.all::<Value>( ACTIONS )? {
			for field in [ "size" , "parts" , "steps" ] {
				one[ field ] = json!( u64::MAX );
			}
			tx.put( ACTIONS , &id , &one )?;
		}
		Ok( () )
	});
	forge.unwrap();
	take_history( &crew , &there );
	assert_eq!( all( here ) , right );
	for kind in [ "action" , "part" ] {
		let last = here.database.view( |tx| tx.get::<u64>( ACTION_NUMBERS , kind.as_bytes() ) );
		assert!( ( 1..1000 ).contains( &last.unwrap().unwrap() ) );
	}
	crew.seal( ONE , "a" , A , 3 , None );

	let forge = there.database.update( |tx| {
		for ( id , mut one ) in tx.all::<Value>( ACTIONS )? {
			one[ "number" ] = json!( LARGEST + 1 );
			tx.put( ACTIONS , &id , &one )?;
		}
		Ok( () )
	});
	forge.unwrap();
	let wrong = check( &crew , &there ).wrong;
	assert!( wrong.iter().any( |one| one.contains( "too large" ) ) , "{wrong:?}" );
}

/// It runs in a thread of its own, because it would never end.
#[ test ]
fn an_action_that_goes_on_in_itself_stops_no_save() {
	let ( said , heard ) = mpsc::channel();
	std::thread::spawn( move || {
		let ( crew , _ ) = crew();
		let save = |id: &str| {
			let input = json!( { "collection": "boards" , "id": id , "data": { "n": 1 } } );
			let action = Uuid( [ 77; 16 ] ).to_string();
			let body = json!( { "verb": "docs.create" , "action_id": action , "input": input } );
			let bearer = Some( "page one".to_owned() );
			let sent = Sent { body: body.to_string().into_bytes() , bearer , ..Sent::default() };
			crew.host().dispatcher.answer( sent ).outcome.is_ok()
		};
		assert!( save( "x1" ) );
		let ( _folder , there ) = export( &crew );
		let forge = there.database.update( |tx| {
			for ( id , mut one ) in tx.all::<Value>( ACTIONS )? {
				one[ "goes_on_in" ] = json!( Uuid::from_slice( &id )?.to_string() );
				tx.put( ACTIONS , &id , &one )?;
			}
			Ok( () )
		});
		forge.unwrap();
		take_history( &crew , &there );
		said.send( save( "x2" ) ).unwrap();
	});
	assert!( heard.recv_timeout( Duration::from_secs( 60 ) ).unwrap() );
}

/// The docs here can be newer than what the file says was done with them.
#[ test ]
fn history_comes_only_where_nothing_was_ever_done() {
	let ( crew , _ ) = crew();
	let ( _folder , there ) = export( &crew );
	let database = &crew.host().instance.database;
	let forget = |tx: &WriteTx| {
		let known = BUCKETS.iter().filter( |bucket| **bucket != ACTION_NUMBERS );
		known.into_iter().try_for_each( |bucket| tx.delete_all( *bucket , &[] ) )
	};
	database.update( forget ).unwrap();
	let numbers = || database.view( |tx| tx.all::<u64>( ACTION_NUMBERS ) ).unwrap();
	let before = numbers();
	take_actions( &there , &crew.host().instance , &known() ).unwrap();
	assert!( database.view( |tx| tx.all::<Value>( ACTIONS ) ).unwrap().is_empty() );
	assert_eq!( numbers() , before );
	assert!( !before.is_empty() );
}

/// Undo would stop at one that is not there.
#[ test ]
fn what_the_file_says_of_missing_actions_is_left_out() {
	let ( crew , _ ) = crew();
	let ( _folder , there ) = export( &crew );
	let forge = there.database.update( |tx| {
		let ( mut place , _ ) = tx.all::<Uuid>( ACTIONS_BY )?.remove( 0 );
		*place.last_mut().unwrap() = 200;
		tx.put( ACTIONS_BY , &place , &Uuid( [ 9; 16 ] ) )?;
		let lost = [ &b"lost"[ .. ] , &[ 7; 16 ] ].concat();
		tx.put( ACTION_NUMBERS , &lost , &LARGEST )?;
		// These say that a part of the history goes, the first ones of nothing.
		tx.put( ACTION_NUMBERS , b"gone1" , &1_u64 )?;
		tx.put( ACTION_NUMBERS , b"go" , &1_u64 )?;
		tx.put( ACTION_NUMBERS , &[ &b"gone"[ .. ] , &[ 7; 20 ] ].concat() , &1_u64 )?;
		tx.put( ACTION_NUMBERS , &[ &b"gone"[ .. ] , &[ 7; 16 ] ].concat() , &u64::MAX )
	});
	forge.unwrap();
	take_history( &crew , &there );
	let database = &crew.host().instance.database;
	let ( by , all ) =
		database.view( |tx| Ok( ( tx.all::<Uuid>( ACTIONS_BY )? , tx.all::<Value>( ACTIONS )? ) ) ).unwrap();
	assert_eq!( by.len() , all.len() );
	assert!( by.iter().all( |( _ , id )| *id != Uuid( [ 9; 16 ] ) ) );
	let numbers = database.view( |tx| tx.all::<u64>( ACTION_NUMBERS ) ).unwrap();
	assert!( numbers.iter().all( |( _ , number )| *number < LARGEST ) );
	assert_eq!( numbers.iter().filter( |( place , _ )| place.starts_with( b"go" ) ).count() , 1 );
	actions::sweep( database , &BTreeMap::new() ).unwrap();
}
