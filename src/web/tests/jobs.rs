//! Jobs: how they are started, seen, stopped, and what is left of them after a stop of the host.

use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::sync::Arc;
use std::thread::sleep;
use std::time::{ Duration , Instant };

use serde_json::{ Value , json };
use tempfile::TempDir;

use super::line::with_key;
use super::sign_in::{ Browser , finish , secret_of };
use super::{ HOME , Host , Setup };
use crate::config::Settings;
use crate::encryption::Key;
use crate::runner::Runner;
use crate::store::{ JOB_DATA , JOBS };

const WORKER: &str = include_str!( "../../../tests/browser/repo/lambdas/worker/main" );
const HOOK: &str = include_str!( "../../../tests/browser/repo/lambdas/hook/main" );
const STAY: &str = include_str!( "../../../tests/always/lambdas/stay/main" );
const STAY_JS: &str = include_str!( "../../../tests/always/lambdas/stay-js/main.js" );
const DEAF: &str = "#!/bin/sh\nexec sleep 600\n";

/// A page and its jobs. The other page is of the same repo, and lists fewer lambdas.
pub struct Page {
	pub host: Host ,
	pub browser: Browser ,
	key: String ,
	repo: TempDir ,
}

fn repo() -> TempDir {
	let folder = TempDir::new().unwrap();
	let write = |name: &str , file: &str , text: &str| {
		let place = folder.path().join( name );
		fs::create_dir_all( &place ).unwrap();
		fs::write( place.join( file ) , text ).unwrap();
		if file == "main" {
			fs::set_permissions( place.join( file ) , fs::Permissions::from_mode( 0o755 ) ).unwrap();
		}
	};
	for ( name , config ) in [
		(
			"start" ,
			"collections: {a: write}\nlambdas: [lambdas/work, lambdas/only, lambdas/deaf, lambdas/hook, lambdas/long, lambdas/stay]\n" ,
		) ,
		( "same" , "collections: {a: write}\nlambdas: [lambdas/work]\n" ) ,
		( "less" , "lambdas: [lambdas/work]\n" ) ,
	] {
		write( &format!( "pages/{name}" ) , "index.html" , "<!doctype html>" );
		write( &format!( "pages/{name}" ) , "config.yaml" , config );
	}
	for ( name , config , main ) in [
		( "work" , "lambdas: [lambdas/work, lambdas/long]\nretries: 1\n" , WORKER ) ,
		( "long" , "jobs_only: true\nmax_run: 20s\nlambdas: [lambdas/work]\n" , WORKER ) ,
		( "only" , "jobs_only: true\nmax_run: 1s\n" , WORKER ) ,
		( "deaf" , "" , DEAF ) ,
		( "hook" , "lambdas: [lambdas/work]\n" , HOOK ) ,
	] {
		write( &format!( "lambdas/{name}" ) , "config.yaml" , &format!( "{config}timeout: 30s\n" ) );
		write( &format!( "lambdas/{name}" ) , "main" , main );
	}
	let stay = "run: always\ncollections: {a: write}\n";
	write( "lambdas/stay-js" , "config.yaml" , stay );
	write( "lambdas/stay-js" , "main.js" , STAY_JS );
	for name in [ "stay" , "stay-too" , "stay-big" , "stay-c" , "stay-d" ] {
		let more = if name == "stay-big" { "memory: 900MB\n" } else { "" };
		write( &format!( "lambdas/{name}" ) , "config.yaml" , &format!( "{stay}{more}" ) );
		write( &format!( "lambdas/{name}" ) , "main" , STAY );
	}
	folder
}

impl Page {
	pub fn open() -> Self {
		Self::open_with( |_| {} )
	}

	pub fn open_with( change: impl FnOnce( &mut Settings ) ) -> Self {
		Self::open_on( change , None )
	}

	pub fn open_on( change: impl FnOnce( &mut Settings ) , runner: Option<Arc<dyn Runner>> ) -> Self {
		let ( repo , folder ) = ( repo() , Arc::new( TempDir::new().unwrap() ) );
		let mut settings = super::settings( &folder );
		settings.note_size = 1000;
		change( &mut settings );
		let setup = Setup::WithLambdas;
		let host = Host::start_on( folder , settings , Key::random() , setup , repo.path() , runner );
		let host = finish( host );
		let id = *host.people.instance_names().values().next().unwrap();
		let instance = host.people.instance( id ).unwrap();
		let text = "name: a\nnew_docs: {encryption: host-readable}\n";
		instance.collections.add( text , &instance.database ).unwrap();
		let pages = "{/: test/pages/start, /same: test/pages/same, /less: test/pages/less}";
		let app = format!( "name: Test\nslug: test\nicon: check\npages: {pages}\n" );
		host.apps.add( &app ).unwrap().unwrap();
		drop( instance );
		Self::of( host , repo )
	}

	pub fn of( host: Host , repo: TempDir ) -> Self {
		let browser = Browser::signed_in( &host );
		let key = key_of( &host , &browser , "/test" );
		Self { host , browser , key , repo }
	}

	/// Changes every job on the disk after the host has stopped, and starts it again.
	pub fn restart( mut self , change: impl Fn( &mut Value ) ) -> Self {
		self.host.stop();
		for instance in self.host.people.instances() {
			let jobs = instance.database.view( |tx| tx.all::<Value>( JOBS ) ).unwrap();
			let save = |tx: &crate::store::WriteTx| {
				for ( place , mut job ) in jobs {
					change( &mut job );
					tx.replace( JOBS , &place , &job )?;
				}
				Ok( () )
			};
			instance.database.update( save ).unwrap();
		}
		Self::of( self.host.restart( self.repo.path() ) , self.repo )
	}

	pub fn send_with( &self , key: &str , request: &Value ) -> Value {
		let body = with_key( &request.to_string() , key );
		self.browser.ask( &self.host , &[ ( "Origin" , HOME ) ] , &body ).envelope()
	}

	pub fn send( &self , verb: &str , input: &Value ) -> Value {
		self.send_with( &self.key , &json!( { "verb": verb , "input": input } ) )
	}

	pub fn start( &self , lambda: &str , steps: &Value ) -> String {
		let input = json!( { "lambda": lambda , "input": { "steps": steps } } );
		let answer = self.send( "lambdas.start" , &input );
		assert_eq!( answer[ "status" ] , 202 , "{answer}" );
		answer[ "job" ].as_str().unwrap().to_owned()
	}

	pub fn of_job( &self , verb: &str , id: &str ) -> Value {
		self.send( verb , &json!( { "id": id } ) )
	}

	pub fn status( &self , id: &str ) -> Value {
		self.of_job( "lambdas.status" , id )[ "result" ].take()
	}

	/// Waits until a job is in one of these states.
	pub fn wait( &self , id: &str , states: &[ &str ] ) -> Value {
		let started = Instant::now();
		loop {
			let status = self.status( id );
			if states.contains( &status[ "state" ].as_str().unwrap_or_default() ) {
				return status;
			}
			assert!( started.elapsed() < Duration::from_secs( 40 ) , "{status}" );
			sleep( Duration::from_millis( 30 ) );
		}
	}

	pub fn wait_for_progress( &self , id: &str ) {
		let started = Instant::now();
		while self.status( id )[ "progress" ].is_null() {
			assert!( started.elapsed() < Duration::from_secs( 40 ) );
			sleep( Duration::from_millis( 30 ) );
		}
	}
}

pub fn key_of( host: &Host , browser: &Browser , path: &str ) -> String {
	let opened = browser.send( host , HOME , "session.open_page" , &json!( { "path": path } ) );
	opened.envelope()[ "result" ][ "key" ].as_str().unwrap().to_owned()
}

fn progress( done: f64 ) -> Value {
	json!( { "verb": "run.progress" , "input": { "done": done , "text": "half" } } )
}

pub fn code( envelope: &Value ) -> &str {
	envelope[ "error" ][ "code" ].as_str().unwrap_or( "" )
}

#[ test ]
fn from_start_to_end() {
	let page = Page::open();
	let steps = json!( [
		{ "say": "hello" } , progress( 0.5 ) ,
		{ "verb": "run.save" , "input": { "note": { "at": 3 } } } ,
		{ "verb": "logs.write" , "input": { "level": "info" , "message": "written" } } ,
		{ "verb": "run.cancelled" } ,
	]);
	let input = json!( {
		"lambda": "lambdas/work" ,
		"input": { "steps": steps } ,
		"about": [ { "collection": "a" , "id": "one" } , { "collection": "a" , "id": "one" } ] ,
	});
	let id = page.send( "lambdas.start" , &input )[ "job" ].as_str().unwrap().to_owned();
	let done = page.wait( &id , &[ "finished" , "failed" ] );
	assert_eq!(
		( &done[ "state" ] , &done[ "try" ] , &done[ "code" ] ) ,
		( &json!( "finished" ) , &json!( 1 ) , &Value::Null )
	);
	assert_eq!( done[ "progress" ] , json!( { "done": 0.5 , "text": "half" } ) );
	assert_eq!( done[ "about" ] , json!( [ { "collection": "a" , "id": "one" } ] ) );
	let result = page.of_job( "lambdas.result" , &id )[ "result" ][ "value" ].take();
	assert_eq!( result[ "job" ] , json!( { "id": id , "try": 1 , "note": null } ) );
	let answers = result[ "answers" ].as_array().unwrap();
	assert!( answers.iter().all( |answer| code( answer ).is_empty() ) , "{answers:?}" );
	assert_eq!( answers[ 3 ][ "result" ] , json!( { "cancelled": false , "reason": null } ) );
	assert!( answers.iter().all( |answer| answer[ "request_id" ] == *id ) );

	let log = page.of_job( "lambdas.log" , &id )[ "result" ].take();
	let lines: Vec<_> = log[ "lines" ]
		.as_array()
		.unwrap()
		.iter()
		.map( |line| ( line[ "level" ].as_str().unwrap() , line[ "text" ].as_str().unwrap() ) )
		.collect();
	assert_eq!( lines , [ ( "output" , "hello" ) , ( "info" , "written" ) ] );
	assert_eq!( log[ "is_cut" ] , false );

	// Its own error, and one that it may not do again.
	let id = page.start( "lambdas/work" , &json!( [ { "fail": "no_milk" } ] ) );
	assert_eq!( page.wait( &id , &[ "failed" ] )[ "code" ] , "no_milk" );
	let failed = page.of_job( "lambdas.result" , &id );
	assert_eq!( ( code( &failed ) , &failed[ "status" ] ) , ( "no_milk" , &json!( 418 ) ) );
	assert_eq!( failed[ "error" ][ "source" ] , "lambda" );
	// One that fails gets its other try, and counts it.
	let id = page.start( "lambdas/work" , &json!( [ { "crash": 1 } ] ) );
	assert_eq!( page.wait( &id , &[ "finished" , "failed" ] )[ "try" ] , 2 );

	// A lambda can say that it only runs as a job, and how long.
	let input = json!( { "lambda": "lambdas/only" , "input": { "steps": [ { "sleep": 20 } ] } } );
	let answer = page.send( "lambdas.call" , &input );
	assert_eq!( answer[ "status" ] , 202 );
	let id = answer[ "job" ].as_str().unwrap();
	assert_eq!( page.wait( id , &[ "failed" ] )[ "code" ] , "timed_out" );

	// In a call that is no job, the same does nothing.
	let steps = json!( [ progress( 1.0 ) , { "verb": "run.save" , "input": { "note": 1 } } ] );
	let input = json!( { "lambda": "lambdas/work" , "input": { "steps": steps } } );
	let answer = page.send( "lambdas.call" , &input );
	assert_eq!( answer[ "result" ][ "job" ] , Value::Null );
	assert_eq!( answer[ "result" ][ "answers" ][ 1 ][ "result" ] , json!( {} ) );
}

#[ test ]
fn who_sees_a_job() {
	let page = Page::open();
	let ids: Vec<_> = ( 0..3 ).map( |_| page.start( "lambdas/work" , &json!( [] ) ) ).collect();
	let deaf = page.start( "lambdas/deaf" , &json!( [] ) );
	let input =
		json!( { "lambda": "lambdas/work" , "about": [ { "collection": "a" , "id": "x" } ] } );
	let about = page.send( "lambdas.start" , &input )[ "job" ].as_str().unwrap().to_owned();
	let list = |key: &str , input: Value| {
		let answer = page.send_with( key , &json!( { "verb": "lambdas.jobs" , "input": input } ) );
		let items = answer[ "result" ][ "items" ].as_array().unwrap().iter();
		let ids: Vec<_> = items.map( |job| job[ "id" ].as_str().unwrap().to_owned() ).collect();
		( ids , answer[ "result" ][ "next" ].as_str().unwrap().to_owned() )
	};
	// The newest first, in parts.
	let all = [ &about , &deaf , &ids[ 2 ] , &ids[ 1 ] , &ids[ 0 ] ].map( Clone::clone );
	assert_eq!( list( &page.key , json!( {} ) ) , ( all.to_vec() , String::new() ) );
	let ( first , next ) = list( &page.key , json!( { "limit": 2 } ) );
	assert_eq!( ( first , &next ) , ( all[ ..2 ].to_vec() , &deaf ) );
	let ( rest , next ) = list( &page.key , json!( { "limit": 3 , "cursor": next } ) );
	assert_eq!( ( rest , &*next ) , ( all[ 2.. ].to_vec() , "" ) );
	let doc = json!( { "doc": { "collection": "a" , "id": "x" } } );
	assert_eq!( list( &page.key , doc ).0 , std::slice::from_ref( &about ) );

	// Another page that could have started them, but not one that reaches less.
	let same = key_of( &page.host , &page.browser , "/test/same" );
	assert_eq!( list( &same , json!( {} ) ).0 , [ &about , &ids[ 2 ] , &ids[ 1 ] , &ids[ 0 ] ].map( Clone::clone ) );
	let less = key_of( &page.host , &page.browser , "/test/less" );
	assert!( list( &less , json!( {} ) ).0.is_empty() );
	for verb in [ "status" , "result" , "cancel" , "log" , "follow" ] {
		for ( key , id ) in [
			( &less , &*ids[ 0 ] ) ,
			( &same , &deaf ) ,
			( &page.key , "x" ) ,
			( &page.key , "0b8e7c9e-5a43-4a39-9f0c-0a4b6f1f2c11" ) ,
		] {
			let request =
				json!( { "verb": format!( "lambdas.{verb}" ) , "input": { "id": id } } );
			assert_eq!( code( &page.send_with( key , &request ) ) , "no_job" , "{verb} {id}" );
		}
	}
	// The Jobs screen has all of them, and only for the one who started them.
	let id = *page.host.people.instance_names().values().next().unwrap();
	let link = page.host.people.add_test_person( id , "Kim" );
	let other = Browser::signed_in_with( &page.host , secret_of( &link.address ) );
	let screen = |browser: &Browser , verb: &str , input: &Value| {
		browser.send( &page.host , HOME , verb , input ).envelope()
	};
	let mut seen = Vec::new();
	let mut cursor = json!( "" );
	loop {
		let input = json!( { "limit": 2 , "cursor": cursor } );
		let mut part = screen( &page.browser , "jobs.list" , &input )[ "result" ].take();
		for job in part[ "items" ].as_array().unwrap() {
			assert_eq!(
				( &job[ "page" ] , &job[ "instance" ][ "id" ] ) ,
				( &json!( "test/pages/start" ) , &json!( id ) )
			);
			seen.push( job[ "id" ].as_str().unwrap().to_owned() );
		}
		cursor = part[ "next" ].take();
		if cursor == "" {
			break;
		}
	}
	assert_eq!( seen , all );
	let none = screen( &other , "jobs.list" , &json!( {} ) );
	assert_eq!( none[ "result" ][ "items" ] , json!( [] ) );
	for verb in [ "jobs.result" , "jobs.log" , "jobs.cancel" ] {
		let refused = screen( &other , verb , &json!( { "id": deaf } ) );
		assert_eq!( code( &refused ) , "no_job" , "{verb}" );
	}
	assert_eq!( code( &screen( &other , "jobs.list" , &json!( { "cursor": deaf } ) ) ) , "no_job" );
	assert_eq!( code( &screen( &page.browser , "jobs.log" , &json!( { "id": deaf } ) ) ) , "" );

	assert_eq!( code( &page.of_job( "lambdas.follow" , &ids[ 0 ] ) ) , "not_supported" );
	assert_eq!( code( &page.of_job( "lambdas.result" , &deaf ) ) , "still_running" );
	page.of_job( "lambdas.cancel" , &deaf );
}

#[ test ]
fn cancelled_jobs() {
	let page = Page::open();
	// One that listens ends by itself, and nothing that it gives after that counts.
	let id =
		page.start( "lambdas/work" , &json!( [ progress( 0.1 ) , { "until_cancelled": true } ] ) );
	page.wait_for_progress( &id );
	let started = Instant::now();
	assert_eq!( page.of_job( "lambdas.cancel" , &id )[ "status" ] , 200 );
	assert_eq!( page.wait( &id , &[ "cancelled" , "finished" , "failed" ] )[ "state" ] , "cancelled" );
	assert!( started.elapsed() < Duration::from_secs( 4 ) );
	assert_eq!( code( &page.of_job( "lambdas.result" , &id ) ) , "cancelled" );
	// Once more changes nothing.
	assert_eq!( page.of_job( "lambdas.cancel" , &id )[ "result" ][ "state" ] , "cancelled" );

	// One that does not is ended.
	let id = page.start( "lambdas/deaf" , &json!( [] ) );
	page.wait( &id , &[ "running" ] );
	let started = Instant::now();
	page.of_job( "lambdas.cancel" , &id );
	page.wait( &id , &[ "cancelled" ] );
	let took = started.elapsed();
	assert!( ( Duration::from_secs( 4 )..Duration::from_secs( 8 ) ).contains( &took ) , "{took:?}" );
}

#[ test ]
fn a_job_goes_on_after_a_stop() {
	let page = Page::open();
	let steps = json!( [
		{ "verb": "run.save" , "input": { "note": "far" } } , progress( 0.1 ) , { "until_cancelled": true } ,
	]);
	let input = json!( { "lambda": "lambdas/work" , "input": { "steps": steps } } );
	let request = json!( { "verb": "lambdas.start" , "input": input , "idempotency_key": "one" } );
	let id = page.send_with( &page.key , &request )[ "job" ].as_str().unwrap().to_owned();
	assert_eq!( page.send_with( &page.key , &request )[ "job" ] , *id );
	page.wait_for_progress( &id );

	// It was told of the stop, so it did not end for good.
	let page = page.restart( |job| {
		assert_eq!( ( &job[ "state" ] , &job[ "crashes" ] ) , ( &json!( "waiting" ) , &json!( 0 ) ) );
	});
	page.wait_for_progress( &id );
	assert_eq!( page.status( &id )[ "try" ] , 2 );
	let again = page.send_with( &page.key , &request );
	assert_eq!( ( &again[ "status" ] , &again[ "job" ] ) , ( &json!( 202 ) , &json!( id ) ) );
	page.of_job( "lambdas.cancel" , &id );
	page.wait( &id , &[ "cancelled" ] );

	// The note is there the next time.
	let steps = json!( [ { "verb": "run.save" , "input": { "note": "far" } } , { "crash": 1 } ] );
	let id = page.start( "lambdas/work" , &steps );
	page.wait( &id , &[ "finished" ] );
	let result = page.of_job( "lambdas.result" , &id );
	assert_eq!( result[ "result" ][ "value" ][ "job" ] , json!( { "id": id , "try": 2 , "note": "far" } ) );

	// Without a stop, the host counts how often it ended in the middle.
	let steps = json!( [ progress( 0.1 ) , { "until_cancelled": true } ] );
	let ( one , two ) = ( page.start( "lambdas/work" , &steps ) , page.start( "lambdas/work" , &steps ) );
	page.wait_for_progress( &one );
	page.wait_for_progress( &two );
	let page = page.restart( |job| {
		if job[ "state" ] == "waiting" {
			job[ "state" ] = "running".into();
			job[ "crashes" ] = 1.into();
		}
	});
	page.wait_for_progress( &one );
	assert_eq!( page.status( &one )[ "state" ] , "running" );
	let page = page.restart( |job| {
		if job[ "state" ] == "waiting" {
			assert_eq!( job[ "crashes" ] , 2 );
			job[ "state" ] = "running".into();
		}
	});
	for id in [ one , two ] {
		assert_eq!( page.wait( &id , &[ "failed" ] )[ "code" ] , "host_restarted" );
		assert_eq!( code( &page.of_job( "lambdas.result" , &id ) ) , "host_restarted" );
	}
}

#[ test ]
fn what_is_kept() {
	let page = Page::open();
	let id =
		page.start( "lambdas/work" , &json!( [ { "verb": "run.save" , "input": { "note": 1 } } ] ) );
	page.wait( &id , &[ "finished" ] );
	let instance = page.host.people.instances().into_iter().find( |one| !one.is_test ).unwrap();
	let count = || {
		let data = instance.database.view( |tx| tx.all::<Value>( JOB_DATA ) ).unwrap();
		let jobs = instance.database.view( |tx| tx.all::<Value>( JOBS ) ).unwrap();
		( data.len() , jobs.len() , jobs.first().map_or( 0 , |job| job.1[ "size" ].as_u64().unwrap() ) )
	};
	// The result, and where the record is. The input and the note went.
	assert!( matches!( count() , ( 2 , 1 , size ) if size > 0 ) , "{:?}" , count() );
	let sweep = |days: i64| {
		let now = jiff::Timestamp::now() + jiff::SignedDuration::from_hours( 24 * days );
		page.host.jobs.sweep( &instance , now ).unwrap();
	};
	sweep( 6 );
	assert_eq!( count().0 , 2 );
	sweep( 8 );
	assert_eq!( count() , ( 1 , 1 , 0 ) );
	assert_eq!( code( &page.of_job( "lambdas.result" , &id ) ) , "result_gone" );
	assert_eq!( page.status( &id )[ "state" ] , "finished" );
	sweep( 40 );
	assert_eq!( count() , ( 0 , 0 , 0 ) );
	assert_eq!( code( &page.of_job( "lambdas.result" , &id ) ) , "no_job" );
}

#[ test ]
fn wrong_input_and_limits() {
	let page = Page::open();
	let steps = json!( [
		{ "verb": "run.progress" , "input": { "done": 1.1 } } ,
		{ "verb": "run.progress" , "input": { "done": "x" } } ,
		{ "verb": "run.progress" , "input": { "text": "x".repeat( 501 ) } } ,
		{ "verb": "run.save" , "input": { "note": "x".repeat( 1000 ) } } ,
		{ "verb": "run.send" , "input": {} } ,
		{ "verb": "run.send" , "input": { "chunk": "x".repeat( 64 * 1024 ) } } ,
		{ "verb": "lambdas.follow" , "input": { "id": "x" } } ,
	]);
	let id = page.start( "lambdas/work" , &steps );
	page.wait( &id , &[ "finished" ] );
	let result = page.of_job( "lambdas.result" , &id );
	let answers = result[ "result" ][ "value" ][ "answers" ].as_array().unwrap();
	let codes: Vec<_> = answers.iter().map( code ).collect();
	let want =
		[ "bad_input" , "bad_input" , "bad_input" , "too_big" , "bad_input" , "too_big" , "not_allowed" ];
	assert_eq!( codes , want );
	for ( input , want ) in [
		( json!( { "lambda": "lambdas/other" } ) , "not_listed" ) ,
		( json!( {} ) , "bad_input" ) ,
		( json!( { "lambda": "lambdas/work" , "about": [ { "id": "x" } ] } ) , "bad_input" ) ,
		(
			json!( { "lambda": "lambdas/work" , "about": [ { "collection": "b" , "id": "x" } ] } ) ,
			"not_listed" ,
		) ,
	] {
		assert_eq!( code( &page.send( "lambdas.start" , &input ) ) , want , "{input}" );
	}
	for input in [
		json!( { "limit": 0 } ) ,
		json!( { "limit": 101 } ) ,
		json!( { "cursor": "x" } ) ,
		json!( { "doc": 1 } ) ,
	] {
		assert_eq!( code( &page.send( "lambdas.jobs" , &input ) ) , "bad_input" , "{input}" );
	}

	// Jobs that start one another come to an end.
	let nested = |inner: Value| {
		let input = json!( { "lambda": "lambdas/work" , "input": { "steps": [ inner ] } } );
		json!( { "verb": "lambdas.start" , "input": input } )
	};
	let steps = ( 0..12 ).fold( json!( { "say": "end" } ) , |inner , _| nested( inner ) );
	page.start( "lambdas/work" , &json!( [ steps ] ) );
	let started = Instant::now();
	loop {
		let all = page.send( "lambdas.jobs" , &json!( { "limit": 100 } ) );
		let all = all[ "result" ][ "items" ].as_array().unwrap().clone();
		if all.iter().all( |job| job[ "state" ] == "finished" ) {
			let last = page.of_job( "lambdas.result" , all[ 0 ][ "id" ].as_str().unwrap() );
			assert_eq!( code( &last[ "result" ][ "value" ][ "answers" ][ 0 ] ) , "too_deep" );
			break;
		}
		assert!( started.elapsed() < Duration::from_secs( 30 ) );
		sleep( Duration::from_millis( 50 ) );
	}
}

/// A job waits for a lambda that is only for jobs, for longer than a call can take, and shows how far
/// it is as a part of its own. For a page the same lambda is a job.
#[ test ]
fn a_job_that_waits_for_a_long_one() {
	let page = Page::open();
	let call = |lambda: &str , progress: Value , steps: Value| json!( { "verb": "lambdas.call" , "input": { "lambda": lambda , "progress": progress , "input": { "steps": steps } } } );
	let told = json!( { "verb": "run.progress" , "input": { "done": 0.5 , "text": "deep" } } );
	let deep = call( "lambdas/work" , json!( [ 0.5 , 1 ] ) , json!( [ told , { "sleep": 2 } ] ) );
	let steps = json!( [
		call( "lambdas/long" , json!( [ 0.2 , 0.6 ] ) , json!( [ { "sleep": 1.5 } , deep ] ) ) ,
		call( "lambdas/long" , json!( [ 0.6 , 0.2 ] ) , json!( [] ) ) ,
	]);
	let id = page.start( "lambdas/work" , &steps );
	let started = Instant::now();
	let is_there = || page.status( &id )[ "progress" ] == json!( { "done": 0.5 , "text": "deep" } );
	while !is_there() {
		assert!( started.elapsed() < Duration::from_secs( 20 ) , "{}" , page.status( &id ) );
		sleep( Duration::from_millis( 50 ) );
	}
	page.wait( &id , &[ "finished" ] );
	let result = page.of_job( "lambdas.result" , &id );
	let answers = &result[ "result" ][ "value" ][ "answers" ];
	assert_eq!( code( &answers[ 0 ][ "result" ][ "answers" ][ 0 ] ) , "" , "{answers}" );
	assert_eq!( code( &answers[ 1 ] ) , "bad_input" );
	assert_eq!(
		page.send( "lambdas.jobs" , &json!( {} ) )[ "result" ][ "items" ].as_array().unwrap().len() ,
		1
	);

	let input = json!( { "lambda": "lambdas/long" , "input": { "steps": [] } } );
	assert_eq!( page.send( "lambdas.call" , &input )[ "status" ] , 202 );
}
