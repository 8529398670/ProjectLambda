//! End-to-end docs. The tests seal and sign them as the shell does.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

use super::*;
use crate::encryption::{ BODY_GROWS , DocChange , DocNote , SignedMode , Statement , WRAPPED_KEY_SIZE };

/// A collection called `cards` for end-to-end docs, and an account that signs.
pub struct Shell {
	pub host: Host ,
	pub key: SignKey ,
	pub cards: Uuid ,
}

/// One change, with the signature that belongs to it unless a test spoils something.
pub struct Change {
	pub input: Value ,
	pub action: Uuid ,
}

impl Shell {
	pub fn new() -> Self {
		let folder = TempDir::new().unwrap();
		let people = open_people( &folder );
		let instance = people.add_test_instance();
		for ( name , encryption ) in
			[ ( "cards" , "end-to-end" ) , ( "boards" , "host-readable" ) , ( "reports" , "end-to-end" ) ]
		{
			let indexes = if name == "boards" { "\nindexes: {filter: [n]}" } else { "" };
			let text = format!( "name: {name}\nnew_docs: {{encryption: {encryption}}}{indexes}" );
			instance.collections.add( &text , &instance.database ).unwrap();
		}
		let key = SignKey::random();
		people.add_test_account( ONE , instance.id , 2 , &key.public() );
		let cards = instance.collections.find( "cards" ).unwrap().id;
		Self { host: Host::over( folder , people , instance ) , key , cards }
	}

	pub fn change(
		&self ,
		collection: &str ,
		id: &str ,
		doc: Uuid ,
		revision: u64 ,
		deleted: bool ,
	) -> Change {
		let size = if deleted { 2 } else { 20 };
		self.signed( &self.key , 2 , ONE , collection , id , doc , revision , deleted , size )
	}

	#[ expect( clippy::too_many_arguments , reason = "each is one field of what is signed" ) ]
	pub fn signed(
		&self ,
		signer: &SignKey ,
		key_number: u64 ,
		account: Uuid ,
		collection: &str ,
		id: &str ,
		doc: Uuid ,
		revision: u64 ,
		deleted: bool ,
		size: usize ,
	) -> Change {
		let body = vec![ revision as u8; size + BODY_GROWS ];
		self.sealed( signer , key_number , account , collection , id , doc , revision , deleted , body )
	}

	#[ expect( clippy::too_many_arguments , reason = "each is one field of what is signed" ) ]
	pub fn sealed(
		&self ,
		signer: &SignKey ,
		key_number: u64 ,
		account: Uuid ,
		collection: &str ,
		id: &str ,
		doc: Uuid ,
		revision: u64 ,
		deleted: bool ,
		body: Vec<u8> ,
	) -> Change {
		self.with_files(
			signer ,
			key_number ,
			account ,
			collection ,
			id ,
			doc ,
			revision ,
			deleted ,
			body ,
			&[] ,
		)
	}

	/// The same for a doc that has older files.
	#[ expect( clippy::too_many_arguments , reason = "each is one field of what is signed" ) ]
	pub fn with_files(
		&self ,
		signer: &SignKey ,
		key_number: u64 ,
		account: Uuid ,
		collection: &str ,
		id: &str ,
		doc: Uuid ,
		revision: u64 ,
		deleted: bool ,
		body: Vec<u8> ,
		files_keys: &[ u8 ] ,
	) -> Change {
		let action = Uuid::random();
		let key = vec![ 1; WRAPPED_KEY_SIZE ];
		let place =
			self.host.instance.collections.find( collection ).map_or( self.cards , |one| one.id );
		let signature = signer.sign( &Statement::doc_change( &DocChange {
			instance: self.host.instance.id ,
			collection: place ,
			doc ,
			account ,
			revision ,
			deleted ,
			action ,
			key_number ,
			key: &key ,
			body: &body ,
			files_keys ,
			id ,
		}));
		let text = |raw: &[ u8 ]| URL_SAFE_NO_PAD.encode( raw );
		let mut input = json!( {
			"collection": collection , "id": id , "uuid": doc.to_string() , "revision": revision ,
			"deleted": deleted , "key": text( &key ) , "key_number": key_number , "body": text( &body ) ,
			"signature": text( &signature ) ,
		});
		let note = vec![ 7; 1 + BODY_GROWS ];
		let signature = signer.sign( &Statement::doc_undo( &DocNote {
			instance: self.host.instance.id ,
			collection: place ,
			doc ,
			account ,
			revision ,
			action ,
			key_number ,
			note: &note ,
		}));
		( input[ "note" ] , input[ "note_signature" ] ) = ( text( &note ).into() , text( &signature ).into() );
		if !files_keys.is_empty() {
			input[ "files_keys" ] = text( files_keys ).into();
		}
		Change { input , action }
	}

	pub fn send_as( &self , caller: &str , change: &Change ) -> Result<Value , Failure> {
		let entry = json!( { "verb": "docs.put" , "input": change.input } );
		self.batch( caller , change.action , &json!( [ entry ] ) )
			.map( |mut done| done[ "results" ][ 0 ].take() )
	}

	fn batch( &self , caller: &str , action: Uuid , changes: &Value ) -> Result<Value , Failure> {
		let body = json!( {
			"verb": "docs.batch" , "action_id": action.to_string() , "input": { "changes": changes } ,
		});
		let sent = Sent {
			body: body.to_string().into_bytes() ,
			bearer: Some( caller.to_owned() ) ,
			..Sent::default()
		};
		let result = self.host.dispatcher.answer( sent ).outcome?;
		Ok( serde_json::from_str( &result.to_string() ).unwrap() )
	}

	pub fn put(
		&self ,
		id: &str ,
		doc: Uuid ,
		revision: u64 ,
		deleted: bool ,
	) -> Result<Value , Failure> {
		self.send_as( "page one" , &self.change( "cards" , id , doc , revision , deleted ) )
	}

	/// What changed after a position. An empty one is the start.
	pub fn changes( &self , after: &str ) -> Value {
		self.host
			.send( "docs.changes" , &json!( { "collection": "cards" , "after": after } ) )
			.unwrap()
	}
}

pub const A: Uuid = Uuid( [ 10; 16 ] );
pub const B: Uuid = Uuid( [ 11; 16 ] );

#[ test ]
fn the_life_of_a_sealed_doc() {
	let shell = Shell::new();
	let first = shell.change( "cards" , "a" , A , 1 , false );
	let made = shell.send_as( "page one" , &first ).unwrap();
	assert_eq!( ( &made[ "id" ] , &made[ "revision" ] ) , ( &json!( "a" ) , &json!( 1 ) ) );
	let found = json!( { "collection": "cards" , "id": "a" } );
	let got = shell.host.send( "docs.get" , &found ).unwrap();
	let want = json!( {
		"id": "a" , "uuid": A.to_string() , "revision": 1 , "mode": "end-to-end" ,
		"owner": ONE.to_string() , "created_at": made[ "created_at" ] , "changed_at": made[ "changed_at" ] ,
		"sealed": {
			"action": first.action.to_string() , "key": first.input[ "key" ] , "key_number": 2 ,
			"body": first.input[ "body" ] , "signature": first.input[ "signature" ] ,
		} ,
	});
	assert_eq!( got , want );
	let listed = shell.host.send( "docs.list" , &json!( { "collection": "cards" } ) ).unwrap();
	assert_eq!( listed , json!( { "items": [ want ] , "next": "" } ) );

	// Only a write with the next revision fits.
	for ( revision , code_wanted ) in [ ( 1 , "id_taken" ) , ( 3 , "changed" ) , ( 2 , "" ) , ( 2 , "changed" ) ] {
		assert_eq!( code( shell.put( "a" , A , revision , false ) ) , code_wanted , "{revision}" );
	}
	let failure = shell.put( "a" , A , 2 , false ).unwrap_err();
	assert_eq!( ( failure.status , &failure.details[ "revision" ] ) , ( 412 , &Json::from( 2 ) ) );
	assert_eq!( code( shell.put( "none" , B , 2 , false ) ) , "changed" );
	assert_eq!( code( shell.put( "none" , B , 1 , true ) ) , "bad_input" );
	// The UUID and the ID belong together.
	assert_eq!( code( shell.put( "a" , B , 3 , false ) ) , "bad_input" );
	assert_eq!( code( shell.put( "b" , A , 1 , false ) ) , "bad_input" );

	shell.put( "a" , A , 3 , true ).unwrap();
	assert_eq!( code( shell.host.send( "docs.get" , &found ) ) , "not_found" );
	assert_eq!( code( shell.put( "a" , A , 4 , false ) ) , "not_found" );
	assert_eq!( code( shell.put( "a" , B , 1 , false ) ) , "id_taken" );
}

#[ test ]
fn everything_in_a_change_is_signed() {
	let shell = Shell::new();
	shell.put( "a" , A , 1 , false ).unwrap();
	let spoiled = |name: &str , value: Value| {
		let mut change = shell.change( "cards" , "a" , A , 2 , false );
		change.input[ name ] = value;
		code( shell.send_as( "page one" , &change ) )
	};
	let text = |raw: &[ u8 ]| Value::from( URL_SAFE_NO_PAD.encode( raw ) );
	for ( name , value ) in [
		( "collection" , json!( "boards" ) ) ,
		( "id" , json!( "b" ) ) ,
		( "uuid" , json!( B.to_string() ) ) ,
		( "revision" , json!( 3 ) ) ,
		( "key" , text( &[ 2; WRAPPED_KEY_SIZE ] ) ) ,
		( "body" , text( &[ 3; 20 + BODY_GROWS ] ) ) ,
		( "signature" , text( &[ 0x81; 65 ] ) ) ,
		( "signature" , text( &[] ) ) ,
	] {
		assert_eq!( spoiled( name , value ) , "bad_signature" , "{name}" );
	}
	for ( name , value ) in [
		( "uuid" , json!( "a" ) ) ,
		( "revision" , json!( 0 ) ) ,
		( "revision" , json!( null ) ) ,
		( "key" , text( &[ 1; 32 ] ) ) ,
		( "key" , json!( "=" ) ) ,
		( "body" , text( &[ 1; BODY_GROWS - 1 ] ) ) ,
		( "id" , json!( "a/b" ) ) ,
	] {
		assert_eq!( spoiled( name , value ) , "bad_input" , "{name}" );
	}
	let mut kept = shell.change( "cards" , "a" , A , 2 , true );
	kept.input[ "deleted" ] = json!( false );
	assert_eq!( code( shell.send_as( "page one" , &kept ) ) , "bad_signature" );
	let mut other_action = shell.change( "cards" , "a" , A , 2 , false );
	other_action.action = Uuid::random();
	assert_eq!( code( shell.send_as( "page one" , &other_action ) ) , "bad_signature" );

	let signed = |key: &SignKey , number , account , size| {
		let change = shell.signed( key , number , account , "cards" , "a" , A , 2 , false , size );
		shell.send_as( "page one" , &change )
	};
	assert_eq!( code( signed( &SignKey::random() , 2 , ONE , 20 ) ) , "bad_signature" );
	assert_eq!( code( signed( &shell.key , 2 , OTHER , 20 ) ) , "bad_signature" );
	let old = signed( &shell.key , 1 , ONE , 20 ).unwrap_err();
	assert_eq!( ( &*old.code , &old.details[ "key_number" ] ) , ( "changed" , &Json::from( 2 ) ) );
	assert_eq!( code( signed( &shell.key , 2 , ONE , 1001 ) ) , "too_big" );
	signed( &shell.key , 2 , ONE , 1000 ).unwrap();
}

#[ test ]
fn who_can_save_sealed_docs() {
	let shell = Shell::new();
	let change = shell.change( "cards" , "a" , A , 1 , false );
	assert_eq!( code( shell.send_as( "lambda one" , &change ) ) , "not_allowed" );
	// Someone without keys has signed nothing.
	assert_eq!( code( shell.send_as( "page other" , &change ) ) , "bad_signature" );
	let input = &change.input;
	assert_eq!( code( shell.host.send( "docs.put" , input ) ) , "unknown_verb" );
	let read_only = shell.change( "reports" , "a" , A , 1 , false );
	assert_eq!( code( shell.send_as( "page one" , &read_only ) ) , "not_allowed" );

	shell.send_as( "page one" , &change ).unwrap();
	for ( verb , input ) in on_a() {
		if verb != "docs.get" {
			assert_eq!( code( shell.host.send( verb , &input ) ) , "end_to_end" , "{verb}" );
		}
		let want = if verb == "docs.get" { "no_key" } else { "end_to_end" };
		assert_eq!( code( shell.host.send_as( "lambda one" , verb , &input ) ) , want , "{verb}" );
		assert_eq!( code( shell.host.send_as( "page other" , verb , &input ) ) , "not_found" , "{verb}" );
	}
	let plain = json!( { "collection": "cards" , "id": "p" , "data": {} } );
	assert_eq!( code( shell.host.send( "docs.create" , &plain ) ) , "end_to_end" );

	let all = json!( { "collection": "cards" } );
	for verb in [ "docs.list" , "docs.query" ] {
		let seen = shell.host.send_as( "lambda one" , verb , &all ).unwrap();
		assert_eq!( seen , json!( { "items": [] , "next": "" , "closed": 1 } ) , "{verb}" );
		let seen = shell.host.send_as( "lambda other" , verb , &all ).unwrap();
		assert_eq!( seen , json!( { "items": [] , "next": "" } ) , "{verb}" );
	}
	assert_eq!( code( shell.host.send_as( "lambda one" , "docs.changes" , &all ) ) , "not_allowed" );
}

#[ test ]
fn both_modes_in_one_collection() {
	let shell = Shell::new();
	let plain = |id: &str| json!( { "verb": "docs.create" , "input": { "collection": "boards" , "id": id , "data": { "n": 1 } } } );
	let sealed = shell.change( "boards" , "s" , A , 1 , false );
	let entry = json!( { "verb": "docs.put" , "input": sealed.input } );
	// All of it is saved, or nothing.
	let failure = shell
		.batch( "page one" , sealed.action , &json!( [ plain( "p" ) , entry , plain( "p" ) ] ) )
		.unwrap_err();
	assert_eq!( ( &*failure.code , &failure.details[ "index" ] ) , ( "id_taken" , &Json::from( 2 ) ) );
	let all = json!( { "collection": "boards" } );
	assert_eq!( shell.host.send( "docs.list" , &all ).unwrap()[ "items" ] , json!( [] ) );
	shell.batch( "page one" , sealed.action , &json!( [ plain( "p" ) , entry ] ) ).unwrap();

	let count = |answer: Value| answer[ "items" ].as_array().unwrap().len();
	assert_eq!( count( shell.host.send( "docs.list" , &all ).unwrap() ) , 2 );
	for input in [
		json!( { "field": "n" , "op": "is" , "value": 1 } ) ,
		json!( { "field": "x" , "op": "is_missing" } ) ,
	] {
		let query = json!( { "collection": "boards" , "where": input } );
		let found = shell.host.send( "docs.query" , &query ).unwrap();
		assert_eq!( ( &found[ "items" ][ 0 ][ "id" ] , &found[ "closed" ] ) , ( &json!( "p" ) , &json!( 1 ) ) );
		assert_eq!( count( found ) , 1 );
	}
	// A sealed change never takes the place of a doc that the host can open.
	let place =
		shell.host.send( "docs.get" , &json!( { "collection": "boards" , "id": "p" } ) ).unwrap();
	let doc = place[ "uuid" ].as_str().unwrap().parse().unwrap();
	let over = shell.change( "boards" , "p" , doc , 2 , false );
	assert_eq!( code( shell.send_as( "page one" , &over ) ) , "bad_input" );
	let changes = shell.host.send( "docs.changes" , &all ).unwrap();
	assert_eq!( changes[ "items" ][ 0 ][ "data" ] , r#"{"n":1}"# );
	assert!( changes[ "items" ][ 1 ][ "sealed" ].is_object() );
	shell.host.send( "docs.delete" , &json!( { "collection": "boards" , "id": "p" } ) ).unwrap();
	let changes = shell.host.send( "docs.changes" , &all ).unwrap();
	let gone = &changes[ "items" ][ 1 ];
	assert_eq!( ( &gone[ "id" ] , &gone[ "deleted" ] ) , ( &json!( "p" ) , &json!( true ) ) );
	assert!( gone.get( "data" ).is_none() );
}

#[ test ]
fn what_changed_since() {
	let shell = Shell::new();
	let ids = |answer: &Value| -> Vec<String> {
		let items = answer[ "items" ].as_array().unwrap().iter();
		items.map( |one| format!( "{}{}" , one[ "id" ].as_str().unwrap() , one[ "revision" ] ) ).collect()
	};
	let next = |answer: &Value| answer[ "next" ].as_str().unwrap().to_owned();
	let mut none = shell.changes( "" );
	let start = next( &none );
	none.as_object_mut().unwrap().remove( "next" );
	assert_eq!( none , json!( { "items": [] , "lost": [] , "lists": [] , "more": false } ) );
	// The same text comes back as long as nothing is new.
	assert_eq!( next( &shell.changes( &start ) ) , start );
	shell.put( "a" , A , 1 , false ).unwrap();
	shell.put( "b" , B , 1 , false ).unwrap();
	let both = shell.changes( "" );
	assert_eq!( ids( &both ) , [ "a1" , "b1" ] );
	assert_eq!( ids( &shell.changes( &start ) ) , [ "a1" , "b1" ] );
	let second = next( &both );
	// It says nothing about how much there is.
	assert!( second != start && second.len() == start.len() );
	shell.put( "a" , A , 2 , false ).unwrap();
	// Each doc is there once, at its last change.
	assert_eq!( ids( &shell.changes( "" ) ) , [ "b1" , "a2" ] );
	let third = shell.changes( &second );
	assert_eq!( ids( &third ) , [ "a2" ] );
	assert_eq!( third[ "items" ][ 0 ][ "change" ] , 3 );
	shell.put( "b" , B , 2 , true ).unwrap();
	let after = shell.changes( &next( &third ) );
	assert_eq!(
		( ids( &after ) , &after[ "items" ][ 0 ][ "deleted" ] ) ,
		( vec![ "b2".to_owned() ] , &json!( true ) )
	);
	let fourth = next( &after );
	assert_eq!( ids( &shell.changes( &fourth ) ) , [ ""; 0 ] );
	// Someone else gets nothing, and gets on.
	let other =
		shell.host.send_as( "page other" , "docs.changes" , &json!( { "collection": "cards" } ) );
	let other = other.unwrap();
	assert_eq!( ( ids( &other ) , &other[ "more" ] ) , ( Vec::new() , &json!( false ) ) );
	// Nobody goes on from the position of another account, or from one that they made up.
	for after in [ next( &other ) , "AAAA".to_owned() , "0".to_owned() ] {
		let input = json!( { "collection": "cards" , "after": after } );
		assert_eq!( code( shell.host.send( "docs.changes" , &input ) ) , "bad_input" );
	}

	// Each is about 1,700 bytes, and an answer has 5,000 at most.
	for number in 0..5 {
		let ( id , doc ) = ( format!( "k{number}" ) , Uuid( [ 20 + number; 16 ] ) );
		let change = shell.signed( &shell.key , 2 , ONE , "cards" , &id , doc , 1 , false , 1000 );
		shell.send_as( "page one" , &change ).unwrap();
	}
	let ( mut after , mut seen , mut parts ) = ( fourth , Vec::new() , 0 );
	loop {
		let part = shell.changes( &after );
		seen.extend( ids( &part ) );
		after = next( &part );
		parts += 1;
		if part[ "more" ] == json!( false ) {
			break;
		}
	}
	assert_eq!( seen , [ "k01" , "k11" , "k21" , "k31" , "k41" ] );
	assert!( parts > 1 );

	let shell = Shell { host: shell.host.reopen() , ..shell };
	assert_eq!( next( &shell.changes( &after ) ) , after );
}

#[ test ]
fn deleting_on_a_full_disk() {
	let mut shell = Shell::new();
	shell.put( "a" , A , 1 , false ).unwrap();
	let taken = used( shell.host.folder.path() ).unwrap();
	shell.host.limit_disk( taken );
	assert_eq!( code( shell.put( "a" , A , 2 , false ) ) , "out_of_space" );
	// A body would be a way around the limit.
	let larger = shell.signed( &shell.key , 2 , ONE , "cards" , "a" , A , 2 , true , 3 );
	assert_eq!( code( shell.send_as( "page one" , &larger ) ) , "bad_input" );
	assert_eq!( code( shell.put( "a" , A , 2 , true ) ) , "" );
}

#[ test ]
fn a_signed_mode() {
	let shell = Shell::new();
	let boards = shell.host.instance.collections.find( "boards" ).unwrap().id;
	let sign = |key: &SignKey , number: u64 , mode: SignedMode , said: &str| {
		let statement = Statement::collection_mode( shell.host.instance.id , boards , number , mode );
		let input = json!( {
			"collection": "boards" , "mode": said , "number": number , "key_number": 2 ,
			"signature": URL_SAFE_NO_PAD.encode( key.sign( &statement ) ) ,
			"proof": URL_SAFE_NO_PAD.encode( [ 7; 32 ] ) ,
		});
		code( shell.host.send( "collections.sign_mode" , &input ) )
	};
	let readable = SignedMode::HostReadable;
	assert_eq!( sign( &SignKey::random() , 1 , readable , "host-readable" ) , "bad_signature" );
	assert_eq!( sign( &shell.key , 1 , SignedMode::EndToEnd , "host-readable" ) , "bad_signature" );
	assert_eq!( sign( &shell.key , 1 , readable , "open" ) , "bad_input" );
	assert_eq!( sign( &shell.key , 1 , readable , "host-readable" ) , "" );
	let statement = Statement::collection_mode( shell.host.instance.id , boards , 2 , readable );
	let input = json!( {
		"collection": "boards" , "mode": "host-readable" , "number": 2 , "key_number": 2 ,
		"signature": URL_SAFE_NO_PAD.encode( shell.key.sign( &statement ) ) ,
		"proof": URL_SAFE_NO_PAD.encode( [ 7; 33 ] ) ,
	});
	assert_eq!( code( shell.host.send( "collections.sign_mode" , &input ) ) , "bad_input" );
	assert_eq!( sign( &shell.key , 1 , readable , "host-readable" ) , "changed" );
	assert_eq!( sign( &shell.key , 2 , SignedMode::EndToEnd , "end-to-end" ) , "" );
	let state = shell.host.instance.database.view( |tx| Collection::state( tx , boards ) ).unwrap();
	let mode = &state.modes[ &ONE ];
	assert_eq!( ( mode.number , mode.encryption ) , ( 2 , Encryption::EndToEnd ) );
	let input = json!( { "collection": "reports" } );
	assert_eq!( code( shell.host.send( "collections.sign_mode" , &input ) ) , "not_allowed" );
	assert_eq!(
		code( shell.host.send_as( "lambda one" , "collections.sign_mode" , &input ) ) ,
		"not_allowed"
	);
}
