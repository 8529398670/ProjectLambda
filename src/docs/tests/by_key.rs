//! End-to-end docs that a request with an API key opens and changes.

use serde_json::Map;

use super::lists::{ Crew , Draft , L , manager , member , text_of };
use super::sealed::{ A , B };
use super::*;
use crate::api_keys::Opener;
use crate::encryption::{ ApiSecret , BoxPublicKey , Statement , SubkeyOf , hash_text , seal_subkey };
use crate::pick::{ Access as Picked , Follows , Reaches };
use crate::store::{ KEY_SUBKEYS , RIGHTS , RIGHTS_LISTS };

/// The API key of these tests.
pub const SCRIPT: Uuid = Uuid( [ 90; 16 ] );

/// What a request has that comes with this secret.
pub fn opener( secret: u8 ) -> Opener {
	Opener::new( SCRIPT , ApiSecret::new( [ secret; 32 ] ) , false )
}

impl Crew {
	fn signed( &self , text: &str , statement: fn( &str ) -> Statement ) -> Value {
		json!( { "text": text , "signature": text_of( &self.keys[ &ONE ].sign( &statement( text ) ) ) } )
	}

	/// What an account signs for the script, with the public halves of this secret.
	fn right( &self , collections: &Value , secret: u8 ) -> String {
		let opener = opener( secret );
		json!( {
			"id": SCRIPT.to_string() , "kind": "key" , "account": ONE.to_string() ,
			"sign": text_of( opener.sign_key().public().as_bytes() ) ,
			"box": text_of( opener.box_key().public().as_bytes() ) ,
			"collections": collections ,
		})
		.to_string()
	}

	fn list_of( &self , rights: &Map<String , Value> ) -> String {
		let found = self.rights()[ "list" ].take();
		let ( number , previous ) = match found[ "text" ].as_str() {
			Some( text ) => {
				let list: Value = serde_json::from_str( text ).unwrap();
				( list[ "number" ].as_u64().unwrap() + 1 , Some( hash_text( text ) ) )
			}
			None => ( 1 , None ) ,
		};
		json!( { "account": ONE.to_string() , "number": number , "previous": previous , "rights": rights } )
			.to_string()
	}

	pub( super ) fn rights( &self ) -> Value {
		self.host().send( "rights.read" , &json!( {} ) ).unwrap()
	}

	/// Signs what the script can open, as a browser does it.
	pub( super ) fn grant( &self , collections: &Value ) -> Result<Value , Failure> {
		let text = self.right( collections , 9 );
		let rights = Map::from_iter( [ ( SCRIPT.to_string() , hash_text( &text ).into() ) ] );
		self.host().send(
			"rights.save" ,
			&json!( {
				"key_number": 2 , "rights": [ self.signed( &text , Statement::account_right ) ] ,
				"list": [ self.signed( &self.list_of( &rights ) , Statement::account_rights ) ] ,
			}) ,
		)
	}

	fn grant_none( &self ) -> Result<Value , Failure> {
		let list = self.signed( &self.list_of( &Map::new() ) , Statement::account_rights );
		self.host().send( "rights.save" , &json!( { "key_number": 2 , "list": [ list ] } ) )
	}

	/// Seals all that the host says the script does not have yet, and gives how much that is.
	pub( super ) fn give_script( &self ) -> usize {
		let mut all = Vec::new();
		for one in self.rights()[ "rights" ].as_array().unwrap() {
			let right: Value = serde_json::from_str( one[ "text" ].as_str().unwrap() ).unwrap();
			let raw = URL_SAFE_NO_PAD.decode( right[ "box" ].as_str().unwrap() ).unwrap();
			let to = BoxPublicKey::read( &raw ).unwrap();
			for wanted in one[ "wanted" ].as_array().unwrap() {
				let id = wanted.get( "account" ).or( wanted.get( "list" ) ).unwrap();
				let whose: Uuid = id.as_str().unwrap().parse().unwrap();
				let number = wanted[ "number" ].as_u64().unwrap();
				for collection in wanted[ "collections" ].as_array().unwrap() {
					let item = collection.as_str().unwrap().parse().unwrap();
					let of = SubkeyOf { key: SCRIPT , whose , number , item };
					let sealed = text_of( &seal_subkey( &to , of , &[ whose.0[ 0 ]; 32 ] ) );
					all.push( json!( {
						"key": SCRIPT.to_string() , "whose": whose.to_string() , "number": number ,
						"item": item.to_string() , "sealed": sealed ,
					}));
				}
			}
		}
		let input = json!( { "key_number": 2 , "subkeys": all } );
		self.host().send( "rights.save" , &input ).unwrap();
		all.len()
	}

	fn follow( &self , keys: Reaches ) {
		let each = [ ( ONE , Picked { host: Reaches::Chosen , keys } ) ].into();
		let others = Picked { host: Reaches::Chosen , keys: Reaches::Chosen };
		self.host().instance.set_follows( Follows::new( each , others ) );
		self.host().people.close_keys( &self.host().instance ).unwrap();
	}

	pub( super ) fn cards_id( &self ) -> String {
		self.shell.cards.to_string()
	}

	fn subkeys( &self ) -> usize {
		let count = |tx: &Tx| Ok( tx.places( KEY_SUBKEYS , &[] , None , 100 )?.len() );
		self.host().instance.database.view( count ).unwrap()
	}

	fn get_as( &self , who: &str , id: &str ) -> Result<Value , Failure> {
		self.card( who , "docs.get" , id , &json!( {} ) )
	}

	pub( super ) fn set_as( &self , who: &str , id: &str , n: u64 ) -> Result<Value , Failure> {
		self.card( who , "docs.set" , id , &json!( { "fields": { "n": n } } ) )
	}
}

/// The owner of the crew with a doc, one in a list, and an API key.
pub( super ) fn crew() -> ( Crew , Draft ) {
	let crew = Crew::new();
	crew.host().people.set_test_key( SCRIPT , Some( ONE ) );
	crew.follow( Reaches::Chosen );
	crew.seal( ONE , "a" , A , 1 , None );
	let list = Draft::first( L , "list" , json!( [ manager( ONE ) , member( OTHER , "change" ) ] ) );
	crew.save( ONE , &list , &[ ( ONE , 2 ) , ( OTHER , 2 ) ] ).unwrap();
	crew.seal( ONE , "b" , B , 1 , Some( &list ) );
	( crew , list )
}

#[ test ]
fn a_key_opens_what_its_account_signed() {
	let ( crew , _ ) = crew();
	// Nothing is signed yet.
	assert_eq!( code( crew.get_as( "key one" , "a" ) ) , "no_key" );
	assert_eq!( code( crew.set_as( "key one" , "a" , 5 ) ) , "end_to_end" );

	// It is for another collection only.
	let reports = crew.host().instance.collections.find( "reports" ).unwrap().id.to_string();
	crew.grant( &json!( { reports: "change" } ) ).unwrap();
	crew.give_script();
	assert_eq!( code( crew.get_as( "key one" , "a" ) ) , "no_key" );

	crew.grant( &json!( { crew.cards_id(): "read" } ) ).unwrap();
	assert_eq!( code( crew.get_as( "key one" , "a" ) ) , "no_key" , "nothing is sealed for it yet" );
	assert!( crew.give_script() >= 2 );
	assert_eq!( crew.give_script() , 0 );
	for id in [ "a" , "b" ] {
		let found = crew.get_as( "key one" , id ).unwrap();
		assert_eq!( found[ "data" ] , json!( { "n": 1 , "t": id } ) );
		assert_eq!( code( crew.set_as( "key one" , id , 5 ) ) , "key_not_allowed" , "it only reads" );
		assert_eq!( code( crew.get_as( "thief one" , id ) ) , "no_key" );
	}

	crew.grant( &json!( { crew.cards_id(): "change" } ) ).unwrap();
	crew.give_script();
	for id in [ "a" , "b" ] {
		crew.set_as( "key one" , id , 5 ).unwrap();
		assert_eq!( crew.get_as( "key one" , id ).unwrap()[ "data" ][ "n" ] , json!( 5 ) );
		assert_eq!( code( crew.set_as( "thief one" , id , 6 ) ) , "end_to_end" );
		// A page gets it sealed, with what the account signed beside it.
		let shown = crew.get_as( "page one" , id ).unwrap();
		assert!( shown.get( "data" ).is_none() );
		assert_eq!( shown[ "sealed" ][ "right" ] , json!( SCRIPT.to_string() ) );
	}
	crew.card( "key one" , "docs.create" , "c" , &json!( { "data": { "n": 7 } } ) ).unwrap();
	assert_eq!( crew.get_as( "key one" , "c" ).unwrap()[ "data" ] , json!( { "n": 7 } ) );
}

#[ test ]
fn a_lambda_that_a_key_calls_only_adds() {
	let ( crew , _ ) = crew();
	let create = |id| crew.card( "helper one" , "docs.create" , id , &json!( { "data": { "n": 7 } } ) );
	assert_eq!( code( create( "c" ) ) , "end_to_end" , "nothing is signed yet" );
	crew.grant( &json!( { crew.cards_id(): "read" } ) ).unwrap();
	crew.give_script();
	assert!( create( "c" ).is_err() , "the key only reads" );

	crew.grant( &json!( { crew.cards_id(): "change" } ) ).unwrap();
	crew.give_script();
	create( "c" ).unwrap();
	assert_eq!( crew.get_as( "key one" , "c" ).unwrap()[ "data" ] , json!( { "n": 7 } ) );
	for id in [ "a" , "b" , "c" ] {
		assert_eq!( code( crew.get_as( "helper one" , id ) ) , "no_key" );
		assert!( crew.set_as( "helper one" , id , 8 ).is_err() );
		assert!( crew.card( "helper one" , "docs.delete" , id , &json!( {} ) ).is_err() );
	}
	assert_eq!( crew.get_as( "key one" , "c" ).unwrap()[ "data" ][ "n" ] , json!( 7 ) );
}

#[ test ]
fn whoever_has_the_disk_cannot_use_a_key() {
	let ( crew , _ ) = crew();
	crew.grant( &json!( { crew.cards_id(): "read" } ) ).unwrap();
	crew.give_script();
	// The thief writes public halves of their own, and then a list that has them.
	let database = &crew.host().instance.database;
	let write = |bucket: crate::store::Bucket , place: Uuid , text: &str| {
		let kept = json!( { "text": text , "signature": "AAAA" , "key_number": 2 } );
		database.update( |tx| tx.replace( bucket , place.as_bytes() , &kept ) ).unwrap();
	};
	let text = crew.right( &json!( "all" ) , 8 );
	let rights = Map::from_iter( [ ( SCRIPT.to_string() , hash_text( &text ).into() ) ] );
	let list = crew.list_of( &rights );
	write( RIGHTS , SCRIPT , &text );
	assert_eq!( code( crew.get_as( "thief one" , "a" ) ) , "no_key" );
	assert_eq!( code( crew.get_as( "key one" , "a" ) ) , "no_key" );
	write( RIGHTS_LISTS , ONE , &list );
	assert_eq!( code( crew.get_as( "thief one" , "a" ) ) , "no_key" );
	assert_eq!( code( crew.set_as( "thief one" , "a" , 6 ) ) , "end_to_end" );
}

#[ test ]
fn what_an_account_cannot_sign() {
	let ( crew , _ ) = crew();
	let all = json!( { crew.cards_id(): "change" } );
	crew.grant( &all ).unwrap();
	let save = |more: Value| code( crew.host().send( "rights.save" , &more ) );
	let list_with = |text: &str| {
		let rights = Map::from_iter( [ ( SCRIPT.to_string() , hash_text( text ).into() ) ] );
		crew.signed( &crew.list_of( &rights ) , Statement::account_rights )
	};
	let right = |text: &str| crew.signed( text , Statement::account_right );

	// The public halves of a key stay what they are.
	let other = crew.right( &all , 8 );
	let input = json!( { "key_number": 2 , "rights": [ right( &other ) ] , "list": [ list_with( &other ) ] } );
	assert_eq!( save( input ) , "bad_input" );
	let same = crew.right( &all , 9 );
	assert_eq!( save( json!( { "key_number": 2 , "rights": [ right( &same ) ] } ) ) , "bad_input" );
	let old = json!( { "key_number": 1 , "rights": [ right( &same ) ] , "list": [ list_with( &same ) ] } );
	assert_eq!( save( old ) , "changed" );
	let mut forged = list_with( &same );
	forged[ "signature" ] = right( &same )[ "signature" ].clone();
	assert_eq!( save( json!( { "key_number": 2 , "list": [ forged ] } ) ) , "bad_signature" );
	let input = json!( { "key_number": 2 , "list": [ list_with( "another text" ) ] } );
	assert_eq!( save( input ) , "bad_input" );
	// Nobody else signs for this account, nor for its key.
	let input = json!( { "key_number": 2 , "rights": [ right( &same ) ] , "list": [ list_with( &same ) ] } );
	assert_eq!( code( crew.host().send_as( "page other" , "rights.save" , &input ) ) , "bad_signature" );
	crew.host().people.set_test_key( SCRIPT , None );
	assert_eq!( save( input ) , "not_found" );
}

#[ test ]
fn new_keys_and_lists_while_no_browser_is_open() {
	let ( crew , list ) = crew();
	crew.grant( &json!( { crew.cards_id(): "change" } ) ).unwrap();
	crew.give_script();
	// Somebody goes, and the list has a new secret that nobody sealed for the script yet.
	let next = list.next( json!( [ manager( ONE ) ] ) , true );
	crew.save( ONE , &next , &[ ( ONE , 2 ) ] ).unwrap();
	assert_eq!( crew.get_as( "key one" , "b" ).unwrap()[ "data" ][ "n" ] , json!( 1 ) );
	crew.set_as( "key one" , "b" , 2 ).unwrap();
	crew.seal( ONE , "b" , B , 3 , Some( &next ) );
	assert_eq!( code( crew.get_as( "key one" , "b" ) ) , "no_key" );
	assert_eq!( crew.give_script() , 1 );
	assert_eq!( crew.get_as( "key one" , "b" ).unwrap()[ "data" ][ "n" ] , json!( 3 ) );

	// Whoever manages a list says whether keys open its docs.
	let keys = |who: &str , allowed: bool| {
		let input = json!( { "list": L.to_string() , "allowed": allowed } );
		code( crew.host().send_as( who , "lists.keys" , &input ) )
	};
	assert_eq!( keys( "page other" , false ) , "not_allowed" );
	assert_eq!( keys( "page one" , false ) , "" );
	assert_eq!( code( crew.get_as( "key one" , "b" ) ) , "no_key" );
	assert_eq!( code( crew.set_as( "key one" , "b" , 4 ) ) , "end_to_end" );
	assert_eq!( crew.give_script() , 0 );
	assert_eq!( crew.get_as( "key one" , "a" ).unwrap()[ "data" ][ "n" ] , json!( 1 ) );
	assert_eq!( keys( "page one" , true ) , "" );
	assert!( crew.give_script() > 0 );
	assert_eq!( crew.get_as( "key one" , "b" ).unwrap()[ "data" ][ "n" ] , json!( 3 ) );
}

#[ test ]
fn a_key_ends_and_leaves_nothing_that_nobody_signed() {
	let ( crew , _ ) = crew();
	crew.grant( &json!( { crew.cards_id(): "change" } ) ).unwrap();
	crew.give_script();
	crew.set_as( "key one" , "a" , 5 ).unwrap();
	let people = &crew.host().people;
	people.set_test_key( SCRIPT , None );
	people.close_keys( &crew.host().instance ).unwrap();
	assert_eq!( crew.subkeys() , 0 );
	assert_eq!( code( crew.get_as( "key one" , "a" ) ) , "no_key" );
	// Its last change would count no more, so the account signs the doc first.
	let found = crew.rights();
	assert_eq!( found[ "rights" ] , json!( [] ) );
	assert_eq!( found[ "ended" ] , json!( [ { "id": SCRIPT.to_string() , "is_used": true } ] ) );
	assert_eq!( found[ "docs" ].as_array().unwrap().len() , 1 );
	assert_eq!( found[ "docs" ][ 0 ][ "id" ] , json!( "a" ) );
	assert_eq!( code( crew.grant_none() ) , "changed" );
	crew.seal( ONE , "a" , A , 3 , None );
	assert_eq!( crew.rights()[ "ended" ][ 0 ][ "is_used" ] , json!( false ) );
	// A list goes along without new rights, also when it says that there are none.
	crew.follow( Reaches::None );
	crew.grant_none().unwrap();
	assert_eq!( crew.rights()[ "ended" ] , json!( [] ) );
}

#[ test ]
fn the_pick_of_the_owner_closes_keys() {
	let ( crew , _ ) = crew();
	let all = json!( { crew.cards_id(): "change" } );
	crew.grant( &all ).unwrap();
	crew.give_script();
	assert!( crew.subkeys() > 0 );
	crew.follow( Reaches::None );
	assert_eq!( crew.subkeys() , 0 );
	assert_eq!( code( crew.get_as( "key one" , "a" ) ) , "no_key" );
	assert_eq!( crew.rights()[ "rights" ] , json!( [] ) );
	assert_eq!( code( crew.grant( &all ) ) , "pick_not_allowed" );
	crew.follow( Reaches::Chosen );
	crew.give_script();
	assert_eq!( crew.get_as( "key one" , "a" ).unwrap()[ "data" ][ "n" ] , json!( 1 ) );
}

/// Everything that this process can write, looked through for some bytes.
#[ cfg( target_os = "linux" ) ]
fn in_memory( hidden: &[ [ u8; 32 ] ] ) -> usize {
	use std::io::{ Read as _ , Seek as _ , SeekFrom };

	let maps = fs::read_to_string( "/proc/self/maps" ).unwrap();
	let mut memory = fs::File::open( "/proc/self/mem" ).unwrap();
	let mut count = 0;
	for line in maps.lines().filter( |line| line.contains( " rw" ) ) {
		let ( from , to ) = line.split_once( ' ' ).unwrap().0.split_once( '-' ).unwrap();
		let from = u64::from_str_radix( from , 16 ).unwrap();
		let size = u64::from_str_radix( to , 16 ).unwrap() - from;
		let mut bytes = vec![ 0; usize::try_from( size ).unwrap() ];
		if memory.seek( SeekFrom::Start( from ) ).is_err() || memory.read_exact( &mut bytes ).is_err() {
			continue;
		}
		for part in bytes.windows( 32 ) {
			let is_one = |one: &[ u8; 32 ]| {
				part.iter().zip( one ).all( |( byte , other )| byte ^ 0xA5 == *other )
			};
			count += usize::from( hidden.iter().any( is_one ) );
		}
		bytes.fill( 0 );
	}
	count
}

/// This looks at the memory of the whole process, so it runs by itself.
#[ cfg( target_os = "linux" ) ]
#[ test ]
#[ ignore = "it looks through all of the memory" ]
fn a_request_leaves_no_keys_in_memory() {
	let ( crew , _ ) = crew();
	crew.grant( &json!( { crew.cards_id(): "change" } ) ).unwrap();
	crew.give_script();
	// They are never here as they are, so that this finds only what a request left.
	let hidden = [ [ ONE.0[ 0 ] ^ 0xA5; 32 ] , [ 9 ^ 0xA5; 32 ] ];
	let before = in_memory( &hidden );
	for _ in 0..20 {
		crew.get_as( "key one" , "a" ).unwrap();
		crew.set_as( "key one" , "a" , 5 ).unwrap();
	}
	let after = in_memory( &hidden );
	assert!( after <= before , "{before} before, {after} after" );
}
