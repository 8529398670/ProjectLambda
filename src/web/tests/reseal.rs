//! Another `secret.key`, with everything as it was.

use std::fs;
use std::os::unix::fs::PermissionsExt as _;

use anyhow::bail;
use serde_json::{ Value , json };

use super::Host;
use super::backups::{ ask , attach , started };
use crate::config::Settings;
use crate::encryption::{ HostKeys , Key };
use crate::reseal::{ run , run_with };
use crate::restore::try_data;
use crate::store::{
	ACTIVITY , BACKUP_KEYS , DOC_IDS , DOC_META , Database , HOST_FILE , MARKER , PEOPLE , SESSIONS ,
};

/// A host with some of everything that is sealed, which has stopped.
fn stopped() -> ( Settings , Key , crate::encryption::Uuid , std::sync::Arc<tempfile::TempDir> ) {
	let ( mut host , _ ) = started();
	attach( &host , "a" , &b"readable".repeat( 1000 ) );
	for words in [ "one" , "two" ] {
		let input = json!( { "collection": "cards" , "id": "a" , "fields": { "words": words } } );
		ask( &host , "docs.set" , &input );
	}
	let other = json!( { "collection": "cards" , "id": "b" , "data": { "words": "gone" } } );
	ask( &host , "docs.create" , &other );
	ask( &host , "docs.delete" , &json!( { "collection": "cards" , "id": "b" } ) );
	let other = json!( { "collection": "cards" , "id": "c" , "data": { "words": "more" } } );
	ask( &host , "docs.create" , &other );
	let ( settings , key , folder ) = ( host.settings.clone() , host.key.clone() , host.folder.clone() );
	let instance = host.instance;
	host.stop();
	end( host );
	fs::write( &settings.secret_file , format!( "{}\n" , key.to_hex().as_str() ) ).unwrap();
	fs::set_permissions( &settings.secret_file , fs::Permissions::from_mode( 0o640 ) ).unwrap();
	( settings , key , instance , folder )
}

/// Waits until nothing of it has the databases open.
pub( super ) fn end( host: Host ) {
	let people = std::sync::Arc::downgrade( &host.people );
	drop( host );
	while people.strong_count() > 0 {
		std::thread::sleep( std::time::Duration::from_millis( 5 ) );
	}
}

/// Another test that starts a program just then has all open files for a moment, with their locks.
pub( super ) fn once_free<T>( mut work: impl FnMut() -> anyhow::Result<T> ) -> anyhow::Result<T> {
	for _ in 0..500 {
		match work() {
			Err( error ) if format!( "{error:#}" ).contains( "already using it" ) => {
				std::thread::sleep( std::time::Duration::from_millis( 10 ) );
			}
			done => return done ,
		}
	}
	work()
}

fn key_in( settings: &Settings ) -> Key {
	Key::from_hex( fs::read_to_string( &settings.secret_file ).unwrap().trim() ).unwrap()
}

/// Looks at everything with the key that is there now.
fn is_good( settings: &Settings , instance: crate::encryption::Uuid ) {
	let key = key_in( settings );
	let found = once_free( || try_data( &settings.data_dir , key.clone() ) ).unwrap();
	assert_eq!( found.wrong , Vec::<String>::new() );
	assert!( found.docs >= 2 && found.copies > 0 && found.files > 0 , "{found:?}" );
	let keys = HostKeys::new( key );
	let keys = keys.instance( instance );
	let database = || Database::open_instance( &settings.data_dir , instance , &keys );
	let database = once_free( database ).unwrap();
	let ( docs , ids ) =
		database.view( |tx| Ok( ( tx.all::<Value>( DOC_META )? , tx.all::<Value>( DOC_IDS )? ) ) ).unwrap();
	assert_eq!( ( docs.len() , ids.len() ) , ( 3 , 3 ) );
}

#[ test ]
fn a_new_key_opens_everything() {
	let ( settings , old , instance , _folder ) = stopped();
	let fingerprint = once_free( || run( &settings ) ).unwrap();
	let new = key_in( &settings );
	assert_ne!( new.to_hex().as_str() , old.to_hex().as_str() );
	assert_eq!( fingerprint , HostKeys::new( new.clone() ).connections.public().fingerprint() );
	is_good( &settings , instance );

	// The old key opens nothing here, and stays for the older backups.
	assert!(
		Database::open_host( &settings.data_dir , &HostKeys::new( old.clone() ) )
			.and_then( |database| database.view( |tx| tx.all::<Value>( PEOPLE ) ) )
			.is_err()
	);
	let folder = settings.secret_file.parent().unwrap();
	let kept: Vec<_> = fs::read_dir( folder )
		.unwrap()
		.map( |entry| entry.unwrap().path() )
		.filter( |path| path.to_string_lossy().contains( ".until-" ) )
		.collect();
	assert_eq!( kept.len() , 1 );
	assert_eq!( fs::read_to_string( &kept[ 0 ] ).unwrap().trim() , old.to_hex().as_str() );
	assert_eq!( fs::metadata( &settings.secret_file ).unwrap().permissions().mode() & 0o777 , 0o640 );

	let keys = HostKeys::new( new );
	let database = once_free( || Database::open_host( &settings.data_dir , &keys ) ).unwrap();
	let ( sessions , now , lines ) = database
		.view( |tx| {
			let now: Option<Value> = tx.get( BACKUP_KEYS , b"now" )?;
			Ok( ( tx.all::<Value>( SESSIONS )?.len() , now , tx.all::<Value>( ACTIVITY )? ) )
		} )
		.unwrap();
	// The saved keys have the old secret.
	assert_eq!( ( sessions , now ) , ( 0 , None ) );
	assert!( lines.iter().any( |( _ , line )| line.to_string().contains( "new_secret_key" ) ) );
}

#[ test ]
fn it_can_end_at_every_step() {
	let ( settings , old , instance , _folder ) = stopped();
	let mut ends = 0;
	loop {
		// Each run ends one step later than the one before, until it gets through.
		let before = key_in( &settings ).to_hex().as_str() == old.to_hex().as_str();
		let ended = once_free( || {
			let mut left = ends;
			run_with( &settings , &mut |step| {
				if left == 0 {
					bail!( "ended at {step}" );
				}
				left -= 1;
				Ok( () )
			} )
		} );
		if ended.is_ok() {
			break;
		}
		ends += 1;
		if settings.data_dir.join( MARKER ).exists() {
			// Databases of two keys are there, so no host starts.
			let keys = HostKeys::new( old.clone() );
			let error = Database::open_host( &settings.data_dir , &keys ).err().unwrap();
			assert!( error.to_string().contains( "new-secret-key" ) , "{error:#}" );
			// The next one goes on from there.
			once_free( || run( &settings ) ).unwrap();
			is_good( &settings , instance );
			assert_ne!( key_in( &settings ).to_hex().as_str() , old.to_hex().as_str() );
			break;
		}
		// Nothing was changed.
		assert!( before );
		is_good( &settings , instance );
	}
	assert!( ends >= 5 , "{ends}" );
	assert!( !settings.data_dir.join( MARKER ).exists() );
	assert!( settings.data_dir.join( HOST_FILE ).exists() );
}

#[ test ]
fn the_swap_can_end_at_every_step() {
	for ends in 0.. {
		let ( settings , old , instance , _folder ) = stopped();
		let ended = once_free( || {
			let ( mut is_marked , mut left ) = ( false , ends );
			run_with( &settings , &mut |step| {
				is_marked = is_marked || step == "marked";
				if is_marked && left == 0 {
					bail!( "ended at {step}" );
				}
				left -= usize::from( is_marked );
				Ok( () )
			} )
		} );
		once_free( || run( &settings ) ).unwrap();
		is_good( &settings , instance );
		assert_ne!( key_in( &settings ).to_hex().as_str() , old.to_hex().as_str() );
		if ended.is_ok() {
			// Marked, four databases, and two names of keys.
			assert_eq!( ends , 7 );
			return;
		}
	}
}
