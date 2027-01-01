//! Docs that the host opens by itself, because the owner picked it for everybody who has them.

use std::collections::{ BTreeMap , HashMap };

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

use super::lists::{ Crew , Draft , L , manager , member , text_of };
use super::sealed::{ A , B };
use super::*;
use crate::carry::went::Ways;
use crate::docs::check::{ Signers , check_all };
use crate::encryption::{
	BoxPublicKey , CollectionKey , DocKey , WrappedFor , open_body , seal_body , seal_escrow ,
	unwrap_for_collection , wrap_for_collection ,
};
use crate::owner::AccountKeys;
use crate::pick::{ Access , Follows , Reaches };
use crate::store::ESCROW;

/// What a browser makes the keys of docs with, for an account or a list.
fn wraps( whose: Uuid ) -> CollectionKey {
	CollectionKey::read( vec![ whose.0[ 0 ]; 32 ] ).unwrap()
}

fn doc_key( doc: Uuid ) -> DocKey {
	DocKey::read( vec![ doc.0[ 0 ] + 100; 32 ] ).unwrap()
}

impl Crew {
	/// Has the host follow a pick that says this of each account.
	fn pick( &self , each: &[ ( Uuid , Reaches ) ] , others: Reaches ) {
		let access = |host| Access { host , keys: Reaches::Chosen };
		let each: HashMap<_ , _> = each.iter().map( |( id , one )| ( *id , access( *one ) ) ).collect();
		self.host().instance.set_follows( Follows::new( each , access( others ) ) );
		self.host().people.close_escrow( &self.host().instance ).unwrap();
	}

	fn wanted( &self , by: &str ) -> Value {
		self.host().send_as( by , "escrow.wanted" , &json!( {} ) ).unwrap()
	}

	/// Gives the host everything that it wants of an account.
	fn give( &self , by: &str ) -> Result<Value , Failure> {
		let wanted = self.wanted( by );
		let raw = URL_SAFE_NO_PAD.decode( wanted[ "box" ].as_str().unwrap() ).unwrap();
		let to = BoxPublicKey::read( &raw ).unwrap();
		let keys = wanted[ "keys" ].as_array().unwrap().iter().map( |one| {
			let id = one.get( "account" ).or( one.get( "list" ) ).unwrap().as_str().unwrap();
			let whose: Uuid = id.parse().unwrap();
			let number = one[ "number" ].as_u64().unwrap();
			let all: BTreeMap<_ , _> = one[ "collections" ]
				.as_array()
				.unwrap()
				.iter()
				.map( |id| ( id.as_str().unwrap() , text_of( &[ whose.0[ 0 ]; 32 ] ) ) )
				.collect();
			let inside = json!( { "collections": all , "docs": {} } ).to_string();
			let sealed =
				seal_escrow( &to , self.host().instance.id , whose , number , inside.as_bytes() );
			json!( { "id": id , "number": number , "sealed": text_of( &sealed ) } )
		});
		let keys: Vec<_> = keys.collect();
		self.host().send_as( by , "escrow.save" , &json!( { "keys": keys } ) )
	}

	/// Saves a card as a browser does, with a key that opens.
	pub( super ) fn seal( &self , by: Uuid , id: &str , doc: Uuid , revision: u64 , list: Option<&Draft> ) {
		let ( key , cards ) = ( doc_key( doc ) , self.shell.cards );
		let under = list.map( |one| ( one.id , one.number , one.secret ) );
		let ( whose , from ) = match under {
			Some( ( list , _ , secret ) ) => ( WrappedFor::List( list , secret ) , list ) ,
			None => ( WrappedFor::Account( 2 ) , by ) ,
		};
		let wrapped = wrap_for_collection( &wraps( from ) , cards , doc , whose , &key );
		let data = json!( { "n": revision , "t": id } ).to_string();
		let body = seal_body( &key , doc , revision , data.as_bytes() );
		let change = self.change_with( by , ( id , doc , revision ) , under , ( wrapped , body ) );
		self.shell.send_as( super::lists::name_of( by ) , &change ).unwrap();
	}

	pub( super ) fn card(
		&self ,
		by: &str ,
		verb: &str ,
		id: &str ,
		more: &Value ,
	) -> Result<Value , Failure> {
		let mut input = json!( { "collection": "cards" , "id": id } );
		input.as_object_mut().unwrap().extend( more.as_object().unwrap().clone() );
		self.host().send_as( by , verb , &input )
	}

	fn escrows( &self ) -> u64 {
		self.host()
			.instance
			.database
			.view( |tx| Ok( tx.places( ESCROW , &[] , None , 100 )?.len() ) )
			.unwrap() as u64
	}
}

#[ test ]
fn a_lambda_opens_what_the_owner_picked() {
	let crew = Crew::new();
	crew.seal( ONE , "a" , A , 1 , None );
	let get = |by: &str , id: &str| crew.card( by , "docs.get" , id , &json!( {} ) );
	let set = |by: &str , id: &str , n: u64| {
		crew.card( by , "docs.set" , id , &json!( { "fields": { "n": n } } ) )
	};
	// Nobody picked anything.
	assert_eq!( crew.wanted( "page one" ) , json!( { "keys": [] } ) );
	assert_eq!( code( get( "run one" , "a" ) ) , "no_key" );
	assert_eq!( code( set( "run one" , "a" , 5 ) ) , "end_to_end" );
	assert_eq!(
		code( crew.card( "run one" , "docs.create" , "x" , &json!( { "data": {} } ) ) ) ,
		"end_to_end"
	);

	crew.pick( &[ ( ONE , Reaches::All ) , ( OTHER , Reaches::Chosen ) ] , Reaches::All );
	assert_eq!( code( get( "run one" , "a" ) ) , "no_key" );
	let wanted = crew.wanted( "page one" );
	assert_eq!( wanted[ "keys" ].as_array().unwrap().len() , 1 );
	assert_eq!( wanted[ "keys" ][ 0 ][ "collections" ].as_array().unwrap().len() , 3 );
	assert_eq!( crew.wanted( "page other" ) , json!( { "keys": [] } ) );
	crew.give( "page one" ).unwrap();
	assert_eq!( crew.wanted( "page one" ) , json!( { "keys": [] } ) );

	assert_eq!( get( "run one" , "a" ).unwrap()[ "data" ] , json!( { "n": 1 , "t": "a" } ) );
	let found = crew.host().send_as( "run one" , "docs.query" , &json!( { "collection": "cards" } ) );
	assert_eq!( found.unwrap()[ "items" ].as_array().unwrap().len() , 1 );
	set( "run one" , "a" , 5 ).unwrap();
	assert_eq!( get( "run one" , "a" ).unwrap()[ "data" ][ "n" ] , json!( 5 ) );
	let made = json!( { "data": { "n": 7 , "t": "made" } } );
	crew.card( "run one" , "docs.create" , "made" , &made ).unwrap();
	assert_eq!( get( "run one" , "made" ).unwrap()[ "data" ][ "n" ] , json!( 7 ) );
	// Only a lambda gets that. To a page the host gives it sealed, and to nobody else.
	let shown = get( "page one" , "made" ).unwrap();
	assert!( shown.get( "data" ).is_none() );
	assert!( shown[ "sealed" ][ "permit" ].is_null() );
	let lambda = crew.host().instance.keys.lambda( Uuid( [ 0; 16 ] ) ).public();
	assert_eq!(
		shown[ "sealed" ][ "lambda" ].as_str().map( str::len ) ,
		Some( text_of( lambda.as_bytes() ).len() )
	);
	assert_eq!( code( get( "run other" , "made" ) ) , "not_found" );

	// A browser opens what the lambda made with what it has itself.
	let raw =
		|name: &str| URL_SAFE_NO_PAD.decode( shown[ "sealed" ][ name ].as_str().unwrap() ).unwrap();
	let doc: Uuid = shown[ "uuid" ].as_str().unwrap().parse().unwrap();
	let whose = WrappedFor::Account( 2 );
	let key =
		unwrap_for_collection( &wraps( ONE ) , crew.shell.cards , doc , whose , &raw( "key" ) ).unwrap();
	let body = open_body( &key , doc , 1 , &raw( "body" ) ).unwrap();
	assert_eq!( serde_json::from_slice::<Value>( &body ).unwrap() , made[ "data" ] );

	// The test of a backup finds every signature right.
	let keys: AccountKeys = crew.host().people.account_keys( ONE ).unwrap().unwrap();
	let signers = Signers::from( [ ( ( ONE , 2 ) , keys.sign ) ] );
	let instance = &crew.host().instance;
	let found = instance.database.view( |tx| check_all( tx , instance , &signers , &Ways::default() ) );
	let found = found.unwrap();
	assert_eq!( ( found.docs , found.unknown , found.wrong.len() ) , ( 2 , 0 , 0 ) , "{found:?}" );

	// Off again, the host has nothing left, and the browsers make new keys.
	crew.pick( &[ ( ONE , Reaches::Chosen ) ] , Reaches::Chosen );
	assert_eq!( crew.escrows() , 0 );
	assert_eq!( code( get( "run one" , "a" ) ) , "no_key" );
	assert_eq!( code( crew.give_one( "page one" ) ) , "pick_not_allowed" );
}

impl Crew {
	/// Gives the host the keys of an account that it did not ask for.
	fn give_one( &self , by: &str ) -> Result<Value , Failure> {
		let instance = &self.host().instance;
		let inside = json!( { "collections": {} , "docs": {} } ).to_string();
		let to = instance.keys.escrow().public();
		let sealed = text_of( &seal_escrow( &to , instance.id , ONE , 2 , inside.as_bytes() ) );
		let keys =
			json!( { "keys": [ { "id": ONE.to_string() , "number": 2 , "sealed": sealed } ] } );
		self.host().send_as( by , "escrow.save" , &keys )
	}
}

#[ test ]
fn the_most_private_on_a_list_decides() {
	let crew = Crew::new();
	let two = Draft::first( L , "list" , json!( [ manager( ONE ) , member( OTHER , "change" ) ] ) );
	crew.save( ONE , &two , &[ ( ONE , 2 ) , ( OTHER , 2 ) ] ).unwrap();
	crew.seal( ONE , "ours" , B , 1 , Some( &two ) );
	let get = |by: &str| crew.card( by , "docs.get" , "ours" , &json!( {} ) );
	let all = [ ONE , OTHER ].map( |id| ( id , Reaches::All ) );

	crew.pick( &[ ( ONE , Reaches::All ) , ( OTHER , Reaches::Chosen ) ] , Reaches::All );
	crew.give( "page one" ).unwrap();
	assert_eq!( crew.escrows() , 1 );
	assert_eq!( code( get( "run one" ) ) , "no_key" );

	crew.pick( &all , Reaches::Chosen );
	assert_eq!( crew.wanted( "page one" )[ "keys" ][ 0 ][ "list" ] , json!( L.to_string() ) );
	crew.give( "page one" ).unwrap();
	assert_eq!( get( "run other" ).unwrap()[ "data" ][ "n" ] , json!( 1 ) );
	let change = json!( { "fields": { "n": 9 } } );
	crew.card( "run other" , "docs.set" , "ours" , &change ).unwrap();
	assert_eq!( get( "run one" ).unwrap()[ "data" ][ "n" ] , json!( 9 ) );

	// Somebody comes whose docs the host does not open. Their list is not open either from then.
	let three = json!( [ manager( ONE ) , member( OTHER , "change" ) , member( THREE , "read" ) ] );
	let three = two.next( three , false );
	crew.save( ONE , &three , &[ ( THREE , 2 ) ] ).unwrap();
	assert_eq!( crew.escrows() , 1 );
	assert_eq!( code( get( "run one" ) ) , "no_key" );
	let due = crew.host().send_as( "page one" , "lists.due" , &json!( {} ) ).unwrap();
	assert!( due[ "items" ][ 0 ][ "due" ].is_string() , "{due}" );
}

#[ test ]
fn wrong_keys_do_not_stay() {
	let crew = Crew::new();
	let two = Draft::first( L , "list" , json!( [ manager( ONE ) , member( OTHER , "read" ) ] ) );
	crew.save( ONE , &two , &[ ( ONE , 2 ) , ( OTHER , 2 ) ] ).unwrap();
	crew.pick( &[ ONE , OTHER ].map( |id| ( id , Reaches::All ) ) , Reaches::All );
	let instance = &crew.host().instance;
	let spoil = |number: u64 , doc: Option<Uuid>| {
		let bad = text_of( &[ 99; 32 ] );
		let docs: BTreeMap<_ , _> = doc.iter().map( |id| ( id.to_string() , bad.clone() ) ).collect();
		let inside =
			json!( { "collections": { crew.shell.cards.to_string(): bad } , "docs": docs } )
				.to_string();
		let to = instance.keys.escrow().public();
		let sealed = text_of( &seal_escrow( &to , instance.id , L , number , inside.as_bytes() ) );
		let keys = json!( { "keys": [ { "id": L.to_string() , "number": number , "sealed": sealed } ] } );
		code( crew.host().send_as( "page other" , "escrow.save" , &keys ) )
	};
	// Not for a secret that the list does not have.
	assert_eq!( spoil( 2 , None ) , "bad_input" );
	// Before there is a doc, nobody can tell.
	assert_eq!( spoil( 1 , Some( B ) ) , "" );
	crew.seal( ONE , "ours" , B , 1 , Some( &two ) );
	let get = || crew.card( "run one" , "docs.get" , "ours" , &json!( {} ) );
	assert_eq!( code( get() ) , "no_key" );
	crew.give( "page one" ).unwrap();
	assert_eq!( get().unwrap()[ "data" ][ "n" ] , json!( 1 ) );
	assert_eq!( crew.wanted( "page one" ) , json!( { "keys": [] } ) );
	// The right one stays.
	assert_eq!( spoil( 1 , Some( B ) ) , "" );
	assert_eq!( get().unwrap()[ "data" ][ "n" ] , json!( 1 ) );
}

#[ test ]
fn new_docs_are_closed_for_whoever_is_private() {
	let crew = Crew::new();
	let make = |by: &str , id: &str| {
		let input = json!( { "collection": "boards" , "id": id , "data": {} } );
		code( crew.host().send_as( by , "docs.create" , &input ) )
	};
	assert_eq!( make( "page one" , "a" ) , "" );
	crew.pick( &[ ( ONE , Reaches::None ) , ( OTHER , Reaches::Chosen ) ] , Reaches::Chosen );
	assert_eq!( make( "page one" , "b" ) , "end_to_end" );
	assert_eq!( make( "page other" , "c" ) , "" );
	// Whoever came since is as everybody else in the instance.
	crew.pick( &[ ( OTHER , Reaches::Chosen ) ] , Reaches::None );
	assert_eq!( [ make( "page one" , "d" ) , make( "page other" , "e" ) ] , [ "end_to_end" , "" ] );
}

#[ test ]
fn a_preview_counts_what_changes() {
	let crew = Crew::new();
	let two = Draft::first( L , "list" , json!( [ manager( ONE ) , member( OTHER , "change" ) ] ) );
	crew.save( ONE , &two , &[ ( ONE , 2 ) , ( OTHER , 2 ) ] ).unwrap();
	crew.seal( ONE , "a" , A , 1 , None );
	crew.seal( ONE , "ours" , B , 1 , Some( &two ) );
	for ( by , id ) in [ ( "page one" , "b" ) , ( "page other" , "c" ) ] {
		let input = json!( { "collection": "boards" , "id": id , "data": {} } );
		crew.host().send_as( by , "docs.create" , &input ).unwrap();
	}
	let follows = |one: Reaches , other: Reaches| {
		let access = |host| Access { host , keys: Reaches::Chosen };
		let each = HashMap::from( [ ( ONE , access( one ) ) , ( OTHER , access( other ) ) ] );
		Follows::new( each , access( Reaches::Chosen ) )
	};
	let instance = &crew.host().instance;
	let count = |old: &Follows , new: &Follows| {
		let found = crate::docs::preview( instance , old , new ).unwrap();
		let sum = |part: fn( &crate::docs::Moves ) -> u64| found.values().map( part ).sum::<u64>();
		[ sum( |one| one.closes ) , sum( |one| one.opens ) , sum( |one| one.shuts ) ]
	};
	let ( usual , all ) =
		( follows( Reaches::Chosen , Reaches::Chosen ) , follows( Reaches::All , Reaches::All ) );
	assert_eq!( count( &usual , &usual ) , [ 0 , 0 , 0 ] );
	assert_eq!( count( &usual , &all ) , [ 0 , 2 , 0 ] );
	assert_eq!( count( &all , &usual ) , [ 0 , 0 , 2 ] );
	// Only what nobody else has.
	assert_eq!( count( &usual , &follows( Reaches::All , Reaches::Chosen ) ) , [ 0 , 1 , 0 ] );
	assert_eq!( count( &all , &follows( Reaches::All , Reaches::None ) ) , [ 1 , 0 , 1 ] );
	assert_eq!( count( &usual , &follows( Reaches::None , Reaches::None ) ) , [ 2 , 0 , 0 ] );
}
