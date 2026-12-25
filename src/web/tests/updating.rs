//! What a host does while another version takes its place.

use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::thread;
use std::time::{ Duration , Instant };

use serde_json::json;
use tempfile::TempDir;

use super::backups::{ Place , ask , later , started };
use super::client::{ call , get };
use super::{ Host , Setup };
use crate::backup::Next;
use crate::control::Step;
use crate::encryption::Uuid;
use crate::store::DOC_META;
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
	let nobody = Host::start( Setup::Pretended );
	assert_eq!( nobody.backups.local( Duration::ZERO ).unwrap() , None );

	let ( host , saved ) = started();
	let folder = host.settings.data_dir.join( "backups/nightly" );
	let there = || {
		let all = fs::read_dir( &folder ).into_iter().flatten();
		all.map( |one| one.unwrap().file_name().into_string().unwrap() ).collect::<Vec<_>>()
	};
	assert!( host.backups.local( Duration::ZERO ).unwrap().unwrap() > 1000 );
	let first = there();
	later( &host , 1 );
	ask( &host , "docs.create" , &json!( { "collection": "cards" , "id": "b" , "data": {} } ) );
	host.backups.local( Duration::ZERO ).unwrap();
	assert_eq!( there().len() , 1 );
	assert_ne!( there() , first );
	let sealed = fs::read( folder.join( &there()[ 0 ] ) ).unwrap();
	let mut place = Place::default();
	place.files.insert( "nightly/a".to_owned() , sealed );
	let opened = place.open( "nightly/a" , &saved.opener() );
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
