//! Docs of two accounts that stay in step, as the host does that by itself. What one value does to
//! another one is in `carry/merging.rs`, and whose turn it is in `carry/turns.rs`.

use std::collections::HashMap;
use std::thread;
use std::time::Duration;

use jiff::{ SignedDuration , Timestamp };
use serde_json::{ Value , json };

use super::accounts::{ Someone , with_two };
use super::instances::with_three;
use super::sign_in::with_app;
use super::{ Host , Uuid };

struct Two {
	host: Host ,
	owner: Someone ,
	kim: Someone ,
	own: Uuid ,
	kims: Uuid ,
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
	let ( own , kims ) = ( id_of( &owner ) , id_of( &kim ) );
	let input = json!( { "account": kims.to_string() , "is_on": true } );
	assert_eq!( code( &owner.shell( &host , "copies.switch" , &input ) ) , "" );
	Two { host , owner , kim , own , kims }
}

impl Two {
	fn offer( &self , what: &Value , two_way: bool ) -> Value {
		let input = json!( {
			"from": self.own.to_string() ,
			"to": self.kims.to_string() ,
			"what": what.to_string() ,
			"name": "Board" ,
			"two_way": two_way ,
		});
		self.owner.shell( &self.host , "mirrors.offer" , &input )
	}

	fn accept( &self , who: &Someone , id: &str , account: Uuid ) -> Value {
		let input = json!( { "id": id , "account": account.to_string() } );
		who.shell( &self.host , "mirrors.accept" , &input )
	}

	/// A mirror that both said yes to.
	fn mirror( &self , what: &Value , two_way: bool ) -> String {
		let made = self.offer( what , two_way );
		let id = made[ "result" ][ "id" ].as_str().unwrap_or_else( || panic!( "{made}" ) ).to_owned();
		assert_eq!( code( &self.accept( &self.kim , &id , self.kims ) ) , "" );
		assert_eq!( code( &self.accept( &self.owner , &id , self.own ) ) , "" );
		id
	}

	fn round( &self ) {
		self.host.carrying.mirror_round( Timestamp::now() ).unwrap();
	}

	/// Makes a doc whose field `name` says which one it is, as its ID is taken for the other one.
	fn make( &self , who: &Someone , name: &str , data: &Value ) {
		let mut data = data.clone();
		data[ "name" ] = name.into();
		let doc = json!( { "collection": "cards" , "id": name , "data": data } );
		let answer = who.page( &self.host , "docs.create" , &doc );
		assert_eq!( code( &answer ) , "" , "{answer}" );
	}

	/// Does something with a doc, by its ID or by its name.
	fn with( &self , who: &Someone , verb: &str , name: &str , fields: &Value ) -> Value {
		let id = self.ids( who ).get( name ).cloned().unwrap_or_else( || name.to_owned() );
		let mut doc = json!( { "collection": "cards" , "id": id } );
		if !fields.is_null() {
			doc[ "fields" ] = fields.clone();
		}
		who.page( &self.host , verb , &doc )
	}

	fn change( &self , who: &Someone , name: &str , fields: &Value ) -> Value {
		self.with( who , "docs.set" , name , fields )
	}

	/// Deletes a doc and gives its ID, with which it can be restored.
	fn delete( &self , who: &Someone , name: &str ) -> String {
		let id = self.ids( who )[ name ].clone();
		assert_eq!( code( &self.with( who , "docs.delete" , &id , &Value::Null ) ) , "" );
		id
	}

	fn restore( &self , who: &Someone , id: &str ) {
		assert_eq!( code( &self.with( who , "docs.restore" , id , &Value::Null ) ) , "" );
	}

	fn docs( &self , who: &Someone ) -> Vec<Value> {
		let list = who.page( &self.host , "docs.query" , &json!( { "collection": "cards" } ) );
		list[ "result" ][ "items" ].as_array().unwrap_or_else( || panic!( "{list}" ) ).clone()
	}

	/// The ID of every doc that somebody has, by its name.
	fn ids( &self , who: &Someone ) -> HashMap<String , String> {
		let text = |value: &Value| value.as_str().unwrap().to_owned();
		let docs = self.docs( who );
		docs.iter().map( |doc| ( text( &doc[ "data" ][ "name" ] ) , text( &doc[ "id" ] ) ) ).collect()
	}

	/// What is in every doc of somebody, by its name.
	fn has( &self , who: &Someone ) -> Vec<Value> {
		let mut all: Vec<_> = self.docs( who ).iter().map( |doc| doc[ "data" ].clone() ).collect();
		all.sort_by_key( |data| data[ "name" ].as_str().unwrap().to_owned() );
		all
	}

	fn listed( &self , who: &Someone ) -> Value {
		who.shell( &self.host , "mirrors.list" , &json!( {} ) )[ "result" ][ "items" ][ 0 ].clone()
	}
}

#[ test ]
fn a_one_way_mirror_follows() {
	let two = two();
	let Two { owner , kim , .. } = &two;
	two.make( owner , "one" , &json!( { "title": "One" } ) );
	two.make( kim , "hers" , &json!( { "title": "Hers" } ) );
	let id = two.offer( &json!( { "kind": "all" } ) , false )[ "result" ][ "id" ].clone();
	let mirror = id.as_str().unwrap();
	let shown = two.listed( kim );
	assert_eq!( ( &shown[ "state" ] , &shown[ "covers" ][ 0 ][ "goes" ] ) , ( &json!( "offered" ) , &json!( 1 ) ) );
	// Nothing goes before both said yes.
	assert_eq!( code( &two.accept( owner , mirror , two.own ) ) , "" );
	assert_eq!( code( &two.accept( owner , mirror , two.kims ) ) , "not_found" );
	two.round();
	assert_eq!( two.has( kim ).len() , 1 );
	assert_eq!( code( &two.accept( kim , mirror , two.kims ) ) , "" );
	two.round();
	let one = json!( { "name": "one" , "title": "One" } );
	let hers = json!( { "name": "hers" , "title": "Hers" } );
	assert_eq!( two.has( kim ) , [ hers.clone() , one.clone() ] );
	assert_eq!( two.has( owner ) , [ one ] );
	assert!( two.listed( owner )[ "in_step" ].is_string() );

	assert_eq!( code( &two.change( owner , "one" , &json!( { "title": "Two" } ) ) ) , "" );
	two.round();
	assert_eq!( two.has( kim )[ 1 ][ "title" ] , "Two" );
	// It cannot be changed there, only deleted, and then it stays away until it is wanted back.
	assert_eq!( code( &two.change( kim , "one" , &json!( { "title": "No" } ) ) ) , "mirrored" );
	let id = two.delete( kim , "one" );
	assert_eq!( code( &two.change( owner , "one" , &json!( { "title": "Three" } ) ) ) , "" );
	two.round();
	assert_eq!( ( two.has( kim ) , two.has( owner ).len() ) , ( vec![ hers ] , 1 ) );
	two.restore( kim , &id );
	two.round();
	assert_eq!( two.has( kim )[ 1 ][ "title" ] , "Three" );

	two.delete( owner , "one" );
	two.round();
	assert_eq!( two.has( kim ).len() , 1 );
	two.restore( owner , "one" );
	two.round();
	assert_eq!( two.has( kim ).len() , 2 );

	// After the end both have what they have, and can do with it what they want.
	assert_eq!( code( &kim.shell( &two.host , "mirrors.end" , &json!( { "id": mirror } ) ) ) , "" );
	assert_eq!( code( &two.change( kim , "one" , &json!( { "title": "Mine" } ) ) ) , "" );
	two.round();
	assert_eq!( two.has( owner )[ 0 ][ "title" ] , "Three" );
}

#[ test ]
fn a_two_way_mirror_has_both_in_step() {
	let two = two();
	let Two { owner , kim , .. } = &two;
	two.make( owner , "one" , &json!( { "title": "One" , "count": 1 , "tags": [ "a" ] } ) );
	two.make( kim , "two" , &json!( { "title": "Two" } ) );
	two.mirror( &json!( { "kind": "all" } ) , true );
	two.round();
	assert_eq!( two.has( owner ) , two.has( kim ) );
	assert_eq!( two.has( owner ).len() , 2 );

	// Different fields both stay, and of one field the later value.
	two.change( owner , "one" , &json!( { "count": 2 , "title": "Early" } ) );
	// Within the same second it would be the original that counts.
	thread::sleep( Duration::from_millis( 1100 ) );
	two.change( kim , "one" , &json!( { "tags": [ "a" , "b" ] , "title": "Late" } ) );
	two.round();
	let want = json!( { "name": "one" , "title": "Late" , "count": 2 , "tags": [ "a" , "b" ] } );
	assert_eq!( ( &two.has( owner )[ 0 ] , &two.has( kim )[ 0 ] ) , ( &want , &want ) );

	// Ctrl+Z takes back what one did, and never what came from the other side.
	two.change( owner , "one" , &json!( { "count": 7 } ) );
	two.change( kim , "two" , &json!( { "title": "Later" } ) );
	two.round();
	let undone = owner.page( &two.host , "actions.undo" , &json!( {} ) );
	assert_eq!( code( &undone ) , "" , "{undone}" );
	two.round();
	assert_eq!( two.has( owner )[ 0 ][ "count" ] , 2 );
	assert_eq!( two.has( owner )[ 1 ][ "title" ] , "Later" );
	assert_eq!( two.has( owner ) , two.has( kim ) );

	two.delete( kim , "one" );
	two.round();
	assert_eq!( two.has( owner ).len() , 1 );
	// The one who has it in the trash because of that can have it back too.
	two.restore( owner , "one" );
	two.round();
	assert_eq!( two.has( kim ).len() , 2 );
	// Nothing goes around in it.
	let before = two.has( kim );
	( 0..3 ).for_each( |_| two.round() );
	assert_eq!( two.has( kim ) , before );
}

#[ test ]
fn only_whom_it_is_about_can_begin_one() {
	let two = two();
	let Two { host , owner , kim , own , kims } = &two;
	let all = json!( { "kind": "all" } );
	let from = |who: &Someone , from: &Uuid , to: &Uuid| {
		let input = json!( {
			"from": from.to_string() ,
			"to": to.to_string() ,
			"what": all.to_string() ,
			"name": "Board" ,
		});
		code( &who.shell( host , "mirrors.offer" , &input ) ).to_owned()
	};
	assert_eq!( from( kim , own , kims ) , "not_allowed" );
	assert_eq!( from( owner , own , own ) , "bad_input" );
	assert_eq!( from( kim , kims , own ) , "" );
	// The same docs can be in one mirror of the two only.
	assert_eq!( code( &two.offer( &all , false ) ) , "not_possible" );
	let id = two.listed( owner )[ "id" ].as_str().unwrap().to_owned();
	assert_eq!( code( &owner.shell( host , "mirrors.end" , &json!( { "id": id } ) ) ) , "" );

	let id = two.mirror( &all , false );
	two.make( owner , "one" , &json!( { "title": "One" } ) );
	// Without the switch it is over, and the docs stay.
	two.round();
	let off = json!( { "account": kims.to_string() , "is_on": false } );
	assert_eq!( code( &owner.shell( host , "copies.switch" , &off ) ) , "" );
	two.round();
	assert_eq!( two.listed( owner ) , Value::Null , "{id}" );
	assert_eq!( two.has( kim ).len() , 1 );
	assert_eq!( code( &two.offer( &all , false ) ) , "mirrors_off" );
}

#[ test ]
fn random_changes_end_the_same_on_both_sides() {
	let two = two();
	let Two { owner , kim , .. } = &two;
	two.mirror( &json!( { "kind": "all" } ) , true );
	// The same numbers each time, so that a problem can be looked at again.
	let mut seed = 7_u64;
	let mut next = |most: u64| {
		seed =
			seed.wrapping_mul( 6_364_136_223_846_793_005 ).wrapping_add( 1_442_695_040_888_963_407 );
		( seed >> 33 ) % most
	};
	for at in 0..8 {
		two.make(
			if at % 2 == 0 { owner } else { kim } ,
			&format!( "doc{at}" ) ,
			&json!( { "n": 0 } ) ,
		);
	}
	two.round();
	// Those of docs in the trash are needed too.
	let ids = [ two.ids( owner ) , two.ids( kim ) ];
	for _ in 0..400 {
		let side = usize::try_from( next( 2 ) ).unwrap();
		let who = [ owner , kim ][ side ];
		let id = &ids[ side ][ &format!( "doc{}" , next( 8 ) ) ];
		match next( 10 ) {
			0 => drop( two.with( who , "docs.delete" , id , &Value::Null ) ) ,
			1 | 2 => drop( two.with( who , "docs.restore" , id , &Value::Null ) ) ,
			3 => two.round() ,
			at => {
				let field = [ "a" , "b" , "n" ][ usize::try_from( at % 3 ).unwrap() ];
				let changed = two.change( who , id , &json!( { field: next( 100 ) } ) );
				assert!( [ "" , "not_found" ].contains( &code( &changed ) ) , "{changed}" );
			}
		}
	}
	( 0..3 ).for_each( |_| two.round() );
	assert_eq!( two.has( owner ) , two.has( kim ) );
	assert!( two.has( owner ).iter().any( |doc| doc[ "a" ].is_number() ) );
	// Nothing is left that waits.
	let listed = two.listed( owner );
	assert_eq!( listed[ "waits_for_host" ] , 0 );
	let later = Timestamp::now() + SignedDuration::from_hours( 2 );
	two.host.carrying.mirror_round( later ).unwrap();
	assert_eq!( two.listed( owner )[ "is_behind" ] , false );
}

#[ test ]
fn links_lead_to_the_doc_on_the_same_side() {
	let two = two();
	let Two { host , owner , kim , .. } = &two;
	// Without an ID the doc gets one that is not its UUID.
	let add = |who: &Someone , data: Value| {
		let made =
			who.page( host , "docs.create" , &json!( { "collection": "cards" , "data": data } ) );
		made[ "result" ][ "id" ].as_str().unwrap_or_else( || panic!( "{made}" ) ).to_owned()
	};
	let board = add( owner , json!( { "name": "board" } ) );
	add( owner , json!( { "name": "card" , "board": board , "all": [ { "one": board } ] } ) );
	two.mirror( &json!( { "kind": "all" } ) , true );
	two.round();
	let there = two.ids( kim )[ "board" ].clone();
	assert_ne!( there , board );
	let card = json!( { "name": "card" , "board": there , "all": [ { "one": there } ] } );
	assert_eq!( two.has( kim )[ 1 ] , card );
	// What is made there links back in the same way.
	add( kim , json!( { "name": "later" , "board": there } ) );
	two.change( kim , "card" , &json!( { "title": "Kim's" } ) );
	two.round();
	let card = json!( { "name": "card" , "board": board , "all": [ { "one": board } ] , "title": "Kim's" } );
	assert_eq!( two.has( owner )[ 1.. ] , [ card , json!( { "name": "later" , "board": board } ) ] );
}

#[ test ]
fn what_is_new_waits_for_room_and_changes_do_not() {
	let two = two();
	let Two { host , owner , kim , kims , .. } = &two;
	two.make( owner , "one" , &json!( { "title": "One" } ) );
	two.mirror( &json!( { "kind": "all" } ) , false );
	two.round();
	host.people.limit_test_storage( *kims , 1 );
	two.make( owner , "two" , &json!( { "title": "Two" } ) );
	two.change( owner , "one" , &json!( { "title": "Changed" } ) );
	two.round();
	let titles = || two.has( kim ).iter().map( |doc| doc[ "title" ].clone() ).collect::<Vec<_>>();
	assert_eq!( titles() , [ "Changed" ] );
	assert_eq!( two.listed( owner )[ "waits_for_host" ] , 1 );
	// Both hear of it once it takes long.
	let told = |who: &Someone| {
		let list = who.shell( host , "notices.list" , &json!( {} ) )[ "result" ].to_string();
		list.matches( "has not been in step for " ).count()
	};
	assert_eq!( ( told( owner ) , told( kim ) ) , ( 0 , 0 ) );
	for hours in [ 2 , 3 ] {
		let later = Timestamp::now() + SignedDuration::from_hours( hours );
		host.carrying.mirror_round( later ).unwrap();
	}
	assert_eq!( ( told( owner ) , told( kim ) ) , ( 1 , 1 ) );
	host.people.limit_test_storage( *kims , 1_000_000 );
	host.carrying.mirror_round( Timestamp::now() + SignedDuration::from_hours( 4 ) ).unwrap();
	assert_eq!( titles() , [ "Changed" , "Two" ] );
	assert_eq!( two.listed( kim )[ "is_behind" ] , false );
}

#[ test ]
fn after_a_restore_both_say_yes_again() {
	let two = two();
	let Two { host , owner , kim , own , kims } = &two;
	two.make( owner , "one" , &json!( { "title": "One" } ) );
	let id = two.mirror( &json!( { "kind": "all" } ) , true );
	two.round();
	host.people.database().update( crate::carry::pause_mirrors ).unwrap();
	two.change( owner , "one" , &json!( { "title": "Two" } ) );
	two.round();
	assert_eq!( two.listed( kim )[ "state" ] , "paused" );
	assert_eq!( two.has( kim )[ 0 ][ "title" ] , "One" );
	assert_eq!( code( &two.accept( kim , &id , *kims ) ) , "" );
	two.round();
	assert_eq!( two.has( kim )[ 0 ][ "title" ] , "One" );
	assert_eq!( code( &two.accept( owner , &id , *own ) ) , "" );
	two.round();
	// It goes on with the same docs and makes no others.
	assert_eq!( two.has( kim ) , two.has( owner ) );
	assert_eq!( two.has( kim ).len() , 1 );
	assert_eq!( two.has( kim )[ 0 ][ "title" ] , "Two" );
}

#[ test ]
fn three_accounts_in_a_ring_never_pass_a_doc_on() {
	let host = with_app();
	let ( shell , accounts , _ ) = with_three( &host );
	let all = json!( { "kind": "all" } ).to_string();
	for at in 0..3 {
		let ( from , to ) = ( &accounts[ at ] , &accounts[ ( at + 1 ) % 3 ] );
		let offer =
			json!( { "from": from , "to": to , "what": all , "name": "" , "two_way": true } );
		let id = shell.get( "mirrors.offer" , &offer )[ "id" ].clone();
		for account in [ from , to ] {
			shell.get( "mirrors.accept" , &json!( { "id": id , "account": account } ) );
		}
	}
	let keys = accounts.each_ref().map( |one| shell.open( "/test" , Some( one ) )[ "key" ].clone() );
	let has = |key: &Value| {
		let list = shell.page( key , "docs.query" , &json!( { "collection": "cards" } ) );
		let docs = list[ "result" ][ "items" ].as_array().unwrap_or_else( || panic!( "{list}" ) ).clone();
		let mut all: Vec<_> =
			docs.iter().map( |doc| doc[ "data" ][ "name" ].as_str().unwrap().to_owned() ).collect();
		all.sort();
		all
	};
	for ( key , name ) in keys.iter().zip( [ "a" , "b" , "c" ] ) {
		let doc = json!( { "collection": "cards" , "data": { "name": name } } );
		assert_eq!( code( &shell.page( key , "docs.create" , &doc ) ) , "" );
	}
	// Each has the docs of both others once, and it stays at that.
	for _ in 0..4 {
		host.carrying.mirror_round( Timestamp::now() ).unwrap();
	}
	for key in &keys {
		assert_eq!( has( key ) , [ "a" , "b" , "c" ] );
	}
}
