//! Lambdas that call lambdas, and what they can do besides docs: locks, secrets, logs, and
//! requests that are made twice.

use std::fs;
use std::slice::from_ref;
use std::thread;
use std::time::Duration;

use serde_json::{ Value , json };
use tempfile::TempDir;

use super::line::with_key;
use super::sign_in::{ Browser , finish };
use super::{ HOME , Host , Setup };
use crate::log::tests::LINES;

const MAIN: &str = include_str!( "../../../tests/browser/repo/lambdas/docs/main" );
const SECRET: &str = "hunter-\\\"22";

/// Takes back what another lambda did outside. It notes what it got in a doc, and fails as long as
/// there is a doc that says so.
const TAKER: &str = r#"#!/usr/bin/env python3
import json
import sys
import urllib.error
import urllib.request

got = json.load( sys.stdin )
context = got[ "context" ]

def ask( verb , data ):
	body = { name: context[ name ] for name in ( "key" , "request_id" , "action_id" ) }
	body.update( { "verb": verb , "input": { "collection": "a" , **data } } )
	request = urllib.request.Request( context[ "address" ] , data=json.dumps( body ).encode() , headers={ "Content-Type": "application/json" } )
	try:
		with urllib.request.urlopen( request ) as answer:
			return json.load( answer )
	except urllib.error.HTTPError:
		return None

if ask( "docs.get" , { "id": "broken" } ):
	sys.exit( 1 )
sent = got[ "input" ]
fields = { "direction": sent[ "direction" ] , "input": sent[ "input" ][ "to" ] , "result": len( sent[ "result" ][ "answers" ] ) }
ask( "docs.set" , { "id": "noted" , "fields": fields , "create": True } )
json.dump( { "result": None } , sys.stdout )
"#;

/// A repo whose lambdas each reach other things. Every one of them does what `lambdas/docs` in
/// the test repo does.
fn repo() -> TempDir {
	let folder = TempDir::new().unwrap();
	let write = |name: &str , file: &str , text: &str| {
		let place = folder.path().join( name );
		fs::create_dir_all( &place ).unwrap();
		fs::write( place.join( file ) , text ).unwrap();
	};
	write( "pages/start" , "index.html" , "<!doctype html>" );
	write(
		"pages/start" ,
		"config.yaml" ,
		"collections: {a: write, b: read}\nlambdas: [lambdas/one, lambdas/flaky, lambdas/leaky, lambdas/mail]\n" ,
	);
	for ( name , config ) in [
		(
			"one" ,
			"collections: {b: write, c: write}\nlambdas: [lambdas/two]\nsecrets: [shop, none]\n" ,
		) ,
		( "two" , "collections: {d: read}\nlambdas: [lambdas/three]\nsecrets: [shop]\n" ) ,
		( "three" , "collections: {a: read, e: write}\nlambdas: [lambdas/three]\n" ) ,
		( "flaky" , "collections: {a: write}\nretries: 2\n" ) ,
		( "leaky" , "secrets: [shop]\n" ) ,
		( "mail" , "undo: lambdas/unmail\n" ) ,
		( "unmail" , "" ) ,
	] {
		let place = format!( "lambdas/{name}" );
		write( &place , "config.yaml" , &format!( "{config}timeout: 30s\n" ) );
		write( &place , "main" , if name == "unmail" { TAKER } else { MAIN } );
		let main = folder.path().join( place ).join( "main" );
		use std::os::unix::fs::PermissionsExt as _;
		fs::set_permissions( main , fs::Permissions::from_mode( 0o755 ) ).unwrap();
	}
	folder
}

/// A page of that repo, opened.
struct Page {
	host: Host ,
	browser: Browser ,
	key: String ,
	_repo: TempDir ,
}

impl Page {
	fn open() -> Self {
		let repo = repo();
		let host = Host::start_from( Setup::WithLambdas , repo.path() , |settings| {
			settings.locks_last = Duration::from_secs( 2 );
		});
		let host = finish( host );
		let id = *host.people.instance_names().values().next().unwrap();
		let instance = host.people.instance( id ).unwrap();
		for name in [ "a" , "b" , "c" , "d" , "e" ] {
			let text = format!( "name: {name}\nnew_docs: {{encryption: host-readable}}\n" );
			instance.collections.add( &text , &instance.database ).unwrap();
		}
		let app = "name: Test\nslug: test\nicon: check\npages: {/: test/pages/start}\n";
		host.apps.add( app ).unwrap().unwrap();
		let file = host.folder.path().join( format!( "data/instances/{id}/config.yaml" ) );
		let secrets = format!(
			"{}secrets:\n  shop:\n    value: \"{SECRET}\"\n    \
				lambdas: [test/lambdas/one, test/lambdas/leaky]\n" ,
			fs::read_to_string( &file ).unwrap()
		);
		fs::write( file , secrets ).unwrap();
		drop( instance );
		Self::of( host.restart( repo.path() ) , repo )
	}

	fn of( host: Host , repo: TempDir ) -> Self {
		let browser = Browser::signed_in( &host );
		let opened =
			browser.send( &host , HOME , "session.open_page" , &json!( { "path": "/test" } ) );
		let key = opened.envelope()[ "result" ][ "key" ].as_str().unwrap().to_owned();
		Self { host , browser , key , _repo: repo }
	}

	fn restart( self ) -> Self {
		let host = self.host.restart( self._repo.path() );
		Self::of( host , self._repo )
	}

	fn send( &self , request: &Value ) -> Value {
		let body = with_key( &request.to_string() , &self.key );
		self.browser.ask( &self.host , &[ ( "Origin" , HOME ) ] , &body ).envelope()
	}

	/// Calls a lambda, that calls the next one, and so on. The last one sends the requests.
	fn through( &self , names: &[ &str ] , requests: &[ Value ] ) -> Vec<Value> {
		let ( first , rest ) = names.split_first().unwrap();
		let mut inner = json!( requests );
		for name in rest.iter().rev() {
			inner = json!( [ call( name , &inner ) ] );
		}
		let mut answer = self.send( &call( first , &inner ) );
		for _ in rest {
			assert_eq!( answer[ "error" ] , Value::Null , "{names:?}" );
			answer = answer[ "result" ][ "answers" ][ 0 ].take();
		}
		let answers = answer[ "result" ][ "answers" ].as_array().cloned();
		answers.unwrap_or_else( || panic!( "{answer}" ) )
	}
}

fn call( name: &str , requests: &Value ) -> Value {
	let input =
		json!( { "lambda": format!( "lambdas/{name}" ) , "input": { "requests": requests } } );
	json!( { "verb": "lambdas.call" , "input": input } )
}

fn code( answer: &Value ) -> String {
	answer[ "error" ][ "code" ].as_str().unwrap_or( "" ).to_owned()
}

/// Reads and then writes in a collection.
fn access( page: &Page , names: &[ &str ] , collection: &str ) -> &'static str {
	let list = json!( { "verb": "docs.list" , "input": { "collection": collection } } );
	let create =
		json!( { "verb": "docs.create" , "input": { "collection": collection , "data": {} } } );
	let codes: Vec<_> = page.through( names , &[ list , create ] ).iter().map( code ).collect();
	match [ &*codes[ 0 ] , &*codes[ 1 ] ] {
		[ "" , "" ] => "write" ,
		[ "" , "not_allowed" ] => "read" ,
		[ "not_listed" , "not_listed" ] => "" ,
		_ => panic!( "{codes:?}" ) ,
	}
}

#[ test ]
fn who_reaches_what() {
	let page = Page::open();
	let one: &[ _ ] = &[ "one" ];
	let two: &[ _ ] = &[ "one" , "two" ];
	let three: &[ _ ] = &[ "one" , "two" , "three" ];
	for ( names , collection , want , rule ) in [
		( one , "a" , "write" , "what the page can do, the lambda can" ) ,
		( one , "b" , "write" , "the lambda's own list allows more" ) ,
		( one , "c" , "write" , "only the lambda lists it" ) ,
		( one , "d" , "" , "only the lambda that it calls lists it" ) ,
		( two , "a" , "write" , "the page's go on" ) ,
		( two , "c" , "write" , "and so do those of the lambda above" ) ,
		( two , "d" , "read" , "its own" ) ,
		( two , "e" , "" , "nothing comes from below" ) ,
		( three , "a" , "write" , "its own list takes nothing away" ) ,
		( three , "d" , "read" , "the wider access of all, which is to read" ) ,
		( three , "e" , "write" , "its own, below two others" ) ,
	] {
		assert_eq!( access( &page , names , collection ) , want , "{names:?} {collection}: {rule}" );
	}

	let secret = json!( { "verb": "secrets.get" , "input": { "name": "shop" } } );
	let none = json!( { "verb": "secrets.get" , "input": { "name": "none" } } );
	let to = |name: &str| call( name , &json!( [] ) );
	for ( names , request , want , rule ) in [
		( one , &secret , "" , "both lists have it" ) ,
		( one , &none , "no_secret" , "there is none" ) ,
		( two , &secret , "secret_not_allowed" , "the instance does not name this lambda" ) ,
		( three , &secret , "secret_not_allowed" , "the lambda above does not pass it on" ) ,
		( one , &to( "two" ) , "" , "it lists it" ) ,
		( one , &to( "one" ) , "not_listed" , "only the page lists it" ) ,
		( two , &to( "two" ) , "not_listed" , "only the lambda above lists it" ) ,
	] {
		assert_eq!( code( &page.through( names , from_ref( request ) )[ 0 ] ) , want , "{rule}" );
	}
	let given = page.through( one , &[ secret ] );
	assert_eq!( given[ 0 ][ "result" ][ "value" ] , "hunter-\"22" );
}

#[ test ]
fn a_loop_ends() {
	let page = Page::open();
	let all = [ "one" , "two" , "three" , "three" , "three" ];
	let to = |name: &str| call( name , &json!( [] ) );
	assert_eq!( code( &page.through( &all[ ..4 ] , &[ to( "three" ) ] )[ 0 ] ) , "" );
	assert_eq!( code( &page.through( &all , &[ to( "three" ) ] )[ 0 ] ) , "too_deep" );
}

#[ test ]
fn a_slow_lambda_cannot_save_after_its_lock_went() {
	let page = Page::open();
	let take = |wait: u64| json!( { "verb": "locks.take" , "input": { "collection": "a" , "name": "x" , "wait": wait } } );
	let save = |by: &str| {
		let input =
			json!( { "collection": "a" , "id": "x" , "data": { "by": by } , "create": true } );
		json!( { "verb": "docs.replace" , "input": input , "with_lock": true } )
	};
	let renew = json!( { "verb": "locks.renew" , "input": {} , "with_lock": true } );
	let get = json!( { "verb": "docs.get" , "input": { "collection": "a" , "id": "x" } } );
	let codes = |answers: Vec<Value>| answers.iter().map( code ).collect::<Vec<_>>();
	thread::scope( |scope| {
		// A lock lasts two seconds here.
		let slow = scope.spawn( || {
			let sleep = json!( { "sleep": 5 } );
			codes( page.through( &[ "one" ] , &[ take( 0 ) , save( "slow" ) , sleep , save( "late" ) , renew ] ) )
		});
		while !code( &page.send( &get ) ).is_empty() {
			thread::sleep( Duration::from_millis( 20 ) );
		}
		let fast = page.through( &[ "one" ] , &[ take( 0 ) , take( 10 ) , save( "fast" ) ] );
		assert_eq!( codes( fast ) , [ "lock_taken" , "" , "" ] );
		assert_eq!( slow.join().unwrap() , [ "" , "" , "lock_lost" , "lock_lost" ] );
	});
	let doc = page.send( &get );
	assert_eq!( doc[ "result" ][ "data" ] , json!( { "by": "fast" } ) );

	// Numbers go on after a restart, so that an old one is never good again.
	let number =
		|page: &Page| page.through( &[ "one" ] , &[ take( 0 ) ] )[ 0 ][ "result" ][ "number" ].as_u64().unwrap();
	let before = number( &page );
	// It was given back when its call ended.
	assert_eq!( number( &page ) , before + 1 );
	assert!( number( &page.restart() ) > before + 1 );
}

#[ test ]
fn no_secret_gets_into_a_log() {
	let page = Page::open();
	let read = json!( [ { "verb": "secrets.get" , "input": { "name": "shop" } } ] );
	let write = json!( {
		"verb": "logs.write" ,
		"input": { "message": "It is hunter-\"22" , "fields": { "key": "hunter-\"22" } } ,
	});
	let input = json!( { "requests": [ read[ 0 ] , write ] , "say": true } );
	let call = json!( { "verb": "lambdas.call" , "input": { "lambda": "lambdas/leaky" , "input": input } } );
	let answer = page.send( &call );
	assert_eq!( answer[ "result" ][ "answers" ][ 1 ][ "result" ][ "kept" ] , true );
	let lines = page.host.logs.all();
	let text = format!( "{lines:?}" );
	assert!( !text.contains( "hunter" ) && text.matches( "[secret]" ).count() == 3 , "{text}" );
	let id = answer[ "request_id" ].as_str().unwrap();
	assert!( lines.iter().all( |( _ , line )| line.request.to_string() == id ) );
	let host = LINES.lock().unwrap();
	assert!( host.iter().any( |line| line.contains( id ) && line.contains( "[secret]" ) ) );
	assert!( !host.iter().any( |line| line.contains( "hunter-" ) ) );
}

#[ test ]
fn a_repeat_is_done_once() {
	let page = Page::open();
	let doc = |verb: &str , more: Value , key: &str| {
		let mut input = more;
		input[ "collection" ] = "a".into();
		input[ "id" ] = "n".into();
		json!( { "verb": verb , "input": input , "idempotency_key": key } )
	};
	page.send( &doc( "docs.create" , json!( { "data": { "n": 0 } } ) , "make" ) );
	let add =
		|by: i64 , key: &str| doc( "docs.add_to_number" , json!( { "field": "n" , "by": by } ) , key );
	let value = |page: &Page| {
		let doc = page
			.send( &json!( { "verb": "docs.get" , "input": { "collection": "a" , "id": "n" } } ) );
		doc[ "result" ][ "data" ][ "n" ].as_i64().unwrap()
	};
	let first = page.send( &add( 1 , "k" ) );
	assert_eq!( code( &first ) , "" );
	assert_eq!( page.send( &add( 1 , "k" ) )[ "result" ] , first[ "result" ] );
	assert_eq!( code( &page.send( &add( 2 , "k" ) ) ) , "other_request" );
	assert_eq!( value( &page ) , 1 );
	page.send( &add( 1 , "other" ) );
	assert_eq!( value( &page ) , 2 );

	// Many at once: one of them does it, and the others hear so or that it still runs.
	thread::scope( |scope| {
		for _ in 0..8 {
			scope.spawn( || {
				let code = code( &page.send( &add( 1 , "many" ) ) );
				assert!( [ "" , "still_running" ].contains( &&*code ) , "{code}" );
			});
		}
	});
	assert_eq!( value( &page ) , 3 );

	// A call of a lambda too, and its key is another one than the same key of the page.
	let inner = add( 1 , "k" );
	let mut lambda = call( "one" , &json!( [ inner , { "sleep": 1 } ] ) );
	lambda[ "idempotency_key" ] = "lambda".into();
	thread::scope( |scope| {
		let running = scope.spawn( || page.send( &lambda ) );
		thread::sleep( Duration::from_millis( 500 ) );
		assert_eq!( code( &page.send( &lambda ) ) , "still_running" );
		let given = running.join().unwrap();
		assert_eq!( page.send( &lambda )[ "result" ] , given[ "result" ] );
	});
	assert_eq!( value( &page ) , 4 );

	// All of that is still so after a restart.
	let page = page.restart();
	assert_eq!( page.send( &add( 1 , "k" ) )[ "result" ] , first[ "result" ] );
	assert_eq!( code( &page.send( &lambda ) ) , "" );
	assert_eq!( value( &page ) , 4 );
}

#[ test ]
fn a_call_that_failed_runs_again() {
	let page = Page::open();
	let add = |id: &str| {
		let input =
			json!( { "collection": "a" , "id": id , "fields": { "n": 1 } , "create": true } );
		json!( { "verb": "docs.set" , "input": input } )
	};
	let run = |id: &str , below: u64| {
		let input = json!( { "requests": [ add( id ) ] , "fail_below": below } );
		page.send(
			&json!( { "verb": "lambdas.call" , "input": { "lambda": "lambdas/flaky" , "input": input } } ) ,
		)
	};
	let good = run( "good" , 3 );
	assert_eq!( good[ "result" ][ "answers" ][ 0 ][ "result" ][ "revision" ] , 3 , "{good}" );
	// Two more tries are all that it gets.
	assert_eq!( code( &run( "bad" , 9 ) ) , "lambda_failed" );
	assert_eq!( code( &run( "bad" , 4 ) ) , "" );
}

#[ test ]
fn what_a_lambda_did_outside_goes_back() {
	let page = Page::open();
	let outside = json!( { "verb": "run.outside" , "input": {} } );
	let set = |id: &str , n: u64| {
		let input =
			json!( { "collection": "a" , "id": id , "fields": { "n": n } , "create": true } );
		json!( { "verb": "docs.set" , "input": input } )
	};
	let get = |id: &str| {
		let doc = page
			.send( &json!( { "verb": "docs.get" , "input": { "collection": "a" , "id": id } } ) );
		doc[ "result" ][ "data" ].clone()
	};
	let take = |direction: &str| {
		page.send( &json!( { "verb": format!( "actions.{direction}" ) , "input": {} } ) )
	};

	let input = json!( { "to": "someone" , "requests": [ outside , set( "x" , 1 ) ] } );
	let sent = page.send(
		&json!( { "verb": "lambdas.call" , "input": { "lambda": "lambdas/mail" , "input": input } } ) ,
	);
	assert_eq!( code( &sent ) , "" , "{sent}" );
	let noted =
		|direction: &str| json!( { "direction": direction , "input": "someone" , "result": 2 } );

	// If it fails, all of it stays, and the next press tries again. Someone else made that doc.
	let id = *page.host.people.instance_names().values().next().unwrap();
	let instance = page.host.people.instance( id ).unwrap();
	let ids = |bucket| instance.database.view( |tx| tx.all::<Value>( bucket ) ).unwrap().len();
	let parts = ids( crate::store::ACTION_PARTS );
	page.through( &[ "one" ] , &[ outside.clone() , set( "broken" , 1 ) ] );
	assert_eq!( code( &take( "undo" ) ) , "cannot_undo" );
	assert_eq!( code( &take( "undo" ) ) , "lambda_failed" );
	assert_eq!( get( "x" ) , json!( { "n": 1 } ) );
	assert_eq!( ids( crate::store::ACTION_PARTS ) , parts + 1 );
	drop( instance );

	// It runs once for each direction, and what it saves is not in its own way.
	for verb in [ "docs.delete" , "docs.purge" ] {
		page.send( &json!( { "verb": verb , "input": { "collection": "a" , "id": "broken" } } ) );
	}
	for _ in 0..2 {
		let undone = take( "undo" );
		assert_eq!( code( &undone ) , "" , "{undone}" );
		assert_eq!( ( get( "x" ) , get( "noted" ) ) , ( Value::Null , noted( "undo" ) ) );
		let done = take( "redo" );
		assert_eq!( code( &done ) , "" , "{done}" );
		assert_eq!( ( get( "x" ) , get( "noted" ) ) , ( json!( { "n": 1 } ) , noted( "redo" ) ) );
	}

	// One that names none cannot be taken back. The next press is about what was before it.
	page.send( &set( "before" , 1 ) );
	page.through( &[ "one" ] , &[ outside , set( "after" , 1 ) ] );
	assert_eq!( code( &take( "undo" ) ) , "cannot_undo" );
	assert_eq!( code( &take( "undo" ) ) , "" );
	assert_eq!( ( get( "before" ) , get( "after" ) ) , ( Value::Null , json!( { "n": 1 } ) ) );
}

#[ test ]
fn where_only_lambdas_write_one_of_them_takes_it_back() {
	let page = Page::open();
	let id = *page.host.people.instance_names().values().next().unwrap();
	let instance = page.host.people.instance( id ).unwrap();
	let change = |writers: &str| {
		let old = instance.collections.find( "a" ).unwrap();
		let text = format!(
			"name: a\nnew_docs: {{encryption: host-readable, seen_by: maker}}\nwritten_by: [{writers}]\n"
		);
		instance.collections.change( &old , &text , &instance.database ).unwrap().unwrap();
	};
	let set = json!( { "verb": "docs.set" , "input": { "collection": "a" , "id": "x" , "fields": { "n": 1 } , "create": true } } );
	let run = || {
		let input = json!( { "to": "someone" , "requests": [ set ] } );
		page.send(
			&json!( { "verb": "lambdas.call" , "input": { "lambda": "lambdas/mail" , "input": input } } ) ,
		)
	};
	let has = |id: &str| {
		let get = json!( { "verb": "docs.get" , "input": { "collection": "a" , "id": id } } );
		page.send( &get )[ "result" ][ "data" ].clone()
	};
	let undo = || code( &page.send( &json!( { "verb": "actions.undo" , "input": {} } ) ) );

	// The lambda that takes it back is not listed, so nothing can.
	change( "test/lambdas/mail" );
	assert_eq!( code( &run() ) , "" );
	assert_eq!( has( "x" ) , json!( { "n": 1 } ) );
	assert_eq!( undo() , "cannot_undo" );
	// A page writes nothing there, and neither does a lambda that the listed one calls.
	assert_eq!( code( &page.send( &set ) ) , "only_lambdas" );
	let through = page.through( &[ "one" ] , std::slice::from_ref( &set ) );
	assert!( format!( "{through:?}" ).contains( "only_lambdas" ) , "{through:?}" );

	// With both listed the host asks that one, and leaves what the first did to it.
	change( "test/lambdas/mail, test/lambdas/unmail" );
	assert_eq!( code( &run() ) , "" );
	assert_eq!( undo() , "" );
	assert_eq!( has( "x" ) , json!( { "n": 1 } ) );
	assert_eq!( has( "noted" )[ "direction" ] , "undo" );
}
