//! One key, webhook or box is in no other one's way, and gives nothing to another one.

use std::fs;
use std::io::Write as _;
use std::net::TcpListener;
use std::os::unix::fs::PermissionsExt as _;
use std::thread::sleep;
use std::time::{ Duration , Instant };

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as TEXT;
use jiff::{ SignedDuration , Timestamp };
use serde_json::{ Value , json };
use tempfile::TempDir;

use super::HOME;
use super::api_keys::Shell;
use super::client::{ Connection , send };
use super::jobs::{ Page , code };
use crate::encryption::Uuid;

const WORKER: &str = include_str!( "../../../tests/browser/repo/lambdas/worker/main" );

fn repo() -> TempDir {
	let folder = TempDir::new().unwrap();
	let write = |name: &str , file: &str , text: &str| {
		let place = folder.path().join( name );
		fs::create_dir_all( &place ).unwrap();
		fs::write( place.join( file ) , text ).unwrap();
		fs::set_permissions( place.join( file ) , fs::Permissions::from_mode( 0o755 ) ).unwrap();
	};
	for ( name , config ) in [
		( "one" , "collections: {a: write, b: read}\nlambdas: [lambdas/work]\n" ) ,
		( "two" , "collections: {c: write}\n" ) ,
	] {
		write( &format!( "pages/{name}" ) , "index.html" , "<!doctype html>" );
		write( &format!( "pages/{name}" ) , "config.yaml" , config );
	}
	write( "lambdas/work" , "config.yaml" , "lambdas: [lambdas/work]\ntimeout: 60s\n" );
	write( "lambdas/work" , "main" , WORKER );
	folder
}

fn script( shell: &Shell , key: &str , body: &Value ) -> Value {
	let bearer = format!( "Bearer {key}" );
	let headers = [ ( "Content-Type" , "application/json" ) , ( "Authorization" , bearer.as_str() ) ];
	send( &shell.host , "POST" , "/_host/api" , &headers , body.to_string().as_bytes() ).envelope()
}

pub( super ) fn hook( page: &Page , name: &str , more: &Value ) -> String {
	let me = page.screen( "accounts.list" , &json!( {} ) )[ "result" ][ "items" ][ 0 ][ "id" ].take();
	let choices = page.screen( "my_schedules.choices" , &json!( { "account": me } ) );
	let app = choices[ "result" ][ "apps" ][ 0 ][ "id" ].clone();
	let instance = page.home().id.to_string();
	let mut input = json!( {
		"instance": instance , "name": name , "account": me , "app": app , "lambda": "test/lambdas/hook" , "collections": { "a": "change" } ,
	});
	input.as_object_mut().unwrap().extend( more.as_object().unwrap().clone() );
	let made = page.screen( "hooks.save" , &input );
	assert_eq!( code( &made ) , "" , "{made}" );
	let given = page.screen( "hooks.address" , &json!( { "instance": instance , "name": name } ) );
	given[ "result" ][ "address" ].as_str().unwrap().strip_prefix( HOME ).unwrap().to_owned()
}

#[ test ]
fn a_retry_key_of_a_lambda_is_for_one_key() {
	let shell = Shell::open_with( repo() );
	let ( _ , wide ) = shell.make( &shell.owner , json!( {} ) );
	let ( _ , narrow ) = shell.make(
		&shell.owner ,
		json!( { "collections": { "c": true } , "lambdas": [ "test/lambdas/work" ] } ) ,
	);
	let made = script(
		&shell ,
		&wide ,
		&json!( { "verb": "docs.create" , "input": { "collection": "a" , "id": "s" , "data": { "secret": "hidden" } } } ) ,
	);
	assert_eq!( made[ "error" ] , Value::Null , "{made}" );
	let read = json!( { "verb": "docs.get" , "input": { "collection": "a" , "id": "s" } } );
	let inner = json!( { "verb": "lambdas.call" , "idempotency_key": "report" , "input": { "lambda": "lambdas/work" , "input": { "steps": [ read ] } } } );
	let call = json!( { "verb": "lambdas.call" , "input": { "lambda": "test/lambdas/work" , "input": { "steps": [ inner ] } } } );
	let first = script(
		&shell ,
		&narrow ,
		&json!( { "verb": "lambdas.call" , "input": { "lambda": "test/lambdas/work" , "input": { "steps": [ read ] } } } ) ,
	);
	assert!( !first.to_string().contains( "hidden" ) , "{first}" );
	let one = script( &shell , &wide , &call );
	assert!( one.to_string().contains( "hidden" ) , "{one}" );
	let two = script( &shell , &narrow , &call );
	assert!( !two.to_string().contains( "hidden" ) , "{two}" );
	// The same key gets the same again.
	let again = script( &shell , &wide , &call );
	let kept = |answer: &Value| answer[ "result" ][ "answers" ][ 0 ][ "result" ].clone();
	assert!( kept( &one ).is_object() , "{one}" );
	assert_eq!( kept( &again ) , kept( &one ) );
}

#[ test ]
fn slow_bodies_are_only_in_the_way_of_their_webhook() {
	let page = Page::open();
	let ( one , two ) = ( hook( &page , "one" , &json!( {} ) ) , hook( &page , "two" , &json!( {} ) ) );
	let mut open = Vec::new();
	for _ in 0..12 {
		let mut connection = Connection::open( &page.host );
		connection.write(
			format!(
				"POST {one} HTTP/1.1\r\nHost: lambda.example.com\r\nContent-Length: 100\r\n\r\n"
			)
			.as_bytes() ,
		);
		open.push( connection );
	}
	sleep( Duration::from_millis( 500 ) );
	let started = Instant::now();
	let answer = send( &page.host , "POST" , &two , &[] , b"{}" ).status;
	assert!(
		answer == 200 && started.elapsed() < Duration::from_secs( 5 ) ,
		"{answer} after {:?}" ,
		started.elapsed()
	);
}

#[ test ]
fn a_silent_receiver_is_in_nobodys_way() {
	let page = Page::open_with( |settings| {
		settings.sandboxes.private_addresses =
			vec![ "127.0.0.0/8".parse().unwrap() , "::1/128".parse().unwrap() ];
	});
	let instance = page.home().id.to_string();
	let silent = TcpListener::bind( ( "127.0.0.1" , 0 ) ).unwrap();
	let good = TcpListener::bind( ( "127.0.0.1" , 0 ) ).unwrap();
	for ( name , to ) in [ ( "silent" , &silent ) , ( "good" , &good ) ] {
		let made = page.screen(
			"webhooks.save" ,
			&json!( { "instance": instance , "name": name , "address": "https://example.com/a" } ) ,
		);
		assert_eq!( code( &made ) , "" , "{made}" );
		page.home().point_webhook(
			name ,
			&format!( "http://localhost:{}/x" , to.local_addr().unwrap().port() ) ,
		);
	}
	let start = |name: &str| {
		let input = json!( { "lambda": "lambdas/work" , "input": {} , "callback": { "webhook": name } } );
		let id = page.send( "lambdas.start" , &input )[ "job" ].as_str().unwrap().to_owned();
		page.wait( &id , &[ "finished" ] );
	};
	for _ in 0..24 {
		start( "silent" );
	}
	start( "good" );
	let ( sender , came ) = std::sync::mpsc::channel();
	std::thread::spawn( move || {
		let ( mut stream , _ ) = good.accept().unwrap();
		sender.send( Instant::now() ).unwrap();
		let _ = stream
			.write_all( b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n" );
	});
	let started = Instant::now();
	page.host.webhooks.round( Timestamp::now() );
	let took = came.try_recv().unwrap() - started;
	assert!( took < Duration::from_secs( 5 ) , "{took:?}" );
	// The silent one rests now, with all that waits for it.
	let started = Instant::now();
	page.host.webhooks.round( Timestamp::now() );
	assert!( started.elapsed() < Duration::from_secs( 5 ) , "{:?}" , started.elapsed() );
}

#[ test ]
fn a_full_box_makes_no_entry_slow() {
	let page = Page::open();
	page.good( "schedules.save" , &json!( { "name": "Look" , "lambda": "lambdas/work" , "changes": "a" , "collections": {} , "input": {} } ) );
	page.good( "docs.create" , &json!( { "collection": "a" , "id": "party" , "data": {} } ) );
	let id = Uuid::random();
	let public = TEXT.encode( crate::encryption::BoxKey::random().public().as_bytes() );
	page.good(
		"boxes.make" ,
		&json!( {
			"collection": "a" , "doc": "party" , "revision": 1 , "id": id.to_string() , "public": public ,
			"key": TEXT.encode( [ 1; 32 ] ) , "lock": null , "most": 3000 ,
		}) ,
	);
	let entry = || {
		let input = json!( { "box": id.to_string() , "id": Uuid::random().to_string() , "sealed": TEXT.encode( vec![ 5; 2000 ] ) } );
		let started = Instant::now();
		let answer = page.send( "entries.add" , &input );
		( started.elapsed() , code( &answer ).to_owned() )
	};
	let sealed = TEXT.encode( vec![ 5; 64 * 1024 ] );
	for part in 0..20 {
		page.home()
			.database
			.update( |tx| {
				for _ in 0..( if part == 19 { 98 } else { 100 } ) {
					let place = [ id.as_bytes() , Uuid::random().as_bytes() ].concat();
					tx.put(
						crate::store::BOX_ENTRIES ,
						&place ,
						&json!( { "at": "2026-01-01T00:00:00Z" , "by": null , "sealed": sealed } ) ,
					)?;
				}
				Ok( () )
			})
			.unwrap();
	}
	// All of them are read once.
	entry();
	let all = [ entry() , entry() , entry() ];
	assert!( all.iter().all( |( _ , code )| code.is_empty() ) , "{all:?}" );
	// On a busy machine one of them can be slow by itself.
	assert!( all.iter().any( |( took , _ )| *took < Duration::from_millis( 200 ) ) , "{all:?}" );
}

#[ test ]
fn what_was_missed_after_a_wrong_clock_is_made_up_for() {
	let page = Page::open();
	let made = page.good( "schedules.save" , &json!( { "name": "Daily" , "lambda": "lambdas/work" , "cron": "0 9 * * *" , "zone": "UTC" , "collections": {} , "input": {} } ) );
	let at: Timestamp = made[ "next_at" ]
		.as_str()
		.or( made[ "result" ][ "next_at" ].as_str() )
		.unwrap_or_else( || panic!( "{made}" ) )
		.parse()
		.unwrap();
	let rest = || {
		let started = Instant::now();
		while page.jobs().iter().any( |job| job[ "state" ] != "finished" ) {
			assert!( started.elapsed() < Duration::from_secs( 60 ) );
			sleep( Duration::from_millis( 100 ) );
		}
	};
	page.host.schedules.round( at );
	rest();
	assert_eq!( page.jobs().len() , 1 );
	let days = |days: i64| SignedDuration::from_hours( 24 * days );
	page.host.schedules.round( at - days( 10 ) );
	// Two more days have come since, and the last was an hour ago.
	page.host.schedules.round( at + days( 2 ) + SignedDuration::from_hours( 1 ) );
	page.host.schedules.round( at + days( 2 ) + SignedDuration::from_hours( 2 ) );
	rest();
	assert_eq!( page.jobs().len() , 2 , "a host that was only off makes up for it once" );
}

#[ test ]
fn a_flooded_webhook_does_not_get_the_whole_line() {
	let page = Page::open();
	let path =
		hook( &page , "one" , &json!( { "lambda": "test/lambdas/deaf" , "per_minute": 6000 } ) );
	let mut took = 0;
	while send( &page.host , "POST" , &path , &[] , b"{}" ).status == 200 {
		took += 1;
		assert!( took < 400 );
	}
	assert!( took >= 200 , "{took}" );
	let started = page.send( "lambdas.start" , &json!( { "lambda": "lambdas/work" , "input": {} } ) );
	assert!( started[ "job" ].is_string() , "{started}" );
}
