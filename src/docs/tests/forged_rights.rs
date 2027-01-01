//! A list of rights in an import that its account did not sign.

use std::cell::RefCell;
use std::collections::{ BTreeSet , HashMap };

use super::by_key::crew;
use super::sealed::A;
use super::*;
use crate::carry::went::Ways;
use crate::docs::Taking;
use crate::docs::check::check_all;
use crate::store::{ DOC_IDS , DOC_META , RIGHTS_LISTS };

#[ test ]
fn a_list_of_rights_needs_its_account() {
	let ( crew , _ ) = crew();
	let here = &crew.host().instance;
	let cards = here.collections.find( "cards" ).unwrap();
	crew.grant( &json!( { crew.cards_id(): "change" } ) ).unwrap();
	crew.give_script();
	crew.set_as( "key one" , "a" , 5 ).unwrap();
	let folder = TempDir::new().unwrap();
	let keys = HostKeys::new( Key::from_hex( &"07".repeat( 32 ) ).unwrap() );
	let there = Instance::at( folder.path() , ( here.id , "x" ) , &keys ).unwrap();
	let copy = |tx: &crate::store::Tx| tx.write_anew( &there.database , |_ , _| true , |_| Ok( () ) );
	here.database.view( copy ).unwrap();
	let signers = HashMap::from( [ ONE , OTHER ].map( |one| ( ( one , 2 ) , crew.keys[ &one ].public() ) ) );
	let wrong =
		|| there.database.view( |tx| check_all( tx , &there , &signers , &Ways::default() ) ).unwrap();
	assert_eq!( ( wrong().wrong , wrong().unknown ) , ( Vec::new() , 0 ) );

	let list = json!( { "account": ONE.to_string() , "number": ( 1_u64 << 53 ) - 1 , "previous": "x" , "rights": {} } );
	let forge = |number: u64| {
		let kept =
			json!( { "text": list.to_string() , "signature": "AAAA" , "key_number": number } );
		there.database.update( |tx| tx.replace( RIGHTS_LISTS , ONE.as_bytes() , &kept ) ).unwrap();
	};
	forge( 2 );
	assert_eq!( wrong().wrong.len() , 1 );
	// Nobody can check one by a key that is not known, and it does not count.
	forge( 99 );
	assert_eq!( ( wrong().wrong , wrong().unknown ) , ( Vec::new() , 1 ) );
	let place = crate::docs::doc_place( cards.id , A );
	here.database
		.update( |tx| {
			tx.delete( DOC_META , &place )?;
			for ( at , doc ) in tx.all::<Uuid>( DOC_IDS )? {
				if doc == A {
					tx.delete( DOC_IDS , &at )?;
				}
			}
			Ok( () )
		})
		.unwrap();
	let before = crew.rights()[ "list" ][ "text" ].clone();
	let taking = Taking {
		import: Uuid( [ 9; 16 ] ) ,
		from: &there ,
		to: here ,
		collection: cards.id ,
		here: Some( cards.id ) ,
		is_same: true ,
		accounts: BTreeSet::from( [ ONE , OTHER ] ) ,
		keys: BTreeSet::from( [ ( ONE , 2 ) , ( OTHER , 2 ) ] ) ,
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
	assert_eq!( docs.take_in( &taking , &cards , |_| Ok( () ) ).unwrap() , 1 );
	assert_eq!( crew.rights()[ "list" ][ "text" ] , before );
	crew.grant( &json!( { crew.cards_id(): "change" } ) ).unwrap();
}
