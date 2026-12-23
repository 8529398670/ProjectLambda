//! Lambdas that call lambdas, and what they can do besides docs: locks, secrets, logs, and
//! requests that are made twice.

use std::fs;
use std::path::Path;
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
		"collections: {a: write, b: read}\nlambdas: [lambdas/one, lambdas/flaky, lambdas/leaky]\n" ,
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
	] {
		let place = format!( "lambdas/{name}" );
		write( &place , "config.yaml" , &format!( "{config}timeout: 30s\n" ) );
		write( &place , "main" , MAIN );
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
		} );
		let host = finish( host );
		let id = *host.people.instance_names().values().next().unwrap();
		let instance = host.people.instance( id ).unwrap();
		for name in [ "a" , "b" , "c" , "d" , "e" ] {
			let text = format!( "name: {name}\nnew_docs: {{encryption: host-readable}}\n" );
			instance.collections.add( &text , &instance.database ).unwrap();
		}
		let app = "name: Test\nslug: test\nicon: check\npages: {/: test/pages/start}\n";
		host.apps.add( app ).unwrap().unwrap();
		let file = find( &host.folder.path().join( "data/instances" ) );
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
			answer = answer[ "result" ][ "answers" ][ 0 ].take();
		}
		let answers = answer[ "result" ][ "answers" ].as_array().cloned();
		answers.unwrap_or_else( || panic!( "{answer}" ) )
	}
}

/// The settings of the one instance.
fn find( folder: &Path ) -> std::path::PathBuf {
	let mut found = fs::read_dir( folder ).unwrap();
	found.next().unwrap().unwrap().path().join( "config.yaml" )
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
		} );
		while !code( &page.send( &get ) ).is_empty() {
			thread::sleep( Duration::from_millis( 20 ) );
		}
		let fast = page.through( &[ "one" ] , &[ take( 0 ) , take( 10 ) , save( "fast" ) ] );
		assert_eq!( codes( fast ) , [ "lock_taken" , "" , "" ] );
		assert_eq!( slow.join().unwrap() , [ "" , "" , "lock_lost" , "lock_lost" ] );
	} );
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
	} );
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
			} );
		}
	} );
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
	} );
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
