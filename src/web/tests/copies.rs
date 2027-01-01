//! Somebody offers somebody else a copy. Their browsers do the sealing, so here it is about who can
//! offer, read and take what, and when it is gone.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use jiff::{ SignedDuration , Timestamp };
use serde_json::{ Value , json };

use super::accounts::{ Someone , new_file , with_two };
use super::sign_in::{ Browser , secret_of };
use super::{ HOME , Host , Uuid };
use crate::encryption::{ SignKey , Statement };
use crate::store::OFFERED;

/// Two people who send each other copies, by their accounts.
struct Two {
	host: Host ,
	owner: Someone ,
	kim: Someone ,
	own: Uuid ,
	kims: Uuid ,
	/// What the account of the owner signs with.
	signer: SignKey ,
}

fn code( answer: &Value ) -> &str {
	answer[ "error" ][ "code" ].as_str().unwrap_or_default()
}

fn two() -> Two {
	let ( host , owner , kim ) = with_two();
	let id_of = |who: &Someone| {
		let list = who.shell( &host , "accounts.list" , &json!( {} ) );
		list[ "result" ][ "items" ][ 0 ][ "id" ].as_str().unwrap().parse::<Uuid>().unwrap()
	};
	let ( own , kims , signer ) = ( id_of( &owner ) , id_of( &kim ) , SignKey::random() );
	host.people.set_test_signer( own , 1 , &signer.public() );
	Two { host , owner , kim , own , kims , signer }
}

impl Two {
	fn offer( &self , who: &Someone , from: Uuid , to: Uuid ) -> Value {
		let input = json!( { "from": from.to_string() , "to": to.to_string() , "what": "{}" , "name": "Board" } );
		who.shell( &self.host , "copies.offer" , &input )
	}

	fn part( &self , id: &str , number: u64 , signed_as: u64 , files: &[ &str ] ) -> Value {
		let sealed = format!( "part {number}" );
		let statement =
			Statement::carry_part( id.parse().unwrap() , signed_as , self.kims , sealed.as_bytes() );
		let input = json!( {
			"id": id ,
			"number": number ,
			"sealed": URL_SAFE_NO_PAD.encode( &sealed ) ,
			"key_number": 1 ,
			"signature": URL_SAFE_NO_PAD.encode( self.signer.sign( &statement ) ) ,
			"files": files ,
		});
		self.owner.shell( &self.host , "copies.put" , &input )
	}

	fn listed( &self , who: &Someone ) -> Vec<String> {
		let list = who.shell( &self.host , "copies.list" , &json!( {} ) );
		let items = list[ "result" ][ "items" ].as_array().unwrap().clone();
		items.iter().map( |one| one[ "state" ].as_str().unwrap().to_owned() ).collect()
	}

	fn parts_left( &self ) -> usize {
		let instance = *self.host.people.instance_names().values().next().unwrap();
		let instance = self.host.people.instance( instance ).unwrap();
		instance.database.view( |tx| tx.places( OFFERED , &[] , None , usize::MAX ) ).unwrap().len()
	}
}

#[ test ]
fn only_the_two_of_them_get_to_a_copy() {
	let two = two();
	let Two { host , owner , kim , own , kims , .. } = &two;
	assert_eq!( code( &two.offer( kim , *own , *kims ) ) , "not_allowed" );
	assert_eq!( code( &two.offer( owner , *own , *own ) ) , "bad_input" );
	let made = two.offer( owner , *own , *kims );
	let id = made[ "result" ][ "id" ].as_str().unwrap();
	assert_eq!( made[ "result" ][ "state" ] , "sealing" , "{made}" );

	// Nobody puts in what another one sealed, or what was sealed for another place in it.
	let read = |who: &Someone , number: u64| {
		who.shell( host , "copies.part" , &json!( { "id": id , "number": number } ) )
	};
	assert_eq!( code( &two.part( id , 1 , 2 , &[] ) ) , "bad_input" );
	assert_eq!( code( &two.part( id , 1 , 1 , &[ &Uuid::random().to_string() ] ) ) , "no_file" );
	for number in [ 1 , 2 , 3 , 0 ] {
		assert_eq!( code( &two.part( id , number , number , &[] ) ) , "" );
	}
	// Before it is ready, whoever shall get it hears nothing of it.
	assert_eq!( ( two.listed( kim ) , two.listed( owner ) ) , ( vec![] , vec![ "sealing".to_owned() ] ) );
	assert_eq!( code( &read( kim , 0 ) ) , "not_found" );
	let ready = |parts: u64| {
		owner.shell( host , "copies.ready" , &json!( { "id": id , "parts": parts , "docs": 2 } ) )
	};
	assert_eq!( code( &ready( 5 ) ) , "bad_input" );
	// What a try before this one left is dropped.
	assert_eq!( code( &ready( 3 ) ) , "" );
	assert_eq!( two.parts_left() , 3 );
	assert_eq!( code( &two.part( id , 1 , 1 , &[] ) ) , "not_found" );
	assert_eq!( two.listed( kim ) , [ "ready" ] );
	assert_eq!( code( &read( owner , 0 ) ) , "not_found" );
	assert_eq!( read( kim , 0 )[ "result" ][ "left" ] , json!( [ 0 , 1 , 2 ] ) );

	// Each part goes once it is saved, and the offer with the first one.
	let took = |who: &Someone , number: u64| {
		who.shell( host , "copies.took" , &json!( { "id": id , "number": number } ) )
	};
	assert_eq!( code( &took( owner , 1 ) ) , "not_found" );
	assert_eq!( code( &took( kim , 1 ) ) , "" );
	assert_eq!( read( kim , 0 )[ "result" ][ "left" ] , json!( [ 0 , 2 ] ) );
	assert_eq!( code( &took( kim , 2 ) ) , "" );
	assert_eq!( code( &took( kim , 0 ) ) , "" );
	assert_eq!( ( two.listed( kim ).len() , two.parts_left() ) , ( 0 , 0 ) );
}

#[ test ]
fn a_file_of_somebody_else_does_not_go_along() {
	let two = two();
	let Two { host , owner , kim , own , kims , .. } = &two;
	let doc = json!( { "collection": "cards" , "id": "mine" , "data": { "title": "Kim's" } } );
	assert_eq!( code( &kim.page( host , "docs.create" , &doc ) ) , "" );
	let ( file , start ) = new_file();
	assert_eq!( code( &kim.page( host , "files.start" , &start ) ) , "" );
	let made = two.offer( owner , *own , *kims );
	let id = made[ "result" ][ "id" ].as_str().unwrap();
	assert_eq!( code( &two.part( id , 1 , 1 , &[ &file ] ) ) , "no_file" );
	assert_eq!( two.parts_left() , 0 );
}

#[ test ]
fn nobody_takes_from_an_account_whose_time_is_over() {
	let two = two();
	let taking = || {
		let input = json!( { "from": two.kims.to_string() } );
		let answer = two.owner.shell( &two.host , "copies.people" , &input );
		assert_eq!( answer[ "error" ] , Value::Null );
		answer[ "result" ][ "items" ].as_array().unwrap().len()
	};
	assert_eq!( taking() , 1 );
	let input = json!( { "account": two.kims.to_string() , "ends": "2020-01-01" } );
	assert_eq!( two.owner.shell( &two.host , "members.set_end" , &input )[ "error" ] , Value::Null );
	assert_eq!( taking() , 0 );
	assert_eq!( code( &two.offer( &two.owner , two.kims , two.own ) ) , "not_found" );
}

#[ test ]
fn a_copy_for_another_instance_needs_both_switches() {
	let two = two();
	let Two { host , owner , own , kims , .. } = &two;
	let far = host.people.add_test_instance().id;
	let other = host.people.add_test_person( far , "Lee" );
	let lee = Browser::signed_in_with( host , secret_of( &other.address ) );
	let list = lee.send( host , HOME , "accounts.list" , &json!( {} ) ).envelope();
	let lees: Uuid = list[ "result" ][ "items" ][ 0 ][ "id" ].as_str().unwrap().parse().unwrap();
	assert_eq!( code( &two.offer( owner , *kims , lees ) ) , "mirrors_off" );
	let people = |from: Uuid| {
		let list = owner.shell( host , "copies.people" , &json!( { "from": from.to_string() } ) );
		list[ "result" ][ "items" ].as_array().unwrap().len()
	};
	assert_eq!( people( *kims ) , 1 );
	for ( at , account ) in [ *kims , lees ].into_iter().enumerate() {
		let input = json!( { "account": account.to_string() , "is_on": true } );
		assert_eq!( code( &two.kim.shell( host , "copies.switch" , &input ) ) , "not_allowed" );
		assert_eq!( code( &owner.shell( host , "copies.switch" , &input ) ) , "" );
		assert_eq!(
			code( &two.offer( owner , *kims , lees ) ) ,
			if at == 0 { "mirrors_off" } else { "" }
		);
	}
	assert_eq!( people( *kims ) , 2 );
	// The switch is for the docs of their own. Somebody else's stay where they are.
	assert_eq!( code( &two.offer( &two.kim , *own , lees ) ) , "not_allowed" );
}

#[ test ]
fn what_nobody_takes_is_gone_in_the_end() {
	let two = two();
	let Two { host , owner , kim , own , kims , .. } = &two;
	let make = || {
		let made = two.offer( owner , *own , *kims );
		let id = made[ "result" ][ "id" ].as_str().unwrap().to_owned();
		assert_eq!( code( &two.part( &id , 0 , 0 , &[] ) ) , "" );
		id
	};
	let ( refused , _ ) = ( make() , make() );
	assert_eq!( two.parts_left() , 2 );
	assert_eq!( code( &kim.shell( host , "copies.refuse" , &json!( { "id": refused } ) ) ) , "" );
	assert_eq!( two.parts_left() , 1 );
	let after = |days: i64| Timestamp::now() + SignedDuration::from_hours( days * 24 );
	host.carrying.sweep_offers( after( 29 ) ).unwrap();
	assert_eq!( ( two.parts_left() , two.listed( owner ).len() ) , ( 1 , 1 ) );
	host.carrying.sweep_offers( after( 31 ) ).unwrap();
	assert_eq!( ( two.parts_left() , two.listed( owner ).len() ) , ( 0 , 0 ) );

	// Whoever is removed leaves no offer behind, and the next sweep takes its parts.
	make();
	host.people.database().update( |tx| crate::carry::forget_offers( tx , *kims ) ).unwrap();
	assert_eq!( two.listed( owner ).len() , 0 );
	host.carrying.sweep_offers( Timestamp::now() ).unwrap();
	assert_eq!( two.parts_left() , 0 );
}
