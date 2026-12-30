//! That a job which the host could not begin waits for its turn again, and that one which is not
//! wanted any more does not run.

use std::sync::Arc;
use std::sync::atomic::{ AtomicUsize , Ordering };
use std::thread::sleep;
use std::time::{ Duration , Instant };

use anyhow::Result;
use serde_json::{ Value , json };

use super::apart::hook;
use super::held_up::{ docs , make , take , until };
use super::jobs::{ Page , code };
use crate::runner::{ Build , Built , ProcessRunner , Runner , Sandbox , Start , Usage };
use crate::store::JOBS;

/// Finds no room for some of the next sandboxes.
struct Moody {
	runner: ProcessRunner ,
	misses: Arc<AtomicUsize> ,
}

impl Runner for Moody {
	fn start( &self , what: &Start ) -> Result<Box<dyn Sandbox>> {
		let less = |left: usize| left.checked_sub( 1 );
		if self.misses.try_update( Ordering::Relaxed , Ordering::Relaxed , less ).is_ok() {
			anyhow::bail!( "no room" );
		}
		self.runner.start( what )
	}

	fn usage( &self ) -> Usage {
		self.runner.usage()
	}

	fn build(
		&self ,
		what: &Build ,
		log: &mut dyn FnMut( &[ u8 ] ) ,
		goes_on: &mut dyn FnMut() -> bool ,
	) -> Result<Built> {
		self.runner.build( what , log , goes_on )
	}

	fn stop( &self ) {
		self.runner.stop();
	}
}

fn all_are( page: &Page , state: &str ) -> bool {
	page.jobs().iter().all( |job| job[ "state" ] == state )
}

fn remove_hook( page: &Page ) {
	let input = json!( { "instance": page.home().id.to_string() , "name": "shop" } );
	assert_eq!( code( &page.screen( "hooks.remove" , &input ) ) , "" );
}

#[ test ]
fn a_disk_that_is_full_for_a_moment_ends_no_job() {
	let page = Page::open();
	let path = hook( &page , "shop" , &json!( { "per_minute": 6000 } ) );
	page.host.jobs.misses.store( 3 , Ordering::Relaxed );
	for at in 0..5 {
		take( &page , &path , &json!( [ make( &format!( "m-{at}" ) ) ] ) );
	}
	until( "each runs" , 60 , || {
		page.host.jobs.look_for_room();
		docs( &page ) == 5
	});
	until( "each ends" , 20 , || all_are( &page , "finished" ) );
	assert_eq!( page.host.jobs.misses.load( Ordering::Relaxed ) , 0 );
}

#[ test ]
fn a_retry_waits_for_room() {
	let page = Page::open();
	// Its lambda can be tried once more.
	let steps = json!( [ { "sleep": 2 } , { "crash": 1 } , make( "second" ) ] );
	let id = page.start( "lambdas/work" , &steps );
	page.wait( &id , &[ "running" ] );
	page.host.jobs.is_disk_full.store( true , Ordering::Relaxed );
	until( "it waits" , 30 , || page.host.jobs.is_held_up() );
	page.host.jobs.is_disk_full.store( false , Ordering::Relaxed );
	page.host.jobs.look_for_room();
	page.wait( &id , &[ "finished" ] );
	assert_eq!( docs( &page ) , 1 );
}

#[ test ]
fn a_job_without_a_sandbox_rests_and_is_in_nobodys_way() {
	let misses = Arc::new( AtomicUsize::new( 0 ) );
	let runner = Moody { runner: ProcessRunner::default() , misses: Arc::clone( &misses ) };
	let page = Page::open_on( |_| {} , Some( Arc::new( runner ) ) );
	let path = hook( &page , "shop" , &json!( { "per_minute": 6000 } ) );
	// Two tries of one job, because its lambda can be tried once more.
	misses.store( 2 , Ordering::Relaxed );
	take( &page , &path , &json!( [ make( "first" ) ] ) );
	until( "it was tried" , 20 , || misses.load( Ordering::Relaxed ) == 0 );
	take( &page , &path , &json!( [ make( "next" ) ] ) );
	until( "the next one runs" , 8 , || docs( &page ) == 1 );
	until( "the first one runs" , 40 , || docs( &page ) == 2 );
	until( "each ends" , 20 , || all_are( &page , "finished" ) );
}

#[ test ]
fn many_that_were_cancelled_stay_so() {
	let page = Page::open();
	let long: Vec<_> =
		( 0..4 ).map( |_| page.start( "lambdas/work" , &json!( [ { "sleep": 25 } ] ) ) ).collect();
	let make = |at: usize| page.start( "lambdas/work" , &json!( [ make( &format!( "c-{at}" ) ) ] ) );
	let all: Vec<_> = ( 0..130 ).map( make ).collect();
	page.host.jobs.is_disk_full.store( true , Ordering::Relaxed );
	for id in all.iter().chain( &long ) {
		assert_eq!( code( &page.of_job( "lambdas.cancel" , id ) ) , "" );
	}
	page.host.jobs.is_disk_full.store( false , Ordering::Relaxed );
	page.host.jobs.save_ends();
	for id in &all {
		assert_eq!( page.status( id )[ "state" ] , "cancelled" );
	}
	let page = page.restart( |_| {} );
	sleep( Duration::from_secs( 3 ) );
	assert_eq!( docs( &page ) , 0 );
}

/// The lambda calls another one, which sleeps and then writes.
#[ test ]
fn a_removed_webhook_saves_nothing_more() {
	for waits in [ true , false ] {
		let page = Page::open();
		let path = hook( &page , "shop" , &json!( { "waits": waits } ) );
		let steps = json!( [ make( "early" ) , { "sleep": 3 } , make( "late" ) ] );
		let input = json!( { "lambda": "lambdas/work" , "input": { "steps": steps } } );
		let body =
			json!( { "steps": [ { "verb": "lambdas.call" , "input": input } ] } ).to_string();
		std::thread::scope( |scope| {
			let asked = || super::client::send( &page.host , "POST" , &path , &[] , body.as_bytes() );
			scope.spawn( asked );
			until( "it runs" , 20 , || docs( &page ) == 1 );
			remove_hook( &page );
			sleep( Duration::from_secs( 5 ) );
			assert_eq!( docs( &page ) , 1 , "waits: {waits}" );
		});
	}
}

#[ test ]
fn a_removed_instance_calls_nothing_back() {
	for is_full in [ false , true ] {
		let page = Page::open();
		let home = page.home();
		page.host.people.new_instance( "Other" ).unwrap();
		let time = if is_full { 2 } else { 30 };
		let start = json!( {
			"lambda": "lambdas/work" ,
			"input": { "steps": [ { "sleep": time } ] } ,
			"callback": { "lambda": "lambdas/work" } ,
		});
		let id = page.send( "lambdas.start" , &start )[ "job" ].as_str().unwrap().to_owned();
		page.wait( &id , &[ "running" ] );
		if is_full {
			// Its end is saved only after the instance went.
			page.host.jobs.is_disk_full.store( true , Ordering::Relaxed );
			sleep( Duration::from_secs( 4 ) );
		}
		let removed = page.screen( "instances.remove" , &json!( { "id": home.id.to_string() } ) );
		assert_eq!( code( &removed ) , "" );
		page.host.jobs.is_disk_full.store( false , Ordering::Relaxed );
		page.host.jobs.save_ends();
		let jobs = || home.database.view( |tx| tx.all::<Value>( JOBS ) ).unwrap();
		let is_over = |job: &Value| !job[ "ended_at" ].is_null();
		let started = Instant::now();
		while !jobs().iter().all( |( _ , job )| is_over( job ) ) {
			assert!( started.elapsed() < Duration::from_secs( 20 ) , "{:?}" , jobs() );
			sleep( Duration::from_millis( 100 ) );
		}
		sleep( Duration::from_secs( 1 ) );
		for ( _ , job ) in jobs().iter().filter( |( _ , job )| job[ "depth" ] == 1 ) {
			assert!( is_full && job[ "started_at" ].is_null() , "{job}" );
		}
	}
}
