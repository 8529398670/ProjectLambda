//! What a restore does not bring back: webhooks, boxes, services and sites that were taken away or
//! changed after the backup.

use std::fs;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{ Value , json };
use tempfile::TempDir;

use super::apart::hook;
use super::backups::{ Place , save_keys };
use super::client::send;
use super::held_up::make;
use super::jobs::{ Page , code };
use super::{ Host , Setup };
use crate::backup::keys::Saved;
use crate::encryption::{ HostKeys , Uuid };
use crate::restore::{ Order , Restored , restore };
use crate::store::{ APPS , BOXES , CONNECTED , Database , HOOKS , instance_dir , is_in_use };

fn change( page: &Page , verb: &str , name: &str , more: &Value ) {
	let mut input = json!( { "instance": page.home().id.to_string() , "name": name } );
	input.as_object_mut().unwrap().extend( more.as_object().unwrap().clone() );
	let answer = page.screen( verb , &input );
	assert_eq!( code( &answer ) , "" , "{answer}" );
}

/// Puts back what is at the place of the backups, into a new folder.
pub( super ) fn put_back( saved: &Saved , place: &Place , ground: &TempDir ) -> Restored {
	try_put_back( saved , place , ground ).unwrap()
}

pub( super ) fn try_put_back(
	saved: &Saved ,
	place: &Place ,
	ground: &TempDir ,
) -> anyhow::Result<Restored> {
	let from = ground.path().join( "drive" );
	for ( name , bytes ) in &place.files {
		let path = from.join( name );
		fs::create_dir_all( path.parent().unwrap() ).unwrap();
		fs::write( path , bytes ).unwrap();
	}
	let order = Order {
		from: &from ,
		keys: std::slice::from_ref( saved ) ,
		config_file: &ground.path().join( "new/config/config.yaml" ) ,
		data_dir: Some( ground.path().join( "new/data" ) ) ,
		day: None ,
		without_missing: false ,
		with_deleted: false ,
	};
	restore( &order , &mut Vec::new() )
}

fn with_backups() -> Page {
	Page::open_with( |settings| settings.backups.to = "drive".to_owned() )
}

#[ test ]
fn an_address_that_was_taken_away_stays_so_after_a_restore() {
	let page = with_backups();
	let saved = save_keys( &page.host );
	let more = json!( { "per_minute": 6000 } );
	hook( &page , "rested" , &json!( { "is_off": true } ) );
	let names = [ "same" , "renewed" , "removed" , "off" ];
	let old: Vec<_> = names.iter().map( |name| hook( &page , name , &more ) ).collect();
	let mut place = Place::default();
	place.run( &page.host.backups ).unwrap();

	change( &page , "hooks.renew" , "renewed" , &json!( { "hours": 0 } ) );
	change( &page , "hooks.remove" , "removed" , &json!( {} ) );
	hook( &page , "off" , &json!( { "is_off": true } ) );
	let ask = |host: &Host , path: &str , id: &str| {
		let steps = json!( { "steps": [ make( id ) ] } ).to_string();
		send( host , "POST" , path , &[] , steps.as_bytes() ).status
	};
	assert_eq!( ask( &page.host , &old[ 0 ] , "used" ) , 200 );
	place.run( &page.host.backups ).unwrap();

	let ground = Arc::new( TempDir::new().unwrap() );
	assert_eq!( put_back( &saved , &place , &ground ).applied.ended , 3 );
	let mut settings = page.host.settings.clone();
	settings.data_dir = ground.path().join( "new/data" );
	settings.file = ground.path().join( "new/config/config.yaml" );
	let repo = TempDir::new().unwrap();
	let source = concat!( env!( "CARGO_MANIFEST_DIR" ) , "/tests/browser/repo/lambdas/hook" );
	let to = repo.path().join( "lambdas/hook" );
	fs::create_dir_all( &to ).unwrap();
	for one in fs::read_dir( source ).unwrap() {
		let one = one.unwrap();
		fs::copy( one.path() , to.join( one.file_name() ) ).unwrap();
	}
	let ( home , key ) = ( page.home().id , page.host.key.clone() );
	let next = Host::start_in( Arc::clone( &ground ) , settings , key , Setup::WithLambdas , repo.path() );
	let after: Vec<_> = old.iter().map( |path| ask( &next , path , "after" ) ).collect();
	assert_eq!( after , [ 200 , 404 , 404 , 404 ] );
	let hooks = next.people.instance( home ).unwrap().hooks();
	let is_off: Vec<_> = hooks.iter().map( |( name , hook )| ( name.as_str() , hook.is_off ) ).collect();
	assert_eq!( is_off , [ ( "off" , true ) , ( "renewed" , true ) , ( "rested" , true ) , ( "same" , false ) ] );
}

/// The same with the copy from before an update, which needs no backups.
#[ test ]
fn an_address_that_was_taken_away_stays_so_after_going_back() {
	let page = Page::open();
	for name in [ "same" , "removed" , "renewed" ] {
		hook( &page , name , &json!( {} ) );
	}
	let ( own , key ) = ( page.home().id , page.host.key.clone() );
	let read = |database: &Database| database.view( |tx| tx.all::<Value>( HOOKS ) ).unwrap();
	page.host.backups.local( Duration::from_secs( 30 ) ).unwrap();
	change( &page , "hooks.remove" , "removed" , &json!( {} ) );
	change( &page , "hooks.renew" , "renewed" , &json!( { "hours": 0 } ) );
	let same = |all: Vec<( Vec<u8> , Value )>| {
		all.into_iter().filter( |( _ , one )| one[ "name" ] == "same" ).collect::<Vec<_>>()
	};
	let before = same( read( &page.home().database ) );
	let ( folder , data ) = ( Arc::clone( &page.host.folder ) , page.host.settings.data_dir.clone() );
	let people = Arc::downgrade( &page.host.people );
	let mut page = page;
	page.host.stop();
	drop( page );
	while people.strong_count() > 0 || is_in_use( &data ) {
		std::thread::sleep( Duration::from_millis( 20 ) );
	}
	crate::restore::local( &data , key.clone() ).unwrap();
	let keys = HostKeys::new( key ).instance( own );
	let after = read( &Database::open_instance( &data , own , &keys ).unwrap() );
	assert_eq!( ( after.len() , same( after ) ) , ( 1 , before ) );
	let settings = fs::read_to_string( instance_dir( &data , own ).join( "config.yaml" ) ).unwrap();
	let ( _ , hooks ) = crate::hooks::read( &settings ).unwrap();
	assert_eq!( hooks.keys().collect::<Vec<_>>() , [ "renewed" , "same" ] );
	drop( folder );
}

/// Services, sites, boxes and outgoing webhooks: one that is as it was, and one that is not.
#[ test ]
fn the_rest_that_was_taken_away_stays_so_too() {
	let page = with_backups();
	let saved = save_keys( &page.host );
	let ( host , own ) = ( page.host.people.database() , page.home() );
	let ( kept , gone ) = ( Uuid( [ 1; 16 ] ) , Uuid( [ 2; 16 ] ) );
	let service = |apps: &[ Uuid ]| json!( { "at": "2027-01-01T00:00:00Z" , "apps": apps.iter().map( ToString::to_string ).collect::<Vec<_>>() } );
	let site = |address: &str| json!( { "address": address , "instance": own.id.to_string() , "published_by": [] } );
	let open = json!( {
		"collection": kept.to_string() , "doc": kept.to_string() , "by": kept.to_string() ,
		"made": "2027-01-01T00:00:00Z" , "public": "" , "key": "" , "is_plain": true , "older_keys": 0 , "most": 5 ,
	});
	let app = Uuid( [ 9; 16 ] );
	let sites = |all: Value| json!( { "slug": "made-up" , "sites": all } );
	let both = json!( { "kept": site( "https://a.test" ) , "gone": site( "https://b.test" ) } );
	host.update( |tx| {
		tx.put( CONNECTED , &kept.0 , &service( &[ kept , gone ] ) )?;
		tx.put( CONNECTED , &gone.0 , &service( &[ kept ] ) )?;
		tx.put( APPS , &app.0 , &sites( both ) )
	})
	.unwrap();
	own.database
		.update( |tx| [ kept , gone ].iter().try_for_each( |id| tx.put( BOXES , &id.0 , &open ) ) )
		.unwrap();
	for name in [ "kept" , "gone" , "moved" ] {
		change( &page , "webhooks.save" , name , &json!( { "address": "https://127.0.0.1/a" } ) );
	}
	let mut place = Place::default();
	place.run( &page.host.backups ).unwrap();

	host.update( |tx| {
		tx.replace( CONNECTED , &kept.0 , &service( &[ kept ] ) )?;
		tx.delete( CONNECTED , &gone.0 )?;
		tx.replace( APPS , &app.0 , &sites( json!( { "kept": site( "https://a.test" ) } ) ) )
	})
	.unwrap();
	let mut closed = open.clone();
	closed[ "closed" ] = "2027-01-02T00:00:00Z".into();
	own.database.update( |tx| tx.replace( BOXES , &gone.0 , &closed ) ).unwrap();
	change( &page , "webhooks.remove" , "gone" , &json!( {} ) );
	own.point_webhook( "moved" , "https://127.0.0.1/b" );
	place.run( &page.host.backups ).unwrap();

	let ground = TempDir::new().unwrap();
	assert_eq!( put_back( &saved , &place , &ground ).applied.ended , 6 );
	let ( data , keys ) = ( ground.path().join( "new/data" ) , HostKeys::new( saved.secret ) );
	let new = Database::open_host( &data , &keys ).unwrap();
	let inside = Database::open_instance( &data , own.id , &keys.instance( own.id ) ).unwrap();
	new.view( |tx| {
		let services = tx.all::<Value>( CONNECTED )?;
		assert_eq!( services.len() , 1 );
		assert_eq!( services[ 0 ].1[ "apps" ] , json!( [ kept.to_string() ] ) );
		let record: Value = tx.get( APPS , &app.0 )?.unwrap();
		assert_eq!( record[ "sites" ].as_object().unwrap().keys().collect::<Vec<_>>() , [ "kept" ] );
		Ok( () )
	})
	.unwrap();
	inside
		.view( |tx| {
			let is_closed = |id: Uuid| {
				Ok::<_ , anyhow::Error>(
					!tx.get::<Value>( BOXES , &id.0 )?.unwrap()[ "closed" ].is_null() ,
				)
			};
			assert_eq!( ( is_closed( kept )? , is_closed( gone )? ) , ( false , true ) );
			Ok( () )
		})
		.unwrap();
	let settings = fs::read_to_string( instance_dir( &data , own.id ).join( "config.yaml" ) ).unwrap();
	let ( webhooks , _ ) = crate::hooks::read( &settings ).unwrap();
	assert_eq!( webhooks.keys().collect::<Vec<_>>() , [ "kept" ] );
}

/// A secret that was replaced can have become known.
#[ test ]
fn an_outgoing_webhook_with_its_old_secret_is_gone() {
	let page = with_backups();
	let ( saved , own ) = ( save_keys( &page.host ) , page.home().id );
	let to = json!( { "address": "https://127.0.0.1/a" } );
	change( &page , "webhooks.save" , "same" , &to );
	change( &page , "webhooks.save" , "renewed" , &to );
	let mut place = Place::default();
	place.run( &page.host.backups ).unwrap();
	let more = json!( { "address": "https://127.0.0.1/a" , "new_secret": true } );
	change( &page , "webhooks.save" , "renewed" , &more );
	place.run( &page.host.backups ).unwrap();
	let ground = TempDir::new().unwrap();
	assert_eq!( put_back( &saved , &place , &ground ).applied.ended , 1 );
	let folder = instance_dir( &ground.path().join( "new/data" ) , own );
	let settings = fs::read_to_string( folder.join( "config.yaml" ) ).unwrap();
	let ( webhooks , _ ) = crate::hooks::read( &settings ).unwrap();
	assert_eq!( webhooks.keys().collect::<Vec<_>>() , [ "same" ] );
}
