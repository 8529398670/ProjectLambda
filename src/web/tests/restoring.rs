//! A backup becomes a host again, and each thing that is wrong with one is named.

use std::fs::{ self , File };
use std::path::{ Path , PathBuf };
use std::sync::Arc;
use std::time::Duration;

use jiff::{ SignedDuration , Timestamp };
use serde_json::{ Value , json };
use tempfile::TempDir;

use super::backups::{
	L , Place , ask , attach , later , on_list , put_list , put_under , save_keys , started ,
};
use super::exporting::{ an_app , bring , sealed , take , with_app_and_keys };
use super::releases::{ Releasing , Repo };
use super::{ Host , Setup , send_to };
use crate::backup::keys::Saved;
use crate::backup::report::Report;
use crate::backup::{ TestNeeds , file_name };
use crate::encryption::{ HostKeys , Key , SignKey , Uuid };
use crate::export::{ ForApp , Wanted , unpack };
use crate::keeping::Keeping;
use crate::restore::{
	Checked , Order , Part , Restored , needed , read_keys , restore , take_part , try_data ,
};
use crate::store::{
	ACCOUNT_KEYS , ACCOUNTS , APPS , BACKUPS , COPIES , DOC_BODY , DOC_META , Database , FILES ,
	GONE_EARLY , INSTANCE_BUCKETS , JOBS , LIST_HEADS , LIST_KEYS , LISTS , OWNER_LISTS , REMOVED ,
	SESSIONS , Tx , instance_dir , is_in_use ,
};

const NAME: [ ( &str , &str ); 1 ] = [ ( "Host" , "lambda.example.com" ) ];

/// A folder like the place of the backups, and room for a new host.
struct Ground {
	folder: TempDir ,
}

impl Ground {
	fn new( place: &Place ) -> Self {
		let ground = Self { folder: TempDir::new().unwrap() };
		for ( name , bytes ) in &place.files {
			let path = ground.from().join( name );
			fs::create_dir_all( path.parent().unwrap() ).unwrap();
			fs::write( path , bytes ).unwrap();
		}
		ground
	}

	fn from( &self ) -> PathBuf {
		self.folder.path().join( "drive" )
	}

	fn data( &self ) -> PathBuf {
		self.folder.path().join( "new/data" )
	}

	fn config( &self ) -> PathBuf {
		self.folder.path().join( "new/config/config.yaml" )
	}

	fn try_restore( &self , keys: &[ Saved ] , without_missing: bool ) -> Result<Restored , String> {
		let ( from , config_file ) = ( self.from() , self.config() );
		let order = Order {
			from: &from ,
			keys ,
			config_file: &config_file ,
			data_dir: Some( self.data() ) ,
			day: None ,
			without_missing ,
			with_deleted: false ,
		};
		restore( &order , &mut Vec::new() ).map_err( |error| format!( "{error:#}" ) )
	}

	fn restore( &self , saved: &Saved ) -> Restored {
		self.try_restore( std::slice::from_ref( saved ) , false ).unwrap()
	}

	fn host( &self , saved: &Saved ) -> Database {
		Database::open_host( &self.data() , &HostKeys::new( saved.secret.clone() ) ).unwrap()
	}

	fn instance( &self , saved: &Saved , id: Uuid ) -> Database {
		let keys = HostKeys::new( saved.secret.clone() ).instance( id );
		Database::open_instance( &self.data() , id , &keys ).unwrap()
	}

	fn check( &self , saved: &Saved ) -> Checked {
		try_data( &self.data() , saved.secret.clone() ).unwrap()
	}

	fn is_empty( &self ) -> bool {
		!self.data().join( "host.db" ).exists() && !self.config().exists()
	}
}

/// The name of a bucket, with its places and records.
type Bucketful = ( &'static str , Vec<( Vec<u8> , Value )> );

/// Everything in the database of an instance.
fn all_of( database: &Database ) -> Vec<Bucketful> {
	let own = INSTANCE_BUCKETS.iter().filter( |bucket| **bucket != DOC_BODY );
	database
		.view( |tx| {
			let mut all = Vec::new();
			for bucket in own {
				if let Ok( found ) = tx.all::<Value>( *bucket ) {
					all.push( ( bucket.name() , found ) );
				}
			}
			Ok( all )
		})
		.unwrap()
}

fn work( host: &Host ) -> String {
	let file = attach( host , "a" , &b"readable".repeat( 1000 ) );
	for words in [ "one" , "two" , "three" ] {
		let input = json!( { "collection": "cards" , "id": "a" , "fields": { "words": words } } );
		ask( host , "docs.set" , &input );
	}
	// Whatever is done to a doc within a few minutes is one copy, but not that.
	let other = json!( { "collection": "cards" , "id": "removed" , "data": { "words": "gone" } } );
	ask( host , "docs.create" , &other );
	ask( host , "docs.delete" , &json!( { "collection": "cards" , "id": "removed" } ) );
	file
}

#[ test ]
fn everything_comes_back() {
	let ( host , saved ) = started();
	let file = work( &host );
	let mut place = Place::default();
	place.run( &host.backups ).unwrap();
	let ground = Ground::new( &place );
	let names = needed( &ground.from() , std::slice::from_ref( &saved ) , None ).unwrap();
	assert!( names.contains( &file_name( host.instance , file.parse().unwrap() ) ) );
	let restored = ground.restore( &saved );
	assert_eq!(
		( restored.files , restored.applied.gone , restored.missing.len() ) ,
		( names.len() , 0 , 0 )
	);

	let before = all_of( &host.people.instance( host.instance ).unwrap().database );
	let after = all_of( &ground.instance( &saved , host.instance ) );
	assert!( before.iter().any( |( name , all )| *name == COPIES.name() && !all.is_empty() ) );
	for ( before , after ) in before.iter().zip( &after ) {
		assert_eq!( before , after );
	}
	let own = |data: &Path| fs::read( instance_dir( data , host.instance ).join( "files" ).join( &file ) );
	assert_eq!( own( &host.settings.data_dir ).unwrap() , own( &ground.data() ).unwrap() );
	assert_eq!( fs::read( ground.config() ).unwrap() , fs::read( &host.settings.file ).unwrap() );
	let secret = fs::read_to_string( ground.config().with_file_name( "secret.key" ) ).unwrap();
	assert_eq!( secret.trim() , saved.secret.to_hex() );
	assert!( !ground.data().join( "restoring" ).exists() );
	assert!( ground.host( &saved ).view( |tx| tx.all::<Value>( SESSIONS ) ).unwrap().is_empty() );

	let found = ground.check( &saved );
	assert_eq!( ( found.wrong.clone() , found.docs , found.files ) , ( Vec::new() , 2 , 1 ) );
	assert!( found.copies > 0 && found.notes > 0 && found.versions > 0 );

	// Nothing takes the place of a host that is there.
	let problem = ground.try_restore( &[ saved ] , false ).unwrap_err();
	assert!( problem.contains( "already" ) , "{problem}" );
}

#[ test ]
fn a_part_becomes_an_export() {
	let ( host , saved ) = started();
	let mut place = Place::default();
	let file = work( &host );
	let b = json!( { "collection": "cards" , "id": "b" , "data": { "words": "gone soon" } } );
	ask( &host , "docs.create" , &b );
	place.run( &host.backups ).unwrap();
	ask( &host , "docs.delete" , &json!( { "collection": "cards" , "id": "b" } ) );
	ask( &host , "docs.purge" , &json!( { "collection": "cards" , "id": "b" } ) );
	place.run( &host.backups ).unwrap();
	let ground = Ground::new( &place );
	let ( from , to ) = ( ground.from() , ground.folder.path().join( "part" ) );
	let phrase = "correct horse battery staple";
	let folder = ground.folder.path().join( "opened" );
	let take = |what: &str , phrase: &str| {
		let part = Part {
			from: &from ,
			keys: std::slice::from_ref( &saved ) ,
			day: None ,
			without_missing: false ,
			wanted: &Wanted::read( what.split( ' ' ) ).unwrap() ,
			phrase ,
			to: &to ,
		};
		let made = take_part( &part , &folder , &mut Vec::new() );
		assert!( !folder.exists() );
		assert_eq!( made.is_ok() , to.exists() );
		made
	};
	assert!( take( "doc:cards/b" , "short" ).is_err() );
	assert!( take( "doc:cards/none" , phrase ).is_err() );
	take( "doc:cards/a doc:cards/b" , phrase ).unwrap();
	let stage = ground.folder.path().join( "stage" );
	let stage = unpack( File::open( &to ).unwrap() , phrase , &stage , 1_000_000_000 ).unwrap();
	assert!( stage.file( file.parse().unwrap() ).exists() );
	let docs = stage.instance.database.view( |tx| tx.all::<Value>( DOC_META ) ).unwrap();
	assert_eq!( docs.len() , 2 );
}

#[ test ]
fn the_new_host_goes_on_with_the_same_backups() {
	let ( host , saved ) = started();
	work( &host );
	let mut place = Place::default();
	place.run( &host.backups ).unwrap();
	let ground = Ground::new( &place );
	ground.restore( &saved );
	let mut settings = host.settings.clone();
	( settings.data_dir , settings.file ) = ( ground.data() , ground.config() );
	let nights = place.nights();
	let ( key , folder ) = ( host.key.clone() , Arc::new( TempDir::new().unwrap() ) );
	drop( host );
	let repo = Path::new( env!( "CARGO_MANIFEST_DIR" ) ).join( "tests/browser/repo" );
	let next = Host::start_in( folder , settings , key , Setup::New , &repo );
	place.sent.clear();
	place.run( &next.backups ).unwrap();
	later( &next , 24 );
	place.run( &next.backups ).unwrap();
	// What is there already is not sent again, and none of it was deleted.
	assert!( !place.sent.iter().any( |name| name.starts_with( "files/" ) ) , "{:?}" , place.sent );
	assert!( nights.iter().all( |night| place.nights().contains( night ) ) );
	assert_eq!( place.nights().len() , nights.len() + 1 );
	for night in place.nights() {
		place.open( &night , &saved.opener() );
	}
}

#[ test ]
fn what_was_deleted_since_then_stays_gone() {
	let ( host , saved ) = started();
	let mut place = Place::default();
	let file = work( &host );
	let doc =
		ask( &host , "docs.create" , &json!( { "collection": "cards" , "id": "b" , "data": {} } ) );
	let doc: Uuid = doc[ "uuid" ].as_str().unwrap().parse().unwrap();
	place.run( &host.backups ).unwrap();
	ask( &host , "files.delete" , &json!( { "file": file } ) );
	ask( &host , "files.purge" , &json!( { "file": file } ) );
	ask( &host , "docs.delete" , &json!( { "collection": "cards" , "id": "b" } ) );
	ask( &host , "docs.purge" , &json!( { "collection": "cards" , "id": "b" } ) );
	place.run( &host.backups ).unwrap();
	let ground = Ground::new( &place );
	assert_eq!( ground.restore( &saved ).applied.gone , 2 );
	let database = ground.instance( &saved , host.instance );
	database
		.view( |tx| {
			assert!( tx.all::<Value>( FILES )?.is_empty() );
			let left = tx.all::<Value>( DOC_META )?;
			let bodies = tx.places( DOC_BODY , &[] , None , 100 )?;
			assert!( !bodies.iter().any( |place| place.ends_with( doc.as_bytes() ) ) , "{left:?}" );
			assert_eq!( tx.all::<Value>( GONE_EARLY )?.len() , 2 );
			Ok( () )
		})
		.unwrap();
	drop( database );
	let left = fs::read_dir( instance_dir( &ground.data() , host.instance ).join( "files" ) );
	assert_eq!( left.map_or( 0 , Iterator::count ) , 0 );
	assert_eq!( ground.check( &saved ).wrong , [ ""; 0 ] );

	// Without what says so, it does not go on by itself.
	let mut other = Ground::new( &place );
	let access = other.from().join( "access" );
	let mut names: Vec<_> =
		fs::read_dir( &access ).unwrap().map( |one| one.unwrap().path() ).collect();
	names.sort();
	let last = names.last().unwrap();
	let mut bytes = fs::read( last ).unwrap();
	let half = bytes.len() / 2;
	bytes[ half ] ^= 1;
	fs::write( last , bytes ).unwrap();
	let problem = other.try_restore( std::slice::from_ref( &saved ) , false ).unwrap_err();
	assert!( problem.contains( last.file_name().unwrap().to_str().unwrap() ) , "{problem}" );
	assert!( other.is_empty() );
	// One in between that is missing is noticed by its number.
	other = Ground::new( &place );
	let next = names.len() as u64 + 2;
	fs::rename( last , last.with_file_name( format!( "{next:012}" ) ) ).ok();
	let own = other.from().join( "access" ).join( last.file_name().unwrap() );
	fs::rename( &own , own.with_file_name( format!( "{next:012}" ) ) ).unwrap();
	let problem = other.try_restore( &[ saved ] , false ).unwrap_err();
	assert!( problem.contains( "they are missing" ) , "{problem}" );
}

/// A collection was deleted for good too early, and came back with an import.
#[ test ]
fn what_came_back_since_then_is_there() {
	let ( host , saved ) = with_app_and_keys();
	let mut place = Place::default();
	place.run( &host.backups ).unwrap();
	let file = sealed( &host , &an_app() );
	let own = host.people.instance( host.instance ).unwrap();
	let cards = own.collections.find( "cards" ).unwrap().id;
	let gone = || {
		let docs = &host.engine.host().docs;
		let now = Timestamp::now();
		docs.remove_collection( &own , &own.collections.by_id( cards ).unwrap() , now ).unwrap();
		docs.purge_collection( &own , cards , now + SignedDuration::from_hours( 700 ) , None ).unwrap();
	};
	let back = || {
		let id = bring( &host , &file );
		assert_eq!( take( &host , id , ForApp::Skip )[ "problem" ] , Value::Null );
	};
	let there = |database: &Database| {
		let docs = |tx: &Tx| tx.places( DOC_META , cards.as_bytes() , None , 100 );
		let files = |tx: &Tx| tx.all::<Value>( FILES );
		database.view( |tx| Ok( ( docs( tx )?.len() , files( tx )?.len() ) ) ).unwrap()
	};
	let whole = there( &own.database );
	assert!( whole.0 > 1 && whole.1 > 0 , "{whole:?}" );
	let restored = |place: &Place| {
		assert_eq!( place.nights().len() , 1 , "it is the one from before" );
		let ground = Ground::new( place );
		let count = ground.restore( &saved ).applied.gone;
		assert_eq!( ground.check( &saved ).wrong , [ ""; 0 ] );
		( count > 0 , there( &ground.instance( &saved , host.instance ) ) )
	};
	for _ in 0..2 {
		gone();
		place.run( &host.backups ).unwrap();
		assert_eq!( restored( &place ) , ( true , ( 0 , 0 ) ) );
		back();
		assert_eq!( there( &own.database ) , whole );
		place.run( &host.backups ).unwrap();
		assert_eq!( restored( &place ) , ( false , whole ) );
	}
	// The same with the copy on this machine, and with nothing sent in between.
	gone();
	back();
	host.backups.local( Duration::from_secs( 30 ) ).unwrap();
	let ( folder , data ) = ( Arc::clone( &host.folder ) , host.settings.data_dir.clone() );
	let ( key , id , people ) = ( host.key.clone() , host.instance , Arc::downgrade( &host.people ) );
	drop( own );
	let mut host = host;
	host.stop();
	drop( host );
	while people.strong_count() > 0 || is_in_use( &data ) {
		std::thread::sleep( Duration::from_millis( 20 ) );
	}
	crate::restore::local( &data , key.clone() ).unwrap();
	let keys = HostKeys::new( key ).instance( id );
	assert_eq!( there( &Database::open_instance( &data , id , &keys ).unwrap() ) , whole );
	drop( folder );
}

/// Instances that were deleted for good or put away since the backup, with an app that only one of
/// them has and one that others have too.
#[ test ]
fn an_instance_that_went_stays_away() {
	let ( host , saved ) = with_app_and_keys();
	let people = Arc::clone( &host.people );
	let [ gone , away , back ] = [ 7 , 8 , 9 ].map( |at| {
		let one = people.add_test_instance();
		people.add_test_member( Uuid( [ at; 16 ] ) , one.id );
		one
	});
	let shared = host.apps.contents( "test" , None ).unwrap().unwrap().id;
	host.apps.change_instances( shared , &gone , true ).unwrap().unwrap();
	let text = include_str!( "../../../tests/browser/app.yaml" ).replace( "slug: test" , "slug: lone" );
	let text = format!( "{text}instances: [{}]\n" , gone.short_name() );
	host.apps.add( &text ).unwrap().unwrap();
	let lone = host.apps.contents( "lone" , None ).unwrap().unwrap().id;
	let text =
		include_str!( "../../../tests/browser/app.yaml" ).replace( "slug: test" , "slug: broken" );
	let own = people.instance( host.instance ).unwrap().short_name();
	let text = format!( "{text}instances: [{own}]\n" );
	host.apps.add( &text ).unwrap().unwrap();
	let broken = host.apps.contents( "broken" , None ).unwrap().unwrap().id;
	let file = host.settings.data_dir.join( format!( "apps/{broken}/config.yaml" ) );
	fs::write( file , b"\xff\xfe" ).unwrap();
	let now = Timestamp::now();
	people.put_away( &back , now ).unwrap();
	let mut place = Place::default();
	place.run( &host.backups ).unwrap();
	host.backups.local( Duration::from_secs( 30 ) ).unwrap();

	people.put_away( &away , now ).unwrap();
	people.bring_back( &back ).unwrap();
	people.put_away( &gone , now ).unwrap();
	let keeping = Keeping::new( Arc::clone( &host.engine ) , Duration::from_hours( 24 * 30 ) ).unwrap();
	keeping.purge( gone.id ).unwrap();
	// The copy goes once a newer list is at the place of the backups.
	let nightly = host.settings.data_dir.join( "backups/nightly" );
	let aside = host.settings.data_dir.with_extension( "aside" );
	fs::rename( &nightly , &aside ).unwrap();
	place.run( &host.backups ).unwrap();
	let ids = [ gone.id , away.id , back.id ];
	let ( first , home ) = ( host.instance , people.instance( host.instance ).unwrap().short_name() );
	let check = |data: &Path , keys: &HostKeys| {
		let database = Database::open_host( data , keys ).unwrap();
		let there = database.view( crate::people::instances_there ).unwrap();
		assert_eq!( ids.map( |id| there.get( &id ).copied() ) , [ None , Some( Some( now ) ) , Some( None ) ] );
		assert!( there.contains_key( &first ) );
		assert!( !instance_dir( data , ids[ 0 ] ).exists() );
		assert!( database.view( |tx| tx.get::<Value>( ACCOUNTS , &[ 7; 16 ] ) ).unwrap().is_none() );
		let apps = database.view( |tx| tx.places( APPS , &[] , None , 9 ) ).unwrap();
		let mut kept = [ shared , broken ].map( |id| id.as_bytes().to_vec() );
		kept.sort_unstable();
		assert_eq!( apps , kept );
		assert!( database.view( |tx| tx.get::<Value>( REMOVED , lone.as_bytes() ) ).unwrap().is_some() );
		let file = data.join( "apps" ).join( shared.to_string() ).join( "config.yaml" );
		let text = fs::read_to_string( file ).unwrap();
		assert!( text.contains( &format!( "instances: [{home}]" ) ) , "{text}" );
	};
	let ground = Ground::new( &place );
	assert_eq!( ground.restore( &saved ).applied.gone , 1 );
	assert_eq!( ground.check( &saved ).wrong , [ ""; 0 ] );
	check( &ground.data() , &HostKeys::new( saved.secret.clone() ) );

	// The same with the copy on this machine.
	let ( folder , data ) = ( Arc::clone( &host.folder ) , host.settings.data_dir.clone() );
	let ( key , left ) = ( host.key.clone() , Arc::downgrade( &people ) );
	drop( ( gone , away , back , keeping , people ) );
	let mut host = host;
	host.stop();
	drop( host );
	while left.strong_count() > 0 || is_in_use( &data ) {
		std::thread::sleep( Duration::from_millis( 20 ) );
	}
	fs::create_dir_all( nightly.parent().unwrap() ).unwrap();
	fs::rename( &aside , &nightly ).unwrap();
	crate::restore::local( &data , key.clone() ).unwrap();
	check( &data , &HostKeys::new( key ) );
	drop( folder );
}

/// Whoever was taken off a list since the backup is not on it again, and one who came to the host
/// only since then is not here at all.
#[ test ]
fn nobody_gets_back_on_a_list() {
	let ( host , saved ) = started();
	let [ one , two , three ] = [ 1 , 2 , 3 ].map( |at| Uuid( [ at; 16 ] ) );
	host.people.add_test_member( two , host.instance );
	let first = put_list( &host , ( 1 , None ) , &[ one , two ] , false );
	put_under( &host );
	let mut place = Place::default();
	place.run( &host.backups ).unwrap();
	let ground = Ground::new( &place );
	ground.restore( &saved );
	assert_eq!( on_list( &ground.instance( &saved , host.instance ) ) , [ one , two ] );
	let found = ground.check( &saved );
	assert_eq!( ( found.wrong.len() , found.lists ) , ( 0 , 1 ) );

	host.people.add_test_member( three , host.instance );
	put_list( &host , ( 2 , Some( &first ) ) , &[ one , three ] , false );
	place.run( &host.backups ).unwrap();
	let ground = Ground::new( &place );
	ground.restore( &saved );
	let database = ground.instance( &saved , host.instance );
	assert_eq!( on_list( &database ) , [ one ] );
	database
		.view( |tx| {
			let keys = tx.places( LIST_KEYS , &[] , None , 10 )?;
			assert_eq!( keys , [ [ L.0 , one.0 ].concat() ] );
			let head: Value = tx.get( LIST_HEADS , &L.0 )?.unwrap();
			// Its next secret is for those who are here.
			assert_eq!( ( &head[ "number" ] , head[ "due" ].is_null() ) , ( &json!( 2 ) , false ) );
			Ok( () )
		})
		.unwrap();
	drop( database );
	assert_eq!( ground.check( &saved ).wrong , [ ""; 0 ] );

	// A version that does not follow from the one before is found.
	ground
		.instance( &saved , host.instance )
		.update( |tx| {
			let place = [ &L.0[ .. ] , &2_u64.to_be_bytes() ].concat();
			let mut version: Value = tx.get( LISTS , &place )?.unwrap();
			version[ "by" ] = two.to_string().into();
			tx.put( LISTS , &place , &version )
		})
		.unwrap();
	let wrong = ground.check( &saved ).wrong;
	assert!( wrong.len() == 1 && wrong[ 0 ].contains( "version 2" ) , "{wrong:?}" );
}

#[ test ]
fn each_thing_that_is_wrong_is_named() {
	let ( host , saved ) = started();
	let file = work( &host );
	let mut place = Place::default();
	place.run( &host.backups ).unwrap();
	let keys = std::slice::from_ref( &saved );
	let night = place.nights().pop().unwrap();
	let attached = file_name( host.instance , file.parse().unwrap() );
	let version = place.files.keys().find( |name| name.starts_with( "versions/" ) ).unwrap().clone();
	for name in [ &night , &attached , &version ] {
		for how in [ "changed" , "cut off" , "missing" ] {
			let ground = Ground::new( &place );
			let path = ground.from().join( name );
			let mut bytes = place.files[ name ].clone();
			let half = bytes.len() / 2;
			match how {
				"changed" => bytes[ half ] ^= 1 ,
				_ => bytes.truncate( half ) ,
			}
			fs::write( &path , bytes ).unwrap();
			if how == "missing" {
				fs::remove_file( &path ).unwrap();
			}
			let problem = ground.try_restore( keys , false ).unwrap_err();
			let is_named =
				problem.contains( name.as_str() ) || ( how == "missing" && *name == night );
			assert!( is_named && ground.is_empty() , "{name} {how}: {problem}" );
			if *name == night {
				assert!( ground.try_restore( keys , true ).is_err() );
				continue;
			}
			// The rest comes back if that is wanted, and knows nothing of what is lost. It starts
			// again where the first try has stopped.
			let restored = ground.try_restore( keys , true ).unwrap();
			assert_eq!( restored.missing.len() , 1 , "{:?}" , restored.missing );
			let found = ground.check( &saved );
			assert_eq!( ( found.wrong , found.files ) , ( Vec::new() , u64::from( *name != attached ) ) );
		}
	}
	let other = Saved::new( Key::random() );
	let ground = Ground::new( &place );
	let problem = ground.try_restore( &[ other ] , true ).unwrap_err();
	assert!( problem.contains( "do not open" ) , "{problem}" );
}

#[ test ]
fn a_restore_that_broke_off_starts_over() {
	let ( host , saved ) = started();
	work( &host );
	let mut place = Place::default();
	place.run( &host.backups ).unwrap();
	let ground = Ground::new( &place );
	// It ended while it moved everything into place.
	fs::create_dir_all( ground.data().join( "restoring" ) ).unwrap();
	fs::write( ground.data().join( "restoring/moving" ) , "" ).unwrap();
	fs::create_dir_all( ground.data().join( "instances/half" ) ).unwrap();
	ground.restore( &saved );
	assert!( !ground.data().join( "instances/half" ).exists() );
	assert_eq!( ground.check( &saved ).wrong , [ ""; 0 ] );
	// Without that mark, it is somebody's data.
	let other = Ground::new( &place );
	fs::create_dir_all( other.data().join( "instances/mine" ) ).unwrap();
	let problem = other.try_restore( &[ saved ] , false ).unwrap_err();
	assert!( problem.contains( "not empty" ) && other.data().join( "instances/mine" ).exists() );
}

#[ test ]
fn what_is_damaged_is_found() {
	let ( host , saved ) = started();
	let file = work( &host );
	let mut place = Place::default();
	place.run( &host.backups ).unwrap();
	let ground = Ground::new( &place );
	ground.restore( &saved );
	let path = instance_dir( &ground.data() , host.instance ).join( "files" ).join( &file );
	let mut bytes = fs::read( &path ).unwrap();
	bytes[ 100 ] ^= 1;
	fs::write( &path , bytes ).unwrap();
	let database = ground.instance( &saved , host.instance );
	let place = database.view( |tx| tx.places( DOC_META , &[] , None , 1 ) ).unwrap().remove( 0 );
	database.update( |tx| tx.put_raw( DOC_META , &place , &[ 1; 64 ] ) ).unwrap();
	drop( database );
	let wrong = ground.check( &saved ).wrong.join( "\n" );
	assert!( wrong.contains( &format!( "the file {file} was changed" ) ) , "{wrong}" );
	assert!( wrong.contains( DOC_META.name() ) , "{wrong}" );
}

#[ test ]
fn repos_and_jobs_come_back() {
	let repo = Repo::new();
	repo.lambda( "a" , "one" );
	repo.commit();
	let all = Releasing::new( &repo );
	let host = &all.host;
	super::manage::finish_in( host );
	all.turn();
	let saved = save_keys( host );
	let mut place = Place::default();
	place.run( &host.backups ).unwrap();
	let ground = Ground::new( &place );
	ground.restore( &saved );
	let repos = fs::read_dir( ground.data().join( "repos" ) ).unwrap().count();
	assert_eq!( repos , 1 );
	let found = ground.check( &saved );
	assert_eq!( found.wrong , [ ""; 0 ] );
	assert!( found.versions > 0 );
	let ended = |database: &Database| {
		let jobs = database.view( |tx| tx.all::<Value>( JOBS ) ).unwrap();
		jobs.iter().all( |( _ , job )| !matches!( job[ "state" ].as_str() , Some( "waiting" | "running" ) ) )
	};
	for instance in host.people.instances() {
		assert!( ended( &ground.instance( &saved , instance.id ) ) );
	}
	let kept = ground.host( &saved );
	assert_eq!(
		kept.view( |tx| Ok( ( tx.all::<Value>( OWNER_LISTS )? , tx.all::<Value>( ACCOUNT_KEYS )? ) ) )
			.unwrap() ,
		host.people
			.database()
			.view( |tx| Ok( ( tx.all::<Value>( OWNER_LISTS )? , tx.all::<Value>( ACCOUNT_KEYS )? ) ) )
			.unwrap()
	);
	assert!( kept.view( |tx| tx.get::<Value>( BACKUPS , &[ 3 ] ) ).unwrap().is_some() );
}

#[ test ]
fn only_the_restore_test_reports() {
	let host = Host::start_with( Setup::Pretended , |settings| {
		settings.backups.to = "drive".to_owned();
		settings.restore_test.machine = "other".to_owned();
	});
	host.people.add_test_member( Uuid( [ 1; 16 ] ) , host.instance );
	let saved = save_keys( &host );
	assert_eq!( host.backups.test_needs().unwrap() , TestNeeds::Nothing );
	Place::default().run( &host.backups ).unwrap();
	let send = |report: &Report , key: &Key| {
		let text = report.sign( &SignKey::saved( key ) ).unwrap();
		send_to( host.port , "POST" , "/_host/tested" , &NAME , text.as_bytes() ).status
	};
	let good = Report::new( None , 60 , None );
	assert_eq!( send( &good , &Key::random() ) , 403 );
	assert_eq!( send( &good , &saved.backup ) , 403 );
	assert_eq!( send( &good , &saved.report ) , 200 );
	// The same one again says nothing new.
	assert_eq!( send( &good , &saved.report ) , 403 );
	assert_eq!( send_to( host.port , "GET" , "/_host/tested" , &NAME , b"" ).status , 405 );
	assert_eq!( host.backups.test_needs().unwrap() , TestNeeds::Nothing );
	std::thread::sleep( Duration::from_millis( 5 ) );
	assert_eq!( send( &Report::new( None , 5 * 60 * 60 , None ) , &saved.report ) , 200 );
	assert_eq!( host.backups.test_needs().unwrap() , TestNeeds::Slow );
	std::thread::sleep( Duration::from_millis( 5 ) );
	assert_eq!( send( &Report::new( None , 60 , Some( "damaged".to_owned() ) ) , &saved.report ) , 200 );
	assert_eq!( host.backups.test_needs().unwrap() , TestNeeds::Failed( "damaged".to_owned() ) );
	later( &host , 11 * 24 );
	assert_eq!( host.backups.test_needs().unwrap() , TestNeeds::Late );
	let mut early = Report::new( None , 60 , None );
	early.at += Duration::from_secs( 60 * 60 * 24 * 30 );
	assert_eq!( send( &early , &saved.report ) , 403 );
}

#[ test ]
fn several_saved_keys_are_read_from_one_text() {
	let ( one , two ) = ( Saved::new( Key::random() ) , Saved::new( Key::random() ) );
	let text = |saved: &Saved| saved.to_text( "https://lambda.example" , "2027-01-01" ).to_string();
	let both = format!( "{}\n\n{}" , text( &one ) , text( &two ) );
	let read = read_keys( &both ).unwrap();
	assert_eq!( read.iter().map( Saved::code ).collect::<Vec<_>>() , [ one.code() , two.code() ] );
	assert!( read_keys( "" ).is_err() );
	assert!( read_keys( &both.replacen( "backup: " , "backup: 0" , 1 ) ).is_err() );
}

#[ test ]
fn messages_that_waited_do_not_go_out_again() {
	let ( host , saved ) = started();
	let instance = host.people.instance( host.instance ).unwrap();
	let now = jiff::Timestamp::now();
	instance.database.update( |tx| crate::hooks::leave( tx , "there" , "{\"paid\":1}" , now ) ).unwrap();
	let mut place = Place::default();
	place.run( &host.backups ).unwrap();
	let ground = Ground::new( &place );
	ground.restore( &saved );
	let after = ground.instance( &saved , host.instance );
	assert!( after.view( |tx| tx.all::<Value>( crate::store::CALLBACKS ) ).unwrap().is_empty() );
}
