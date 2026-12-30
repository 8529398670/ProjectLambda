//! What one member can take of what everybody needs: keys, and places for files that come in pieces.

use std::sync::atomic::{ AtomicUsize , Ordering };

use serde_json::{ Value , json };

use super::api_keys::Shell;
use super::client::send;
use super::jobs::code;
use super::line::{ Line , opening , with_key };
use crate::people::roles::Role;

#[ test ]
fn a_key_has_a_largest_size() {
	let shell = Shell::open();
	let ( member , _ ) = shell.person( "Mem" , Role::User );
	let make = |collections: Value| {
		let input = json!( { "name": "k" , "collections": collections } );
		code( &shell.ask( &member , "api_keys.make" , &input ) ).to_owned()
	};
	assert_eq!( make( json!( { ( "n".repeat( 201 ) ): true } ) ) , "bad_input" );
	let many = |size: usize| ( 0..900 ).map( move |at| ( format!( "{at:0size$}" ) , json!( true ) ) );
	assert_eq!( make( Value::Object( many( 190 ).collect() ) ) , "not_possible" );
	assert_eq!( make( Value::Object( many( 40 ).collect() ) ) , "" );
}

#[ test ]
fn a_member_has_so_many_keys_at_most() {
	let shell = Shell::open();
	let ( member , _ ) = shell.person( "Mem" , Role::User );
	let ( other , _ ) = shell.person( "Oth" , Role::User );
	let make = |who| shell.ask( who , "api_keys.make" , &json!( { "name": "s" } ) );
	// At the same time, so that none gets past the count.
	let made = AtomicUsize::new( 0 );
	std::thread::scope( |scope| {
		for _ in 0..4 {
			scope.spawn( || {
				for _ in 0..27 {
					if code( &make( &member ) ).is_empty() {
						made.fetch_add( 1 , Ordering::Relaxed );
					}
				}
			});
		}
	});
	assert_eq!( made.into_inner() , 100 );
	assert_eq!( code( &make( &member ) ) , "not_possible" );
	assert_eq!( code( &make( &other ) ) , "" );
	let all = shell.ask( &member , "api_keys.list" , &json!( {} ) );
	let id = all[ "result" ][ "items" ][ 0 ][ "id" ].clone();
	assert_eq!( code( &shell.ask( &member , "api_keys.stop" , &json!( { "id": id } ) ) ) , "" );
	assert_eq!( code( &make( &member ) ) , "" );
	// The owner has no such limit.
	assert!( ( 0..102 ).all( |_| code( &make( &shell.owner ) ).is_empty() ) );
}

/// A connection of a script with its key.
struct Scripted<'a> {
	shell: &'a Shell ,
	key: String ,
	line: Line ,
}

impl<'a> Scripted<'a> {
	fn open( shell: &'a Shell , key: &str ) -> Self {
		let line = Line::connect_from( &shell.host , &[] ).unwrap();
		let answer = line.ask( &shell.host , &[] , &opening( &json!( { "key": key } ) ) );
		assert_eq!( answer.code() , "" , "{}" , answer.text() );
		Self { shell , key: key.to_owned() , line }
	}

	fn ask( &self , verb: &str , input: &Value ) -> Value {
		self.ask_with( verb , input , &[] )
	}

	fn ask_with( &self , verb: &str , input: &Value , beside: &[ u8 ] ) -> Value {
		let body = with_key( &json!( { "verb": verb , "input": input } ).to_string() , &self.key );
		let ( number , message ) = self.line.seal( &body );
		let length = u32::try_from( message.len() ).unwrap().to_be_bytes();
		let mut sent = [ &length[ .. ] , &message ].concat();
		if !beside.is_empty() {
			sent.extend( self.line.seal_beside( number , beside ) );
		}
		let headers = [ ( "Content-Type" , "application/octet-stream" ) ];
		let mut answer = send( &self.shell.host , "POST" , "/_host/sealed-bytes" , &headers , &sent );
		if answer.status != 200 {
			return answer.envelope();
		}
		let length = u32::from_be_bytes( answer.body[ ..4 ].try_into().unwrap() ) as usize;
		answer.body = answer.body[ 4..4 + length ].to_vec();
		self.line.read( number , answer ).envelope()
	}

	fn start( &self , doc: &str ) -> Value {
		let input = json!( { "collection": "a" , "doc": doc , "name": "f" , "type": "text/plain" , "in_pieces": true } );
		self.ask( "files.start" , &input )
	}
}

/// One member with eight keys has every place for files in pieces.
#[ test ]
fn a_member_leaves_places_for_files_in_pieces() {
	let shell = Shell::open();
	let ( member , _ ) = shell.person( "Mem" , Role::User );
	let ( _ , other ) = shell.make( &shell.owner , json!( {} ) );
	let doc = json!( { "collection": "a" , "id": "d" , "data": {} } );
	assert_eq!( shell.code( &other , "docs.create" , &doc ) , "" );
	let owner = Scripted::open( &shell , &other );
	let before = owner.start( "d" );
	assert_eq!( code( &before ) , "" , "{before}" );
	let own = json!( { "collection": "a" , "id": "m" , "data": {} } );
	let mut open = 0;
	for at in 0..8 {
		let ( _ , key ) = shell.make( &member , json!( {} ) );
		if at == 0 {
			assert_eq!( shell.code( &key , "docs.create" , &own ) , "" );
		}
		let line = Scripted::open( &shell , &key );
		for _ in 0..8 {
			let answer = line.start( "m" );
			if !code( &answer ).is_empty() {
				break;
			}
			open += 1;
		}
	}
	let owners = owner.start( "d" );
	assert_eq!( open , 16 );
	assert_eq!( code( &owners ) , "" );
}

/// Files that are not whole yet count together, and what one of them had is free again when it goes.
#[ test ]
fn open_files_share_the_storage_of_their_account() {
	let shell = Shell::open();
	let ( member , account ) = shell.person( "Mem" , Role::User );
	let limit = 10_000_000_u64;
	let input = json!( { "account": account.to_string() , "limits": { "storage": limit } } );
	assert_eq!( code( &shell.ask( &shell.owner , "members.set_limits" , &input ) ) , "" );
	let ( _ , key ) = shell.make( &member , json!( {} ) );
	let own = json!( { "collection": "a" , "id": "m" , "data": {} } );
	assert_eq!( shell.code( &key , "docs.create" , &own ) , "" );
	let line = Scripted::open( &shell , &key );
	let begin = || {
		let made = line.start( "m" );
		assert_eq!( code( &made ) , "" , "{made}" );
		( made[ "result" ][ "id" ].clone() , made[ "result" ][ "piece" ].as_u64().unwrap() )
	};
	let fill = |file: &Value , piece: u64| {
		let bytes = vec![ 7; usize::try_from( piece ).unwrap() ];
		let mut taken = 0;
		for number in 0..=limit / piece {
			let input = json!( { "file": file , "piece": number } );
			let sent = line.ask_with( "files.send" , &input , &bytes );
			if !code( &sent ).is_empty() {
				assert_eq!( code( &sent ) , "storage_full" , "{sent}" );
				return ( taken , true );
			}
			taken += piece;
		}
		( taken , false )
	};
	let ( first , piece ) = begin();
	let ( taken , is_full ) = fill( &first , piece );
	assert!(
		is_full && taken <= limit && taken + 2 * piece > limit ,
		"{taken} in pieces of {piece}"
	);
	let ( second , _ ) = begin();
	assert_eq!( fill( &second , piece ) , ( 0 , true ) );
	assert_eq!( code( &line.ask( "files.cancel" , &json!( { "file": first } ) ) ) , "" );
	assert_eq!( fill( &second , piece ) , ( taken , true ) );
}
