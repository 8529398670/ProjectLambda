//! Lambdas that were given the keys of some end-to-end docs.

use std::collections::{ BTreeMap , BTreeSet };

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

use super::sealed::{ A , B , Shell };
use super::*;
use crate::docs::permits::permit_of;
use crate::encryption::{ DocChange , DocKey , SignKey , Statement , made_doc_id , seal_body };
use crate::pieces::{ Needs , Piece , PieceKind , Ready };
use crate::store::PERMITS;

const C: Uuid = Uuid( [ 12; 16 ] );
const LAMBDA: Uuid = Uuid( [ 30; 16 ] );
const ACTION: Uuid = Uuid( [ 31; 16 ] );
const LATER: Uuid = Uuid( [ 32; 16 ] );

/// Three docs that the lambda may change, may read, and gets no key for.
pub struct Docs3 {
	pub shell: Shell ,
	pub keys: BTreeMap<Uuid , ( DocKey , String )> ,
}

fn text( raw: &[ u8 ] ) -> String {
	URL_SAFE_NO_PAD.encode( raw )
}

impl Docs3 {
	pub fn new() -> Self {
		let mut docs = Self { shell: Shell::new() , keys: BTreeMap::new() };
		for ( id , doc , n ) in [ ( "a" , A , 1 ) , ( "b" , B , 2 ) , ( "c" , C , 3 ) ] {
			let raw = [ doc.0[ 0 ]; 32 ];
			docs.keys.insert( doc , ( DocKey::read( raw.to_vec() ).unwrap() , text( &raw ) ) );
			docs.put( id , doc , 1 , &json!( { "n": n , "t": format!( "word{n}" ) } ) );
		}
		docs
	}

	/// Saves a doc as a device does.
	fn put( &self , id: &str , doc: Uuid , revision: u64 , data: &Value ) {
		let body = seal_body( &self.keys[ &doc ].0 , doc , revision , data.to_string().as_bytes() );
		let change =
			self.shell.sealed( &self.shell.key , 2 , ONE , "cards" , id , doc , revision , false , body );
		self.shell.send_as( "page one" , &change ).unwrap();
	}

	fn lambda( &self ) -> Piece {
		let names =
			[ ( "cards" , Access::Write ) , ( "reports" , Access::Write ) , ( "notes" , Access::Write ) ];
		Piece {
			id: LAMBDA ,
			name: "test/lambdas/sort".to_owned() ,
			kind: PieceKind::Lambda ,
			package: PathBuf::new() ,
			repo: "test".to_owned() ,
			commit: String::new() ,
			image: None ,
			shared: BTreeSet::new() ,
			alias: None ,
			pin: None ,
			health: None ,
			description: None ,
			input: None ,
			output: None ,
			rebuild: true ,
			collections: names.map( |( name , access )| ( name.to_owned() , access ) ).into() ,
			lambdas: BTreeSet::new() ,
			allowed_hosts: Default::default() ,
			secrets: BTreeSet::new() ,
			accounts: BTreeMap::new() ,
			retries: 0 ,
			keep_logs: Duration::ZERO ,
			undo: None ,
			jobs_only: false ,
			max_run: Duration::ZERO ,
			keep_results: Duration::ZERO ,
			timeout: Duration::from_secs( 1 ) ,
			needs: Needs {
				is_warm: false ,
				is_always: false ,
				memory: None ,
				cpu: None ,
				scratch: 0 ,
				ready: Ready::Auto ,
			} ,
			version: LAMBDA ,
			has_dockerfile: false ,
			is_wasm: false ,
			browser: BTreeSet::new() ,
			texts: Object::new() ,
			guide: None ,
			files: BTreeMap::new() ,
		}
	}

	fn signer( &self ) -> SignPublicKey {
		self.shell.host.instance.keys.lambda( LAMBDA ).public()
	}

	/// A good permit to change `a` and to add docs.
	fn permit( &self , action: Uuid ) -> Value {
		json!( {
			"lambda": "test/lambdas/sort" , "sign": text( self.signer().as_bytes() ) ,
			"instance": self.shell.host.instance.id.to_string() , "account": ONE.to_string() ,
			"action": action.to_string() , "ends": "2100-01-01T00:00:00Z" ,
			"collections": { self.shell.cards.to_string(): { "change": { A.to_string(): [ 1 , B.to_string() ] } , "create": true } } ,
		})
	}

	/// What the shell sends with a call.
	fn sent( &self , permit: &Value , signer: &SignKey ) -> Value {
		let permit = permit.to_string();
		let signature = text( &signer.sign( &Statement::lambda_permit( &permit ) ) );
		let keys =
			json!( { A.to_string(): self.keys[ &A ].1 , B.to_string(): self.keys[ &B ].1 } );
		json!( {
			"permit": permit , "signature": signature , "key_number": 2 ,
			"keys": { self.shell.cards.to_string(): keys } ,
		})
	}

	fn read( &self , sent: &Value ) -> Result<Option<Keyed> , Failure> {
		let host = &self.shell.host;
		let Json::Object( input ) =
			Json::parse( json!( { "docs": sent } ).to_string().as_bytes() ).unwrap()
		else {
			panic!( "it is an object" )
		};
		let keys = Keys {
			instance: host.instance.id ,
			given: Given::default() ,
			ending: Ending::default() ,
		};
		let Caller::Page( reach ) = keys.by_key( "page one" , Came::Directly ).unwrap() else {
			panic!( "it is a page" )
		};
		let newest = host.people.account_keys( ONE ).unwrap();
		let lambda = self.lambda();
		Keyed::read(
			ACTION ,
			&reach ,
			( &lambda , "test/lambdas/sort" ) ,
			&lambda.collections ,
			&host.instance ,
			newest.as_ref() ,
			&Input::from( input ) ,
		)
	}

	/// Starts a call with a good permit.
	pub fn start( &self ) {
		let keyed =
			self.read( &self.sent( &self.permit( ACTION ) , &self.shell.key ) ).unwrap().unwrap();
		*self.shell.host.given.lock().unwrap() = Some( Arc::new( keyed ) );
	}

	/// Uses a verb as the lambda, with the action of its call.
	fn send( &self , verb: &str , input: Value ) -> Result<Value , Failure> {
		let mut input = input;
		if verb != "docs.batch" {
			input[ "collection" ] = "cards".into();
		}
		let body = json!( { "verb": verb , "action_id": ACTION.to_string() , "input": input } );
		let bearer = Some( "lambda one".to_owned() );
		let sent = Sent { body: body.to_string().into_bytes() , bearer , ..Sent::default() };
		let result = self.shell.host.dispatcher.answer( sent ).outcome?;
		Ok( serde_json::from_str( &result.to_string() ).unwrap() )
	}

	/// How many docs each permit is kept for.
	fn permits( &self ) -> Vec<u64> {
		let all = |tx: &Tx| tx.all::<Value>( PERMITS );
		let all = self.shell.host.instance.database.view( all ).unwrap();
		all.into_iter().map( |( _ , permit )| permit[ "docs" ].as_u64().unwrap() ).collect()
	}
}

fn ids( answer: &Value ) -> Vec<&str> {
	answer[ "items" ].as_array().unwrap().iter().map( |one| one[ "id" ].as_str().unwrap() ).collect()
}

#[ test ]
fn only_what_was_given_opens() {
	let docs = Docs3::new();
	docs.start();
	let got = docs.send( "docs.get" , json!( { "id": "b" } ) ).unwrap();
	assert_eq!(
		( &got[ "data" ] , &got[ "mode" ] ) ,
		( &json!( { "n": 2 , "t": "word2" } ) , &json!( "end-to-end" ) )
	);
	assert!( got.get( "sealed" ).is_none() );
	let chosen = docs.send( "docs.get" , json!( { "ids": [ "a" ] , "fields": [ "n" ] } ) ).unwrap();
	assert_eq!( chosen[ "items" ][ 0 ][ "data" ] , json!( { "n": 1 } ) );
	assert_eq!( code( docs.send( "docs.get" , json!( { "id": "c" } ) ) ) , "no_key" );
	assert_eq!( code( docs.send( "docs.get" , json!( { "ids": [ "a" , "c" ] } ) ) ) , "no_key" );

	for verb in [ "docs.list" , "docs.query" ] {
		let all = docs.send( verb , json!( {} ) ).unwrap();
		assert_eq!( ( ids( &all ) , &all[ "closed" ] ) , ( vec![ "a" , "b" ] , &json!( 1 ) ) , "{verb}" );
	}
	let query = json!( {
		"where": { "field": "n" , "op": "at_least" , "value": 1 } , "sort": [ { "field": "n" , "descending": true } ] ,
		"search": { "text": "word" , "fields": [ "t" ] } , "limit": 1 , "count": true ,
	});
	let mut query = query;
	let first = docs.send( "docs.query" , query.clone() ).unwrap();
	assert_eq!(
		( ids( &first ) , &first[ "count" ] , &first[ "closed" ] ) ,
		( vec![ "b" ] , &json!( 2 ) , &json!( 1 ) )
	);
	query[ "cursor" ] = first[ "next" ].clone();
	assert_eq!( ids( &docs.send( "docs.query" , query ).unwrap() ) , [ "a" ] );

	// Another device gave the doc a new key in the meantime.
	let other = DocKey::random();
	let body = seal_body( &other , B , 2 , b"{}" );
	let change = docs.shell.sealed( &docs.shell.key , 2 , ONE , "cards" , "b" , B , 2 , false , body );
	docs.shell.send_as( "page one" , &change ).unwrap();
	assert_eq!( code( docs.send( "docs.get" , json!( { "id": "b" } ) ) ) , "no_key" );
	assert_eq!( docs.send( "docs.list" , json!( {} ) ).unwrap()[ "closed" ] , 2 );
	// Only a lambda gets what the host opens for it.
	let seen = docs
		.shell
		.host
		.send( "docs.get" , &json!( { "collection": "cards" , "id": "a" } ) )
		.unwrap();
	assert!( seen.get( "data" ).is_none() && seen[ "sealed" ].is_object() );
}

#[ test ]
fn changes_of_a_lambda() {
	let docs = Docs3::new();
	docs.start();
	let set = |id: &str| json!( { "id": id , "fields": { "n": 7 } } );
	assert_eq!( code( docs.send( "docs.set" , set( "b" ) ) ) , "not_allowed" );
	assert_eq!( code( docs.send( "docs.set" , set( "c" ) ) ) , "no_key" );
	assert_eq!( code( docs.send( "docs.set" , set( "none" ) ) ) , "not_found" );
	assert_eq!( docs.send( "docs.set" , set( "a" ) ).unwrap()[ "revision" ] , 2 );
	let mut old = set( "a" );
	old[ "base_revision" ] = 1.into();
	assert_eq!( code( docs.send( "docs.set" , old ) ) , "changed" );
	// The same doc again, in the same call.
	let added =
		docs.send( "docs.add_to_number" , json!( { "id": "a" , "field": "n" , "by": 1 } ) ).unwrap();
	assert_eq!( ( &added[ "value" ] , &added[ "revision" ] ) , ( &json!( 8 ) , &json!( 3 ) ) );
	let data = json!( { "n": 9 } );
	docs.send( "docs.create" , json!( { "id": "new" , "data": data } ) ).unwrap();
	assert_eq!(
		code( docs.send( "docs.create" , json!( { "id": "new" , "data": data } ) ) ) ,
		"id_taken"
	);
	docs.send( "docs.set" , set( "new" ) ).unwrap();
	assert_eq!(
		docs.send( "docs.get" , json!( { "id": "new" } ) ).unwrap()[ "data" ] ,
		json!( { "n": 7 } )
	);
	docs.send( "docs.create" , json!( { "data": {} } ) ).unwrap();
	// Three docs, and a note for each of the five changes.
	assert_eq!( docs.permits() , [ 8 ] );

	// All that a device needs to check it comes along.
	let changes = docs.shell.changes( "" );
	let permit = docs.permit( ACTION ).to_string();
	let shown = changes[ "permits" ].as_object().unwrap();
	assert_eq!( shown.len() , 1 );
	let ( name , given ) = shown.iter().next().unwrap();
	assert_eq!( ( &given[ "text" ] , &given[ "key_number" ] ) , ( &json!( permit ) , &json!( 2 ) ) );
	let bytes = |text: &Value| URL_SAFE_NO_PAD.decode( text.as_str().unwrap() ).unwrap();
	let mut checked = 0;
	// Not all of them fit in one answer.
	assert_eq!( changes[ "more" ] , true );
	let rest = docs.shell.changes( changes[ "next" ].as_str().unwrap() );
	assert_eq!( rest[ "permits" ] , changes[ "permits" ] );
	let items = [ &changes , &rest ].map( |part| part[ "items" ].as_array().unwrap() );
	for item in items.into_iter().flatten() {
		let sealed = &item[ "sealed" ];
		if sealed.get( "permit" ).is_none() {
			continue;
		}
		assert_eq!( &sealed[ "permit" ] , name );
		assert_eq!( sealed[ "action" ] , ACTION.to_string() );
		let ( doc , id ): ( Uuid , _ ) =
			( item[ "uuid" ].as_str().unwrap().parse().unwrap() , item[ "id" ].as_str().unwrap() );
		assert_eq!( doc == made_doc_id( ACTION , docs.shell.cards , id ) , doc != A );
		let change = DocChange {
			instance: docs.shell.host.instance.id ,
			collection: docs.shell.cards ,
			doc ,
			account: ONE ,
			revision: item[ "revision" ].as_u64().unwrap() ,
			deleted: false ,
			action: ACTION ,
			key_number: 2 ,
			key: &bytes( &sealed[ "key" ] ) ,
			body: &bytes( &sealed[ "body" ] ) ,
			files_keys: &[] ,
			id ,
		};
		let signature = bytes( &sealed[ "signature" ] );
		docs.signer().check( &Statement::doc_change( &change ) , &signature ).unwrap();
		checked += 1;
	}
	assert_eq!( checked , 3 );
	let some = json!( { "collection": "cards" , "ids": [ "a" , "b" , "new" ] } );
	assert_eq!( docs.shell.host.send( "docs.get" , &some ).unwrap()[ "permits" ] , changes[ "permits" ] );

	// A permit goes with the last doc that needs it.
	let kept = || {
		let mut changes = docs.shell.changes( "" );
		loop {
			let items = changes[ "items" ].as_array().unwrap();
			if let Some( found ) = items.iter().find( |item| item[ "id" ] == "new" ) {
				return found[ "sealed" ][ "body" ].as_str().unwrap().len();
			}
			assert_eq!( changes[ "more" ] , true );
			changes = docs.shell.changes( changes[ "next" ].as_str().unwrap() );
		}
	};
	let before = kept();
	docs.send( "docs.delete" , json!( { "id": "new" } ) ).unwrap();
	assert!( kept() < before );
	// The state before is an old copy now, which needs it too.
	assert_eq!( docs.permits() , [ 10 ] );
	docs.put( "a" , A , 4 , &json!( { "n": 10 } ) );
	assert_eq!( docs.permits() , [ 9 ] );
	let b = json!( { "collection": "cards" , "ids": [ "a" , "b" ] } );
	assert!( docs.shell.host.send( "docs.get" , &b ).unwrap().get( "permits" ).is_none() );
	let batch = json!( { "changes": [
		{ "verb": "docs.set" , "input": { "collection": "cards" , "id": "a" , "fields": { "n": 1 } } } ,
		{ "verb": "docs.set" , "input": { "collection": "cards" , "id": "b" , "fields": { "n": 1 } } } ,
	]});
	let failure = docs.send( "docs.batch" , batch ).unwrap_err();
	assert_eq!( ( &*failure.code , &failure.details[ "index" ] ) , ( "not_allowed" , &Json::from( 1 ) ) );
	assert_eq!( docs.permits() , [ 9 ] );
	// Nothing is left of the other one, so it needs none.
	docs.shell.host.send( "docs.purge" , &json!( { "collection": "cards" , "id": "new" } ) ).unwrap();
	assert_eq!( docs.permits() , [ 5 ] );
	let tx = |tx: &Tx| find( tx , &docs.shell.host.instance , docs.shell.cards , "a" );
	let ( _ , meta ) = docs.shell.host.instance.database.view( tx ).unwrap().unwrap();
	assert_eq!( permit_of( &meta ) , None );

	// The next call has none of it.
	*docs.shell.host.given.lock().unwrap() = None;
	assert_eq!( code( docs.send( "docs.set" , set( "a" ) ) ) , "end_to_end" );
}

#[ test ]
fn permits_for_something_else() {
	let docs = Docs3::new();
	let key = &docs.shell.key;
	let good = docs.permit( ACTION );
	docs.read( &docs.sent( &good , key ) ).unwrap().unwrap();
	assert!( docs.read( &Value::Null ).unwrap().is_none() );
	let failed = |sent: &Value| docs.read( sent ).map( |_| () ).unwrap_err().code;

	assert_eq!( failed( &docs.sent( &good , &SignKey::random() ) ) , "bad_signature" );
	let reports = docs.shell.host.instance.collections.find( "reports" ).unwrap().id.to_string();
	let boards = docs.shell.host.instance.collections.find( "boards" ).unwrap().id.to_string();
	let rights = |collection: &str| json!( { collection: { "change": { A.to_string(): [ 1 , B.to_string() ] } , "create": false } } );
	for ( name , value ) in [
		( "lambda" , json!( "test/lambdas/other" ) ) ,
		( "sign" , json!( text( SignKey::random().public().as_bytes() ) ) ) ,
		( "instance" , json!( B.to_string() ) ) ,
		( "account" , json!( OTHER.to_string() ) ) ,
		( "action" , json!( LATER.to_string() ) ) ,
		( "ends" , json!( "2020-01-01T00:00:00Z" ) ) ,
		// The page can only read the first, the lambda does not list the second, and nobody
		// made the third.
		( "collections" , rights( &reports ) ) ,
		( "collections" , rights( &boards ) ) ,
		( "collections" , rights( &B.to_string() ) ) ,
	] {
		let mut permit = good.clone();
		permit[ name ] = value.clone();
		assert_eq!( failed( &docs.sent( &permit , key ) ) , "not_allowed" , "{name} {value}" );
		// Changed after it was signed.
		let mut sent = docs.sent( &good , key );
		sent[ "permit" ] = permit.to_string().into();
		assert_eq!( failed( &sent ) , "bad_signature" , "{name} {value}" );
	}
	let mut permit = good.clone();
	permit[ "more" ] = 1.into();
	assert_eq!( failed( &docs.sent( &permit , key ) ) , "bad_input" );

	let sent = docs.sent( &good , key );
	let one = |doc: &str , key: &str| json!( { doc: key } );
	let ( doc , raw ) = ( A.to_string() , docs.keys[ &A ].1.as_str() );
	for ( name , value , want ) in [
		( "key_number" , json!( 1 ) , "changed" ) ,
		( "signature" , json!( "=" ) , "bad_signature" ) ,
		( "keys" , Value::Null , "bad_input" ) ,
		( "keys" , json!( { boards: one( &doc , raw ) } ) , "not_allowed" ) ,
		( "keys" , json!( { docs.shell.cards.to_string(): one( &doc , "AAAA" ) } ) , "bad_input" ) ,
		( "keys" , json!( { docs.shell.cards.to_string(): one( "a" , raw ) } ) , "bad_input" ) ,
		( "keys" , json!( { docs.shell.cards.to_string(): [] } ) , "bad_input" ) ,
	] {
		let mut sent = sent.clone();
		sent[ name ] = value.clone();
		assert_eq!( failed( &sent ) , want , "{name} {value}" );
	}
}
