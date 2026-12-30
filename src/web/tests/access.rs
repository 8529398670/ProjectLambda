//! What a restore does with lists of access that are odd, old or only half sent, and what it does not
//! bring back.

use std::fs;

use serde_json::{ Value , json };
use tempfile::TempDir;

use super::apart::hook;
use super::backups::{ Place , said , save_keys };
use super::held_up::make;
use super::jobs::{ Page , code };
use super::standing::put_back;
use crate::backup::Next;
use crate::encryption::{ HostKeys , Uuid };
use crate::store::{ API_KEYS , CONNECTED , Database , instance_dir };

fn with_backups() -> Page {
	Page::open_with( |settings| settings.backups.to = "drive".to_owned() )
}

/// A service that was connected anew, with another account there or another key.
#[ test ]
fn a_service_that_was_connected_anew_is_gone() {
	let page = with_backups();
	let saved = save_keys( &page.host );
	let host = page.host.people.database();
	let place_of = Uuid( [ 1; 16 ] );
	let one = |key: &str , a_day: u64 , at: &str| {
		json!( {
			"at": at , "apps": [ place_of.to_string() ] , "keys": { "key": key } , "a_day": a_day , "renews": key ,
		})
	};
	host.update( |tx| tx.put( CONNECTED , &place_of.0 , &one( "leaked" , 1000 , "2026-12-01T00:00:00Z" ) ) )
		.unwrap();
	let mut place = Place::default();
	place.run( &page.host.backups ).unwrap();
	host.update( |tx| tx.replace( CONNECTED , &place_of.0 , &one( "new" , 1 , "2026-12-02T00:00:00Z" ) ) )
		.unwrap();
	place.run( &page.host.backups ).unwrap();
	let ground = TempDir::new().unwrap();
	assert_eq!( put_back( &saved , &place , &ground ).applied.ended , 1 );
	let new = Database::open_host( &ground.path().join( "new/data" ) , &HostKeys::new( saved.secret ) )
		.unwrap();
	let all = new.view( |tx| tx.all::<Value>( CONNECTED ) ).unwrap();
	assert!( all.is_empty() || all[ 0 ].1[ "keys" ][ "key" ] != "leaked" , "the old key is back" );
}

/// A webhook that says and takes less since the backup.
#[ test ]
fn a_webhook_that_was_made_narrower_is_off() {
	let page = with_backups();
	let saved = save_keys( &page.host );
	hook( &page , "shop" , &json!( { "waits": true , "per_minute": 6000 , "size": 9_000_000 } ) );
	let mut place = Place::default();
	place.run( &page.host.backups ).unwrap();
	hook( &page , "shop" , &json!( { "waits": false , "per_minute": 1 , "size": 1000 } ) );
	place.run( &page.host.backups ).unwrap();
	let ground = TempDir::new().unwrap();
	assert_eq!( put_back( &saved , &place , &ground ).applied.ended , 1 );
	let settings =
		instance_dir( &ground.path().join( "new/data" ) , page.home().id ).join( "config.yaml" );
	let ( _ , hooks ) = crate::hooks::read( &fs::read_to_string( settings ).unwrap() ).unwrap();
	assert!( hooks[ "shop" ].is_off || !hooks[ "shop" ].waits , "it answers again" );
}

/// The list of access arrives, but the host never hears that. Then the key is stopped.
#[ test ]
fn a_list_of_access_that_the_host_never_heard_of_is_not_the_last() {
	let page = with_backups();
	let saved = save_keys( &page.host );
	let mut place = Place::default();
	place.run( &page.host.backups ).unwrap();
	let count = |database: &Database| {
		database.view( |tx| tx.places( API_KEYS , &[] , None , 99 ) ).unwrap().len()
	};
	assert_eq!( count( page.host.people.database() ) , 0 );
	let made = page.screen( "api_keys.make" , &json!( { "name": "Script" } ) );
	assert_eq!( code( &made ) , "" , "{made}" );
	place.end_after_next();
	place.run( &page.host.backups ).unwrap_err();
	let id = made[ "result" ][ "id" ].clone();
	let stopped = page.screen( "api_keys.stop" , &json!( { "id": id } ) );
	assert_eq!( code( &stopped ) , "" , "{stopped}" );
	assert_eq!( count( page.host.people.database() ) , 0 );
	place.run( &page.host.backups ).unwrap();
	place.run( &page.host.backups ).unwrap();
	let ground = TempDir::new().unwrap();
	put_back( &saved , &place , &ground );
	let new = Database::open_host( &ground.path().join( "new/data" ) , &HostKeys::new( saved.secret ) )
		.unwrap();
	assert_eq!( count( &new ) , 0 , "the key that was stopped is back" );
}

/// Somebody deletes a doc for good between any two steps of the script.
#[ test ]
fn deleting_all_the_time_does_not_keep_the_backup_from_coming() {
	let page = with_backups();
	save_keys( &page.host );
	let mut place = Place::default();
	place.run( &page.host.backups ).unwrap();
	place.run( &page.host.backups ).unwrap();
	std::thread::sleep( std::time::Duration::from_millis( 1100 ) );
	page.host.backups.want().unwrap().unwrap();
	let backups = &page.host.backups;
	let mut others = Vec::new();
	for at in 0..60 {
		let id = format!( "d{at}" );
		let made = page.send( "docs.create" , &make( &id )[ "input" ] );
		assert_eq!( code( &made ) , "" , "{made}" );
		let gone = page.send( "docs.delete" , &json!( { "collection": "a" , "id": id } ) );
		assert_eq!( code( &gone ) , "" , "{gone}" );
		let gone = page.send( "docs.purge" , &json!( { "collection": "a" , "id": id } ) );
		assert_eq!( code( &gone ) , "" , "{gone}" );
		match backups.next().unwrap() {
			Next::Send( name , _ ) => {
				let mut bytes = Vec::new();
				backups.read( &name ).unwrap().send( &mut bytes ).unwrap();
				backups.done( &name , &said( &name , &bytes ).to_string() ).unwrap().unwrap();
				if !name.starts_with( "access/" ) {
					others.push( name.clone() );
				}
				place.files.insert( name , bytes );
			}
			Next::Delete( name ) => {
				place.files.remove( &name );
				backups.done( &name , "" ).unwrap().unwrap();
				others.push( format!( "delete {name}" ) );
			}
			next => others.push( format!( "{next:?}" ) ) ,
		}
	}
	assert!( others.iter().any( |one| one.starts_with( "nightly/" ) ) , "no backup came in 60 steps" );
}

/// A file in the place of the backups whose name is a high number.
#[ test ]
fn a_gap_in_the_lists_of_access_is_one_line() {
	let page = with_backups();
	let saved = save_keys( &page.host );
	let mut place = Place::default();
	place.run( &page.host.backups ).unwrap();
	for high in [ 100_000_u64 , 400_000 ] {
		let ground = TempDir::new().unwrap();
		let from = ground.path().join( "drive" );
		let mut files = place.files.clone();
		files.insert( format!( "access/{high:012}" ) , b"anything".to_vec() );
		for ( name , bytes ) in &files {
			let path = from.join( name );
			fs::create_dir_all( path.parent().unwrap() ).unwrap();
			fs::write( path , bytes ).unwrap();
		}
		let order = crate::restore::Order {
			from: &from ,
			keys: std::slice::from_ref( &saved ) ,
			config_file: &ground.path().join( "new/config/config.yaml" ) ,
			data_dir: Some( ground.path().join( "new/data" ) ) ,
			day: None ,
			without_missing: false ,
			with_deleted: false ,
		};
		let error = crate::restore::restore( &order , &mut Vec::new() ).unwrap_err().to_string();
		assert!( error.contains( "they are missing" ) && error.len() < 2_000 , "{}" , error.len() );
	}
}

/// Whoever can write in the place of the backups puts an older list there once more, under a name
/// that sorts behind all others.
#[ test ]
fn an_older_list_of_access_under_another_name_does_not_count() {
	let page = with_backups();
	let saved = save_keys( &page.host );
	let mut place = Place::default();
	place.run( &page.host.backups ).unwrap();
	let made = page.screen( "api_keys.make" , &json!( { "name": "Script" } ) );
	place.run( &page.host.backups ).unwrap();
	let older = place.files.keys().rfind( |name| name.starts_with( "access/" ) ).unwrap().clone();
	page.screen( "api_keys.stop" , &json!( { "id": made[ "result" ][ "id" ] } ) );
	place.run( &page.host.backups ).unwrap();
	let short = format!( "access/{}" , older[ "access/".len().. ].trim_start_matches( '0' ) );
	let bytes = place.files[ &older ].clone();
	place.files.insert( short , bytes );
	let ground = TempDir::new().unwrap();
	put_back( &saved , &place , &ground );
	let new = Database::open_host( &ground.path().join( "new/data" ) , &HostKeys::new( saved.secret ) )
		.unwrap();
	let keys = new.view( |tx| tx.places( API_KEYS , &[] , None , 99 ) ).unwrap().len();
	assert_eq!( keys , 0 , "the key that was stopped is back" );
}
