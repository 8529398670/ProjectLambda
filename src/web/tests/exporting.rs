//! Exports: what is in one, and what is not taken from one that somebody changed.

use std::collections::{ BTreeMap , BTreeSet };
use std::fs;
use std::io::{ Read as _ , Write as _ };
use std::path::Path;
use std::sync::Arc;
use std::thread::sleep;
use std::time::{ Duration , Instant };

use jiff::{ SignedDuration , Timestamp };
use serde_json::{ Value , json };
use tar::{ EntryType , Header };
use tempfile::TempDir;

use super::backups::{ ask , attach , on_list , put_list , put_under , started };
use super::client::send;
use super::{ Host , Setup };
use crate::actions::give_away;
use crate::apps::Goal;
use crate::backup::keys::Saved;
use crate::carry::went::Ways;
use crate::collections::Collection;
use crate::docs::{ Counts , Docs , Taking , take_actions };
use crate::encryption::{ FileSealer , HostKeys , Key , SealedKind , Uuid };
use crate::export::{ Export , ForApp , Stage , Wanted , unpack };
use crate::people::Instance;
use crate::restore::open::Opened;
use crate::store::{
	ACTIONS , COPIES , DOC_IDS , DOC_META , FILES , IMPORTS , LIST_HEADS , LIST_NUMBERS , LISTS , PEOPLE ,
	private_folder ,
};

pub( super ) const PHRASE: &str = "correct horse battery staple";
pub( super ) const PLENTY: u64 = 1_000_000_000;
const REPO: &str = concat!( env!( "CARGO_MANIFEST_DIR" ) , "/tests/browser/repo" );

/// A host with an app that has some of everything.
pub( super ) fn with_app() -> Host {
	with_app_and_keys().0
}

pub( super ) fn with_app_and_keys() -> ( Host , Saved ) {
	let ( host , saved ) = started();
	host.apps.add( include_str!( "../../../tests/browser/app.yaml" ) ).unwrap().unwrap();
	let instance = host.people.instance( host.instance ).unwrap();
	let cards = instance.collections.find( "cards" ).unwrap();
	let text = instance.collections.text( cards.id ).unwrap();
	// Every save is one of its own, so that there are old copies.
	let text = format!( "{text}\njoin_saves: 0s\n" );
	instance.collections.change( &cards , &text , &instance.database ).unwrap().unwrap();
	attach( &host , "a" , &b"readable".repeat( 1000 ) );
	for words in [ "one" , "two" ] {
		let input = json!( { "collection": "cards" , "id": "a" , "fields": { "words": words } } );
		ask( &host , "docs.set" , &input );
	}
	for id in [ "b" , "c" ] {
		let input = json!( { "collection": "cards" , "id": id , "data": { "words": "more" } } );
		ask( &host , "docs.create" , &input );
	}
	ask( &host , "docs.delete" , &json!( { "collection": "cards" , "id": "b" } ) );
	host.people
		.database()
		.update( |tx| {
			let mut person: Value = tx.get( PEOPLE , &[ 1; 16 ] )?.unwrap();
			person[ "owner" ] = json!( true );
			tx.put( PEOPLE , &[ 1; 16 ] , &person )
		})
		.unwrap();
	// The calls of the tests are in no app.
	let app = host.apps.contents( "test" , None ).unwrap().unwrap().id;
	instance
		.database
		.update( |tx| {
			for ( id , _ ) in tx.all::<Value>( ACTIONS )? {
				give_away( tx , Uuid::from_slice( &id )? , app )?;
			}
			Ok( () )
		})
		.unwrap();
	( host , saved )
}

pub( super ) fn an_app() -> Wanted {
	Wanted { app: Some( "test".to_owned() ) , ..Wanted::default() }
}

pub( super ) fn gather( host: &Host , wanted: &Wanted , folder: &Path ) -> anyhow::Result<Export> {
	Export::gather( &host.people , &host.apps , &host.settings.data_dir , wanted , folder )
}

pub( super ) fn sealed( host: &Host , wanted: &Wanted ) -> Vec<u8> {
	let folder = TempDir::new().unwrap();
	let export = gather( host , wanted , &folder.path().join( "made" ) ).unwrap();
	let mut out = Vec::new();
	let sealer = FileSealer::with_passphrase( PHRASE , export.about.id , SealedKind::Export );
	export.write( sealer , &mut out ).unwrap();
	assert_eq!( out.len() as u64 , export.size() );
	out
}

fn count( stage: &Stage , bucket: crate::store::Bucket ) -> usize {
	stage.instance.database.view( |tx| Ok( tx.all::<Value>( bucket )?.len() ) ).unwrap()
}

#[ test ]
fn an_app_goes_there_with_all_it_has() {
	let host = with_app();
	let file = sealed( &host , &an_app() );
	for shown in [ &b"readable"[ .. ] , b"cards" , b"export.json" ] {
		assert!( !file.windows( shown.len() ).any( |part| part == shown ) );
	}
	let folder = TempDir::new().unwrap();
	let to = folder.path().join( "stage" );
	assert!( unpack( &file[ .. ] , "wrong" , &to , PLENTY ).is_err() );
	assert!( unpack( &file[ .. ] , PHRASE , &to , 1000 ).is_err() );
	assert!( !to.exists() );
	let stage = unpack( &file[ .. ] , PHRASE , &to , PLENTY ).unwrap();
	assert_eq!( stage.about.app.as_ref().unwrap().slug , "test" );
	assert!( stage.app.as_ref().unwrap().contains( "slug: test" ) );
	assert!( stage.about.pieces.iter().any( |piece| piece.path == "pages/start" ) );
	assert_eq!( count( &stage , DOC_META ) , 3 );
	assert!( count( &stage , COPIES ) > 0 && count( &stage , ACTIONS ) > 0 );
	let files = stage.instance.database.view( |tx| tx.all::<Value>( FILES ) ).unwrap();
	let id = Uuid::from_slice( &files[ 0 ].0 ).unwrap();
	let own = crate::attached::folder_of( &host.settings.data_dir , host.instance );
	assert_eq!( fs::read( stage.file( id ) ).unwrap() , fs::read( own.join( id.to_string() ) ).unwrap() );
	for piece in &stage.about.pieces {
		stage.package( piece.version ).unwrap();
	}
	// It can be opened again after a restart.
	let about = stage.about.clone();
	drop( stage );
	assert_eq!( count( &Stage::open( &to , about ).unwrap() , DOC_META ) , 3 );
}

fn cards_of( stage: &Stage ) -> ( Uuid , &str ) {
	let one = stage.about.collections.iter().find( |one| one.name == "cards" ).unwrap();
	( one.id , &stage.collections[ &one.id ] )
}

/// A place that has nothing yet of what comes in, as on a new host.
struct New {
	folder: TempDir ,
	instance: Instance ,
}

impl New {
	fn of( stage: &Stage ) -> Self {
		let folder = TempDir::new().unwrap();
		let keys = HostKeys::new( Key::random() );
		let of = &stage.about.instance;
		let instance = Instance::at( folder.path() , ( of.id , &of.name ) , &keys ).unwrap();
		Self { folder , instance }
	}

	fn add( &self , stage: &Stage ) -> Arc<Collection> {
		let ( id , text ) = cards_of( stage );
		let all = &self.instance.collections;
		all.add_as( id , text , BTreeMap::new() , &self.instance.database ).unwrap()
	}

	fn taking<'a>( &'a self , stage: &'a Stage , here: Option<Uuid> ) -> Taking<'a> {
		Taking {
			import: Uuid( [ 9; 16 ] ) ,
			from: &stage.instance ,
			to: &self.instance ,
			collection: cards_of( stage ).0 ,
			here ,
			is_same: true ,
			accounts: stage.about.owner.accounts().collect() ,
			keys: BTreeSet::new() ,
			own: None ,
			into: None ,
			lists: Default::default() ,
		}
	}

	fn take( &self , docs: &Docs , stage: &Stage , cards: &Collection ) -> u64 {
		let own = crate::attached::folder_of( self.folder.path() , self.instance.id );
		private_folder( &own ).unwrap();
		let link = |id: Uuid| Ok( fs::hard_link( stage.file( id ) , own.join( id.to_string() ) )? );
		docs.take_in( &self.taking( stage , Some( cards.id ) ) , cards , link ).unwrap()
	}

	fn count( &self , bucket: crate::store::Bucket ) -> usize {
		self.instance.database.view( |tx| Ok( tx.places( bucket , &[] , None , 100 )?.len() ) ).unwrap()
	}

	/// Whether everything in it opens and fits together.
	fn check( &self , docs: u64 ) {
		let signers = std::collections::HashMap::new();
		let found = self
			.instance
			.database
			.view( |tx| {
				crate::docs::check::check_all( tx , &self.instance , &signers , &Ways::default() )
			})
			.unwrap();
		assert_eq!( ( &found.wrong , found.docs ) , ( &Vec::new() , docs ) );
	}
}

#[ test ]
fn docs_go_there_as_they_are() {
	let host = with_app();
	let folder = TempDir::new().unwrap();
	let to = folder.path().join( "stage" );
	let stage = unpack( &sealed( &host , &an_app() )[ .. ] , PHRASE , &to , PLENTY ).unwrap();
	let docs = &host.engine.host().docs;
	let new = New::of( &stage );
	// It can be counted before there is a collection.
	let all_new = Counts { new: 3 , ..Counts::default() };
	assert_eq!( new.taking( &stage , None ).count().unwrap() , all_new );
	let cards = new.add( &stage );
	assert_eq!( new.taking( &stage , Some( cards.id ) ).count().unwrap() , all_new );
	assert_eq!( new.take( docs , &stage , &cards ) , 3 );
	take_actions( &stage.instance , &new.instance , &BTreeSet::new() ).unwrap();
	new.check( 3 );
	for bucket in [ DOC_META , DOC_IDS , COPIES , FILES , ACTIONS ] {
		let there =
			stage.instance.database.view( |tx| Ok( tx.places( bucket , &[] , None , 100 )?.len() ) );
		assert_eq!( new.count( bucket ) , there.unwrap() , "{}" , bucket.name() );
	}

	// A second time there is nothing to do.
	assert_eq!( new.take( docs , &stage , &cards ) , 0 );
	let same = Counts { same: 3 , ..Counts::default() };
	assert_eq!( new.taking( &stage , Some( cards.id ) ).count().unwrap() , same );

	// Undone, those that were not deleted go to the trash, and can come again.
	let import = new.taking( &stage , None ).import;
	assert_eq!( docs.take_out( &new.instance , import ).unwrap() , ( 2 , 0 ) );
	assert_eq!( docs.take_out( &new.instance , import ).unwrap() , ( 0 , 0 ) );
	new.check( 3 );
	assert_eq!( new.take( docs , &stage , &cards ) , 2 );
	new.check( 3 );
}

#[ test ]
fn what_is_here_stays() {
	let host = with_app();
	let folder = TempDir::new().unwrap();
	let to = folder.path().join( "stage" );
	let stage = unpack( &sealed( &host , &an_app() )[ .. ] , PHRASE , &to , PLENTY ).unwrap();
	let docs = &host.engine.host().docs;
	let new = New::of( &stage );
	new.instance.database.update( |tx| tx.put( DOC_IDS , b"other" , &Uuid::random() ) ).unwrap();
	let cards = new.add( &stage );
	new.take( docs , &stage , &cards );
	// The host that it came from has changed one since, and deleted another.
	let input = json!( { "collection": "cards" , "id": "a" , "fields": { "words": "three" } } );
	ask( &host , "docs.set" , &input );
	ask( &host , "docs.delete" , &json!( { "collection": "cards" , "id": "c" } ) );
	let own = host.people.instance( host.instance ).unwrap();
	let cards = own.collections.find( "cards" ).unwrap();
	let taking = Taking { to: &own , ..new.taking( &stage , Some( cards.id ) ) };
	let counts = taking.count().unwrap();
	assert_eq!( counts , Counts { clashes: 2 , same: 1 , ..Counts::default() } );
	let link = |_| panic!( "nothing is new" );
	assert_eq!( docs.take_in( &taking , &cards , link ).unwrap() , 0 );
	let waiting = |most| {
		let mut waiting = read( &taking.waiting( None , most , PLENTY ).unwrap() );
		serde_json::from_value::<Vec<Value>>( waiting[ "items" ].take() ).unwrap()
	};
	let last = waiting;
	let waiting = last( 10 );
	assert_eq!( waiting.len() , 2 );
	let a = waiting.iter().find( |one| one[ "doc" ][ "id" ] == "a" ).unwrap();
	assert_eq!( ( &a[ "doc" ][ "data" ][ "words" ] , &a[ "is_clash" ] ) , ( &json!( "two" ) , &json!( true ) ) );
	assert_eq!( a[ "files" ].as_array().unwrap().len() , 1 );
	assert_eq!( last( 1 ).len() , 1 );
	taking.done( a[ "doc" ][ "uuid" ].as_str().unwrap().parse().unwrap() ).unwrap();
	assert_eq!( taking.count().unwrap() , Counts { clashes: 1 , same: 2 , ..Counts::default() } );
	assert_eq!( last( 10 ).len() , 1 );
}

#[ test ]
fn some_docs_go_alone() {
	let host = with_app();
	let docs = BTreeMap::from( [ ( "cards".to_owned() , BTreeSet::from( [ "c".to_owned() ] ) ) ] );
	let folder = TempDir::new().unwrap();
	let to = folder.path().join( "stage" );
	let only = Wanted { docs , ..Wanted::default() };
	let stage = unpack( &sealed( &host , &only )[ .. ] , PHRASE , &to , PLENTY ).unwrap();
	assert!( stage.about.app.is_none() && stage.about.pieces.is_empty() );
	let counts = [ DOC_META , DOC_IDS , FILES , ACTIONS ].map( |bucket| match bucket {
		DOC_IDS => stage.instance.database.view( |tx| Ok( tx.all::<Uuid>( DOC_IDS )?.len() ) ).unwrap() ,
		_ => count( &stage , bucket ) ,
	});
	assert_eq!( counts , [ 1 , 1 , 0 , 0 ] );
	for wrong in [
		Wanted::default() ,
		Wanted { app: Some( "none".to_owned() ) , ..Wanted::default() } ,
		Wanted { collections: BTreeSet::from( [ "none".to_owned() ] ) , ..Wanted::default() } ,
		Wanted {
			docs: BTreeMap::from( [ ( "cards".to_owned() , BTreeSet::from( [ "none".to_owned() ] ) ) ] ) ,
			..Wanted::default()
		} ,
	] {
		assert!( gather( &host , &wrong , &folder.path().join( "made" ) ).is_err() );
	}
	assert!( !folder.path().join( "made" ).exists() );
}

/// Waits until the host has done something.
pub( super ) fn wait( mut is_done: impl FnMut() -> bool ) {
	let end = Instant::now() + Duration::from_secs( 60 );
	while !is_done() {
		assert!( Instant::now() < end , "it takes too long" );
		sleep( Duration::from_millis( 20 ) );
	}
}

pub( super ) fn read( json: &crate::json::Json ) -> Value {
	serde_json::from_str( &json.to_string() ).unwrap()
}

fn shown( host: &Host , id: Uuid ) -> Value {
	read( &host.moving.show_import( id , None ).unwrap() )
}

/// Waits until an import is no longer in this state, and gives what it is then.
pub( super ) fn after( host: &Host , id: Uuid , state: &str ) -> Value {
	wait( || shown( host , id )[ "state" ] != state );
	shown( host , id )
}

/// Brings a file to a host, and opens it.
pub( super ) fn bring( host: &Host , file: &[ u8 ] ) -> Uuid {
	let id = host.moving.add_all( &mut &file[ .. ] ).unwrap();
	host.moving.open_import( id , PHRASE ).unwrap();
	assert_eq!( after( host , id , "opening" )[ "state" ] , "ready" );
	id
}

/// What a preview says of a collection.
fn cards( shown: &Value ) -> &Value {
	shown[ "collections" ].as_array().unwrap().iter().find( |one| one[ "name" ] == "cards" ).unwrap()
}

pub( super ) fn take( host: &Host , id: Uuid , for_app: ForApp ) -> Value {
	host.moving.take( id , for_app ).unwrap();
	after( host , id , "taking" )
}

fn docs_there( host: &Host , collection: &str ) -> u64 {
	let instance = host.people.instance_names().into_values().next().unwrap();
	let instance = host.people.instance( instance ).unwrap();
	let id = instance.collections.find( collection ).unwrap().id;
	Docs::size_of( &instance , id ).unwrap().docs
}

#[ test ]
fn an_export_is_downloaded_in_parts() {
	let host = with_app();
	assert!( host.moving.make( "test" , an_app() , "too short" ).is_err() );
	let id = host.moving.make( "test" , an_app() , PHRASE ).unwrap();
	let one = || read( &host.moving.show_exports( None ).unwrap() )[ 0 ].clone();
	wait( || one()[ "path" ] != Value::Null || one()[ "problem" ] != Value::Null );
	let path = one()[ "path" ].as_str().unwrap().to_owned();
	let whole = send( &host , "GET" , &path , &[] , b"" );
	assert_eq!( whole.status , 200 );
	assert_eq!( whole.body.len() as u64 , one()[ "size" ].as_u64().unwrap() );
	let rest = send( &host , "GET" , &path , &[ ( "Range" , "bytes=1000-" ) ] , b"" );
	assert_eq!( ( rest.status , &rest.body[ .. ] ) , ( 206 , &whole.body[ 1000.. ] ) );
	assert_eq!( send( &host , "HEAD" , &path , &[] , b"" ).status , 200 );
	let mut parts: Vec<_> = path.split( '/' ).map( str::to_owned ).collect();
	parts[ 4 ] = "a".repeat( parts[ 4 ].len() );
	assert_eq!( send( &host , "GET" , &parts.join( "/" ) , &[] , b"" ).status , 404 );
	let folder = TempDir::new().unwrap();
	unpack( &whole.body[ .. ] , PHRASE , &folder.path().join( "stage" ) , PLENTY ).unwrap();

	host.moving.sweep( Timestamp::now() + SignedDuration::from_hours( 23 ) ).unwrap();
	assert_eq!( one()[ "id" ] , id.to_string() );
	host.moving.sweep( Timestamp::now() + SignedDuration::from_hours( 25 ) ).unwrap();
	assert_eq!( one() , Value::Null );
	assert_eq!( send( &host , "GET" , &path , &[] , b"" ).status , 404 );
	assert_eq!( fs::read_dir( host.settings.data_dir.join( "exports" ) ).unwrap().count() , 0 );
}

#[ test ]
fn a_file_arrives_in_parts() {
	let host = with_app();
	let file = sealed( &host , &an_app() );
	let id = host.moving.begin( "test.export" , file.len() as u64 ).unwrap();
	assert!( host.moving.open_import( id , PHRASE ).is_err() );
	let half = file.len() / 2;
	assert_eq!( host.moving.add_part( id , 0 , &file[ ..half ] ).unwrap() , half as u64 );
	// One that was already there, one that is too far, and one that is too long.
	for ( at , part ) in [ ( 0 , &file[ ..half ] ) , ( half + 1 , &file[ half + 1.. ] ) , ( half , &file[ .. ] ) ] {
		assert_eq!( host.moving.add_part( id , at as u64 , part ).unwrap() , half as u64 );
	}
	let host = host.restart( Path::new( REPO ) );
	assert_eq!( shown( &host , id )[ "arrived" ] , half );
	assert_eq!( host.moving.add_part( id , half as u64 , &file[ half.. ] ).unwrap() , file.len() as u64 );
	// While something else is done with it, nothing says that it is being opened.
	let busy = host.moving.claim( id );
	assert!( host.moving.open_import( id , PHRASE ).is_err() );
	assert!( host.moving.remove_import( id ).is_err() );
	assert_eq!( shown( &host , id )[ "state" ] , "arriving" );
	drop( busy );
	host.moving.open_import( id , "wrong wrong wrong" ).unwrap();
	let wrong = after( &host , id , "opening" );
	assert_eq!( wrong[ "state" ] , "arriving" );
	assert!( wrong[ "problem" ].as_str().is_some() );
	host.moving.open_import( id , PHRASE ).unwrap();
	let ready = after( &host , id , "opening" );
	assert_eq!( ( &ready[ "state" ] , &ready[ "problem" ] ) , ( &json!( "ready" ) , &Value::Null ) );

	// Nothing of it is new here.
	assert_eq!( ready[ "app" ][ "is_same" ] , true );
	let counts = cards( &ready );
	assert_eq!( ( &counts[ "new" ] , &counts[ "same" ] ) , ( &json!( 0 ) , &json!( 3 ) ) );
	let taken = take( &host , id , ForApp::Skip );
	assert_eq!( ( &taken[ "state" ] , &taken[ "added" ] ) , ( &json!( "taken" ) , &json!( 0 ) ) );
	host.moving.remove_import( id ).unwrap();
	assert!( host.moving.show_import( id , None ).is_err() );
	assert!( !host.settings.data_dir.join( "imports" ).join( id.to_string() ).exists() );
}

/// A new host that has become the one of the owner of an export.
fn taken_over( file: &[ u8 ] ) -> ( Host , Uuid ) {
	let host = Host::start( Setup::New );
	let id = bring( &host , file );
	host.moving.take_over( id ).unwrap();
	assert!( host.moving.take_over( id ).is_err() );
	( host , id )
}

#[ test ]
fn a_new_host_gets_all_of_it() {
	let old = with_app();
	let file = sealed( &old , &an_app() );
	let ( host , id ) = taken_over( &file );
	assert_eq!( host.people.instance_names().into_values().collect::<Vec<_>>() , [ old.instance ] );
	assert_eq!( cards( &shown( &host , id ) )[ "is_new" ] , true );
	let taken = take( &host , id , ForApp::Add( None ) );
	assert_eq!( ( &taken[ "problem" ] , &taken[ "added" ] ) , ( &Value::Null , &json!( 3 ) ) );
	let ids = |host: &Host| host.apps.contents( "test" , None ).unwrap().map( |app| app.id );
	assert_eq!( ids( &host ) , ids( &old ) );
	assert_eq!( docs_there( &host , "cards" ) , 2 );
	let here = host.people.instance( old.instance ).unwrap();
	let signers = std::collections::HashMap::new();
	let check = |tx: &crate::store::Tx| {
		crate::docs::check::check_all( tx , &here , &signers , &Ways::default() )
	};
	let found = here.database.view( check ).unwrap();
	assert_eq!( ( &found.wrong , found.docs ) , ( &Vec::new() , 3 ) );
	drop( here );

	// Undone, it leaves nothing but the trash. Then it can come again.
	assert_eq!( host.moving.undo_import( id ).unwrap() , 0 );
	assert!( host.moving.undo_import( id ).is_err() );
	assert_eq!( ( ids( &host ) , shown( &host , id )[ "state" ].clone() ) , ( None , json!( "undone" ) ) );
}

/// A new host with the same people has the same lists. Any other one asks who everybody is.
#[ test ]
fn shared_docs_bring_their_lists() {
	let old = with_app();
	let [ one , two ] = [ 1 , 2 ].map( |at| Uuid( [ at; 16 ] ) );
	old.people.add_test_member( two , old.instance );
	put_list( &old , ( 1 , None ) , &[ one , two ] , true );
	put_under( &old );
	let file = sealed( &old , &an_app() );
	let ( host , id ) = taken_over( &file );
	assert_eq!( shown( &host , id )[ "people" ] , json!( [] ) );
	let taken = take( &host , id , ForApp::Add( None ) );
	assert_eq!( ( &taken[ "problem" ] , &taken[ "added" ] ) , ( &Value::Null , &json!( 3 ) ) );
	let here = host.people.instance( old.instance ).unwrap();
	assert_eq!( on_list( &here.database ) , [ one , two ] );

	let ( other , _ ) = started();
	let id = bring( &other , &file );
	let seen = shown( &other , id );
	let mut on: Vec<_> =
		seen[ "people" ].as_array().unwrap().iter().map( |one| &one[ "account" ] ).collect();
	on.sort_by_key( |one| one.to_string() );
	assert_eq!( on , [ &json!( one.to_string() ) , &json!( two.to_string() ) ] );
	assert_eq!( ( &cards( &seen )[ "new" ] , &cards( &seen )[ "clashes" ] ) , ( &json!( 0 ) , &json!( 1 ) ) );
}

/// Whoever makes a file can write anything into its lists that nobody has to sign.
#[ test ]
fn lists_of_nobody_are_refused() {
	let group = Uuid( [ 0x77; 16 ] );
	let change = |host: &Host , how: &str| {
		let home = host.people.instance( host.instance ).unwrap();
		home.database
			.update( |tx| {
				let ( place , mut version ) = tx.all::<Value>( LISTS )?.remove( 0 );
				let mut list: Value = serde_json::from_str( version[ "text" ].as_str().unwrap() )?;
				let on = match how {
					"itself" => list[ "id" ].clone() ,
					"none" => return Ok( () ) ,
					_ => json!( group.to_string() ) ,
				};
				let mut other = list.clone();
				list[ "members" ].as_array_mut().unwrap().push( json!( { "group": on , "can": "read" } ) );
				version[ "text" ] = json!( list.to_string() );
				if how != "everybody" {
					tx.put( LISTS , &place , &version )?;
				}
				if how == "a group" {
					( other[ "id" ] , other[ "kind" ] ) = ( on , json!( "group" ) );
					other[ "members" ].as_array_mut().unwrap().truncate( 1 );
					version[ "text" ] = json!( other.to_string() );
					let first = [ &group.0[ .. ] , &1_u64.to_be_bytes() ].concat();
					tx.put( LISTS , &first , &version )?;
					let head = json!( { "number": 1 , "name": "Managers" , "is_admins": true , "is_hosts": true } );
					tx.put( LIST_HEADS , &group.0 , &head )?;
				}
				if how == "everybody" {
					let id: Uuid = serde_json::from_value( list[ "id" ].clone() )?;
					tx.put( LIST_NUMBERS , b"everyone" , &id )?;
				}
				Ok( () )
			})
			.unwrap();
	};
	for ( how , problem ) in [
		( "none" , "" ) ,
		( "itself" , "is no group" ) ,
		( "a group" , "the host did not make it" ) ,
		( "everybody" , "another group is the one of everybody" ) ,
	] {
		let host = with_app();
		put_list( &host , ( 1 , None ) , &[ Uuid( [ 1; 16 ] ) ] , true );
		put_under( &host );
		change( &host , how );
		let folder = TempDir::new().unwrap();
		let opened =
			unpack( &sealed( &host , &an_app() )[ .. ] , PHRASE , &folder.path().join( "stage" ) , PLENTY );
		match opened {
			Ok( _ ) => assert_eq!( problem , "" , "{how}" ) ,
			Err( error ) => {
				let said = format!( "{error:#}" );
				assert!( !problem.is_empty() && said.contains( problem ) , "{how}: {said}" );
			}
		}
	}

	// What an admin said of a group is not signed either, so it does not come along.
	let there = with_app();
	put_list( &there , ( 1 , None ) , &[ Uuid( [ 1; 16 ] ) ] , true );
	let there = there.people.instance( there.instance ).unwrap();
	let ( id , head ) = there.database.view( |tx| Ok( tx.all::<Value>( LIST_HEADS )?.remove( 0 ) ) ).unwrap();
	let mut said = head;
	( said[ "is_admins" ] , said[ "named_by" ] ) = ( json!( true ) , json!( group.to_string() ) );
	let own = Uuid::from_slice( &id ).unwrap();
	there.database
		.update( |tx| {
			tx.put( LIST_NUMBERS , b"everyone" , &own )?;
			tx.replace( LIST_HEADS , &id , &said )
		})
		.unwrap();
	let here = with_app();
	let here = here.people.instance( here.instance ).unwrap();
	let now = Timestamp::now();
	there.database
		.view( |from| {
			here.database.update( |tx| crate::lists::take_in( from , tx , here.id , own , now ) )
		})
		.unwrap();
	let ( head , everyone ) = here
		.database
		.view( |tx| {
			Ok( ( tx.get::<Value>( LIST_HEADS , &id )? , tx.get::<Uuid>( LIST_NUMBERS , b"everyone" )? ) )
		})
		.unwrap();
	let head = head.unwrap();
	assert_eq!( ( head.get( "is_admins" ) , head.get( "named_by" ) , everyone ) , ( None , None , None ) );
}

#[ test ]
fn commands_bring_all_of_it() {
	let old = with_app();
	let file = sealed( &old , &an_app() );
	let host = Host::start( Setup::New );
	let id = host.moving.add_all( &mut &file[ .. ] ).unwrap();
	let wrong = host.moving.open_for_command( id , "wrong wrong wrong" ).unwrap_err().to_string();
	assert!( wrong.starts_with( "it does not open" ) , "{wrong}" );
	assert!( host.moving.show_import( id , None ).is_err() );
	let id = host.moving.add_all( &mut &file[ .. ] ).unwrap();
	let said = read( &host.moving.open_for_command( id , PHRASE ).unwrap() );
	assert!( said[ "said" ].as_str().unwrap().contains( "It becomes" ) , "{said}" );
	let said = host.moving.take_for_command( id , None ).unwrap();
	assert!( said.starts_with( "Took 3 docs" ) && said.contains( "yours" ) , "{said}" );
	assert!( host.apps.contents( "test" , None ).unwrap().is_some() );
	let id = host.moving.add_all( &mut &file[ .. ] ).unwrap();
	let said = read( &host.moving.open_for_command( id , PHRASE ).unwrap() );
	assert!( said[ "said" ].as_str().unwrap().contains( "here, and the same" ) , "{said}" );
	assert_eq!( host.moving.take_for_command( id , None ).unwrap() , "Took 0 docs" );
}

#[ test ]
fn a_taking_goes_on_after_a_stop() {
	let old = with_app();
	let ( host , id ) = taken_over( &sealed( &old , &an_app() ) );
	// As if it had been stopped right after it began.
	let database = host.people.database();
	let state = |state: &str| {
		database
			.update( |tx| {
				let mut one: Value = tx.get( IMPORTS , id.as_bytes() )?.unwrap();
				one[ "state" ] = json!( state );
				one[ "for_app" ] = json!( { "Add": null } );
				tx.put( IMPORTS , id.as_bytes() , &one )
			})
			.unwrap();
	};
	state( "Taking" );
	let host = host.restart( Path::new( REPO ) );
	let taken = after( &host , id , "taking" );
	assert_eq!( ( &taken[ "problem" ] , &taken[ "added" ] ) , ( &Value::Null , &json!( 3 ) ) );
	let history = |host: &Host| {
		let here = host.people.instance( old.instance ).unwrap();
		here.database.view( |tx| Ok( tx.all::<Value>( ACTIONS )?.len() ) ).unwrap()
	};
	assert!( history( &host ) > 0 );
	// The last step has not been written down, and everything is done once more. The history had not come yet.
	let forget = |tx: &crate::store::WriteTx| {
		crate::actions::BUCKETS.iter().try_for_each( |bucket| tx.delete_all( *bucket , &[] ) )
	};
	host.people.instance( old.instance ).unwrap().database.update( forget ).unwrap();
	host.people
		.database()
		.update( |tx| {
			let mut one: Value = tx.get( IMPORTS , id.as_bytes() )?.unwrap();
			one[ "state" ] = json!( "Taking" );
			tx.put( IMPORTS , id.as_bytes() , &one )
		})
		.unwrap();
	let host = host.restart( Path::new( REPO ) );
	let taken = after( &host , id , "taking" );
	assert_eq!( ( &taken[ "problem" ] , &taken[ "added" ] ) , ( &Value::Null , &json!( 3 ) ) );
	assert_eq!( docs_there( &host , "cards" ) , 2 );
	assert!( history( &host ) > 0 );
}

/// Whoever made the file can write any time into it, also the last one that there is.
#[ test ]
fn impossible_times_stop_nothing() {
	let last = json!( Timestamp::MAX.to_string() );
	let gone = json!( { "at": last , "by": null , "for_good": false } );
	for ( name , value ) in [ ( "changed_at" , &last ) , ( "joined_at" , &last ) , ( "gone" , &gone ) ] {
		let host = with_app();
		let home = host.people.instance( host.instance ).unwrap();
		let cards = home.collections.find( "cards" ).unwrap();
		let text = format!( "{}delete_after: 30d\n" , home.collections.text( cards.id ).unwrap() );
		let cards = home.collections.change( &cards , &text , &home.database ).unwrap().unwrap();
		home.database
			.update( |tx| {
				let of = |meta: &Value| meta[ "id" ] == "c";
				let ( place , mut meta ) =
					tx.all::<Value>( DOC_META )?.into_iter().find( |( _ , meta )| of( meta ) ).unwrap();
				meta[ name ] = value.clone();
				tx.put( DOC_META , &place , &meta )
			})
			.unwrap();
		let file = sealed( &host , &an_app() );
		let docs = &host.engine.host().docs;
		docs.purge_collection( &home , cards.id , Timestamp::now() , None ).unwrap();
		let id = bring( &host , &file );
		assert_eq!( take( &host , id , ForApp::Skip )[ "problem" ] , Value::Null );
		let all = json!( { "collection": "cards" } );
		let there = ask( &host , "docs.list" , &all )[ "items" ].as_array().unwrap().len();
		let away = ask( &host , "docs.trash" , &all )[ "items" ].as_array().unwrap().len();
		assert_eq!( ( there , away ) , if name == "gone" { ( 1 , 2 ) } else { ( 2 , 1 ) } , "{name}" );
		docs.sweep( &home , Timestamp::now() ).unwrap();
		docs.thin( &home , Timestamp::now() ).unwrap();
		ask( &host , "docs.purge" , &json!( { "collection": "cards" , "all": true } ) );
	}
}

#[ test ]
fn an_app_comes_beside_or_instead() {
	let old = with_app();
	let file = sealed( &old , &an_app() );
	// Under another name, with the docs that are here.
	let id = bring( &old , &file );
	let taken = take( &old , id , ForApp::Add( None ) );
	assert!( taken[ "problem" ].as_str().is_some() , "{taken}" );
	let taken = take( &old , id , ForApp::Add( Some( "second".to_owned() ) ) );
	assert_eq!( taken[ "problem" ] , Value::Null );
	assert!( old.apps.contents( "second" , None ).unwrap().is_some() );
	old.moving.undo_import( id ).unwrap();
	assert!( old.apps.contents( "second" , None ).unwrap().is_none() );
	assert!( old.apps.contents( "test" , None ).unwrap().is_some() );

	// In the place of one that has changed.
	let text = |host: &Host| host.apps.contents( "test" , None ).unwrap().unwrap().text;
	let ( before , app ) = ( text( &old ) , old.apps.contents( "test" , None ).unwrap().unwrap().id );
	let changed = before.replacen( "name: " , "name: New " , 1 );
	assert_ne!( changed , before );
	old.apps.save( &changed , Goal::Change { id: app , was: &before } ).unwrap().unwrap();
	let id = bring( &old , &file );
	assert_eq!( shown( &old , id )[ "app" ][ "is_same" ] , false );
	assert_eq!( take( &old , id , ForApp::Replace )[ "problem" ] , Value::Null );
	assert_ne!( text( &old ) , changed );
	old.moving.undo_import( id ).unwrap();
	assert_eq!( text( &old ) , changed );
}

/// The public address of an app is not in its export, and stays where it was at an import.
#[ test ]
fn public_sites_stay_out() {
	let host = with_app();
	let text = || host.apps.contents( "test" , None ).unwrap().unwrap();
	let sites = "sites:\n  main:\n    address: https://blog.example.com  # mine\n    published_by: [test/lambdas/docs]\n    allowed_hosts: [\"a.example.org\"]\n";
	let before = text();
	let with_site = format!( "{}\n{sites}" , before.text.trim_end() );
	host.apps
		.save( &with_site , Goal::Change { id: before.id , was: &before.text } )
		.unwrap()
		.unwrap();
	let file = sealed( &host , &an_app() );
	let entries = entries_of( &file );
	assert!(
		entries
			.iter()
			.all( |( _ , bytes , _ )| !String::from_utf8_lossy( bytes ).contains( "blog.example.com" ) )
	);
	let id = bring( &host , &file );
	assert_eq!( shown( &host , id )[ "app" ][ "is_same" ] , true );
	assert_eq!( take( &host , id , ForApp::Replace )[ "problem" ] , Value::Null );
	let read = |text: &str| crate::config::edit::read( text , "sites" ).unwrap();
	assert!( read( &with_site ).is_some() );
	assert_eq!(
		format!( "{:?}" , read( &text().text ) ).replace( "Plain" , "Text" ) ,
		format!( "{:?}" , read( &with_site ) ).replace( "Plain" , "Text" )
	);
}

/// One thing in a file: its name, its bytes, and what it is.
type Entry = ( String , Vec<u8> , EntryType );

fn entries_of( file: &[ u8 ] ) -> Vec<Entry> {
	let opened = Opened::with_passphrase( file , SealedKind::Export , PHRASE ).unwrap();
	let mut tar = tar::Archive::new( opened );
	let read = |entry: std::io::Result<tar::Entry<'_ , _>>| {
		let mut entry = entry.unwrap();
		let name = entry.path().unwrap().to_str().unwrap().to_owned();
		let mut bytes = Vec::new();
		entry.read_to_end( &mut bytes ).unwrap();
		( name , bytes , EntryType::Regular )
	};
	tar.entries().unwrap().map( read ).collect()
}

fn seal( entries: &[ Entry ] ) -> Vec<u8> {
	let mut tar = Vec::new();
	for ( name , bytes , kind ) in entries {
		let mut header = Header::new_ustar();
		header.as_old_mut().name[ ..name.len() ].copy_from_slice( name.as_bytes() );
		header.set_entry_type( *kind );
		header.set_size( bytes.len() as u64 );
		if *kind != EntryType::Regular {
			header.set_link_name( "/etc/passwd" ).unwrap();
		}
		header.set_cksum();
		tar.write_all( header.as_bytes() ).unwrap();
		tar.write_all( bytes ).unwrap();
		tar.resize( tar.len().next_multiple_of( 512 ) , 0 );
	}
	tar.resize( tar.len() + 1024 , 0 );
	let ( sealer , start ) = FileSealer::with_passphrase( PHRASE , Uuid::random() , SealedKind::Export );
	let mut out = Vec::new();
	let mut to = crate::backup::outgoing::Outgoing::sealed( &mut out , ( sealer , start ) ).unwrap();
	to.write_all( &tar ).unwrap();
	to.end().unwrap();
	out
}

/// Changes what a file says about itself.
fn say( entries: &mut [ Entry ] , change: impl FnOnce( &mut Value ) ) {
	let mut about: Value = serde_json::from_slice( &entries[ 0 ].1 ).unwrap();
	change( &mut about );
	entries[ 0 ].1 = about.to_string().into_bytes();
}

#[ test ]
fn a_changed_file_leaves_nothing() {
	let host = with_app();
	let file = sealed( &host , &an_app() );
	let folder = TempDir::new().unwrap();
	let to = folder.path().join( "stage" );
	let good = entries_of( &file );
	drop( unpack( &seal( &good )[ .. ] , PHRASE , &to , PLENTY ).unwrap() );
	fs::remove_dir_all( &to ).unwrap();

	let last = good.len() - 1;
	assert!( good[ last ].0.starts_with( "files/" ) );
	type Change = Box<dyn Fn( &mut Vec<Entry> )>;
	let changes: Vec<( &str , Change )> = vec![
		( "a name that leads out" , Box::new( move |all| all[ last ].0 = "../../evil".to_owned() ) ) ,
		(
			"the same in what it says" ,
			Box::new( move |all| {
				all[ last ].0 = "files/../../evil".to_owned();
				say( all , |about| {
					let parts = about[ "parts" ].as_array_mut().unwrap();
					parts.last_mut().unwrap()[ 0 ] = json!( "files/../../evil" );
				});
			}) ,
		) ,
		(
			"a link" ,
			Box::new( move |all| {
				all[ last ].2 = EntryType::Symlink;
				all[ last ].1.clear();
			}) ,
		) ,
		(
			"a name twice" ,
			Box::new( move |all| {
				let twice = all[ last ].clone();
				all.push( twice );
			}) ,
		) ,
		(
			"twice in what it says" ,
			Box::new( move |all| {
				let twice = all[ last ].clone();
				all.push( twice );
				say( all , |about| {
					let parts = about[ "parts" ].as_array_mut().unwrap();
					parts.push( parts.last().unwrap().clone() );
				});
			}) ,
		) ,
		( "one too few" , Box::new( |all| drop( all.pop() ) ) ) ,
		( "another order" , Box::new( |all| all.swap( 1 , 2 ) ) ) ,
		( "another size" , Box::new( move |all| all[ last ].1.push( 0 ) ) ) ,
		(
			"a file that no record has" ,
			Box::new( move |all| {
				all[ last ].1.push( 0 );
				say( all , |about| {
					let parts = about[ "parts" ].as_array_mut().unwrap();
					let size = parts.last().unwrap()[ 1 ].as_u64().unwrap();
					parts.last_mut().unwrap()[ 1 ] = json!( size + 1 );
				});
			}) ,
		) ,
		(
			"another version" ,
			Box::new( |all| {
				let one = all.iter_mut().find( |one| one.0.starts_with( "versions/" ) ).unwrap();
				one.1[ 600 ] ^= 1;
			}) ,
		) ,
		(
			"another secret" ,
			Box::new( |all| {
				say( all , |about| about[ "instance" ][ "id" ] = json!( Uuid::random().to_string() ) );
			}) ,
		) ,
		(
			"accounts that are not there" ,
			Box::new( |all| {
				say( all , |about| about[ "owner" ][ "accounts" ] = json!( [] ) );
			}) ,
		) ,
		(
			"another name of a collection" ,
			Box::new( |all| {
				say( all , |about| about[ "collections" ][ 0 ][ "name" ] = json!( "other" ) );
			}) ,
		) ,
	];
	for ( what , change ) in changes {
		let mut entries = good.clone();
		change( &mut entries );
		assert!( unpack( &seal( &entries )[ .. ] , PHRASE , &to , PLENTY ).is_err() , "{what}" );
		assert!( !to.exists() , "{what}" );
	}
	for at in [ 0 , 40 , file.len() / 2 , file.len() - 1 ] {
		let mut changed = file.clone();
		changed[ at ] ^= 1;
		assert!( unpack( &changed[ .. ] , PHRASE , &to , PLENTY ).is_err() , "{at}" );
		assert!( unpack( &file[ ..at ] , PHRASE , &to , PLENTY ).is_err() , "{at}" );
	}
	assert!( !folder.path().join( "evil" ).exists() );
	assert_eq!( fs::read_dir( folder.path() ).unwrap().count() , 0 );
}

/// The host was killed after the app had been saved and before the import said so.
#[ test ]
fn a_stop_right_after_the_app_was_replaced() {
	let old = with_app();
	let file = sealed( &old , &an_app() );
	let text = |host: &Host| host.apps.contents( "test" , None ).unwrap().unwrap().text;
	let ( before , app ) = ( text( &old ) , old.apps.contents( "test" , None ).unwrap().unwrap().id );
	let changed = before.replacen( "name: " , "name: New " , 1 );
	old.apps.save( &changed , Goal::Change { id: app , was: &before } ).unwrap().unwrap();
	let id = bring( &old , &file );
	assert_eq!( take( &old , id , ForApp::Replace )[ "problem" ] , Value::Null );
	// The record as it was saved right before the app.
	old.people
		.database()
		.update( |tx| {
			let mut one: Value = tx.get( IMPORTS , id.as_bytes() )?.unwrap();
			one[ "state" ] = json!( "Taking" );
			one[ "added" ][ "app" ] = Value::Null;
			assert_eq!( one[ "added" ][ "before" ] , changed.as_str() );
			assert_eq!( one[ "added" ][ "has_begun" ] , true );
			tx.put( IMPORTS , id.as_bytes() , &one )
		})
		.unwrap();
	let host = old.restart( Path::new( REPO ) );
	let taken = after( &host , id , "taking" );
	assert_eq!( taken[ "problem" ] , Value::Null );
	host.moving.undo_import( id ).unwrap();
	assert_eq!( text( &host ) , changed , "the settings from before the import are lost" );
}

/// Whoever changed the settings after an import does not lose that by undoing the import.
#[ test ]
fn an_undone_import_leaves_later_settings() {
	let old = with_app();
	let file = sealed( &old , &an_app() );
	let get = |host: &Host| host.apps.contents( "test" , None ).unwrap().unwrap();
	let first = get( &old );
	let changed = first.text.replacen( "name: " , "name: New " , 1 );
	old.apps.save( &changed , Goal::Change { id: first.id , was: &first.text } ).unwrap().unwrap();
	let id = bring( &old , &file );
	assert_eq!( take( &old , id , ForApp::Replace )[ "problem" ] , Value::Null );
	let imported = get( &old ).text;
	let later = imported.replacen( "name: " , "name: Later " , 1 );
	old.apps.save( &later , Goal::Change { id: first.id , was: &imported } ).unwrap().unwrap();
	old.moving.undo_import( id ).unwrap();
	assert_eq!( get( &old ).text , later , "the settings that were saved after the import are gone" );
}

/// The host was killed after the import had said which app it replaces and before the app was saved.
#[ test ]
fn a_stop_right_before_the_app_is_replaced() {
	let old = with_app();
	let file = sealed( &old , &an_app() );
	let get = |host: &Host| host.apps.contents( "test" , None ).unwrap().unwrap();
	let first = get( &old );
	let changed = first.text.replacen( "name: " , "name: New " , 1 );
	old.apps.save( &changed , Goal::Change { id: first.id , was: &first.text } ).unwrap().unwrap();
	let id = bring( &old , &file );
	assert_eq!( take( &old , id , ForApp::Replace )[ "problem" ] , Value::Null );
	let imported = get( &old ).text;
	assert_ne!( imported , changed );
	// The app as it was right before that, and the record as it was saved then.
	old.apps.save( &changed , Goal::Change { id: first.id , was: &imported } ).unwrap().unwrap();
	old.people
		.database()
		.update( |tx| {
			let mut one: Value = tx.get( IMPORTS , id.as_bytes() )?.unwrap();
			one[ "state" ] = json!( "Taking" );
			assert_eq!( one[ "added" ][ "before" ] , changed.as_str() );
			assert_eq!( one[ "added" ][ "after" ] , imported.as_str() );
			assert!( one[ "added" ][ "app" ].is_string() );
			tx.put( IMPORTS , id.as_bytes() , &one )
		})
		.unwrap();
	let host = old.restart( Path::new( REPO ) );
	let taken = after( &host , id , "taking" );
	assert_eq!( taken[ "problem" ] , Value::Null );
	assert_eq!( get( &host ).text , imported );
}
