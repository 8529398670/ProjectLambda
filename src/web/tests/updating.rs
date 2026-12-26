//! What a host does while another version takes its place.

use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::thread;
use std::time::{ Duration , Instant };

use serde_json::json;
use tempfile::TempDir;

use super::backups::{ Place , ask , attach , later , started };
use super::client::{ call , get };
use super::reseal::{ end , once_free };
use super::{ Host , Setup };
use crate::backup::Next;
use crate::control::Step;
use crate::encryption::{ HostKeys , Uuid };
use crate::restore::{ local , try_data };
use crate::store::{ DOC_META , Database , HOST_FILE , MAKING , MOVING , PEOPLE , SESSIONS };
use crate::update::went_back;

const SLOW: &str = r#"{"verb":"test.slow","input":{}}"#;

/// A repo with one lambda, whose `main` is this.
fn repo( main: &str ) -> TempDir {
	let folder = TempDir::new().unwrap();
	let place = folder.path().join( "lambdas/one" );
	fs::create_dir_all( &place ).unwrap();
	fs::write( place.join( "config.yaml" ) , "timeout: 5s\nhealth: {}\n" ).unwrap();
	fs::write( place.join( "main" ) , main ).unwrap();
	fs::set_permissions( place.join( "main" ) , fs::Permissions::from_mode( 0o755 ) ).unwrap();
	folder
}

#[ test ]
fn nobody_gets_in_while_it_is_closed() {
	let host = Host::start( Setup::Pretended );
	host.update.run( Step::StopSoon ).unwrap();
	assert_eq!( get( &host , "/" , &[] ).status , 200 );
	thread::scope( |scope| {
		// It began before, so it gets its answer, and the host waits for that.
		let slow = scope.spawn( || {
			let headers =
				[ ( "Authorization" , "Bearer page-key" ) , ( "Content-Type" , "application/json" ) ];
			super::client::send( &host , "POST" , "/_host/api" , &headers , SLOW.as_bytes() )
		} );
		thread::sleep( Duration::from_millis( 100 ) );
		let started = Instant::now();
		host.update.run( Step::Close ).unwrap();
		assert!( started.elapsed() < Duration::from_secs( 5 ) );
		assert_ne!( slow.join().unwrap().status , 503 );
	} );

	let page = get( &host , "/anything" , &[] );
	assert_eq!( ( page.status , page.header( "refresh" ) ) , ( 503 , "3" ) );
	assert!( page.text().contains( "<!doctype html>" ) );
	assert_eq!( get( &host , "/_host/lib/host.css" , &[] ).status , 503 );
	assert_eq!( get( &host , "/_host/health" , &[] ).status , 200 );
	let refused = call( &host , &[] , SLOW );
	assert_eq!( ( refused.status , refused.header( "retry-after" ) ) , ( 503 , "2" ) );
	assert_eq!( refused.code() , "updating" );
	// It is on its way out, and does not come back.
	assert!( host.update.run( Step::Open ).is_err() );
}

#[ test ]
fn a_version_shows_that_it_works() {
	let good = repo( "#!/bin/sh\ncat >/dev/null\necho '{\"result\":{}}'\n" );
	let host = Host::start_from( Setup::New , good.path() , |_| {} );
	assert!( host.update.run( Step::TryLive ).is_err() , "it is open" );
	host.door.close();
	let ( instance , _ ) = host.people.test_user().unwrap();
	for _ in 0..2 {
		let said = host.update.run( Step::TryLive ).unwrap();
		assert_eq!( said , "Tried a doc, a file and test/lambdas/one" );
		let docs = instance.database.view( |tx| tx.all::<serde_json::Value>( DOC_META ) ).unwrap();
		assert!( docs.is_empty() && !instance.database.is_remembered().unwrap() );
	}
	let failed = || host.people.database().view( went_back ).unwrap();
	host.update.run( Step::WentBack( format!( "{}the end\n" , "a".repeat( 5000 ) ) ) ).unwrap();
	let reason = failed().unwrap().reason;
	assert!( reason.len() == 2000 && reason.ends_with( "the end" ) );
	host.update.run( Step::Open ).unwrap();
	assert_eq!( ( failed() , get( &host , "/" , &[] ).status ) , ( None , 200 ) );

	let bad = repo( "#!/bin/sh\necho broken >&2\nexit 3\n" );
	let host = Host::start_from( Setup::New , bad.path() , |_| {} );
	host.door.close();
	let problem = host.update.run( Step::TryLive ).unwrap_err().to_string();
	assert!( problem.starts_with( "test/lambdas/one: its check failed" ) , "{problem}" );
	assert!( host.door.is_closed() );
}

#[ test ]
fn a_backup_on_this_disk() {
	// Nobody has to save keys for it.
	let nobody = Host::start( Setup::Pretended );
	assert!( nobody.backups.local( Duration::ZERO ).unwrap() > 1000 );

	let ( host , _ ) = started();
	let folder = host.settings.data_dir.join( "backups/nightly" );
	let there = || {
		let all = fs::read_dir( &folder ).into_iter().flatten();
		all.map( |one| one.unwrap().file_name().into_string().unwrap() ).collect::<Vec<_>>()
	};
	assert!( host.backups.local( Duration::ZERO ).unwrap() > 1000 );
	let first = there();
	later( &host , 1 );
	ask( &host , "docs.create" , &json!( { "collection": "cards" , "id": "b" , "data": {} } ) );
	host.backups.local( Duration::ZERO ).unwrap();
	assert_eq!( there().len() , 1 );
	assert_ne!( there() , first );
	let sealed = fs::read( folder.join( &there()[ 0 ] ) ).unwrap();
	let mut place = Place::default();
	place.files.insert( "nightly/a".to_owned() , sealed );
	let opened = place.open( "nightly/a" , &HostKeys::new( host.key.clone() ).local_copies() );
	assert_eq!( opened.of( host.instance ).iter().filter( |( name , _ )| name == "doc_meta" ).count() , 2 );

	// It stays until a later one is at the other place.
	assert_ne!( host.backups.next().unwrap() , Next::Nothing );
	assert_eq!( there().len() , 1 );
	later( &host , 24 );
	let mut place = Place::default();
	place.run( &host.backups ).unwrap();
	host.backups.next().unwrap();
	assert!( !folder.exists() );

	// While a new version is checked, there is no good moment.
	let ( instance , _ ): ( _ , Uuid ) = host.people.test_user().unwrap();
	instance.database.remember().unwrap();
	assert!( host.backups.local( Duration::from_millis( 10 ) ).is_err() );
}

#[ test ]
fn an_update_that_damages_something_is_undone() {
	let ( mut host , _ ) = started();
	attach( &host , "a" , &b"readable".repeat( 1000 ) );
	let words = |words: &str| json!( { "collection": "cards" , "id": "a" , "fields": { "words": words } } );
	ask( &host , "docs.set" , &words( "before" ) );
	let sessions =
		|database: &Database| database.view( |tx| tx.places( SESSIONS , &[] , None , 99 ) ).unwrap();
	let ( stays , ends ) = ( [ 7; 16 ] , [ 8; 16 ] );
	let session = json!( {} );
	host.people
		.database()
		.update( |tx| {
			tx.put( SESSIONS , &stays , &session )?;
			tx.put( SESSIONS , &ends , &session )
		} )
		.unwrap();
	host.backups.local( Duration::ZERO ).unwrap();

	// What happens afterwards is taken back, but nobody who was signed out comes in again.
	ask( &host , "docs.set" , &words( "after" ) );
	let gone = attach( &host , "b" , b"later" );
	host.people.database().update( |tx| tx.delete( SESSIONS , &ends ) ).unwrap();
	let ( settings , key , instance ) = ( host.settings.clone() , host.key.clone() , host.instance );
	let _folder = host.folder.clone();
	assert!(
		local( &settings.data_dir , key.clone() ).unwrap_err().to_string().contains( "is running" )
	);
	host.stop();
	end( host );
	let keys = HostKeys::new( key.clone() );
	let own = || {
		once_free( || {
			Database::open_instance( &settings.data_dir , instance , &keys.instance( instance ) )
		} )
		.unwrap()
	};
	own().update( |tx| {
		for place in tx.places( DOC_META , &[] , None , 99 )? {
			tx.put_raw( DOC_META , &place , b"damaged" )?;
		}
		Ok( () )
	} )
	.unwrap();
	assert!( !once_free( || try_data( &settings.data_dir , key.clone() ) ).unwrap().wrong.is_empty() );

	let done = once_free( || local( &settings.data_dir , key.clone() ) ).unwrap();
	assert!( done.at.is_some() && done.stays_signed_in );
	let found = once_free( || try_data( &settings.data_dir , key.clone() ) ).unwrap();
	assert_eq!( ( found.wrong , found.docs ) , ( Vec::<String>::new() , 1 ) );
	assert!( !settings.data_dir.join( MAKING ).exists() );
	let folder = settings.data_dir.join( "backups/replaced" );
	assert!( folder.join( HOST_FILE ).exists() );
	let files = own().view( crate::attached::all_of ).unwrap();
	assert!( files.len() == 1 && files.iter().all( |( id , .. )| id.to_string() != gone ) );
	{
		let open = || Database::open_host( &settings.data_dir , &keys );
		let database = once_free( open ).unwrap();
		assert!( sessions( &database ).contains( &stays.to_vec() ) );
		assert!( !sessions( &database ).contains( &ends.to_vec() ) );
	}

	// It ended while things were moved, so no host starts before it goes on.
	let making = settings.data_dir.join( MAKING );
	fs::create_dir( &making ).unwrap();
	fs::rename( settings.data_dir.join( HOST_FILE ) , making.join( HOST_FILE ) ).unwrap();
	fs::write( making.join( MOVING ) , b"" ).unwrap();
	let open = || Database::open_host( &settings.data_dir , &keys );
	assert!( format!( "{:#}" , open().unwrap_err() ).contains( "docker/restore.sh" ) );
	assert_eq!( once_free( || local( &settings.data_dir , key.clone() ) ).unwrap().at , None );
	let people = once_free( open ).unwrap().view( |tx| tx.places( PEOPLE , &[] , None , 99 ) ).unwrap();
	assert!( !people.is_empty() );

	// What is there says nothing any more, so everyone signs in again.
	fs::write( settings.data_dir.join( HOST_FILE ) , b"damaged" ).unwrap();
	assert!( !once_free( || local( &settings.data_dir , key.clone() ) ).unwrap().stays_signed_in );
	assert!( sessions( &once_free( open ).unwrap() ).is_empty() );
	assert_eq!(
		once_free( || try_data( &settings.data_dir , key.clone() ) ).unwrap().wrong ,
		Vec::<String>::new()
	);
}
