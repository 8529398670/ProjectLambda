//! What goes on for a key or a schedule while something else changes.

use std::fs;
use std::io::Read as _;
use std::os::unix::fs::PermissionsExt as _;
use std::thread::sleep;
use std::time::{ Duration , Instant };

use jiff::{ SignedDuration , Timestamp };
use serde_json::{ Value , json };
use tempfile::TempDir;

use super::api_keys::Shell;
use super::client::{ Connection , send };
use super::line::{ Line , opening , with_key };
use super::sign_in::Browser;
use crate::people::roles::Role;

const WORKER: &str = include_str!( "../../../tests/browser/repo/lambdas/worker/main" );
const AFTER: &str = "#!/usr/bin/env python3
import json, sys, time, urllib.request
got = json.load( sys.stdin )
context = got[ 'context' ]
time.sleep( 3 )
body = { name: context[ name ] for name in ( 'key' , 'request_id' , 'action_id' ) }
body |= { 'verb': 'docs.create' , 'input': { 'collection': 'a' , 'id': 'after' , 'data': { 'told': got[ 'input' ] } } }
request = urllib.request.Request( context[ 'address' ] , json.dumps( body ).encode() , { 'Content-Type': 'application/json' } )
try:
	answer = json.load( urllib.request.urlopen( request ) )
except urllib.error.HTTPError as error:
	answer = json.load( error )
json.dump( { 'result': answer } , sys.stdout )
";

pub( super ) fn repo() -> TempDir {
	let folder = TempDir::new().unwrap();
	let write = |name: &str , file: &str , text: &str| {
		let place = folder.path().join( name );
		fs::create_dir_all( &place ).unwrap();
		fs::write( place.join( file ) , text ).unwrap();
		fs::set_permissions( place.join( file ) , fs::Permissions::from_mode( 0o755 ) ).unwrap();
	};
	for ( name , config ) in [
		( "one" , "collections: {a: write, b: read}\nlambdas: [lambdas/work, lambdas/after]\n" ) ,
		( "two" , "collections: {c: write}\n" ) ,
	] {
		write( &format!( "pages/{name}" ) , "index.html" , "<!doctype html>" );
		write( &format!( "pages/{name}" ) , "config.yaml" , config );
	}
	for ( name , main ) in [ ( "work" , WORKER ) , ( "after" , AFTER ) ] {
		write( &format!( "lambdas/{name}" ) , "config.yaml" , "timeout: 60s\n" );
		write( &format!( "lambdas/{name}" ) , "main" , main );
	}
	folder
}

fn script( shell: &Shell , key: &str , verb: &str , input: &Value ) -> Value {
	let bearer = format!( "Bearer {key}" );
	let headers = [ ( "Content-Type" , "application/json" ) , ( "Authorization" , bearer.as_str() ) ];
	let body = json!( { "verb": verb , "input": input } ).to_string();
	send( &shell.host , "POST" , "/_host/api" , &headers , body.as_bytes() ).envelope()
}

pub( super ) fn jobs( shell: &Shell , who: &Browser ) -> Vec<Value> {
	let mut all = shell.ask( who , "jobs.list" , &json!( { "limit": 100 } ) );
	std::mem::take( all[ "result" ][ "items" ].as_array_mut().unwrap() )
}

fn is_over( job: &Value ) -> bool {
	[ "finished" , "failed" , "cancelled" ].contains( &job[ "state" ].as_str().unwrap() )
}

pub( super ) fn rest( shell: &Shell , who: &Browser ) {
	let started = Instant::now();
	while !jobs( shell , who ).iter().all( is_over ) {
		assert!( started.elapsed() < Duration::from_secs( 60 ) );
		sleep( Duration::from_millis( 200 ) );
	}
}

/// A callback of a job runs, and writes, after its key was stopped.
#[ test ]
fn nothing_is_called_back_for_a_stopped_key() {
	let shell = Shell::open_with( repo() );
	let ( id , key ) = shell.make( &shell.owner , json!( { "collections": { "a": true } } ) );
	let ( _ , other ) = shell.make( &shell.owner , json!( {} ) );
	script(
		&shell ,
		&key ,
		"lambdas.start" ,
		&json!( {
			"lambda": "test/lambdas/work" , "input": { "steps": [ { "sleep": 50 } ] } ,
			"callback": { "lambda": "test/lambdas/after" } ,
		}) ,
	);
	sleep( Duration::from_secs( 3 ) );
	let stopped = shell.ask( &shell.owner , "api_keys.stop" , &json!( { "id": id } ) );
	assert_eq!( stopped[ "error" ] , Value::Null );
	sleep( Duration::from_secs( 1 ) );
	rest( &shell , &shell.owner );
	let doc = script( &shell , &other , "docs.get" , &json!( { "collection": "a" , "id": "after" } ) );
	assert_eq!( doc[ "error" ][ "code" ] , "not_found" , "written after the stop" );
}

/// A stream of a job that a key follows after it was stopped.
#[ test ]
fn a_stopped_key_follows_nothing() {
	let shell = Shell::open_with( repo() );
	let ( _ , first ) = shell.make( &shell.owner , json!( {} ) );
	let ( id , key ) = shell.make( &shell.owner , json!( {} ) );
	let started = script(
		&shell ,
		&first ,
		"lambdas.start" ,
		&json!( {
			"lambda": "test/lambdas/work" ,
			"input": { "steps": [ { "sleep": 9 } , { "say": "late" } , { "sleep": 2 } ] } ,
		}) ,
	);
	let job = started[ "job" ].as_str().unwrap_or_else( || panic!( "{started}" ) ).to_owned();
	let line = Line::connect_from( &shell.host , &[] ).unwrap();
	line.ask( &shell.host , &[] , &opening( &json!( { "key": key } ) ) );
	let body = json!( { "verb": "lambdas.follow" , "input": { "id": job } } ).to_string();
	let ( _ , message ) = line.seal( &with_key( &body , &key ) );
	let mut connection = Connection::open( &shell.host );
	let head = format!(
		"POST /_host/sealed-stream HTTP/1.1\r\nHost: lambda.example.com\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\n\r\n" ,
		message.len()
	);
	connection.write( &[ head.as_bytes() , &message ].concat() );
	let stream = connection.stream();
	stream.set_read_timeout( Some( Duration::from_millis( 500 ) ) ).unwrap();
	let mut read = |time: u64| {
		let ( started , mut got , mut is_closed ) = ( Instant::now() , Vec::new() , false );
		let mut part = [ 0; 4096 ];
		while started.elapsed() < Duration::from_secs( time ) && !is_closed {
			match stream.read( &mut part ) {
				Ok( 0 ) => is_closed = true ,
				Ok( size ) => got.extend_from_slice( &part[ ..size ] ) ,
				Err( _ ) => {}
			}
		}
		( String::from_utf8_lossy( &got ).matches( "data: " ).count() , is_closed , got.len() )
	};
	assert!( read( 3 ).0 > 0 , "it follows at first" );
	let stopped = shell.ask( &shell.owner , "api_keys.stop" , &json!( { "id": id } ) );
	assert_eq!( stopped[ "error" ] , Value::Null );
	let after = read( 10 );
	assert_eq!( after.0 , 0 , "events after the stop" );
}

pub( super ) fn save( shell: &Shell , key: &str , name: &str , more: &Value ) -> Timestamp {
	let mut input = json!( { "name": name , "lambda": "test/lambdas/work" , "collections": {} } );
	input.as_object_mut().unwrap().extend( more.as_object().unwrap().clone() );
	let made = script( shell , key , "schedules.save" , &input );
	made[ "result" ][ "next_at" ].as_str().unwrap_or_else( || panic!( "{made}" ) ).parse().unwrap()
}

/// The clock of the host is days behind for a while, as with an empty battery, and is set right.
#[ test ]
fn a_clock_that_was_behind_repeats_nothing() {
	let shell = Shell::open_with( repo() );
	let ( _ , key ) = shell.make( &shell.owner , json!( {} ) );
	let at = save( &shell , &key , "Daily" , &json!( { "cron": "0 9 * * *" , "zone": "UTC" } ) );
	shell.host.schedules.round( at );
	rest( &shell , &shell.owner );
	assert_eq!( jobs( &shell , &shell.owner ).len() , 1 );
	shell.host.schedules.round( at - SignedDuration::from_hours( 24 * 10 ) );
	shell.host.schedules.round( at + SignedDuration::from_mins( 30 ) );
	rest( &shell , &shell.owner );
	assert_eq!( jobs( &shell , &shell.owner ).len() , 1 , "the same 9:00 ran twice" );
}

/// 50 of somebody who has no room keep those of others from running.
#[ test ]
fn those_that_stay_due_hold_up_no_others() {
	let shell = Shell::open_with( repo() );
	let ( ada , account ) = shell.person( "Ada" , Role::User );
	let limits = json!( { "running": 1 , "queue": 1 } );
	shell.ask(
		&shell.owner ,
		"members.set_limits" ,
		&json!( { "account": account , "limits": limits } ) ,
	);
	let ( _ , hers ) = shell.make( &ada , json!( {} ) );
	let ( _ , key ) = shell.make( &shell.owner , json!( {} ) );
	let mut last = Timestamp::now();
	for at in 0..50 {
		last = save( &shell , &hers , &format!( "s{at}" ) , &json!( { "cron": "* * * * *" } ) );
	}
	for _ in 0..2 {
		script(
			&shell ,
			&hers ,
			"lambdas.start" ,
			&json!( {
				"lambda": "test/lambdas/work" , "input": { "steps": [ { "sleep": 40 } ] } ,
			}) ,
		);
		sleep( Duration::from_secs( 1 ) );
	}
	let at = save( &shell , &key , "Mine" , &json!( { "cron": "* * * * *" } ) );
	let at = at.max( last ) + SignedDuration::from_mins( 1 );
	for more in 0..5 {
		shell.host.schedules.round( at + SignedDuration::from_mins( more ) );
	}
	let mine = script( &shell , &key , "schedules.list" , &json!( {} ) );
	assert!( mine[ "result" ][ "items" ][ 0 ][ "job" ].is_string() , "5 minutes, and it never ran" );
}
