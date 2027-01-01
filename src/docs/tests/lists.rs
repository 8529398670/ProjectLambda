//! Docs under lists, with several people. The tests sign as the shell does, and as one that lies.

use std::collections::HashMap;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use jiff::SignedDuration;

use super::sealed::{ A , B , Change , Shell };
use super::*;
use crate::encryption::{ BODY_GROWS , DocChange , DocNote , Statement , WRAPPED_KEY_SIZE , hash_text };
use crate::lists;

pub( super ) const L: Uuid = Uuid( [ 40; 16 ] );
pub( super ) const M: Uuid = Uuid( [ 41; 16 ] );
pub( super ) const G: Uuid = Uuid( [ 42; 16 ] );

pub( super ) fn text_of( raw: &[ u8 ] ) -> String {
	URL_SAFE_NO_PAD.encode( raw )
}

/// Three people with keys, and `FOUR` who has none yet.
pub( super ) struct Crew {
	pub( super ) shell: Shell ,
	pub( super ) keys: HashMap<Uuid , SignKey> ,
}

/// One version of a list, before it is signed.
#[ derive( Clone ) ]
pub( super ) struct Draft {
	pub( super ) id: Uuid ,
	pub( super ) kind: &'static str ,
	pub( super ) number: u64 ,
	pub( super ) previous: Option<String> ,
	pub( super ) secret: u64 ,
	pub( super ) members: Value ,
}

impl Draft {
	pub( super ) fn first( id: Uuid , kind: &'static str , members: Value ) -> Self {
		Self { id , kind , number: 1 , previous: None , secret: 1 , members }
	}

	pub( super ) fn next( &self , members: Value , is_new_secret: bool ) -> Self {
		Self {
			number: self.number + 1 ,
			previous: Some( hash_text( &self.text() ) ) ,
			secret: self.secret + u64::from( is_new_secret ) ,
			members ,
			..self.clone()
		}
	}

	fn text( &self ) -> String {
		let mut check = [ self.secret as u8; 32 ];
		check[ 0 ] = self.id.0[ 0 ];
		let seal = vec![ check[ 1 ]; 1216 ];
		json!( {
			"id": self.id.to_string() , "kind": self.kind , "number": self.number , "previous": self.previous ,
			"secret": { "number": self.secret , "check": text_of( &check ) , "box": text_of( &seal ) } ,
			"members": self.members ,
		})
		.to_string()
	}
}

pub( super ) fn name_of( account: Uuid ) -> &'static str {
	match account {
		ONE => "page one" ,
		THREE => "page three" ,
		FOUR => "page four" ,
		_ => "page other" ,
	}
}

pub( super ) fn manager( account: Uuid ) -> Value {
	json!( { "account": account.to_string() , "can": "change" , "manages": true } )
}

pub( super ) fn member( account: Uuid , can: &str ) -> Value {
	json!( { "account": account.to_string() , "can": can } )
}

impl Crew {
	pub( super ) fn new() -> Self {
		let mut shell = Shell::new();
		let mut keys = HashMap::new();
		for account in [ OTHER , THREE ] {
			let key = SignKey::random();
			let people = &shell.host.people;
			people.add_test_account( account , shell.host.instance.id , 2 , &key.public() );
			keys.insert( account , key );
		}
		shell.host.people.add_test_member( FOUR , shell.host.instance.id );
		keys.insert( ONE , std::mem::replace( &mut shell.key , SignKey::random() ) );
		Self { shell , keys }
	}

	pub( super ) fn host( &self ) -> &Host {
		&self.shell.host
	}

	/// What a browser sends for a version, with a key for everybody of `for_whom`.
	pub( super ) fn sent( &self , by: Uuid , draft: &Draft , for_whom: &[ ( Uuid , u64 ) ] ) -> Value {
		let text = draft.text();
		let key = |( id , number ): &( Uuid , u64 )| json!( { "member": id.to_string() , "number": number , "key": "AAAA" } );
		let mut input = json!( {
			"signature": text_of( &self.keys[ &by ].sign( &Statement::list_text( &text ) ) ) ,
			"text": text , "key_number": 2 , "keys": for_whom.iter().map( key ).collect::<Vec<_>>() ,
		});
		// Whoever takes themself off sends no name.
		if draft.kind == "group" && draft.members.to_string().contains( &by.to_string() ) {
			let is_everyone = draft.id == crate::lists::everyone_of( self.host().instance.id );
			input[ "name" ] = if is_everyone { "Everyone" } else { "Friends" }.into();
		}
		input
	}

	pub( super ) fn save(
		&self ,
		by: Uuid ,
		draft: &Draft ,
		for_whom: &[ ( Uuid , u64 ) ] ,
	) -> Result<Value , Failure> {
		self.save_with( by , draft , for_whom , &json!( {} ) )
	}

	pub( super ) fn save_with(
		&self ,
		by: Uuid ,
		draft: &Draft ,
		for_whom: &[ ( Uuid , u64 ) ] ,
		more: &Value ,
	) -> Result<Value , Failure> {
		let mut input = self.sent( by , draft , for_whom );
		input.as_object_mut().unwrap().extend( more.as_object().unwrap().clone() );
		if draft.number > 1 && draft.secret > 1 && !for_whom.is_empty() {
			input[ "older" ] = "AAAA".into();
		}
		self.host().send_as( name_of( by ) , "lists.save" , &input )
	}

	pub( super ) fn put(
		&self ,
		by: Uuid ,
		id: &str ,
		doc: Uuid ,
		revision: u64 ,
		list: Option<&Draft> ,
	) -> Result<Value , Failure> {
		self.put_under( by , id , doc , revision , list.map( |one| ( one.id , one.number , one.secret ) ) )
	}

	/// The same for a doc that the host could read until now.
	pub( super ) fn put_closing(
		&self ,
		by: Uuid ,
		id: &str ,
		doc: Uuid ,
		revision: u64 ,
		list: Option<&Draft> ,
	) -> Result<Value , Failure> {
		let list = list.map( |one| ( one.id , one.number , one.secret ) );
		let mut change = self.change_under( by , id , doc , revision , list );
		change.input[ "closes" ] = true.into();
		self.shell.send_as( name_of( by ) , &change )
	}

	fn put_under(
		&self ,
		by: Uuid ,
		id: &str ,
		doc: Uuid ,
		revision: u64 ,
		list: Option<( Uuid , u64 , u64 )> ,
	) -> Result<Value , Failure> {
		self.shell.send_as( name_of( by ) , &self.change_under( by , id , doc , revision , list ) )
	}

	fn change_under(
		&self ,
		by: Uuid ,
		id: &str ,
		doc: Uuid ,
		revision: u64 ,
		list: Option<( Uuid , u64 , u64 )> ,
	) -> Change {
		let sealed = ( vec![ 1; WRAPPED_KEY_SIZE ] , vec![ revision as u8; 20 + BODY_GROWS ] );
		self.change_with( by , ( id , doc , revision ) , list , sealed )
	}

	/// The same with a key and a body that somebody can open.
	pub( super ) fn change_with(
		&self ,
		by: Uuid ,
		( id , doc , revision ): ( &str , Uuid , u64 ) ,
		list: Option<( Uuid , u64 , u64 )> ,
		( key , body ): ( Vec<u8> , Vec<u8> ) ,
	) -> Change {
		let action = Uuid::random();
		let change = DocChange {
			instance: self.host().instance.id ,
			collection: self.shell.cards ,
			doc ,
			account: by ,
			revision ,
			deleted: false ,
			action ,
			key_number: 2 ,
			key: &key ,
			body: &body ,
			files_keys: &[] ,
			id ,
		};
		let statement = match list {
			None => Statement::doc_change( &change ) ,
			Some( ( list , number , secret ) ) => {
				Statement::doc_shared( &change , lists::Under { list , number , secret }.into() )
			}
		};
		let note = vec![ 7; 1 + BODY_GROWS ];
		let about = DocNote {
			instance: self.host().instance.id ,
			collection: self.shell.cards ,
			doc ,
			account: by ,
			revision ,
			action ,
			key_number: 2 ,
			note: &note ,
		};
		let noted = match list {
			None => Statement::doc_undo( &about ) ,
			Some( ( list , number , _ ) ) => Statement::doc_shared_undo( &about , list , number ) ,
		};
		let mut input = json!( {
			"collection": "cards" , "id": id , "uuid": doc.to_string() , "revision": revision , "deleted": false ,
			"key": text_of( &key ) , "key_number": 2 , "body": text_of( &body ) ,
			"signature": text_of( &self.keys[ &by ].sign( &statement ) ) ,
			"note": text_of( &note ) , "note_signature": text_of( &self.keys[ &by ].sign( &noted ) ) ,
		});
		if let Some( ( list , number , secret ) ) = list {
			( input[ "list" ] , input[ "list_number" ] , input[ "secret_number" ] ) =
				( list.to_string().into() , number.into() , secret.into() );
		}
		Change { input , action }
	}

	/// Everything that is new for an account after a position: the docs, what it lost, and the next
	/// position.
	pub( super ) fn news( &self , account: Uuid , after: &str ) -> ( Vec<String> , Vec<Value> , String ) {
		let ( mut after , mut items , mut lost ) = ( after.to_owned() , Vec::new() , Vec::new() );
		loop {
			let input = json!( { "collection": "cards" , "after": after } );
			let part = self.host().send_as( name_of( account ) , "docs.changes" , &input ).unwrap();
			let shown =
				|one: &Value| format!( "{}{}" , one[ "id" ].as_str().unwrap() , one[ "revision" ] );
			items.extend( part[ "items" ].as_array().unwrap().iter().map( shown ) );
			lost.extend( part[ "lost" ].as_array().unwrap().iter().cloned() );
			after = part[ "next" ].as_str().unwrap().to_owned();
			if part[ "more" ] == json!( false ) {
				return ( items , lost , after );
			}
		}
	}

	pub( super ) fn sees( &self , account: Uuid , id: &str ) -> bool {
		let input = json!( { "collection": "cards" , "id": id } );
		let found = self.host().send_as( name_of( account ) , "docs.get" , &input );
		assert!( found.is_ok() || found.as_ref().is_err_and( |error| error.code == "not_found" ) );
		found.is_ok()
	}

	pub( super ) fn read( &self , account: Uuid , id: Uuid ) -> Value {
		let input = json!( { "lists": [ { "id": id.to_string() } ] } );
		let found = self.host().send_as( name_of( account ) , "lists.read" , &input ).unwrap();
		found[ "items" ].get( 0 ).cloned().unwrap_or( Value::Null )
	}
}

#[ test ]
fn a_doc_for_two() {
	let crew = Crew::new();
	let first = Draft::first( L , "list" , json!( [ manager( ONE ) , member( OTHER , "read" ) ] ) );
	crew.put( ONE , "own" , B , 1 , None ).unwrap();
	assert_eq!( code( crew.put( ONE , "a" , A , 1 , Some( &first ) ) ) , "changed" );
	// The secret has to be there for everybody who has keys, and for nobody else.
	assert_eq!( code( crew.save( ONE , &first , &[ ( ONE , 2 ) ] ) ) , "bad_input" );
	assert_eq!( code( crew.save( ONE , &first , &[ ( ONE , 2 ) , ( OTHER , 1 ) ] ) ) , "changed" );
	assert_eq!( code( crew.save( ONE , &first , &[ ( ONE , 2 ) , ( OTHER , 2 ) , ( THREE , 2 ) ] ) ) , "bad_input" );
	assert_eq!( code( crew.save( OTHER , &first , &[ ( ONE , 2 ) , ( OTHER , 2 ) ] ) ) , "not_allowed" );
	crew.save( ONE , &first , &[ ( ONE , 2 ) , ( OTHER , 2 ) ] ).unwrap();
	assert_eq!( crew.news( OTHER , "" ).0 , [ ""; 0 ] );
	let ( .. , before ) = crew.news( OTHER , "" );
	crew.put( ONE , "a" , A , 1 , Some( &first ) ).unwrap();

	let ( items , lost , at ) = crew.news( OTHER , &before );
	assert_eq!( ( items , lost.len() ) , ( vec![ "a1".to_owned() ] , 0 ) );
	assert_eq!( crew.news( OTHER , "" ).0 , [ "a1" ] );
	assert_eq!( crew.news( ONE , "" ).0.len() , 2 );
	assert_eq!( crew.news( THREE , "" ).0 , [ ""; 0 ] );
	assert_eq!(
		( crew.sees( OTHER , "a" ) , crew.sees( OTHER , "own" ) , crew.sees( THREE , "a" ) ) ,
		( true , false , false )
	);
	let input = json!( { "collection": "cards" , "id": "a" } );
	let item = crew.host().send_as( "page other" , "docs.get" , &input ).unwrap();
	assert_eq!( ( &item[ "owner" ] , &item[ "by" ] ) , ( &json!( ONE.to_string() ) , &json!( ONE.to_string() ) ) );
	assert_eq!( item[ "list" ] , json!( { "id": L.to_string() , "number": 1 , "secret": 1 } ) );
	assert_eq!( code( crew.put( OTHER , "a" , A , 2 , Some( &first ) ) ) , "read_only" );
	assert_eq!( code( crew.put( THREE , "a" , A , 2 , Some( &first ) ) ) , "not_found" );
	assert_eq!( crew.read( THREE , L ) , Value::Null );
	let read = crew.read( OTHER , L );
	assert_eq!( read[ "versions" ][ 0 ][ "text" ] , first.text() );
	assert_eq!(
		( read[ "keys" ].as_array().unwrap().len() , &read[ "keys" ][ 0 ][ "member" ] ) ,
		( 1 , &json!( OTHER.to_string() ) )
	);

	// Now they can change it. Their change says who made it, and whose it is stays.
	let second = first.next( json!( [ manager( ONE ) , member( OTHER , "change" ) ] ) , false );
	crew.save( ONE , &second , &[] ).unwrap();
	assert_eq!( code( crew.put( OTHER , "a" , A , 2 , Some( &first ) ) ) , "changed" );
	crew.put( OTHER , "a" , A , 2 , Some( &second ) ).unwrap();
	let item = crew.host().send( "docs.get" , &input ).unwrap();
	assert_eq!(
		( &item[ "owner" ] , &item[ "by" ] ) ,
		( &json!( ONE.to_string() ) , &json!( OTHER.to_string() ) )
	);
	// Of what it was before, they get what was under the list.
	let copies = |who: &str| {
		let read = crew.host().send_as( who , "docs.copies" , &input ).unwrap();
		read[ "items" ].as_array().unwrap().len()
	};
	assert_eq!( ( copies( "page one" ) , copies( "page other" ) ) , ( 1 , 1 ) );
	// They cannot take it to a list of their own, or off this one.
	let theirs = Draft::first( M , "list" , json!( [ manager( OTHER ) ] ) );
	crew.save( OTHER , &theirs , &[ ( OTHER , 2 ) ] ).unwrap();
	assert_eq!( code( crew.put( OTHER , "a" , A , 3 , Some( &theirs ) ) ) , "not_allowed" );
	assert_eq!( code( crew.put( OTHER , "a" , A , 3 , None ) ) , "not_allowed" );
	assert_eq!( code( crew.put( ONE , "a" , A , 3 , None ) ) , "bad_input" );
	assert_eq!( crew.news( OTHER , &at ).0 , [ "a2" ] );

	// Off the list, nothing comes any more, whatever the browser says.
	let third = second.next( json!( [ manager( ONE ) ] ) , false );
	let done = crew.save( ONE , &third , &[] ).unwrap();
	assert!( done[ "due" ].is_string() );
	assert_eq!( code( crew.put( OTHER , "a" , A , 3 , Some( &third ) ) ) , "not_found" );
	assert!( !crew.sees( OTHER , "a" ) );
	let ( items , lost , _ ) = crew.news( OTHER , &at );
	assert_eq!( ( items , lost ) , ( Vec::new() , vec![ json!( { "list": L.to_string() } ) ] ) );
	let fourth = third.next( json!( [ manager( ONE ) ] ) , true );
	let missing = crew.sent( ONE , &fourth , &[ ( ONE , 2 ) ] );
	assert_eq!( code( crew.host().send( "lists.save" , &missing ) ) , "bad_input" );
	let done = crew.save( ONE , &fourth , &[ ( ONE , 2 ) ] ).unwrap();
	assert_eq!( done[ "due" ] , Value::Null );
	assert_eq!( crew.read( ONE , L )[ "older" ].as_array().unwrap().len() , 1 );
	// A doc is only written with the newest secret.
	assert_eq!( code( crew.put_under( ONE , "a" , A , 3 , Some( ( L , 4 , 1 ) ) ) ) , "changed" );
	crew.put( ONE , "a" , A , 3 , Some( &fourth ) ).unwrap();
}

#[ test ]
fn lists_that_lie() {
	let crew = Crew::new();
	let first = Draft::first( L , "list" , json!( [ manager( ONE ) , member( OTHER , "change" ) ] ) );
	let both = [ ( ONE , 2 ) , ( OTHER , 2 ) ];
	crew.save( ONE , &first , &both ).unwrap();
	let next = first.next( json!( [ manager( ONE ) , manager( OTHER ) ] ) , false );
	assert_eq!( code( crew.save( OTHER , &next , &[] ) ) , "not_allowed" );
	// Someone else's signature, and a text that was changed after it was signed.
	let mut input = crew.sent( ONE , &next , &[] );
	input[ "signature" ] = crew.sent( OTHER , &next , &[] )[ "signature" ].clone();
	assert_eq!( code( crew.host().send( "lists.save" , &input ) ) , "bad_signature" );
	let mut input = crew.sent( ONE , &next , &[] );
	input[ "text" ] = first.next( json!( [ manager( ONE ) ] ) , false ).text().into();
	assert_eq!( code( crew.host().send( "lists.save" , &input ) ) , "bad_signature" );
	// It has to follow the newest one, and nobody can be on it who is not in the instance.
	let skips = Draft { number: 3 , ..next.clone() };
	assert_eq!( code( crew.save( ONE , &skips , &[] ) ) , "bad_list" );
	let other_past = Draft { previous: Some( hash_text( "x" ) ) , ..next.clone() };
	assert_eq!( code( crew.save( ONE , &other_past , &[] ) ) , "bad_list" );
	let stranger = first.next( json!( [ manager( ONE ) , member( Uuid( [ 99; 16 ] ) , "read" ) ] ) , false );
	assert_eq!( code( crew.save( ONE , &stranger , &[] ) ) , "bad_list" );
	let nobody = first.next( json!( [ member( ONE , "change" ) ] ) , false );
	assert_eq!( code( crew.save( ONE , &nobody , &[] ) ) , "last_manager" );
	// Nobody learns whether there is a group that they are not in.
	let group = Draft::first( G , "group" , json!( [ manager( THREE ) ] ) );
	crew.save( THREE , &group , &[ ( THREE , 2 ) ] ).unwrap();
	for id in [ G , M ] {
		let with = first.next(
			json!( [ manager( ONE ) , { "group": id.to_string() , "can": "read" } ] ) ,
			false ,
		);
		let failure = crew.save( ONE , &with , &[ ( id , 1 ) ] ).unwrap_err();
		assert_eq!( failure.message , "A group on the list is not there." );
	}
	crew.save( ONE , &next , &[] ).unwrap();
	assert_eq!( code( crew.save( ONE , &next , &[] ) ) , "changed" );
	// Anyone can leave, and the one who is left has to stay.
	let left = next.next( json!( [ manager( OTHER ) ] ) , false );
	crew.save( ONE , &left , &[] ).unwrap();
	let empty = left.next( json!( [] ) , false );
	assert_eq!( code( crew.save( OTHER , &empty , &[] ) ) , "last_manager" );
}

#[ test ]
fn whoever_only_adds_ends_nothing() {
	let crew = Crew::new();
	let list = Draft::first( L , "list" , json!( [ manager( ONE ) , member( OTHER , "add" ) ] ) );
	crew.save( ONE , &list , &[ ( ONE , 2 ) , ( OTHER , 2 ) ] ).unwrap();
	let put = |by: Uuid , revision: u64 , more: &Value| {
		let under = Some( ( list.id , list.number , list.secret ) );
		let mut change = crew.change_under( by , "wall" , A , revision , under );
		change.input.as_object_mut().unwrap().extend( more.as_object().unwrap().clone() );
		code( crew.shell.send_as( name_of( by ) , &change ) )
	};
	let ends = json!( { "delete_at": "2999-01-01T00:00:00Z" } );
	assert_eq!( put( ONE , 1 , &json!( {} ) ) , "" );
	assert_eq!( put( OTHER , 2 , &json!( {} ) ) , "" );
	assert_eq!( put( OTHER , 3 , &ends ) , "add_only" );
	assert_eq!( put( ONE , 3 , &ends ) , "" );
	// Nor can they take away the end that somebody else set. The same one is no change.
	assert_eq!( put( OTHER , 4 , &json!( { "delete_at": null } ) ) , "add_only" );
	assert_eq!( put( OTHER , 4 , &ends ) , "" );
}

#[ test ]
fn a_group_on_a_list() {
	let crew = Crew::new();
	let group = Draft::first( G , "group" , json!( [ manager( ONE ) , member( OTHER , "change" ) ] ) );
	crew.save( ONE , &group , &[ ( ONE , 2 ) , ( OTHER , 2 ) ] ).unwrap();
	let list = json!( [ manager( ONE ) , { "group": G.to_string() , "can": "change" } ] );
	let list = Draft::first( L , "list" , list );
	assert_eq!( code( crew.save( ONE , &list , &[ ( ONE , 2 ) , ( G , 2 ) ] ) ) , "changed" );
	crew.save( ONE , &list , &[ ( ONE , 2 ) , ( G , 1 ) ] ).unwrap();
	crew.put( ONE , "a" , A , 1 , Some( &list ) ).unwrap();
	crew.put( ONE , "b" , B , 1 , Some( &group ) ).unwrap();
	let mut all = crew.news( OTHER , "" ).0;
	all.sort();
	assert_eq!( all , [ "a1" , "b1" ] );
	assert_eq!( crew.read( OTHER , L )[ "keys" ][ 0 ][ "member" ] , G.to_string() );

	// Whoever comes to the group later gets all of it, however old.
	let ( .. , at ) = crew.news( THREE , "" );
	let more =
		group.next( json!( [ manager( ONE ) , member( OTHER , "change" ) , member( THREE , "read" ) ] ) , false );
	assert_eq!( code( crew.save( ONE , &more , &[] ) ) , "bad_input" );
	crew.save( ONE , &more , &[ ( THREE , 2 ) ] ).unwrap();
	let ( mut items , lost , at ) = crew.news( THREE , &at );
	items.sort();
	assert_eq!( ( items , lost.len() ) , ( vec![ "a1".to_owned() , "b1".to_owned() ] , 0 ) );
	assert_eq!( crew.news( THREE , &at ).0 , [ ""; 0 ] );
	// Nobody has more on a list than in the group.
	assert_eq!( code( crew.put( THREE , "a" , A , 2 , Some( &list ) ) ) , "read_only" );
	crew.put( OTHER , "a" , A , 2 , Some( &list ) ).unwrap();
	assert_eq!( crew.news( THREE , &at ).0 , [ "a2" ] );

	// Whoever goes loses both, and both need a new secret.
	let fewer = more.next( json!( [ manager( ONE ) , member( OTHER , "change" ) ] ) , true );
	crew.save( ONE , &fewer , &[ ( ONE , 2 ) , ( OTHER , 2 ) ] ).unwrap();
	let ( items , lost , _ ) = crew.news( THREE , &at );
	assert_eq!( ( items.len() , lost.len() ) , ( 0 , 2 ) );
	assert_eq!(
		( &crew.read( ONE , G )[ "due" ] , crew.read( ONE , L )[ "due" ].is_string() ) ,
		( &Value::Null , true )
	);
	let renewed = list.next( list.members.clone() , true );
	assert_eq!( code( crew.save( ONE , &renewed , &[ ( ONE , 2 ) , ( G , 1 ) ] ) ) , "changed" );
	crew.save( ONE , &renewed , &[ ( ONE , 2 ) , ( G , 2 ) ] ).unwrap();
	assert_eq!( crew.read( ONE , L )[ "due" ] , Value::Null );
	assert!( crew.sees( OTHER , "a" ) && !crew.sees( THREE , "a" ) );
}

#[ test ]
fn who_waits_for_the_secret() {
	let crew = Crew::new();
	// Someone with no keys is on it, and sees nothing sealed until they have the secret.
	let list = Draft::first( L , "list" , json!( [ manager( ONE ) , member( FOUR , "read" ) ] ) );
	crew.save( ONE , &list , &[ ( ONE , 2 ) ] ).unwrap();
	crew.put( ONE , "a" , A , 1 , Some( &list ) ).unwrap();
	let ( items , _ , at ) = crew.news( FOUR , "" );
	assert_eq!( ( items.len() , crew.sees( FOUR , "a" ) ) , ( 0 , false ) );
	let people = &crew.host().people;
	people.add_test_account( FOUR , crew.host().instance.id , 1 , &SignKey::random().public() );
	let same = list.next( list.members.clone() , false );
	crew.save( ONE , &same , &[ ( FOUR , 1 ) ] ).unwrap();
	assert_eq!( crew.news( FOUR , &at ).0 , [ "a1" ] );
	assert!( crew.sees( FOUR , "a" ) );
}

#[ test ]
fn a_doc_that_moves() {
	let crew = Crew::new();
	crew.put( ONE , "a" , A , 1 , None ).unwrap();
	crew.put( ONE , "b" , B , 1 , None ).unwrap();
	let one = Draft::first(
		L ,
		"list" ,
		json!( [ manager( ONE ) , member( OTHER , "read" ) , member( THREE , "read" ) ] ) ,
	);
	crew.save( ONE , &one , &[ ( ONE , 2 ) , ( OTHER , 2 ) , ( THREE , 2 ) ] ).unwrap();
	let ( .. , at ) = crew.news( OTHER , "" );
	crew.put( ONE , "a" , A , 2 , Some( &one ) ).unwrap();
	let ( items , _ , at ) = crew.news( OTHER , &at );
	assert_eq!( items , [ "a2" ] );
	let ( .. , of_three ) = crew.news( THREE , "" );

	let other = Draft::first( M , "list" , json!( [ manager( ONE ) , member( THREE , "read" ) ] ) );
	crew.save( ONE , &other , &[ ( ONE , 2 ) , ( THREE , 2 ) ] ).unwrap();
	crew.put( ONE , "a" , A , 3 , Some( &other ) ).unwrap();
	let ( items , lost , _ ) = crew.news( OTHER , &at );
	assert_eq!( ( items.len() , lost ) , ( 0 , vec![ json!( { "uuid": A.to_string() } ) ] ) );
	let ( items , lost , _ ) = crew.news( THREE , &of_three );
	assert_eq!( ( items , lost.len() ) , ( vec![ "a3".to_owned() ] , 0 ) );
	assert_eq!( crew.news( ONE , "" ).0 , [ "b1" , "a3" ] );
	// It is the same after a restart.
	let Crew { shell , keys } = crew;
	let crew = Crew { shell: Shell { host: shell.host.reopen() , ..shell } , keys };
	assert_eq!( crew.news( ONE , "" ).0 , [ "b1" , "a3" ] );
}

#[ test ]
fn rights_that_end() {
	let crew = Crew::new();
	let now = jiff::Timestamp::now();
	let until = ( now + SignedDuration::from_hours( 1 ) ).strftime( "%Y-%m-%dT%H:%M:%SZ" ).to_string();
	let guest = json!( { "account": OTHER.to_string() , "can": "read" , "until": until } );
	let list = Draft::first( L , "list" , json!( [ manager( ONE ) , guest , member( THREE , "read" ) ] ) );
	crew.save( ONE , &list , &[ ( ONE , 2 ) , ( OTHER , 2 ) , ( THREE , 2 ) ] ).unwrap();
	crew.put( ONE , "a" , A , 1 , Some( &list ) ).unwrap();
	let ( .. , at ) = crew.news( OTHER , "" );
	let database = &crew.host().instance.database;
	let has_over = |at| database.view( |tx| lists::has_over( tx , at ) ).unwrap();
	let later = now + SignedDuration::from_hours( 2 );
	assert_eq!( ( has_over( now ) , has_over( later ) ) , ( false , true ) );
	database.update( |tx| lists::end_over( tx , later ) ).unwrap();
	assert!( !has_over( later ) );
	assert_eq!( crew.news( OTHER , &at ).1 , [ json!( { "list": L.to_string() } ) ] );
	assert!( !crew.sees( OTHER , "a" ) && crew.sees( THREE , "a" ) );
	assert!( crew.read( ONE , L )[ "due" ].is_string() );

	// Whoever is removed from the instance has no secret any more, and the list says so.
	database.update( |tx| lists::forget_account( tx , THREE , later ) ).unwrap();
	assert_eq!( crew.read( THREE , L ) , Value::Null );
	assert!( !crew.sees( THREE , "a" ) );
	let year = later + SignedDuration::from_hours( 367 * 24 );
	database.update( |tx| lists::thin_lost( tx , year ) ).unwrap();
	assert_eq!( crew.news( OTHER , &at ).1 , [ Value::Null; 0 ] );
}
