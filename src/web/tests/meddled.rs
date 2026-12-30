//! What others can do to the backup: to its files while it is made, and to what it finds later.

use std::fs;
use std::sync::atomic::{ AtomicBool , AtomicUsize , Ordering };
use std::time::{ Duration , Instant };

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::{ Value , json };
use tempfile::TempDir;

use super::backups::{ Place , ask , attach , later , said , save_keys , started };
use super::instances::with_three;
use super::sign_in::with_app_and;
use super::standing::{ put_back , try_put_back };
use crate::backup::Next;
use crate::encryption::{ FileKey , seal_file_info };
use crate::store::{ DOC_BODY , FILES };

/// One run of docker/backup.sh, which breaks off when something cannot be read.
fn run( host: &super::Host , place: &mut Place ) -> bool {
	loop {
		match host.backups.next().unwrap() {
			Next::Nothing => return true ,
			Next::List => {
				let all: Vec<_> =
					place.files.iter().map( |( name , bytes )| said( name , bytes ) ).collect();
				host.backups.listed( &Value::from( all ).to_string() ).unwrap();
			}
			Next::Delete( name ) => {
				place.files.remove( &name );
				host.backups.done( &name , "" ).unwrap().unwrap();
			}
			Next::Send( name , _ ) => {
				let mut bytes = Vec::new();
				let Ok( reading ) = host.backups.read( &name ) else { return false };
				if reading.send( &mut bytes ).is_err() {
					host.backups.failed( "it could not be sent" );
					return false;
				}
				// As long as rclone takes for a small file, at least.
				std::thread::sleep( Duration::from_millis( 200 ) );
				let about = said( &name , &bytes ).to_string();
				place.files.insert( name.clone() , bytes );
				host.backups.done( &name , &about ).unwrap().unwrap();
			}
		}
	}
}

/// Somebody uploads small files and deletes them for good, while the database has some size.
fn comes_with( megabytes: usize , attackers: usize ) -> ( usize , usize , usize ) {
	let ( host , _saved ) = started();
	let mut place = Place::default();
	place.run( &host.backups ).unwrap();
	let instance = host.people.instance( host.instance ).unwrap();
	for at in 0..megabytes {
		instance
			.database
			.update( |tx| {
				for one in 0..100_u32 {
					let place = [
						&[ 9; 16 ][ .. ] ,
						&( at as u64 ).to_be_bytes() ,
						&u64::from( one ).to_be_bytes() ,
					]
					.concat();
					tx.put( DOC_BODY , &place , &"x".repeat( 10_000 ) )?;
				}
				Ok( () )
			})
			.unwrap();
	}
	later( &host , 24 );
	let ( is_over , cycles ) = ( AtomicBool::new( false ) , AtomicUsize::new( 0 ) );
	let started = Instant::now();
	let mut runs = 0;
	std::thread::scope( |scope| {
		for _ in 0..attackers {
			scope.spawn( || {
				// A few are there at any time, and each only for a moment.
				let mut files = std::collections::VecDeque::new();
				while !is_over.load( Ordering::Relaxed ) {
					files.push_back( attach( &host , "x" , b"1" ) );
					if files.len() > 5 {
						let id = files.pop_front().unwrap();
						ask(
							&host ,
							"files.delete" ,
							&json!( { "file": id , "for_good": true } ) ,
						);
					}
					cycles.fetch_add( 1 , Ordering::Relaxed );
				}
			});
		}
		while place.nights().len() < 2 && started.elapsed() < Duration::from_secs( 60 ) {
			run( &host , &mut place );
			runs += 1;
		}
		is_over.store( true , Ordering::Relaxed );
	});
	( place.nights().len() , runs , cycles.load( Ordering::Relaxed ) )
}

#[ test ]
fn files_that_go_while_the_databases_are_read_are_in_it() {
	let ( nights , runs , cycles ) = comes_with( 200 , 3 );
	assert_eq!( nights , 2 , "no backup after {runs} runs and {cycles} files" );
}

/// Somebody in two instances begins a file in the second with the ID of one in the first.
#[ test ]
fn the_same_file_in_two_instances() {
	for is_attacked in [ false , true ] {
		let host = with_app_and( |settings| settings.backups.to = "drive".to_owned() );
		let ( shell , accounts , lab ) = with_three( &host );
		let saved = save_keys( &host );
		let opened: Vec<_> = accounts.iter().map( |id| shell.open( "/test" , Some( id ) ) ).collect();
		let page = |who: usize , verb: &str , input: &Value| {
			let answer = shell.page( &opened[ who ][ "key" ] , verb , input );
			assert_eq!( answer[ "error" ] , Value::Null , "{verb} {answer}" );
			answer[ "result" ].clone()
		};
		for who in [ 0 , 2 ] {
			page(
				who ,
				"docs.create" ,
				&json!( { "collection": "cards" , "id": "d" , "data": {} } ) ,
			);
		}
		let key = FileKey::random();
		let id = key.id();
		let start = |size: u64| {
			let info =
				json!( { "name": "a" , "type": "text/plain" , "size": size } ).to_string();
			json!( {
				"collection": "cards" , "doc": "d" , "id": id.to_string() , "size": size ,
				"info": URL_SAFE_NO_PAD.encode( seal_file_info( &key , id , info.as_bytes() ) ) ,
				"file_key": key.reveal() ,
			})
		};
		// The victim begins, and whoever can read the doc sees the ID and the key at once.
		page( 0 , "files.start" , &start( 5 ) );
		let seen = page(
			0 ,
			"files.list" ,
			&json!( { "collection": "cards" , "doc": "d" , "unfinished": true } ) ,
		);
		assert_eq!( seen[ "items" ][ 0 ][ "id" ] , id.to_string() );
		assert!( seen[ "items" ][ 0 ][ "file_key" ].is_string() );
		if is_attacked {
			page( 2 , "files.start" , &start( 0 ) );
			page( 2 , "files.finish" , &json!( { "file": id.to_string() } ) );
		}
		let mut place = Place::default();
		place.run( &host.backups ).unwrap();
		// The rest of the victim's file arrives.
		let home =
			*host.people.instance_names().values().find( |one| one.to_string() != lab ).unwrap();
		assert_ne!( home.to_string() , lab );
		let instance = host.people.instance( home ).unwrap();
		let path = host.settings.data_dir.join( format!( "instances/{home}/files/{id}" ) );
		fs::write( &path , [ 7; 33 ] ).unwrap();
		instance
			.database
			.update( |tx| {
				let mut record: Value = tx.get( FILES , id.as_bytes() )?.unwrap();
				record[ "is_done" ] = true.into();
				tx.put( FILES , id.as_bytes() , &record )
			})
			.unwrap();
		later( &host , 24 );
		place.run( &host.backups ).unwrap();
		assert_eq!( place.nights().len() , 2 );
		let ground = TempDir::new().unwrap();
		let restored = put_back( &saved , &place , &ground );
		let there = ground.path().join( format!( "new/data/instances/{home}/files/{id}" ) );
		assert_eq!( restored.missing , Vec::<String>::new() , "{is_attacked}" );
		assert_eq!( fs::read( there ).unwrap().len() , 33 , "{is_attacked}" );
	}
}

/// An old backup under the name of the newest one.
#[ test ]
fn an_old_backup_with_a_new_name() {
	let ( host , saved ) = started();
	let mut place = Place::default();
	place.run( &host.backups ).unwrap();
	attach( &host , "x" , b"new" );
	later( &host , 24 );
	place.run( &host.backups ).unwrap();
	let nights = place.nights();
	assert_eq!( nights.len() , 2 );
	let old = place.files[ &nights[ 0 ] ].clone();
	place.files.insert( nights[ 1 ].clone() , old );
	let ground = TempDir::new().unwrap();
	let refused = try_put_back( &saved , &place , &ground ).map( drop ).unwrap_err();
	assert!( format!( "{refused:#}" ).contains( "it is an older one" ) , "{refused:#}" );
	assert!( !ground.path().join( "new/data/host.db" ).exists() );
}
