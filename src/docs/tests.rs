use std::collections::BTreeSet;
use std::fs;
use std::sync::Mutex;
use std::thread;
use std::time::Duration;

use serde_json::{ Value , json };
use tempfile::TempDir;

use super::*;
use crate::actions::About;
use crate::attached::{ self , Attached };
use crate::config::PeopleLimits;
use crate::disk::used;
use crate::encryption::{ HostKeys , Key , SignKey , SignPublicKey };
use crate::keys::Ending;
use crate::lambdas::Keyed;
use crate::links::text::Kind as LinkKind;
use crate::links::{ Links , Visit };
use crate::people;
use crate::runner::ProcessRunner;
use crate::sandboxes::Step;
use crate::store::{ Database , instance_dir };
use crate::wire::{
	AskedByKey , ByApiKey , Caller , Callers , Came , Dispatcher , Run , Sent , SignedIn , Site ,
};

mod brought;
mod by_key;
mod carried;
mod carrying;
mod endless;
mod escrow;
mod files;
mod forged_rights;
mod guests;
mod keyed;
mod links;
mod lists;
mod long_undo;
mod merged;
mod old;
mod once;
mod passed;
mod past;
mod queries;
mod rivals;
mod sealed;
mod sharing;
mod together;
mod undo;
mod why;
mod written;

const HOME: &str = "https://lambda.example.com";
const LIMITS: Limits = Limits { doc: 1000 , call: 5000 , batch: 4 , piece: 1000 };
const GB: u64 = 1_000_000_000;
/// For the files of anyone but the owner.
const STORAGE: u64 = 5000;

const ONE: Uuid = Uuid( [ 1; 16 ] );
const OTHER: Uuid = Uuid( [ 2; 16 ] );
/// Those that only the tests of lists add.
const THREE: Uuid = Uuid( [ 3; 16 ] );
const FOUR: Uuid = Uuid( [ 4; 16 ] );

/// What the lambdas of a test can open.
type Given = Arc<Mutex<Option<Arc<Keyed>>>>;

/// A key is `page` or `lambda`, or `run` for a lambda in a call, or `key` for a script, and the
/// account it is for. A `thief` has the ID of the same API key and not its secret.
struct Keys {
	instance: Uuid ,
	given: Given ,
	ending: Ending ,
}

fn a_run() -> Run {
	Run {
		request_id: Uuid::random() ,
		action_id: Uuid::random() ,
		about: About::default() ,
		ends: Timestamp::MAX ,
		step: Arc::new( Step::alone() ) ,
		page: Uuid( [ 50; 16 ] ) ,
		job: None ,
		always: None ,
		outside: Default::default() ,
	}
}

impl ByApiKey for Keys {
	fn whose( &self , _: &str ) -> Option<SignedIn> {
		Some( SignedIn { session: Uuid( [ 51; 16 ] ) , person: Uuid( [ 52; 16 ] ) } )
	}

	fn by_api_key( &self , key: &str , _: &AskedByKey<'_> ) -> Result<Caller> {
		Ok( self.by_key( key , Came::Plain )? )
	}
}

impl Callers for Keys {
	fn by_key( &self , key: &str , _: Came ) -> Result<Caller , Failure> {
		let ( kind , account ) = key.split_once( ' ' ).ok_or_else( Failure::key_expired )?;
		let collections = [
			( "cards" , Access::Write ) ,
			( "boards" , Access::Write ) ,
			( "reports" , Access::Read ) ,
			( "not-made" , Access::Write ) ,
			( "tables" , Access::Write ) ,
		];
		let collections = collections.map( |( name , access )| ( name.to_owned() , access ) ).into();
		// What a link gives, by its ID or that of its box.
		if kind == "view" || kind == "send" {
			let id: Uuid = account.parse().unwrap();
			let is_view = kind == "view";
			let visit = Visit {
				link: id ,
				kind: if is_view { LinkKind::View } else { LinkKind::Send } ,
				lambdas: false ,
				drop: ( !is_view ).then_some( id ) ,
				handshake: None ,
			};
			return Ok( Caller::Visitor( Arc::new( Reach {
				collections ,
				visit: Some( Arc::new( visit ) ) ,
				..Reach::nothing( self.instance , id )
			})));
		}
		let secret = if kind == "thief" { 8 } else { 9 };
		let account = match account {
			"one" => ONE ,
			"three" => THREE ,
			"four" => FOUR ,
			_ => OTHER ,
		};
		let base = Reach::nothing( self.instance , account );
		// Two lambdas that have names of their own.
		let base = match kind {
			"rook" => {
				Reach { piece: written::ROOK , name: written::ROOK_NAME.to_owned() , ..base }
			}
			"crow" => {
				Reach { piece: written::CROW , name: "games/lambdas/crow".to_owned() , ..base }
			}
			_ => base ,
		};
		let reach = Arc::new( Reach {
			collections ,
			keyed: self.given.lock().unwrap().clone().filter( |_| kind == "lambda" ) ,
			ending: self.ending.clone() ,
			// The helper is a lambda that a request with the key called.
			run: matches!( kind , "run" | "helper" | "rook" | "crow" ).then( a_run ) ,
			key: matches!( kind , "key" | "thief" | "helper" ).then_some( by_key::SCRIPT ) ,
			opener: matches!( kind , "key" | "thief" | "helper" )
				.then( || Arc::new( by_key::opener( secret ) ) ) ,
			..base
		});
		Ok( match kind {
			"page" => Caller::Page( reach ) ,
			"key" | "thief" => Caller::Key( reach ) ,
			_ => Caller::Lambda( reach ) ,
		})
	}

	fn by_cookie( &self , _: &str , _: &Site ) -> Result<Option<SignedIn>> {
		Ok( None )
	}

	fn device_of( &self , _: Uuid ) -> Result<Option<SignPublicKey>> {
		Ok( None )
	}

	fn check_role( &self , reach: &Reach , verb: &str , changes: bool ) -> anyhow::Result<()> {
		if let Some( visit ) = &reach.visit {
			visit.check( verb , changes , false )?;
		}
		Ok( () )
	}

	fn take_request( &self , _: &Reach ) -> anyhow::Result<Option<std::time::Duration>> {
		Ok( None )
	}

	fn take_visit( &self , _: Uuid , _: &str ) -> Option<std::time::Duration> {
		None
	}

	fn take_shell_request( &self , _: &crate::wire::SignedIn ) -> Option<std::time::Duration> {
		None
	}

	fn check_second( &self , _: &SignedIn , _: &str ) -> anyhow::Result<()> {
		Ok( () )
	}

	fn good_csrf( &self , _: &SignedIn , _: &str ) -> bool {
		false
	}

	fn is_set_up( &self ) -> bool {
		true
	}
}

struct Host {
	dispatcher: Dispatcher ,
	people: Arc<People> ,
	instance: Arc<Instance> ,
	folder: TempDir ,
	given: Given ,
	/// That of every key.
	ending: Ending ,
}

impl Host {
	fn new() -> Self {
		let folder = TempDir::new().unwrap();
		let people = open_people( &folder );
		let instance = people.add_test_instance();
		for name in [ "cards" , "boards" , "reports" ] {
			let indexes =
				if name == "boards" { "\nindexes: {filter: [n, /o/x], text: [t]}" } else { "" };
			let text = format!( "name: {name}\nnew_docs: {{encryption: host-readable}}{indexes}" );
			instance.collections.add( &text , &instance.database ).unwrap();
		}
		people.add_test_account( ONE , instance.id , 1 , &SignKey::random().public() );
		Self::over( folder , people , instance )
	}

	fn over( folder: TempDir , people: People , instance: Arc<Instance> ) -> Self {
		people.add_test_member( OTHER , instance.id );
		let people = Arc::new( people );
		let given = Given::default();
		let ending = Ending::default();
		let dispatcher = dispatcher( &folder , &people , instance.id , ( &given , &ending ) , GB , LIMITS );
		Self { dispatcher , people , instance , folder , given , ending }
	}

	/// Sets how much of the disk the data can take.
	fn limit_disk( &mut self , disk: u64 ) {
		self.dispatcher = dispatcher(
			&self.folder ,
			&self.people ,
			self.instance.id ,
			( &self.given , &self.ending ) ,
			disk ,
			LIMITS ,
		);
	}

	/// The same data after a restart.
	fn reopen( self ) -> Self {
		let Self { dispatcher , people , instance , folder , .. } = self;
		let id = instance.id;
		drop( ( dispatcher , people , instance ) );
		let people = open_people( &folder );
		let instance = people.instance( id ).unwrap();
		Self::over( folder , people , instance )
	}

	fn raw( &self , key: &str , verb: &str , input: &str ) -> Result<Json , Failure> {
		let body = format!( r#"{{"verb":"{verb}","input":{input}}}"# );
		let is_script = key.starts_with( "key " ) || key.starts_with( "thief " );
		let sent = Sent {
			body: body.into_bytes() ,
			bearer: Some( key.to_owned() ) ,
			came: if is_script { Came::Plain } else { Came::default() } ,
			..Sent::default()
		};
		self.dispatcher.answer( sent ).outcome
	}

	fn send_as( &self , key: &str , verb: &str , input: &Value ) -> Result<Value , Failure> {
		let result = self.raw( key , verb , &input.to_string() )?;
		Ok( serde_json::from_str( &result.to_string() ).unwrap() )
	}

	fn send( &self , verb: &str , input: &Value ) -> Result<Value , Failure> {
		self.send_as( "page one" , verb , input )
	}

	/// Makes a card.
	fn card( &self , id: &str , data: &Value ) {
		self.send( "docs.create" , &json!( { "collection": "cards" , "id": id , "data": data } ) )
			.unwrap();
	}

	fn data( &self , id: &str ) -> Value {
		self.send( "docs.get" , &json!( { "collection": "cards" , "id": id } ) ).unwrap()[ "data" ]
			.take()
	}
}

fn dispatcher(
	folder: &TempDir ,
	people: &Arc<People> ,
	instance: Uuid ,
	( given , ending ): ( &Given , &Ending ) ,
	disk: u64 ,
	limits: Limits ,
) -> Dispatcher {
	dispatcher_with( folder , people , instance , ( given , ending ) , disk , limits , LONGEST )
}

fn dispatcher_with(
	folder: &TempDir ,
	people: &Arc<People> ,
	instance: Uuid ,
	( given , ending ): ( &Given , &Ending ) ,
	disk: u64 ,
	limits: Limits ,
	time: Duration ,
) -> Dispatcher {
	let space = Space::new( folder.path() , disk , Arc::new( ProcessRunner::default() ) );
	let mut registry = Registry::default();
	let attached = attached::Settings {
		data_dir: folder.path().to_owned() ,
		space: space.clone() ,
		piece: limits.piece ,
		uploads: Duration::from_secs( 60 ) ,
	};
	Attached::new( attached , Arc::clone( people ) ).unwrap().register( &mut registry );
	Links::new( Arc::clone( people ) , space.clone() ).register( &mut registry );
	let settings = Settings { data_dir: folder.path().to_owned() , space , limits , time };
	Docs::new( settings , Arc::clone( people ) ).register( &mut registry );
	let keys = || Keys { instance , given: Arc::clone( given ) , ending: ending.clone() };
	Dispatcher::new( registry , Arc::new( keys() ) ).with_api_keys( Arc::new( keys() ) )
}

fn open_people( folder: &TempDir ) -> People {
	let keys = HostKeys::new( Key::from_hex( &"07".repeat( 32 ) ).unwrap() );
	let settings = people::Settings {
		address: HOME.to_owned() ,
		data_dir: folder.path().to_owned() ,
		link_lasts: Duration::from_secs( 60 ) ,
		signing_in: Default::default() ,
		invite_lasts: std::time::Duration::from_secs( 7 * 24 * 60 * 60 ) ,
		links: Default::default() ,
		limits: PeopleLimits { storage: STORAGE , ..Default::default() } ,
		has_backups: false ,
		pack: None ,
	};
	let database = Database::open_host( folder.path() , &keys ).unwrap();
	People::open( settings , database , keys ).unwrap()
}

fn code( outcome: Result<Value , Failure> ) -> String {
	outcome.map_or_else( |failure| failure.code.into_owned() , |_| String::new() )
}

/// One good input for each verb that needs a doc, for the card `a`.
fn on_a() -> [ ( &'static str , Value ); 8 ] {
	[
		( "docs.get" , json!( { "collection": "cards" , "id": "a" } ) ) ,
		( "docs.set" , json!( { "collection": "cards" , "id": "a" , "fields": { "x": 1 } } ) ) ,
		( "docs.replace" , json!( { "collection": "cards" , "id": "a" , "data": {} } ) ) ,
		( "docs.remove" , json!( { "collection": "cards" , "id": "a" , "fields": [ "x" ] } ) ) ,
		( "docs.delete" , json!( { "collection": "cards" , "id": "a" } ) ) ,
		(
			"docs.add_to_number" ,
			json!( { "collection": "cards" , "id": "a" , "field": "n" , "by": 1 } ) ,
		) ,
		(
			"docs.add_to_list" ,
			json!( { "collection": "cards" , "id": "a" , "field": "l" , "items": [ 1 ] } ) ,
		) ,
		(
			"docs.remove_from_list" ,
			json!( { "collection": "cards" , "id": "a" , "field": "l" , "items": [ 1 ] } ) ,
		) ,
	]
}

/// The shell runs the same cases, in `tests/browser/fields.spec.js`.
#[ test ]
fn changes_as_the_shell_makes_them() {
	let host = Host::new();
	let object = |json: Json| match json {
		Json::Object( object ) => object ,
		other => panic!( "{other} is not an object" ) ,
	};
	let mut cases = object( Json::parse( include_bytes!( "../../tests/alike/fields.json" ) ).unwrap() );
	let entry = |verb: &str , mut input: Object , id: &str| {
		input.insert( "collection".to_owned() , "cards".into() );
		input.insert( "id".to_owned() , id.into() );
		Json::object( [ ( "verb" , verb.into() ) , ( "input" , Json::Object( input ) ) ] )
	};
	let data_of = |id: &str| {
		let place = host.instance.collections.find( "cards" ).unwrap().id;
		let read = |tx: &Tx| {
			let ( doc , meta ) = find( tx , &host.instance , place , id )?.unwrap();
			Ok( read_data( tx , &host.instance , place , doc , &meta )?.0 )
		};
		host.instance.database.view( read ).unwrap()
	};
	for ( kind , least ) in [ ( "changes" , 70 ) , ( "chosen" , 10 ) ] {
		let Some( Json::List( all ) ) = cases.remove( kind ) else { panic!( "no {kind}" ) };
		assert!( all.len() >= least );
		for ( index , case ) in all.into_iter().enumerate() {
			let mut case = object( case );
			let about = case.remove( "about" ).unwrap();
			let id = format!( "{kind}-{index}" );
			let mut take = |name: &str| case.remove( name );
			let before = object( take( "data" ).unwrap() );
			let verb = match take( "verb" ) {
				Some( Json::Text( verb ) ) => verb ,
				_ => "docs.get".to_owned() ,
			};
			let create = Object::from( [ ( "data".to_owned() , Json::Object( before ) ) ] );
			let mut changes = vec![ entry( "docs.create" , create , &id ) ];
			if verb == "docs.get" {
				let changes = Json::object( [ ( "changes" , Json::List( changes ) ) ] );
				host.raw( "page one" , "docs.batch" , &changes.to_string() ).unwrap();
				let input = Json::object( [
					( "collection" , "cards".into() ) ,
					( "id" , id.as_str().into() ) ,
					( "fields" , take( "fields" ).unwrap() ) ,
				]);
				let answer = host.raw( "page one" , &verb , &input.to_string() );
				if let Some( field ) = take( "error" ) {
					assert_eq!( answer.unwrap_err().details[ "field" ] , field , "{about}" );
				} else {
					let got = object( answer.unwrap() ).remove( "data" );
					assert_eq!( got , take( "want" ) , "{about}" );
				}
				continue;
			}
			// Both in one batch wait for the disk only once.
			let change = entry( &verb , object( take( "input" ).unwrap() ) , &id );
			if verb == "docs.create" {
				changes.clear();
			}
			changes.push( change );
			let changes = Json::object( [ ( "changes" , Json::List( changes ) ) ] );
			let answer = host.raw( "page one" , "docs.batch" , &changes.to_string() );
			if let Some( field ) = take( "error" ) {
				let failure = answer.unwrap_err();
				let got = ( failure.status , &*failure.code , &failure.details[ "field" ] );
				assert_eq!( got , ( 400 , "bad_input" , &field ) , "{about}" );
				continue;
			}
			assert_eq!( data_of( &id ) , object( take( "want" ).unwrap() ) , "{about}" );
			let Some( Json::List( mut results ) ) = object( answer.unwrap() ).remove( "results" ) else {
				panic!( "{about}: no results" )
			};
			let mut result = object( results.pop().unwrap() );
			for name in [ "id" , "uuid" , "revision" , "created" ] {
				result.remove( name );
			}
			assert_eq!( result , take( "more" ).map( object ).unwrap_or_default() , "{about}" );
		}
	}
}

#[ test ]
fn the_life_of_a_doc() {
	let host = Host::new();
	let made = host
		.send(
			"docs.create" ,
			&json!( { "collection": "cards" , "id": "a" , "data": { "n": null } } ) ,
		)
		.unwrap();
	let uuid = made[ "uuid" ].clone();
	assert_eq!( made , json!( { "id": "a" , "uuid": uuid , "revision": 1 } ) );
	let first = host.send( "docs.get" , &json!( { "collection": "cards" , "id": "a" } ) ).unwrap();
	let time = first[ "created_at" ].as_str().unwrap();
	assert_eq!( time.len() , "2026-12-22T12:00:00Z".len() );
	let want = json!( {
		"id": "a" , "uuid": uuid , "revision": 1 , "mode": "host-readable" ,
		"owner": ONE.to_string() , "created_at": time , "changed_at": time , "data": { "n": null } ,
	});
	assert_eq!( first , want );

	for ( verb , more , data ) in [
		(
			"docs.set" ,
			json!( { "fields": { "/x/y": 1 , "t": "a" } } ) ,
			json!( { "n": null , "t": "a" , "x": { "y": 1 } } ) ,
		) ,
		// It changes nothing, and is a write all the same.
		(
			"docs.set" ,
			json!( { "fields": {} } ) ,
			json!( { "n": null , "t": "a" , "x": { "y": 1 } } ) ,
		) ,
		(
			"docs.remove" ,
			json!( { "fields": [ "n" , "/x/y" , "none" ] } ) ,
			json!( { "t": "a" , "x": {} } ) ,
		) ,
		( "docs.replace" , json!( { "data": { "new": [ 1 ] } } ) , json!( { "new": [ 1 ] } ) ) ,
	] {
		let before =
			host.send( "docs.get" , &json!( { "collection": "cards" , "id": "a" } ) ).unwrap();
		let revision = before[ "revision" ].as_u64().unwrap();
		let mut input = more;
		input[ "collection" ] = "cards".into();
		input[ "id" ] = "a".into();
		input[ "base_revision" ] = revision.into();
		let mut want = json!( { "id": "a" , "uuid": uuid , "revision": revision + 1 } );
		if verb != "docs.remove" {
			want[ "created" ] = false.into();
		}
		assert_eq!( host.send( verb , &input ).unwrap() , want , "{verb}" );
		assert_eq!( host.data( "a" ) , data , "{verb}" );
		// The same again is based on an old revision.
		let failure = host.send( verb , &input ).unwrap_err();
		assert_eq!( ( failure.status , &*failure.code ) , ( 412 , "changed" ) );
		assert_eq!( failure.details[ "revision" ] , Json::from( revision + 1 ) );
	}

	let input = json!( { "collection": "cards" , "id": "a" , "base_revision": 5 } );
	let deleted = host.send( "docs.delete" , &input ).unwrap();
	assert_eq!( deleted , json!( { "id": "a" , "uuid": uuid , "revision": 6 } ) );
	for ( verb , mut input ) in on_a() {
		assert_eq!( code( host.send( verb , &input ) ) , "not_found" , "{verb}" );
		input[ "base_revision" ] = 6.into();
		assert_eq!( code( host.send( verb , &input ) ) , "not_found" , "{verb}" );
	}
	let again = json!( { "collection": "cards" , "id": "a" , "data": {} } );
	assert_eq!( code( host.send( "docs.create" , &again ) ) , "id_taken" );
	// An ID is taken in its own collection only.
	let elsewhere = json!( { "collection": "boards" , "id": "a" , "data": {} } );
	assert_eq!( host.send( "docs.create" , &elsewhere ).unwrap()[ "revision" ] , 1 );

	// Its record says that it is deleted. What was in it is an old copy.
	let place = host.instance.collections.find( "cards" ).unwrap().id;
	host.instance
		.database
		.view( |tx| {
			let ( doc , meta ) = find( tx , &host.instance , place , "a" )?.unwrap();
			assert!( meta.gone.is_some() );
			let ( data , _held ) = read_data( tx , &host.instance , place , doc , &meta )?;
			assert_eq!( Json::Object( data ).to_string() , "{}" );
			Ok( () )
		})
		.unwrap();
}

#[ test ]
fn a_doc_that_is_not_there() {
	let host = Host::new();
	for ( verb , mut input ) in on_a() {
		if verb != "docs.get" {
			input[ "base_revision" ] = 1.into();
			let failure = host.send( verb , &input ).unwrap_err();
			assert_eq!( ( &*failure.code , failure.details.len() ) , ( "changed" , 0 ) , "{verb}" );
		}
		input[ "base_revision" ] = Value::Null;
		assert_eq!( code( host.send( verb , &input ) ) , "not_found" , "{verb}" );
	}
	for ( verb , id ) in [ ( "docs.set" , "s" ) , ( "docs.replace" , "r" ) ] {
		let mut input =
			json!( { "collection": "cards" , "id": id , "fields": { "/a/b": 1 } , "data": {} } );
		input[ "create" ] = "yes".into();
		assert_eq!( code( host.send( verb , &input ) ) , "bad_input" , "{verb}" );
		input[ "create" ] = true.into();
		for ( created , revision ) in [ ( true , 1 ) , ( false , 2 ) ] {
			let done = host.send( verb , &input ).unwrap();
			assert_eq!(
				( &done[ "created" ] , &done[ "revision" ] ) ,
				( &created.into() , &revision.into() )
			);
		}
	}
	assert_eq!( host.data( "s" ) , json!( { "a": { "b": 1 } } ) );

	// Without an ID, the UUID is the ID.
	let made = host.send( "docs.create" , &json!( { "collection": "cards" , "data": {} } ) ).unwrap();
	assert_eq!( made[ "id" ] , made[ "uuid" ] );
	host.send( "docs.get" , &json!( { "collection": "cards" , "id": made[ "uuid" ] } ) ).unwrap();
}

#[ test ]
fn someone_elses_docs() {
	let host = Host::new();
	host.card( "a" , &json!( { "private": true } ) );
	for ( verb , mut input ) in on_a() {
		assert_eq!( code( host.send_as( "page other" , verb , &input ) ) , "not_found" , "{verb}" );
		// The revision would say that there is such a doc.
		input[ "base_revision" ] = 7.into();
		assert_eq!( code( host.send_as( "page other" , verb , &input ) ) , "not_found" , "{verb}" );
	}
	let many = json!( { "collection": "cards" , "ids": [ "a" , "b" ] } );
	let found = host.send_as( "page other" , "docs.get" , &many ).unwrap();
	assert_eq!( found , json!( { "items": [] , "missing": [ "a" , "b" ] } ) );
	let listed =
		host.send_as( "page other" , "docs.list" , &json!( { "collection": "cards" } ) ).unwrap();
	assert_eq!( listed , json!( { "items": [] , "next": "" } ) );
	// A lambda of the same account sees what the page does.
	let ( verb , input ) = &on_a()[ 0 ];
	assert_eq!(
		host.send_as( "lambda one" , verb , input ).unwrap()[ "data" ] ,
		json!( { "private": true } )
	);
	assert_eq!( host.data( "a" ) , json!( { "private": true } ) );
}

#[ test ]
fn what_a_key_reaches() {
	let host = Host::new();
	let mut verbs = on_a().to_vec();
	verbs.push( ( "docs.create" , json!( { "id": "a" , "data": {} } ) ) );
	verbs.push( ( "docs.list" , json!( {} ) ) );
	for ( verb , mut input ) in verbs {
		let reads = matches!( verb , "docs.get" | "docs.list" );
		input[ "collection" ] = "secrets".into();
		let failure = host.send( verb , &input ).unwrap_err();
		assert_eq!( ( failure.status , &*failure.code ) , ( 403 , "not_listed" ) , "{verb}" );
		assert_eq!( failure.details[ "name" ] , Json::from( "secrets" ) );
		input[ "collection" ] = "not-made".into();
		assert_eq!( code( host.send( verb , &input ) ) , "not_found" , "{verb}" );
		input[ "collection" ] = "reports".into();
		let want = match verb {
			"docs.get" => "not_found" ,
			"docs.list" => "" ,
			_ => "not_allowed" ,
		};
		assert_eq!( code( host.send( verb , &input ) ) , want , "{verb}" );
		if !reads {
			let batch = json!( { "changes": [ { "verb": verb , "input": input } ] } );
			assert_eq!( code( host.send( "docs.batch" , &batch ) ) , "not_allowed" , "{verb}" );
		}
	}
}

#[ test ]
fn everything_comes_back_as_it_was_sent() {
	let host = Host::new();
	let data = r#"{"":"","big":12345678901234567890123,"e":1e400,"long":0.10000000000000000000001,"minus":-0,"n":1.0,"t":"é\n🌍\u0000","z":[null,true,{}]}"#;
	let input = format!( r#"{{"collection":"cards","id":"a","data":{data}}}"# );
	host.raw( "page one" , "docs.create" , &input ).unwrap();
	let get = r#"{"collection":"cards","id":"a"}"#;
	let read = |host: &Host| {
		let Json::Object( mut doc ) = host.raw( "page one" , "docs.get" , get ).unwrap() else {
			panic!( "no object" )
		};
		doc.remove( "data" ).unwrap()
	};
	let want = Json::parse( data.as_bytes() ).unwrap();
	assert_eq!( read( &host ) , want );
	let set = r#"{"collection":"cards","id":"a","fields":{"/new/number":12345678901234567890}}"#;
	host.raw( "page one" , "docs.set" , set ).unwrap();
	assert!( read( &host ).to_string().contains( r#""number":12345678901234567890"# ) );
	host.raw( "page one" , "docs.remove" , &get.replace( '}' , r#","fields":["new"]}"# ) ).unwrap();

	let host = host.reopen();
	assert_eq!( read( &host ) , want );
}

#[ test ]
fn the_file_shows_nothing() {
	let host = Host::new();
	host.card( "a-secret-id" , &json!( { "title": "a secret title" } ) );
	let file = instance_dir( host.folder.path() , host.instance.id ).join( "instance.db" );
	let bytes = fs::read( file ).unwrap();
	for secret in [ "a-secret-id" , "a secret title" , "title" , &ONE.to_string() , "host-readable" ] {
		let found = bytes.windows( secret.len() ).any( |part| part == secret.as_bytes() );
		assert!( !found , "{secret}" );
	}
}

#[ test ]
fn writers_at_once_lose_nothing() {
	const WRITERS: usize = 50;
	let host = Host::new();
	host.card( "a" , &json!( { "sum": 0 } ) );
	thread::scope( |scope| {
		for _ in 0..WRITERS {
			scope.spawn( || {
				loop {
					let get = json!( { "collection": "cards" , "id": "a" } );
					let doc = host.send( "docs.get" , &get ).unwrap();
					let sum = doc[ "data" ][ "sum" ].as_u64().unwrap() + 1;
					let set = json!( {
						"collection": "cards" , "id": "a" ,
						"fields": { "sum": sum } , "base_revision": doc[ "revision" ] ,
					});
					match host.send( "docs.set" , &set ) {
						Ok( _ ) => break ,
						Err( failure ) => assert_eq!( failure.code , "changed" ) ,
					}
				}
			});
		}
	});
	let doc = host.send( "docs.get" , &json!( { "collection": "cards" , "id": "a" } ) ).unwrap();
	assert_eq!( ( &doc[ "data" ][ "sum" ] , &doc[ "revision" ] ) , ( &json!( WRITERS ) , &json!( WRITERS + 1 ) ) );
}

/// Unlike with `docs.set`, nobody has to try again.
#[ test ]
fn adding_at_once_loses_nothing() {
	const CALLERS: usize = 50;
	let host = Host::new();
	host.card( "a" , &json!( { "sum": 0.5 , "left": ( 0..CALLERS ).collect::<Vec<_>>() } ) );
	thread::scope( |scope| {
		for caller in 0..CALLERS {
			let host = &host;
			scope.spawn( move || {
				let add = |verb: &str , mut more: Value| {
					more[ "id" ] = "a".into();
					change( verb , more )
				};
				// In one batch they wait for the disk only once.
				let changes = [
					add( "docs.add_to_number" , json!( { "field": "sum" , "by": caller } ) ) ,
					add(
						"docs.add_to_list" ,
						json!( { "field": "/in/list" , "items": [ caller , "x" ] } ) ,
					) ,
					add(
						"docs.remove_from_list" ,
						json!( { "field": "left" , "items": [ caller ] } ) ,
					) ,
					add(
						"docs.add_to_list" ,
						json!( { "field": "once" , "items": [ "x" ] , "skip_present": true } ) ,
					) ,
				];
				let done = host.send( "docs.batch" , &json!( { "changes": changes } ) ).unwrap();
				assert_eq!( done[ "results" ][ 2 ][ "removed" ] , 1 );
			});
		}
	});
	let mut data = host.data( "a" );
	assert_eq!( data[ "sum" ] , json!( 1225.5 ) );
	assert_eq!( ( &data[ "left" ] , &data[ "once" ] ) , ( &json!( [] ) , &json!( [ "x" ] ) ) );
	let list = data[ "in" ][ "list" ].as_array_mut().unwrap();
	list.retain( |item| item != "x" );
	assert_eq!( list.len() , CALLERS );
	assert!( ( 0..CALLERS ).all( |caller| list.contains( &json!( caller ) ) ) );
}

fn change( verb: &str , more: Value ) -> Value {
	let mut input = more;
	input[ "collection" ] = "cards".into();
	json!( { "verb": verb , "input": input } )
}

#[ test ]
fn a_batch_happens_or_does_not() {
	let host = Host::new();
	host.card( "a" , &json!( { "n": 1 } ) );
	let mut changes = vec![
		change( "docs.create" , json!( { "id": "b" , "data": {} } ) ) ,
		// Each sees what those before it did.
		change( "docs.set" , json!( { "id": "b" , "fields": { "x": 1 } , "base_revision": 1 } ) ) ,
		change( "docs.delete" , json!( { "id": "a" } ) ) ,
		change( "docs.create" , json!( { "id": "a" , "data": {} } ) ) ,
	];
	let failure = host.send( "docs.batch" , &json!( { "changes": changes } ) ).unwrap_err();
	assert_eq!( ( &*failure.code , &failure.details[ "index" ] ) , ( "id_taken" , &Json::from( 3 ) ) );
	assert_eq!( host.data( "a" ) , json!( { "n": 1 } ) );
	let gone = json!( { "collection": "cards" , "id": "b" } );
	assert_eq!( code( host.send( "docs.get" , &gone ) ) , "not_found" );

	// One more than the limit, whatever is in it.
	let many = json!( { "changes": vec![ Value::Null; 5 ] } );
	let failure = host.send( "docs.batch" , &many ).unwrap_err();
	assert_eq!( ( failure.status , &*failure.code ) , ( 413 , "too_big" ) );
	assert_eq!( [ &failure.details[ "limit" ] , &failure.details[ "size" ] ] , [ &4.into() , &5.into() ] );

	changes[ 3 ] =
		change( "docs.replace" , json!( { "id": "c" , "data": { "c": 1 } , "create": true } ) );
	let done = host.send( "docs.batch" , &json!( { "changes": changes } ) ).unwrap();
	let short: Vec<_> = done[ "results" ]
		.as_array()
		.unwrap()
		.iter()
		.map( |one| ( one[ "id" ].as_str().unwrap() , one[ "revision" ].as_u64().unwrap() ) )
		.collect();
	assert_eq!( short , [ ( "b" , 1 ) , ( "b" , 2 ) , ( "a" , 2 ) , ( "c" , 1 ) ] );
	assert_eq!( done[ "results" ][ 3 ][ "created" ] , true );
	assert_eq!( host.data( "b" ) , json!( { "x": 1 } ) );

	// All changes of one call carry its action.
	let place = host.instance.collections.find( "cards" ).unwrap().id;
	let metas: Vec<( _ , Meta )> =
		host.instance.database.view( |tx| tx.list( DOC_META , place.as_bytes() , None , 9 ) ).unwrap();
	assert!( metas.windows( 2 ).all( |pair| pair[ 0 ].1.action == pair[ 1 ].1.action ) );

	assert_eq!(
		host.send( "docs.batch" , &json!( { "changes": [] } ) ).unwrap() ,
		json!( { "results": [] } )
	);
	for ( bad , want ) in [
		( json!( 1 ) , "bad_input" ) ,
		( json!( { "verb": "docs.delete" } ) , "bad_input" ) ,
		(
			json!( { "verb": "docs.get" , "input": { "collection": "cards" , "id": "b" } } ) ,
			"bad_input" ,
		) ,
		( json!( { "verb": "docs.batch" , "input": { "changes": [] } } ) , "bad_input" ) ,
		( change( "docs.delete" , json!( {} ) ) , "bad_input" ) ,
		( change( "docs.delete" , json!( { "id": "none" } ) ) , "not_found" ) ,
		(
			change( "docs.set" , json!( { "id": "b" , "fields": {} , "base_revision": 9 } ) ) ,
			"changed" ,
		) ,
	] {
		let good = change( "docs.set" , json!( { "id": "b" , "fields": { "late": 1 } } ) );
		let failure =
			host.send( "docs.batch" , &json!( { "changes": [ good , bad ] } ) ).unwrap_err();
		assert_eq!( ( &*failure.code , &failure.details[ "index" ] ) , ( want , &Json::from( 1 ) ) , "{bad}" );
	}
	assert_eq!( host.data( "b" ) , json!( { "x": 1 } ) );
}

#[ test ]
fn the_size_of_a_doc() {
	let host = Host::new();
	// {"t":""} around it.
	let sized = |size: usize| json!( { "t": "a".repeat( size - 8 ) } );
	let limit = usize::try_from( LIMITS.doc ).unwrap();
	host.card( "a" , &sized( limit ) );
	let failure = |verb: &str , more: Value| {
		let mut input = more;
		input[ "collection" ] = "cards".into();
		let failure = host.send( verb , &input ).unwrap_err();
		assert_eq!( ( failure.status , &*failure.code ) , ( 413 , "too_big" ) , "{verb}" );
		assert_eq!( failure.details[ "limit" ] , LIMITS.doc.into() );
		assert_eq!( failure.details[ "size" ] , ( LIMITS.doc + 1 ).into() , "{verb}" );
	};
	failure( "docs.create" , json!( { "id": "b" , "data": sized( limit + 1 ) } ) );
	failure( "docs.replace" , json!( { "id": "a" , "data": sized( limit + 1 ) } ) );
	host.card( "b" , &sized( limit - 6 ) );
	// What counts is the whole doc after the change: ,"n":1 has 6 bytes.
	host.send( "docs.set" , &json!( { "collection": "cards" , "id": "b" , "fields": { "n": 1 } } ) )
		.unwrap();
	failure( "docs.set" , json!( { "id": "b" , "fields": { "n": 12 } } ) );
	// It counts bytes and not letters.
	failure( "docs.create" , json!( { "data": { "t": format!( "{}aaa" , "é".repeat( 495 ) ) } } ) );
	host.send( "docs.delete" , &json!( { "collection": "cards" , "id": "a" } ) ).unwrap();
}

#[ test ]
fn how_deep_a_doc_can_be() {
	let host = Host::new();
	let nested = |depth: usize| {
		let lists = depth - 1;
		format!( r#"{{"a":{}{}}}"# , "[".repeat( lists ) , "]".repeat( lists ) )
	};
	let create = |id: &str , data: &str| {
		let input = format!( r#"{{"collection":"cards","id":"{id}","data":{data}}}"# );
		host.raw( "page one" , "docs.create" , &input ).map( |_| () )
	};
	create( "a" , &nested( DEEPEST ) ).unwrap();
	assert_eq!( host.data( "a" ).to_string() , nested( DEEPEST ) );
	let failure = create( "b" , &nested( DEEPEST + 1 ) ).unwrap_err();
	assert_eq!( ( &*failure.code , &failure.details[ "field" ] ) , ( "bad_input" , &Json::from( "data" ) ) );

	// A path cannot get past it either.
	let set = |names: usize , value: Value| {
		let fields = json!( { "/a".repeat( names ): value } );
		host.send(
			"docs.set" ,
			&json!( { "collection": "cards" , "id": "c" , "fields": fields , "create": true } ) ,
		)
	};
	assert_eq!( code( set( DEEPEST - 1 , json!( {} ) ) ) , "" );
	assert_eq!( code( set( DEEPEST - 1 , json!( [ [] ] ) ) ) , "bad_input" );
	assert_eq!( code( set( DEEPEST , json!( 1 ) ) ) , "bad_input" );

	let add = |depth: usize| {
		let item = format!( "{}{}" , "[".repeat( depth ) , "]".repeat( depth ) );
		let input = format!( r#"{{"collection":"cards","id":"a","field":"l","items":[{item}]}}"# );
		host.raw( "page one" , "docs.add_to_list" , &input ).map( |_| () )
	};
	add( DEEPEST - 2 ).unwrap();
	for depth in [ DEEPEST - 1 , DEEPEST ] {
		assert_eq!( add( depth ).unwrap_err().details[ "field" ] , Json::from( "items" ) );
	}
}

/// A list of docs has the chosen fields only, and so has more room.
#[ test ]
fn chosen_fields_of_many_docs() {
	let host = Host::new();
	for index in 0..8 {
		let data = json!( { "n": index , "t": "a".repeat( 900 ) } );
		host.card( &format!( "doc-{index}" ) , &data );
	}
	let input = json!( { "collection": "cards" , "fields": [ "n" ] } );
	let page = host.send( "docs.list" , &input ).unwrap();
	assert_eq!( page[ "next" ] , "" );
	let mut numbers: Vec<_> = page[ "items" ]
		.as_array()
		.unwrap()
		.iter()
		.map( |doc| {
			assert_eq!( doc[ "data" ].as_object().unwrap().len() , 1 );
			doc[ "data" ][ "n" ].as_u64().unwrap()
		})
		.collect();
	numbers.sort_unstable();
	assert!( numbers.into_iter().eq( 0..8 ) );
	let ids: Vec<_> = ( 0..8 ).map( |index| format!( "doc-{index}" ) ).collect();
	let input = json!( { "collection": "cards" , "ids": ids , "fields": [ "n" ] } );
	let found = host.send( "docs.get" , &input ).unwrap();
	assert_eq!( found[ "items" ][ 7 ][ "data" ] , json!( { "n": 7 } ) );

	let choose = |count: usize| {
		let fields: Vec<_> = ( 0..count ).map( |index| format!( "f{index}" ) ).collect();
		code( host.send( "docs.list" , &json!( { "collection": "cards" , "fields": fields } ) ) )
	};
	assert_eq!( [ choose( 500 ) , choose( 501 ) ] , [ "" , "bad_input" ] );
}

#[ test ]
fn the_pages_of_a_list() {
	let host = Host::new();
	host.people.limit_test_storage( OTHER , 1_000_000 );
	let mut want = Vec::new();
	for index in 0..7 {
		let id = format!( "doc-{index}" );
		host.card( &id , &json!( { "n": index } ) );
		let theirs = json!( { "collection": "cards" , "data": {} } );
		host.send_as( "page other" , "docs.create" , &theirs ).unwrap();
		if index == 3 {
			host.send( "docs.delete" , &json!( { "collection": "cards" , "id": id } ) ).unwrap();
		} else {
			want.push( id );
		}
	}
	host.send( "docs.create" , &json!( { "collection": "boards" , "data": {} } ) ).unwrap();

	for limit in [ 1 , 2 , 3 , 5 , 6 , 7 , 500 ] {
		let ( mut ids , mut uuids ) = ( Vec::new() , Vec::new() );
		let ( mut cursor , mut pages ) = ( String::new() , 0 );
		loop {
			let input = json!( { "collection": "cards" , "limit": limit , "cursor": cursor } );
			let page = host.send( "docs.list" , &input ).unwrap();
			for doc in page[ "items" ].as_array().unwrap() {
				ids.push( doc[ "id" ].as_str().unwrap().to_owned() );
				uuids.push( doc[ "uuid" ].as_str().unwrap().to_owned() );
			}
			pages += 1;
			page[ "next" ].as_str().unwrap().clone_into( &mut cursor );
			if cursor.is_empty() {
				break;
			}
		}
		assert!( uuids.is_sorted() );
		ids.sort();
		assert_eq!( ids , want );
		// The last page is never empty.
		assert_eq!( pages , 6_usize.div_ceil( limit ) );
	}

	for ( name , value ) in [
		( "limit" , json!( 0 ) ) ,
		( "limit" , json!( 501 ) ) ,
		( "limit" , json!( 1.5 ) ) ,
		( "limit" , json!( -1 ) ) ,
		( "limit" , json!( "9" ) ) ,
		( "cursor" , json!( "abc" ) ) ,
		( "cursor" , json!( 1 ) ) ,
	] {
		let mut input = json!( { "collection": "cards" } );
		input[ name ] = value;
		let failure = host.send( "docs.list" , &input ).unwrap_err();
		assert_eq!( ( &*failure.code , &failure.details[ "field" ] ) , ( "bad_input" , &name.into() ) );
	}
}

#[ test ]
fn a_list_goes_on_past_many_docs_of_others() {
	let host = Host::new();
	let ( place , account ) = ( host.instance.collections.find( "cards" ).unwrap().id , OTHER );
	host.card( "a" , &json!( {} ) );
	let mut meta: Meta = host
		.instance
		.database
		.view( |tx| Ok( find( tx , &host.instance , place , "a" )?.unwrap().1 ) )
		.unwrap();
	meta.owner = account;
	host.instance
		.database
		.update( |tx| {
			for _ in 0..450 {
				tx.put( DOC_META , &doc_place( place , Uuid::random() ) , &meta )?;
			}
			Ok( () )
		})
		.unwrap();
	host.card( "b" , &json!( {} ) );
	let page = host.send( "docs.list" , &json!( { "collection": "cards" } ) ).unwrap();
	assert_eq!( ( page[ "items" ].as_array().unwrap().len() , &page[ "next" ] ) , ( 2 , &json!( "" ) ) );
}

#[ test ]
fn an_answer_is_no_larger_than_a_call() {
	let host = Host::new();
	let ids: Vec<_> = ( 0..8 ).map( |index| format!( "doc-{index}" ) ).collect();
	for id in &ids {
		host.card( id , &json!( { "t": "a".repeat( 900 ) } ) );
	}
	let mut seen = 0;
	let mut cursor = json!( null );
	loop {
		let input = json!( { "collection": "cards" , "cursor": cursor } );
		let page = host.send( "docs.list" , &input ).unwrap();
		assert!( page[ "items" ].to_string().len() < 5100 );
		seen += page[ "items" ].as_array().unwrap().len();
		cursor = page[ "next" ].clone();
		if cursor == "" {
			break;
		}
	}
	assert_eq!( seen , ids.len() );

	let get =
		|ids: &[ String ]| host.send( "docs.get" , &json!( { "collection": "cards" , "ids": ids } ) );
	assert_eq!( get( &ids[ ..4 ] ).unwrap()[ "items" ].as_array().unwrap().len() , 4 );
	assert_eq!( code( get( &ids ) ) , "too_big" );
}

#[ test ]
fn many_ids_at_once() {
	let host = Host::new();
	host.card( "a" , &json!( { "n": 1 } ) );
	host.card( "b" , &json!( { "n": 2 } ) );
	let get =
		|ids: &Value| host.send( "docs.get" , &json!( { "collection": "cards" , "ids": ids } ) );
	let found = get( &json!( [ "b" , "none" , "a" , "b" , "none" ] ) ).unwrap();
	let order: Vec<_> = found[ "items" ].as_array().unwrap().iter().map( |doc| &doc[ "id" ] ).collect();
	assert_eq!( ( json!( order ) , &found[ "missing" ] ) , ( json!( [ "b" , "a" ] ) , &json!( [ "none" ] ) ) );
	assert_eq!( get( &json!( [] ) ).unwrap() , json!( { "items": [] , "missing": [] } ) );
	let many = |count: usize| json!( ( 0..count ).map( |index| index.to_string() ).collect::<Vec<_>>() );
	assert_eq!( get( &many( 500 ) ).unwrap()[ "missing" ].as_array().unwrap().len() , 500 );
	for bad in [ many( 501 ) , json!( [ 1 ] ) , json!( [ "a b" ] ) , json!( "a" ) ] {
		assert_eq!( code( get( &bad ) ) , "bad_input" );
	}
	let both = json!( { "collection": "cards" , "id": "a" , "ids": [ "a" ] } );
	assert_eq!( code( host.send( "docs.get" , &both ) ) , "bad_input" );
	assert_eq!( code( host.send( "docs.get" , &json!( { "collection": "cards" } ) ) ) , "bad_input" );
}

#[ test ]
fn good_and_bad_ids() {
	for ( id , good ) in [
		( "a" , true ) ,
		( "Az09._~-" , true ) ,
		( "..." , true ) ,
		( &"a".repeat( 128 ) , true ) ,
		( &"a".repeat( 129 ) , false ) ,
		( "" , false ) ,
		( "." , false ) ,
		( ".." , false ) ,
		( "a/b" , false ) ,
		( "a b" , false ) ,
		( "a%20" , false ) ,
		( "é" , false ) ,
		( "a\n" , false ) ,
	] {
		assert_eq!( check_id( "id" , id ).is_ok() , good , "{id:?}" );
	}
}

#[ test ]
fn nothing_is_saved_for_a_call_that_ended() {
	let host = Host::new();
	host.card( "a" , &json!( { "n": 1 } ) );
	let set = json!( { "collection": "cards" , "id": "a" , "fields": { "n": 2 } } );
	host.send_as( "lambda one" , "docs.set" , &set ).unwrap();
	// Its key was good when the write was let in.
	host.ending.end();
	let set = json!( { "collection": "cards" , "id": "a" , "fields": { "n": 3 } } );
	assert_eq!( code( host.send_as( "lambda one" , "docs.set" , &set ) ) , "key_expired" );
	let shown =
		host.send_as( "lambda one" , "docs.get" , &json!( { "collection": "cards" , "id": "a" } ) );
	assert_eq!( shown.unwrap()[ "data" ] , json!( { "n": 2 } ) );
}

#[ test ]
fn a_full_disk() {
	let mut host = Host::new();
	host.card( "a" , &json!( { "n": 1 } ) );
	// Exactly full, so not one byte can be added.
	let taken = used( host.folder.path() ).unwrap();
	assert!( taken > 0 );
	host.limit_disk( taken );
	let set = json!( { "collection": "cards" , "id": "a" , "fields": { "n": 2 } } );
	let failure = host.send( "docs.set" , &set ).unwrap_err();
	assert_eq!( ( failure.status , &*failure.code ) , ( 507 , "out_of_space" ) );
	assert_eq!( host.data( "a" ) , json!( { "n": 1 } ) );
	host.send( "docs.delete" , &json!( { "collection": "cards" , "id": "a" } ) ).unwrap();

	// The changes of a batch count together.
	let taken = used( host.folder.path() ).unwrap();
	// The last hundredth is for nobody.
	host.limit_disk( ( taken + 5500 ) * 100 / 99 + 100 );
	let batch = |count: usize| {
		let one = change( "docs.create" , json!( { "data": { "t": "a".repeat( 100 ) } } ) );
		json!( { "changes": vec![ one; count ] } )
	};
	let failure = host.send( "docs.batch" , &batch( 3 ) ).unwrap_err();
	assert_eq!( ( &*failure.code , &failure.details[ "index" ] ) , ( "out_of_space" , &2.into() ) );
	let listed = host.send( "docs.list" , &json!( { "collection": "cards" } ) ).unwrap();
	assert_eq!( listed[ "items" ] , json!( [] ) );
}

#[ test ]
fn space_counts_what_the_disk_gives() {
	let folder = TempDir::new().unwrap();
	assert_eq!( used( folder.path() ).unwrap() , 0 );
	fs::create_dir( folder.path().join( "a" ) ).unwrap();
	fs::write( folder.path().join( "a/b" ) , vec![ 1; 100_000 ] ).unwrap();
	let taken = used( folder.path() ).unwrap();
	assert!( ( 100_000..200_000 ).contains( &taken ) , "{taken}" );
}

/// Many small values take far more memory than text, also if they came one by one.
#[ test ]
fn how_many_values_a_doc_can_have() {
	let mut host = Host::new();
	let limits = Limits { doc: 1_000_000 , call: 5_000_000 , batch: 4 , piece: 1000 };
	let ending = ( &host.given , &host.ending );
	host.dispatcher = dispatcher( &host.folder , &host.people , host.instance.id , ending , GB , limits );
	let zeros = |count: usize| json!( vec![ 0; count ] );
	let input = json!( { "collection": "cards" , "id": "a" , "data": { "n": zeros( 90_000 ) } } );
	assert_eq!( host.send( "docs.create" , &input ).unwrap()[ "revision" ] , 1 );
	let input =
		json!( { "collection": "cards" , "id": "a" , "fields": { "m": zeros( 20_000 ) } } );
	assert_eq!( code( host.send( "docs.set" , &input ) ) , "too_big" );
}

/// Each call makes some progress, so whoever asks again gets to the end.
#[ test ]
fn a_call_stops_when_its_time_is_over() {
	let mut host = Host::new();
	for collection in [ "cards" , "boards" ] {
		for id in [ "a" , "b" , "c" ] {
			let input = json!( { "collection": collection , "id": id , "data": { "n": 1 } } );
			host.send( "docs.create" , &input ).unwrap();
		}
	}
	let ending = ( &host.given , &host.ending );
	host.dispatcher = dispatcher_with(
		&host.folder ,
		&host.people ,
		host.instance.id ,
		ending ,
		GB ,
		LIMITS ,
		Duration::ZERO ,
	);
	for collection in [ "cards" , "boards" ] {
		for verb in [ "docs.list" , "docs.query" ] {
			let mut input = json!( { "collection": collection } );
			for step in 0..3 {
				let page = host.send( verb , &input ).unwrap();
				assert_eq!( page[ "items" ].as_array().unwrap().len() , 1 , "{verb}" );
				assert_eq!( page[ "next" ] == "" , step == 2 , "{verb}" );
				input[ "cursor" ] = page[ "next" ].clone();
			}
		}
		let page = host.send( "docs.changes" , &json!( { "collection": collection } ) ).unwrap();
		assert_eq!( ( page[ "items" ].as_array().unwrap().len() , &page[ "more" ] ) , ( 1 , &json!( true ) ) );
		let get = |ids: Value| {
			host.send( "docs.get" , &json!( { "collection": collection , "ids": ids } ) )
		};
		assert!( get( json!( [ "a" ] ) ).is_ok() );
		assert_eq!( get( json!( [ "a" , "b" ] ) ).unwrap_err().code , "timed_out" );
		let set = |id: &str| json!( { "verb": "docs.set" , "input": { "collection": collection , "id": id , "fields": { "n": 2 } } } );
		let batch = |changes: Value| host.send( "docs.batch" , &json!( { "changes": changes } ) );
		assert_eq!( batch( json!( [ set( "a" ) , set( "b" ) ] ) ).unwrap_err().code , "timed_out" );
		// Nothing of it was saved.
		assert_eq!( get( json!( [ "a" ] ) ).unwrap()[ "items" ][ 0 ][ "revision" ] , 1 );
		assert!( batch( json!( [ set( "a" ) ] ) ).is_ok() );
	}
}
