//! What another account signed elsewhere, before its docs were carried here.

use std::collections::HashMap;

use super::sealed::{ A , Shell };
use super::*;
use crate::carry::SignedIn;
use crate::carry::went::{ Firsts , Kind , Text , Ways , Went , place_of };
use crate::docs::check::check_all;
use crate::store::{ ACTION_NOTES , ACTIONS , COPIES , DOC_META , WENT , WriteTx };

/// Changes every record of a bucket.
fn change_all( tx: &WriteTx , bucket: crate::store::Bucket , change: impl Fn( &mut Value ) ) {
	for ( place , mut value ) in tx.all::<Value>( bucket ).unwrap() {
		change( &mut value );
		tx.put( bucket , &place , &value ).unwrap();
	}
}

/// What is wrong with old copies and notes, without the number of the record.
fn wrong( shell: &Shell , ways: &Ways ) -> Vec<String> {
	let signers = HashMap::from( [ ( ( ONE , 2 ) , shell.key.public() ) ] );
	let instance = &shell.host.instance;
	let found = instance.database.view( |tx| check_all( tx , instance , &signers , ways ) ).unwrap();
	let mut names: Vec<String> = found
		.wrong
		.iter()
		.map( |one| one.split( ' ' ).next().unwrap().to_owned() )
		.filter( |name| name != "doc_meta" )
		.collect();
	names.sort();
	names.dedup();
	names
}

#[ test ]
fn what_was_signed_elsewhere_is_checked_there() {
	let shell = Shell::new();
	let instance = &shell.host.instance;
	let old = instance.collections.find( "cards" ).unwrap();
	let text = "name: cards\nnew_docs: {encryption: end-to-end}\njoin_saves: 0s\n";
	instance.collections.change( &old , text , &instance.database ).unwrap().unwrap();
	for revision in 1..=3 {
		shell.put( "a" , A , revision , false ).unwrap();
	}
	assert_eq!( wrong( &shell , &Ways::default() ) , [ ""; 0 ] );

	// The doc has another account, collection names and ID now. Only its place says where it was.
	let signed_in = SignedIn {
		instance: instance.id ,
		collection: shell.cards ,
		account: ONE ,
		id: Some( "a".into() ) ,
	};
	let signed_in = serde_json::to_value( Some( Box::new( signed_in ) ) ).unwrap();
	let carry = |tx: &WriteTx| {
		change_all( tx , DOC_META , |meta| meta[ "owner" ] = json!( OTHER ) );
		change_all( tx , COPIES , |kept| {
			let meta = if kept.get( "meta" ).is_some() { &mut kept[ "meta" ] } else { kept };
			( meta[ "owner" ] , meta[ "id" ] , meta[ "signed_in" ] ) =
				( json!( OTHER ) , json!( A.to_string() ) , signed_in.clone() );
		});
		change_all( tx , ACTIONS , |action| action[ "account" ] = json!( OTHER ) );
		change_all( tx , ACTION_NOTES , |kept| {
			if let Some( note ) = kept.get_mut( "Sealed" ) {
				note[ "signed_in" ] = signed_in.clone();
			}
		});
	};
	instance
		.database
		.update( |tx| {
			carry( tx );
			Ok( () )
		})
		.unwrap();
	// Nothing says that the two accounts are the same, so the place counts for nothing.
	assert_eq!( wrong( &shell , &Ways::default() ) , [ "action_parts" , "copies" ] );

	let text = |kind , from , to| {
		let keys =
			( kind == Kind::Person ).then( || Firsts { from: String::new() , to: String::new() } );
		let text = Text { kind , from , to , number: 1 , previous: None , keys };
		Went { text: serde_json::to_string( &text ).unwrap() , signatures: Vec::new() }
	};
	let ways = |went: Went| {
		let host = shell.host.people.database();
		host.update( |tx| tx.replace( WENT , &place_of( ONE , 1 ) , &went ) ).unwrap();
		host.view( Ways::read ).unwrap()
	};
	let elsewhere = ways( text( Kind::Account , ONE , Uuid::random() ) );
	assert_eq!( wrong( &shell , &elsewhere ) , [ "action_parts" , "copies" ] );
	let as_person = ways( text( Kind::Person , ONE , OTHER ) );
	assert_eq!( wrong( &shell , &as_person ) , [ "action_parts" , "copies" ] );
	let right = ways( text( Kind::Account , ONE , OTHER ) );
	assert_eq!( wrong( &shell , &right ) , [ ""; 0 ] );

	// A browser finds it where it finds everything else that was signed.
	let input = json!( { "collection": "cards" , "id": "a" } );
	let shown = shell.host.send_as( "page other" , "docs.copies" , &input ).unwrap();
	let there = &shown[ "items" ][ 0 ][ "sealed" ][ "signed_in" ];
	assert_eq!( ( &there[ "account" ] , &there[ "id" ] ) , ( &json!( ONE ) , &json!( "a" ) ) );
}
