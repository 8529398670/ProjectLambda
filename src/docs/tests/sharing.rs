//! Groups, where new docs go, and what the browsers of managers have to do.

use std::collections::BTreeMap;

use super::lists::{ Crew , Draft , G , L , M , manager , member , name_of };
use super::sealed::A;
use super::*;
use crate::lists::text::Can;

const EVERYBODY: [ Uuid; 4 ] = [ ONE , OTHER , THREE , FOUR ];

/// A small generator of numbers that are the same each time.
struct Dice( u64 );

impl Dice {
	fn below( &mut self , most: usize ) -> usize {
		self.0 ^= self.0 << 13;
		self.0 ^= self.0 >> 7;
		self.0 ^= self.0 << 17;
		usize::try_from( self.0 % most as u64 ).unwrap()
	}
}

fn group( id: Uuid , can: &str ) -> Value {
	json!( { "group": id.to_string() , "can": can } )
}

impl Crew {
	/// Saves a version with keys for everybody on it who has some.
	pub( super ) fn save_all( &self , by: Uuid , draft: &Draft , groups: &[ ( Uuid , u64 ) ] ) {
		let accounts = [ ONE , OTHER , THREE ].map( |id| ( id , 2 ) );
		let text = draft.members.to_string();
		let on = |( id , _ ): &( Uuid , u64 )| text.contains( &id.to_string() );
		let keys: Vec<_> =
			accounts.into_iter().chain( groups.iter().copied() ).filter( on ).collect();
		self.save( by , draft , &keys ).unwrap();
	}

	pub( super ) fn on( &self , by: Uuid , verb: &str , input: &Value ) -> Result<Value , Failure> {
		self.host().send_as( name_of( by ) , verb , input )
	}

	pub( super ) fn board( &self , by: Uuid , id: &str , more: &Value ) -> Result<Value , Failure> {
		let mut input = json!( { "collection": "boards" , "id": id , "data": { "n": 1 } } );
		for ( name , value ) in more.as_object().unwrap() {
			input[ name ] = value.clone();
		}
		self.on( by , "docs.create" , &input )
	}

	/// What somebody can do with a board: nothing, `read`, `add` or `change`.
	pub( super ) fn can( &self , by: Uuid , id: &str ) -> &'static str {
		let on = |more: Value| {
			let mut input = json!( { "collection": "boards" , "id": id } );
			for ( name , value ) in more.as_object().unwrap() {
				input[ name ] = value.clone();
			}
			input
		};
		let got = self.on( by , "docs.get" , &on( json!( {} ) ) );
		let ( mut cursor , mut is_listed ) = ( Value::Null , false );
		loop {
			let input = json!( { "collection": "boards" , "cursor": cursor } );
			let part = self.on( by , "docs.query" , &input ).unwrap();
			is_listed |=
				part[ "items" ].as_array().unwrap().iter().any( |one| one[ "id" ] == json!( id ) );
			cursor = part[ "next" ].clone();
			if cursor.as_str().is_none_or( str::is_empty ) {
				break;
			}
		}
		assert_eq!( got.is_ok() , is_listed , "{id}" );
		if let Err( error ) = got {
			assert_eq!( error.code , "not_found" );
			let set = self.on( by , "docs.set" , &on( json!( { "fields": { "n": 2 } } ) ) );
			assert_eq!( code( set ) , "not_found" );
			return "";
		}
		let set = self.on( by , "docs.set" , &on( json!( { "fields": { "n": 2 } } ) ) );
		let added =
			self.on( by , "docs.add_to_list" , &on( json!( { "field": "log" , "items": [ 1 ] } ) ) );
		match ( set , added ) {
			( Ok( _ ) , Ok( _ ) ) => "change" ,
			( Err( error ) , Ok( _ ) ) if error.code == "add_only" => "add" ,
			( Err( one ) , Err( other ) ) if one.code == "read_only" && other.code == "read_only" => {
				"read"
			}
			other => panic!( "{other:?}" ) ,
		}
	}

	fn settings( &self , name: &str , more: &str ) {
		let text = format!( "name: {name}\n{more}" );
		let instance = &self.host().instance;
		let old = instance.collections.find( name ).unwrap();
		instance.collections.change( &old , &text , &instance.database ).unwrap().unwrap();
	}
}

#[ test ]
fn new_docs_go_where_the_collection_says() {
	let crew = Crew::new();
	for who in [ OTHER , THREE ] {
		crew.host().people.limit_test_storage( who , 1_000_000 );
	}
	crew.host().people.set_test_role( OTHER , crate::people::Rank::User );
	crew.host().people.set_test_role( THREE , crate::people::Rank::User );
	let friends = Draft::first( G , "group" , json!( [ manager( ONE ) , member( OTHER , "change" ) ] ) );
	crew.save_all( ONE , &friends , &[] );
	crew.settings( "boards" , "new_docs: {encryption: host-readable, seen_by: group}" );
	assert_eq!( code( crew.board( ONE , "none" , &json!( {} ) ) ) , "needs_group" );
	assert_eq!( code( crew.board( THREE , "none" , &json!( { "group": "Friends" } ) ) ) , "needs_group" );
	crew.board( OTHER , "ours" , &json!( { "group": "Friends" } ) ).unwrap();
	crew.board( OTHER , "seen" , &json!( { "group": G.to_string() , "others_can": "read" } ) )
		.unwrap();
	crew.board( OTHER , "log" , &json!( { "group": "Friends" , "others_can": "add" } ) ).unwrap();
	let can = |id| [ ONE , OTHER , THREE ].map( |who| crew.can( who , id ) );
	assert_eq!( can( "ours" ) , [ "change" , "change" , "" ] );
	assert_eq!( can( "seen" ) , [ "read" , "change" , "" ] );
	assert_eq!( can( "log" ) , [ "add" , "change" , "" ] );
	// A lambda does the same for whoever calls it, and shows what they may do.
	let input = json!( { "collection": "boards" , "id": "made" , "data": {} , "group": "Friends" , "others_can": "read" } );
	crew.host().send_as( "lambda other" , "docs.create" , &input ).unwrap();
	let shown = crew.host().send_as(
		"lambda one" ,
		"docs.get" ,
		&json!( { "collection": "boards" , "id": "made" } ) ,
	);
	assert_eq!( shown.unwrap()[ "can" ] , "read" );

	crew.settings(
		"boards" ,
		"new_docs: {encryption: host-readable, seen_by: group, group: Friends, others_can: read}" ,
	);
	crew.board( OTHER , "usual" , &json!( {} ) ).unwrap();
	assert_eq!( can( "usual" ) , [ "read" , "change" , "" ] );

	crew.settings( "boards" , "new_docs: {encryption: host-readable, seen_by: everyone}" );
	assert_eq!( code( crew.board( OTHER , "all" , &json!( {} ) ) ) , "needs_group" );
	let id = crate::lists::everyone_of( crew.host().instance.id );
	let all = Draft::first( id , "group" , json!( [ manager( ONE ) ] ) );
	assert_eq!(
		code( crew.save(
			OTHER ,
			&Draft { members: json!( [ manager( OTHER ) ] ) , ..all.clone() } ,
			&[ ( OTHER , 2 ) ]
		)) ,
		"not_allowed"
	);
	crew.save_all( ONE , &all , &[] );
	crew.board( OTHER , "all" , &json!( {} ) ).unwrap();
	// Also for somebody whom no browser has put into the group yet.
	assert_eq!( EVERYBODY.map( |who| crew.can( who , "all" ) ) , [ "read" , "change" , "read" , "read" ] );
	crew.board( OTHER , "wiki" , &json!( { "others_can": "change" } ) ).unwrap();
	assert_eq!( EVERYBODY.map( |who| crew.can( who , "wiki" ) ) , [ "change"; 4 ] );

	crew.settings( "boards" , "can_add: [admin, Friends]\nnew_docs: {encryption: host-readable}" );
	// Anybody can call a group of their own the same. It lets nobody in.
	let own = Draft::first( M , "group" , json!( [ manager( THREE ) ] ) );
	crew.save_all( THREE , &own , &[] );
	for ( who , want ) in [ ( ONE , true ) , ( OTHER , true ) , ( THREE , false ) , ( FOUR , false ) ] {
		let made = crew.board( who , &format!( "by-{}" , name_of( who ).replace( ' ' , "-" ) ) , &json!( {} ) );
		assert_eq!( made.is_ok() , want , "{}" , name_of( who ) );
	}
}

#[ test ]
fn sharing_giving_away_and_leaving() {
	let crew = Crew::new();
	for who in [ OTHER , THREE ] {
		crew.host().people.limit_test_storage( who , 1_000_000 );
	}
	crew.board( ONE , "a" , &json!( {} ) ).unwrap();
	let first = Draft::first( L , "list" , json!( [ manager( ONE ) , member( OTHER , "add" ) ] ) );
	let to =
		|list: Uuid| json!( { "collection": "boards" , "id": "a" , "list": list.to_string() } );
	assert_eq!( code( crew.on( ONE , "docs.move" , &to( L ) ) ) , "changed" );
	crew.save_all( ONE , &first , &[] );
	let before =
		crew.on( ONE , "docs.get" , &json!( { "collection": "boards" , "id": "a" } ) ).unwrap();
	crew.on( ONE , "docs.move" , &to( L ) ).unwrap();
	let after =
		crew.on( ONE , "docs.get" , &json!( { "collection": "boards" , "id": "a" } ) ).unwrap();
	assert_eq!( ( &before[ "data" ] , before[ "list" ].is_null() ) , ( &after[ "data" ] , true ) );
	assert_eq!( after[ "list" ][ "id" ] , json!( L.to_string() ) );
	assert_eq!( crew.can( OTHER , "a" ) , "add" );
	// Whoever has it from somebody else does not decide who sees it, nor whose it is.
	let own = Draft::first( M , "list" , json!( [ manager( OTHER ) ] ) );
	crew.save_all( OTHER , &own , &[] );
	assert_eq!( code( crew.on( OTHER , "docs.move" , &to( M ) ) ) , "not_allowed" );
	let give =
		|to: Uuid| json!( { "collection": "boards" , "id": "a" , "account": to.to_string() } );
	assert_eq!( code( crew.on( OTHER , "docs.give" , &give( OTHER ) ) ) , "not_allowed" );
	assert_eq!( code( crew.on( ONE , "docs.give" , &give( THREE ) ) ) , "bad_input" );
	crew.on( ONE , "docs.give" , &give( OTHER ) ).unwrap();
	let owner =
		crew.on( ONE , "docs.get" , &json!( { "collection": "boards" , "id": "a" } ) ).unwrap();
	assert_eq!( owner[ "owner" ] , json!( OTHER.to_string() ) );

	// Somebody takes themself off, a viewer too, and does nothing else with it.
	crew.host().people.set_test_role( OTHER , crate::people::Rank::Viewer );
	let raised = first.next( json!( [ manager( ONE ) , member( OTHER , "change" ) ] ) , false );
	assert_eq!( code( crew.save( OTHER , &raised , &[] ) ) , "not_allowed" );
	let left = first.next( json!( [ manager( ONE ) ] ) , false );
	crew.save( OTHER , &left , &[] ).unwrap();
	assert_eq!( crew.can( OTHER , "a" ) , "" );
	assert_eq!( code( crew.save( OTHER , &Draft { id: G , ..own } , &[ ( OTHER , 2 ) ] ) ) , "read_only" );
	let due = crew.on( ONE , "lists.due" , &json!( {} ) ).unwrap();
	assert_eq!(
		( &due[ "items" ][ 0 ][ "id" ] , due[ "items" ][ 0 ][ "due" ].is_string() ) ,
		( &json!( L.to_string() ) , true )
	);
}

#[ test ]
fn groups_have_names() {
	let crew = Crew::new();
	for who in [ OTHER , THREE ] {
		crew.host().people.set_test_role( who , crate::people::Rank::User );
	}
	let friends = Draft::first( G , "group" , json!( [ manager( OTHER ) , member( THREE , "read" ) ] ) );
	crew.save_all( OTHER , &friends , &[] );
	let names = |who , all: bool| {
		let found = crew.on( who , "groups.list" , &json!( { "all": all } ) ).unwrap();
		let shown = |one: &Value| format!( "{} {} {}" , one[ "name" ] , one[ "can" ] , one[ "manages" ] );
		found[ "items" ].as_array().unwrap().iter().map( shown ).collect::<Vec<_>>()
	};
	assert_eq!( names( THREE , false ) , [ r#""Friends" "read" false"# ] );
	assert_eq!(
		( names( ONE , false ).len() , names( ONE , true ) ) ,
		( 0 , vec![ r#""Friends" null false"#.to_owned() ] )
	);
	assert_eq!( code( crew.on( THREE , "groups.list" , &json!( { "all": true } ) ) ) , "role_too_low" );
	let rename = |name: &str| json!( { "id": G.to_string() , "name": name } );
	assert_eq!( code( crew.on( THREE , "groups.rename" , &rename( "Mine" ) ) ) , "not_allowed" );
	assert_eq!( code( crew.on( FOUR , "groups.rename" , &rename( "Mine" ) ) ) , "not_found" );
	assert_eq!( code( crew.on( OTHER , "groups.rename" , &rename( " " ) ) ) , "bad_input" );
	crew.on( OTHER , "groups.rename" , &rename( "Family" ) ).unwrap();
	crew.on( ONE , "groups.rename" , &rename( "Family Two" ) ).unwrap();
	let find = |who , input: Value| {
		let found = crew.on( who , "people.find" , &input ).unwrap();
		found[ "items" ]
			.as_array()
			.unwrap()
			.iter()
			.map( |one| one[ "name" ].to_string() )
			.collect::<Vec<_>>()
	};
	assert_eq!( find( THREE , json!( { "text": "famil" } ) ) , [ r#""Family Two""# ] );
	assert_eq!( find( FOUR , json!( { "text": "famil" } ) ) , [ ""; 0 ] );
	assert_eq!(
		find( FOUR , json!( { "ids": [ OTHER.to_string() , G.to_string() ] } ) ) ,
		[ r#""Test""# ]
	);

	crew.board( OTHER , "a" , &json!( { "group": "Family Two" , "others_can": "read" } ) ).unwrap();
	assert_eq!(
		code( crew.on( OTHER , "groups.delete" , &json!( { "id": G.to_string() } ) ) ) ,
		"bad_list"
	);
	crew.on( OTHER , "docs.delete" , &json!( { "collection": "boards" , "id": "a" } ) ).unwrap();
	crew.on( OTHER , "docs.purge" , &json!( { "collection": "boards" , "id": "a" } ) ).unwrap();
	crew.on( OTHER , "groups.delete" , &json!( { "id": G.to_string() } ) ).unwrap();
	assert_eq!( names( OTHER , false ) , [ ""; 0 ] );
	assert_eq!( code( crew.board( OTHER , "b" , &json!( { "group": G.to_string() } ) ) ) , "needs_group" );
	assert_eq!(
		code( crew.save( OTHER , &friends.next( json!( [ manager( OTHER ) ] ) , false ) , &[] ) ) ,
		"bad_list"
	);
}

#[ test ]
fn whoever_leaves_changes_nothing_for_the_others() {
	let crew = Crew::new();
	let more = |name: Value , members: &[ Uuid ] , key: &str| {
		let keys: Vec<_> = members
			.iter()
			.map( |id| json!( { "member": id.to_string() , "number": 2 , "key": key } ) )
			.collect();
		json!( { "name": name , "keys": keys } )
	};
	let key_of = |who: Uuid| crew.read( who , G )[ "keys" ].clone();
	let all = json!( [ manager( ONE ) , member( OTHER , "read" ) , member( THREE , "read" ) ] );
	let first = Draft::first( G , "group" , all );
	crew.save( ONE , &first , &[ ( ONE , 2 ) , ( OTHER , 2 ) , ( THREE , 2 ) ] ).unwrap();
	let before = key_of( ONE );
	assert!( before.to_string().contains( "AAAA" ) , "{before}" );
	// Somebody takes themself off, and brings a name or a key for one who stays.
	let without = first.next( json!( [ manager( ONE ) , member( THREE , "read" ) ] ) , false );
	for ( name , members ) in [ ( json!( "Mine now" ) , &[][ .. ] ) , ( Value::Null , &[ ONE ][ .. ] ) ] {
		let input = more( name , members , "BBBB" );
		assert_eq!( code( crew.save_with( OTHER , &without , &[] , &input ) ) , "not_allowed" );
	}
	crew.save_with( OTHER , &without , &[] , &more( Value::Null , &[] , "" ) ).unwrap();
	// Whoever manages it cannot replace a key that somebody has either.
	let last = without.next( json!( [ manager( ONE ) , manager( THREE ) ] ) , false );
	crew.save_with( ONE , &last , &[] , &more( Value::Null , &[ ONE , THREE ] , "BBBB" ) ).unwrap();
	assert_eq!( key_of( ONE ) , before );
	assert!( !key_of( THREE ).to_string().contains( "BBBB" ) );
}

#[ test ]
fn nobody_gets_in_the_way_of_a_list() {
	let crew = Crew::new();
	for who in [ OTHER , THREE ] {
		crew.host().people.set_test_role( who , crate::people::Rank::User );
		crew.host().people.limit_test_storage( who , 1_000_000 );
	}
	// Two groups with one name mean none, unless an admin named one of them.
	let theirs = Draft::first( G , "group" , json!( [ manager( THREE ) , member( OTHER , "change" ) ] ) );
	crew.save_all( THREE , &theirs , &[] );
	let by_name = json!( { "group": "Friends" , "others_can": "read" } );
	assert_eq!( code( crew.board( OTHER , "a" , &by_name ) ) , "needs_group" );
	crew.board( THREE , "own" , &by_name ).unwrap();
	let id = json!( { "group": G.to_string() , "others_can": "read" } );
	let made = crew.board( OTHER , "a" , &id ).unwrap();
	let real = Draft::first( M , "group" , json!( [ manager( ONE ) , member( OTHER , "change" ) ] ) );
	crew.save_all( ONE , &real , &[] );
	crew.board( OTHER , "b" , &by_name ).unwrap();
	assert_eq!( [ ONE , THREE ].map( |who| crew.can( who , "b" ) ) , [ "read" , "" ] );
	let found = crew.on( OTHER , "groups.list" , &json!( {} ) ).unwrap();
	let mut counts: Vec<_> = found[ "items" ]
		.as_array()
		.unwrap()
		.iter()
		.map( |one| ( one[ "id" ] == json!( M.to_string() ) , one[ "is_admins" ] == json!( true ) ) )
		.collect();
	counts.sort_unstable();
	assert_eq!( counts , [ ( false , false ) , ( true , true ) ] );

	// A setting means the group that an admin named, whatever people call their own.
	crew.settings(
		"boards" ,
		"new_docs: {encryption: host-readable, seen_by: group, group: Friends, others_can: read}" ,
	);
	let mine = Uuid( [ 43; 16 ] );
	crew.save_all(
		OTHER ,
		&Draft::first( mine , "group" , json!( [ manager( OTHER ) , manager( THREE ) ] ) ) ,
		&[] ,
	);
	crew.board( OTHER , "set" , &json!( {} ) ).unwrap();
	assert_eq!( [ ONE , THREE ].map( |who| crew.can( who , "set" ) ) , [ "read" , "" ] );
	assert_eq!( code( crew.board( OTHER , "both" , &by_name ) ) , "needs_group" );
	// A group that somebody else named does not count, whoever made it.
	let rename = |name: &str| json!( { "id": mine.to_string() , "name": name } );
	crew.on( OTHER , "groups.rename" , &rename( "Mine" ) ).unwrap();
	crew.board( OTHER , "mine" , &json!( { "group": "Mine" } ) ).unwrap();
	crew.on( THREE , "groups.rename" , &rename( "Theirs" ) ).unwrap();
	assert_eq!( code( crew.board( OTHER , "theirs" , &json!( { "group": "Theirs" } ) ) ) , "needs_group" );

	// The list that the host makes is one and the same, and its UUID cannot be guessed.
	let list = |id: &str| {
		let input = json!( { "collection": "boards" , "id": id } );
		crew.on( OTHER , "docs.get" , &input ).unwrap()[ "list" ][ "id" ].clone()
	};
	assert!( made.is_object() );
	crew.board( OTHER , "c" , &id ).unwrap();
	assert_eq!( list( "a" ) , list( "c" ) );
	assert_ne!( list( "a" ) , list( "b" ) );
	let version = list( "a" ).as_str().unwrap().as_bytes()[ 14 ];
	assert_eq!( version , b'4' );
}

#[ test ]
fn closing_a_doc_is_for_whoever_manages_it() {
	let crew = Crew::new();
	crew.settings( "cards" , "new_docs: {encryption: host-readable}" );
	let list = Draft::first( L , "list" , json!( [ manager( ONE ) , member( OTHER , "change" ) ] ) );
	crew.save_all( ONE , &list , &[] );
	let input = json!( { "collection": "cards" , "id": "a" , "data": { "n": 1 } , "list": L.to_string() } );
	crew.on( ONE , "docs.create" , &input ).unwrap();
	let on = json!( { "collection": "cards" , "id": "a" } );
	let doc = crew.on( OTHER , "docs.get" , &on ).unwrap()[ "uuid" ].as_str().unwrap().parse().unwrap();
	crew.settings( "cards" , "new_docs: {encryption: end-to-end}" );
	assert_eq!( code( crew.put_closing( OTHER , "a" , doc , 2 , Some( &list ) ) ) , "not_allowed" );
	assert_eq!( crew.on( ONE , "docs.get" , &on ).unwrap()[ "revision" ] , 1 );
	crew.put_closing( ONE , "a" , doc , 2 , Some( &list ) ).unwrap();
}

#[ test ]
fn a_list_and_whoever_is_over() {
	let crew = Crew::new();
	let over = json!( { "account": OTHER.to_string() , "can": "read" , "until": "2020-01-01T00:00:00Z" } );
	let list = Draft::first( L , "list" , json!( [ manager( ONE ) , over ] ) );
	// A key for them is not needed, and not kept.
	crew.save( ONE , &list , &[ ( ONE , 2 ) , ( OTHER , 2 ) ] ).unwrap();
	assert_eq!( crew.read( ONE , L )[ "keys" ].as_array().unwrap().len() , 1 );
	// It opens no way to look at a group either.
	let secret = Draft::first( G , "group" , json!( [ manager( THREE ) ] ) );
	crew.save_all( THREE , &secret , &[] );
	let past =
		json!( { "group": G.to_string() , "can": "read" , "until": "2020-01-01T00:00:00Z" } );
	let near = Draft::first( M , "list" , json!( [ manager( ONE ) , past ] ) );
	assert_eq!( code( crew.save( ONE , &near , &[ ( ONE , 2 ) ] ) ) , "bad_list" );
	let longer = list.next( json!( [ manager( ONE ) , member( OTHER , "read" ) ] ) , false );
	crew.save( ONE , &longer , &[ ( OTHER , 2 ) ] ).unwrap();
	assert_eq!( crew.read( OTHER , L )[ "keys" ].as_array().unwrap().len() , 1 );
}

#[ test ]
fn lists_take_storage() {
	let crew = Crew::new();
	crew.host().people.set_test_role( OTHER , crate::people::Rank::User );
	let instance = &crew.host().instance;
	let size = |who| instance.database.view( |tx| crate::lists::size_of( tx , who ) ).unwrap();
	assert_eq!( size( OTHER ) , 0 );
	let list = Draft::first( L , "list" , json!( [ manager( OTHER ) , member( THREE , "read" ) ] ) );
	crew.save_all( OTHER , &list , &[] );
	assert!( size( OTHER ) > 1000 && size( ONE ) == 0 , "{}" , size( OTHER ) );
	crew.host().people.limit_test_storage( OTHER , 10 );
	let other = Draft::first( M , "list" , json!( [ manager( OTHER ) ] ) );
	assert_eq!( code( crew.save( OTHER , &other , &[ ( OTHER , 2 ) ] ) ) , "storage_full" );
	// Taking somebody off always works, and so does the secret that is due then. Nothing else does.
	let fewer = list.next( json!( [ manager( OTHER ) ] ) , false );
	crew.save( OTHER , &fewer , &[] ).unwrap();
	assert_eq!(
		code( crew.save( OTHER , &fewer.next( fewer.members.clone() , false ) , &[] ) ) ,
		"storage_full"
	);
	let more = fewer.next( list.members.clone() , true );
	assert_eq!( code( crew.save( OTHER , &more , &[ ( OTHER , 2 ) , ( THREE , 2 ) ] ) ) , "storage_full" );
	let renewed = fewer.next( fewer.members.clone() , true );
	crew.save( OTHER , &renewed , &[ ( OTHER , 2 ) ] ).unwrap();
}

#[ test ]
fn when_somebody_is_removed() {
	let crew = Crew::new();
	crew.host().people.limit_test_storage( OTHER , 1_000_000 );
	crew.host().people.set_test_role( OTHER , crate::people::Rank::User );
	let list = Draft::first(
		L ,
		"list" ,
		json!( [ manager( OTHER ) , member( THREE , "read" ) , member( ONE , "change" ) ] ) ,
	);
	crew.save_all( OTHER , &list , &[] );
	let alone = Draft::first( M , "list" , json!( [ manager( OTHER ) ] ) );
	crew.save_all( OTHER , &alone , &[] );
	for ( id , list ) in [ ( "both" , L ) , ( "alone" , M ) ] {
		crew.board( OTHER , id , &json!( { "list": list.to_string() } ) ).unwrap();
	}
	crew.put( OTHER , "sealed" , A , 1 , Some( &list ) ).unwrap();
	let ( host , docs ) = ( crew.host() , crew.host().docs() );
	host.people.remove_test_account( OTHER );
	host.instance
		.database
		.update( |tx| crate::lists::forget_account( tx , OTHER , jiff::Timestamp::now() ) )
		.unwrap();
	docs.pass_on_shared( &host.instance , OTHER ).unwrap();
	let left = docs.count_left( &host.instance , OTHER ).unwrap();
	assert_eq!( left.iter().map( |( _ , one )| one.docs + one.sealed ).sum::<u64>() , 1 );
	let owner = |collection: &str , id: &str| {
		let input = json!( { "collection": collection , "id": id } );
		crew.on( ONE , "docs.get" , &input ).map( |doc| doc[ "owner" ].clone() )
	};
	assert_eq!( owner( "boards" , "both" ).unwrap() , json!( ONE.to_string() ) );
	assert_eq!( owner( "cards" , "sealed" ).unwrap() , json!( ONE.to_string() ) );
	docs.hand_over( &host.instance , OTHER , Goes::To( ONE ) ).unwrap();
	assert_eq!( owner( "boards" , "alone" ).unwrap() , json!( ONE.to_string() ) );
	assert_eq!( crew.can( ONE , "alone" ) , "change" );

	// Nobody manages the list. The owner reads it and gives it to somebody on it, and that is all.
	let due = crew.on( ONE , "lists.due" , &json!( {} ) ).unwrap();
	assert_eq!( due[ "lost" ] , json!( [ L.to_string() ] ) );
	assert_eq!(
		code( crew.save(
			THREE ,
			&list.next( json!( [ manager( THREE ) , member( ONE , "change" ) ] ) , false ) ,
			&[]
		)) ,
		"not_allowed"
	);
	host.people.set_test_owner( ONE );
	let given = list.next( json!( [ manager( OTHER ) , member( THREE , "read" ) , manager( ONE ) ] ) , false );
	crew.save( ONE , &given , &[] ).unwrap();
	let next = given.next( json!( [ manager( ONE ) , member( THREE , "read" ) ] ) , true );
	crew.save_all( ONE , &next , &[] );
	let due = crew.on( ONE , "lists.due" , &json!( {} ) ).unwrap();
	assert_eq!( ( &due[ "items" ] , &due[ "lost" ] ) , ( &json!( [] ) , &json!( [] ) ) );
}

#[ test ]
fn a_doc_changes_its_mode() {
	let crew = Crew::new();
	crew.settings( "cards" , "new_docs: {encryption: host-readable}" );
	let on = |more: Value| {
		let mut input = json!( { "collection": "cards" , "id": "a" } );
		for ( name , value ) in more.as_object().unwrap() {
			input[ name ] = value.clone();
		}
		input
	};
	crew.on( ONE , "docs.create" , &on( json!( { "data": { "secret": "words" } } ) ) ).unwrap();
	crew.on( ONE , "docs.set" , &on( json!( { "fields": { "secret": "more words" } } ) ) ).unwrap();
	let doc = crew.on( ONE , "docs.get" , &on( json!( {} ) ) ).unwrap()[ "uuid" ]
		.as_str()
		.unwrap()
		.parse()
		.unwrap();
	assert_eq!( code( crew.put_closing( ONE , "a" , doc , 3 , None ) ) , "bad_input" );
	crew.settings( "cards" , "new_docs: {encryption: end-to-end}" );
	assert_eq!( code( crew.on( OTHER , "docs.key" , &on( json!( {} ) ) ) ) , "not_found" );
	assert_eq!( crew.on( ONE , "docs.key" , &on( json!( {} ) ) ).unwrap()[ "revision" ] , 2 );
	assert_eq!( code( crew.put( ONE , "a" , doc , 3 , None ) ) , "bad_input" );
	crew.put_closing( ONE , "a" , doc , 3 , None ).unwrap();
	let shown = crew.on( ONE , "docs.get" , &on( json!( {} ) ) ).unwrap();
	assert_eq!( ( &shown[ "mode" ] , shown[ "data" ].is_null() ) , ( &json!( "end-to-end" ) , true ) );
	// Nothing is left that the host could open.
	let copies = crew.on( ONE , "docs.copies" , &on( json!( {} ) ) ).unwrap();
	assert_eq!( copies[ "items" ] , json!( [] ) );
	assert_eq!( crew.on( ONE , "docs.key" , &on( json!( {} ) ) ).unwrap_err().code , "end_to_end" );
	// With a key that does not open it, nothing changes on the way back.
	crew.settings( "cards" , "new_docs: {encryption: host-readable}" );
	let key = "A".repeat( 43 );
	assert_eq!(
		code( crew.on( ONE , "docs.open_up" , &on( json!( { "revision": 3 , "key": key } ) ) ) ) ,
		"bad_input"
	);
	assert_eq!(
		code( crew.on( ONE , "docs.open_up" , &on( json!( { "revision": 2 , "key": key } ) ) ) ) ,
		"changed"
	);
}

/// A list, who is on it and may do what, and the groups on it.
type Drafted = ( Draft , BTreeMap<Uuid , ( Can , bool )> , Vec<( usize , Can )> );

/// What the rules say, in the plainest way: who is on which list, and which one a doc is under.
#[ derive( Default ) ]
struct Model {
	/// The members of each list, with whether they manage it. A group is one of them by its place
	/// in this list.
	lists: Vec<Drafted> ,
	/// The owner of each doc, and its list.
	docs: Vec<( String , Uuid , Option<usize> )> ,
}

impl Model {
	fn can( &self , who: Uuid , list: usize ) -> Option<( Can , bool )> {
		let ( _ , members , groups ) = &self.lists[ list ];
		let own = members.get( &who ).copied();
		let through = groups.iter().filter_map( |( group , can )| {
			Some( ( self.lists[ *group ].1.get( &who )?.0.min( *can ) , false ) )
		});
		own.into_iter().chain( through ).reduce( |one , other| ( one.0.max( other.0 ) , one.1 || other.1 ) )
	}

	fn of_doc( &self , who: Uuid , doc: usize ) -> &'static str {
		let ( _ , owner , list ) = &self.docs[ doc ];
		let found = list.map_or( ( *owner == who ).then_some( Can::Change ) , |list| {
			self.can( who , list ).map( |( can , _ )| can )
		});
		found.map_or( "" , Can::as_str )
	}
}

#[ test ]
fn everybody_can_do_what_the_rules_say() {
	let crew = Crew::new();
	let who = [ ONE , OTHER , THREE ];
	let mut dice = Dice( 0x2026_1226 );
	let mut model = Model::default();
	let rights = [ Can::Read , Can::Add , Can::Change ];
	for step in 0..2000 {
		let by = who[ dice.below( 3 ) ];
		match dice.below( 10 ) {
			// A new list or group, or another version of one.
			0..=4 => {
				let at = if model.lists.len() < 8 { model.lists.len() } else { dice.below( 8 ) };
				let is_group = at < 3;
				let mut members = BTreeMap::from( [ ( by , ( Can::Change , true ) ) ] );
				for other in who {
					if other != by && dice.below( 2 ) == 0 {
						let manages = dice.below( 5 ) == 0;
						let can = if manages { Can::Change } else { rights[ dice.below( 3 ) ] };
						members.insert( other , ( can , manages ) );
					}
				}
				let mut groups = Vec::new();
				if !is_group && dice.below( 2 ) == 0 {
					let group = dice.below( 3 );
					if model.lists[ group ].1.contains_key( &by ) {
						groups.push( ( group , rights[ dice.below( 3 ) ] ) );
					}
				}
				let shown = members.iter().map( |( id , ( can , manages ) )| {
					let mut one = member( *id , can.as_str() );
					if *manages {
						one[ "manages" ] = true.into();
					}
					one
				});
				let in_it =
					groups.iter().map( |( at , can )| group( model.lists[ *at ].0.id , can.as_str() ) );
				let shown: Value = shown.chain( in_it ).collect();
				let keys: Vec<_> = members.keys().map( |id| ( *id , 2 ) ).collect();
				let keys = keys.into_iter().chain(
					groups
						.iter()
						.map( |( at , _ )| ( model.lists[ *at ].0.id , model.lists[ *at ].0.secret ) ) ,
				);
				let keys: Vec<_> = keys.collect();
				let kind = if is_group { "group" } else { "list" };
				if at == model.lists.len() {
					let id = Uuid( [ 100 + u8::try_from( at ).unwrap(); 16 ] );
					let draft = Draft::first( id , kind , shown );
					crew.save( by , &draft , &keys ).unwrap();
					model.lists.push( ( draft , members , groups ) );
				} else {
					let draft = model.lists[ at ].0.next( shown , true );
					let may = model.lists[ at ].1.get( &by ).is_some_and( |( _ , manages )| *manages );
					let saved = crew.save( by , &draft , &keys );
					assert_eq!( saved.is_ok() , may , "step {step}: {saved:?}" );
					if may {
						model.lists[ at ] = ( draft , members , groups );
					}
				}
			}
			5 if model.docs.len() < 12 => {
				let id = format!( "doc-{}" , model.docs.len() );
				crew.board( by , &id , &json!( {} ) ).unwrap();
				model.docs.push( ( id , by , None ) );
			}
			// Somebody takes themself off.
			6 if model.lists.len() == 8 => {
				let at = dice.below( 8 );
				let ( draft , members , _ ) = &mut model.lists[ at ];
				let is_last = members.iter().all( |( id , ( _ , manages ) )| *id == by || !manages );
				if !members.contains_key( &by ) || is_last {
					continue;
				}
				let mut rest = draft.members.clone();
				rest.as_array_mut()
					.unwrap()
					.retain( |one| one[ "account" ] != json!( by.to_string() ) );
				let next = draft.next( rest , false );
				crew.save( by , &next , &[] ).unwrap();
				*draft = next;
				members.remove( &by );
			}
			_ if !model.docs.is_empty() && !model.lists.is_empty() => {
				let ( doc , list ) = ( dice.below( model.docs.len() ) , dice.below( model.lists.len() ) );
				let ( id , owner , was ) = model.docs[ doc ].clone();
				let own = was.map_or( ( owner == by ).then_some( ( Can::Change , true ) ) , |was| {
					model.can( by , was )
				});
				let may_share = own.is_some_and( |( can , manages )| {
					manages || can == Can::Change && owner == by
				});
				let may_add = model.can( by , list ).is_some_and( |( can , _ )| can >= Can::Add );
				let input = json!( { "collection": "boards" , "id": id , "list": model.lists[ list ].0.id.to_string() } );
				let moved = crew.on( by , "docs.move" , &input );
				let want = may_share && ( may_add || was == Some( list ) );
				assert_eq!( moved.is_ok() , want , "step {step}: {moved:?}" );
				if want {
					model.docs[ doc ].2 = Some( list );
				}
			}
			_ => {}
		}
		if step % 4 == 0 && !model.docs.is_empty() {
			let doc = dice.below( model.docs.len() );
			for one in who {
				assert_eq!(
					crew.can( one , &model.docs[ doc ].0 ) ,
					model.of_doc( one , doc ) ,
					"step {step}"
				);
			}
		}
	}
	// What each browser would have of it is the same.
	for one in who {
		let mut want = Vec::new();
		for ( doc , ( id , .. ) ) in model.docs.iter().enumerate() {
			if !model.of_doc( one , doc ).is_empty() {
				want.push( id.clone() );
			}
		}
		let ( mut after , mut got ) = ( String::new() , BTreeSet::new() );
		loop {
			let part = crew
				.on( one , "docs.changes" , &json!( { "collection": "boards" , "after": after } ) )
				.unwrap();
			got.extend(
				part[ "items" ]
					.as_array()
					.unwrap()
					.iter()
					.map( |item| item[ "id" ].as_str().unwrap().to_owned() ) ,
			);
			after = part[ "next" ].as_str().unwrap().to_owned();
			if part[ "more" ] == json!( false ) {
				break;
			}
		}
		want.sort();
		assert_eq!( got.into_iter().collect::<Vec<_>>() , want );
	}
}

#[ test ]
fn a_move_between_groups_is_one_step() {
	let crew = Crew::new();
	let first = Draft::first( G , "group" , json!( [ manager( ONE ) , member( OTHER , "change" ) ] ) );
	let second = Draft::first( M , "group" , json!( [ manager( ONE ) ] ) );
	crew.save_all( ONE , &first , &[] );
	crew.save_all( ONE , &second , &[] );
	let is_in = |group: Uuid| {
		let read = crew.read( ONE , group );
		let last = read[ "versions" ].as_array().unwrap().last().unwrap()[ "text" ].to_string();
		last.contains( &OTHER.to_string() )
	};
	let out = first.next( json!( [ manager( ONE ) ] ) , false );
	let into = second.next( json!( [ manager( ONE ) , member( OTHER , "change" ) ] ) , false );
	let both = |by: Uuid , from: &Draft , to: &Draft , keys: &[ ( Uuid , u64 ) ]| json!( { "from": crew.sent( by , from , &[] ) , "to": crew.sent( by , to , keys ) } );
	let there = [ ( OTHER , 2 ) ];
	// Whoever manages neither, or only the first one, moves nobody.
	let wrong = crew.on( THREE , "groups.move" , &both( THREE , &out , &into , &there ) );
	assert_eq!( code( wrong ) , "not_allowed" );
	// If the second one is out of date, the first stays too.
	assert_eq!( code( crew.on( ONE , "groups.move" , &both( ONE , &out , &second , &[] ) ) ) , "changed" );
	assert_eq!( ( is_in( G ) , is_in( M ) ) , ( true , false ) );
	assert_eq!( code( crew.on( ONE , "groups.move" , &both( ONE , &out , &out , &[] ) ) ) , "bad_input" );

	crew.on( ONE , "groups.move" , &both( ONE , &out , &into , &there ) ).unwrap();
	assert_eq!( ( is_in( G ) , is_in( M ) ) , ( false , true ) );
}
