//! Schedules, triggers and what is called once a job has ended.

use std::io::{ Read as _ , Write as _ };
use std::net::TcpListener;
use std::sync::Arc;
use std::sync::mpsc::{ Receiver , channel };
use std::thread::{ self , sleep };
use std::time::{ Duration , Instant };

use jiff::{ SignedDuration , Timestamp };
use serde_json::{ Value , json };

use super::HOME;
use super::accounts::Someone;
use super::api_keys::Shell;
use super::jobs::{ Page , code };
use super::sign_in::{ Browser , secret_of };
use crate::encryption::{ Uuid , hmac_sha256 };
use crate::keeping::Keeping;
use crate::people::Instance;
use crate::people::roles::Role;
use crate::schedules::after_restore;
use crate::store::{ SCHEDULES , SCHEDULES_DUE };

const PATIENCE: Duration = Duration::from_secs( 40 );

fn seconds( count: i64 ) -> SignedDuration {
	SignedDuration::from_secs( count )
}

fn create( id: &str ) -> Value {
	json!( { "verb": "docs.create" , "input": { "collection": "a" , "id": id , "data": { "x": 1 } } } )
}

fn add_one( id: &str ) -> Value {
	json!( {
		"verb": "docs.add_to_number" ,
		"input": { "collection": "a" , "id": id , "field": "x" , "by": 1 } ,
	})
}

impl Page {
	pub fn home( &self ) -> Arc<Instance> {
		self.host.people.instances().into_iter().find( |one| !one.is_test ).unwrap()
	}

	pub fn good( &self , verb: &str , input: &Value ) -> Value {
		let mut answer = self.send( verb , input );
		assert_eq!( code( &answer ) , "" , "{verb}: {answer}" );
		answer[ "result" ].take()
	}

	fn save( &self , name: &str , more: &Value ) -> Value {
		let mut input = json!( { "name": name , "lambda": "lambdas/work" } );
		input.as_object_mut().unwrap().extend( more.as_object().unwrap().clone() );
		self.good( "schedules.save" , &input )
	}

	fn one( &self , name: &str ) -> Value {
		let mut all = self.good( "schedules.list" , &json!( {} ) );
		let all = all[ "items" ].as_array_mut().unwrap();
		all.iter_mut().find( |one| one[ "name" ] == name ).map( Value::take ).unwrap_or_default()
	}

	pub fn screen( &self , verb: &str , input: &Value ) -> Value {
		self.browser.send( &self.host , HOME , verb , input ).envelope()
	}

	pub fn jobs( &self ) -> Vec<Value> {
		let mut all = self.screen( "jobs.list" , &json!( { "limit": 100 } ) );
		std::mem::take( all[ "result" ][ "items" ].as_array_mut().unwrap() )
	}

	/// Looks for what is due until this is so.
	fn look_until( &self , what: &str , is_so: impl Fn() -> bool ) {
		let started = Instant::now();
		while !is_so() {
			assert!( started.elapsed() < PATIENCE , "{what}: {:?}" , self.jobs() );
			self.host.schedules.round( Timestamp::now() );
			sleep( Duration::from_millis( 100 ) );
		}
	}

	/// Goes on until no trigger has anything left.
	fn rest( &self ) {
		let started = Instant::now();
		let mut quiet = Instant::now();
		let mut before = 0;
		while quiet.elapsed() < Duration::from_secs( 5 ) {
			assert!( started.elapsed() < 2 * PATIENCE );
			self.host.schedules.round( Timestamp::now() );
			let jobs = self.jobs();
			let is_going =
				jobs.iter().any( |job| job[ "state" ] != "finished" && job[ "state" ] != "failed" );
			if is_going || jobs.len() != before {
				( quiet , before ) = ( Instant::now() , jobs.len() );
			}
			sleep( Duration::from_millis( 100 ) );
		}
	}

	fn count( &self , id: &str ) -> Value {
		self.good( "docs.get" , &json!( { "collection": "a" , "id": id } ) )[ "data" ][ "x" ].take()
	}
}

fn next_of( one: &Value ) -> Timestamp {
	one[ "next_at" ].as_str().unwrap_or_else( || panic!( "{one}" ) ).parse().unwrap()
}

#[ test ]
fn one_runs_at_its_time_and_once() {
	let page = Page::open();
	page.good( "docs.create" , &create( "sum" )[ "input" ] );
	let made = page.save( "Each minute" , &json!( {
		"cron": "* * * * *" , "input": { "steps": [ add_one( "sum" ) ] } , "collections": { "a": "change" } ,
	}));
	let at = next_of( &made );
	page.host.schedules.round( at - seconds( 1 ) );
	assert_eq!( page.jobs().len() , 0 );
	page.host.schedules.round( at );
	let job = page.one( "Each minute" )[ "job" ].as_str().unwrap().to_owned();
	// It is the job of its person, with the name of the schedule.
	let jobs = page.jobs();
	assert_eq!( ( jobs.len() , &jobs[ 0 ][ "id" ] ) , ( 1 , &json!( job ) ) );
	page.look_until( "one run" , || page.count( "sum" ) == 2 );

	// The same time comes no second time, also not after the clock was set back.
	page.host.schedules.round( at );
	page.host.schedules.round( at - seconds( 3600 ) );
	assert_eq!( ( page.jobs().len() , page.count( "sum" ) ) , ( 1 , json!( 2 ) ) );
	assert_eq!( next_of( &page.one( "Each minute" ) ) , at + seconds( 60 ) );

	// What it does while nobody is there is in the history, but the next undo is not that.
	let next = page.good( "actions.next" , &json!( { "direction": "undo" } ) );
	assert!( !next.to_string().contains( &job ) , "{next}" );

	// One that comes while the last run goes on is let go by.
	let slow = page.save(
		"Slow" ,
		&json!( { "cron": "* * * * *" , "input": { "steps": [ { "sleep": 3 } ] } } ) ,
	);
	page.host.schedules.round( next_of( &slow ) );
	let first = page.one( "Slow" );
	page.host.schedules.round( next_of( &first ) );
	let second = page.one( "Slow" );
	assert_eq!( second[ "job" ] , first[ "job" ] );
	assert!( second[ "skipped_at" ].is_string() , "{second}" );

	// One for a single time is gone after it.
	let soon = Timestamp::now() + seconds( 100 );
	page.save( "Once" , &json!( { "at": soon.to_string() } ) );
	page.host.schedules.round( soon + seconds( 1 ) );
	assert_eq!( page.one( "Once" ) , Value::Null );
}

/// A time without a zone is on the clock of the person, whatever the clock does that day.
#[ test ]
fn a_time_on_the_clock() {
	let page = Page::open();
	for ( zone , at , wanted ) in [
		( "America/New_York" , "2090-01-15T09:00" , "2090-01-15T14:00:00Z" ) ,
		( "America/New_York" , "2090-07-15T09:00" , "2090-07-15T13:00:00Z" ) ,
		// Between 2 and 3 there is nothing on that night, and between 1 and 2 all is there twice.
		( "America/New_York" , "2090-03-12T02:30" , "2090-03-12T07:30:00Z" ) ,
		( "America/New_York" , "2090-11-05T01:30" , "2090-11-05T05:30:00Z" ) ,
		( "Asia/Kolkata" , "2090-01-15T09:00:00" , "2090-01-15T03:30:00Z" ) ,
		( "Asia/Kolkata" , "2090-01-15T09:00:00Z" , "2090-01-15T09:00:00Z" ) ,
	] {
		let made = page.save( "Clock" , &json!( { "zone": zone , "at": at } ) );
		assert_eq!( made[ "at" ] , wanted , "{at} in {zone}" );
	}
	let wrong = json!( { "name": "Clock" , "lambda": "lambdas/work" , "at": "2090-02-30T09:00" } );
	assert_eq!( code( &page.send( "schedules.save" , &wrong ) ) , "bad_input" );
}

/// One that follows a doc is no step of its own.
#[ test ]
fn without_a_step() {
	let page = Page::open();
	let steps = || page.good( "actions.list" , &json!( {} ) )[ "items" ].as_array().unwrap().len();
	let before = steps();
	let quiet = page.save( "Follows" , &json!( { "at": "2090-01-15T09:00" , "undo": false } ) );
	page.good( "schedules.delete" , &json!( { "id": quiet[ "id" ] , "undo": false } ) );
	assert_eq!( steps() , before );
	page.save( "Follows" , &json!( { "at": "2090-01-15T09:00" } ) );
	assert_eq!( steps() , before + 1 );
}

/// A stop of the host at any moment loses no run and makes none twice.
#[ test ]
fn a_stop_in_between() {
	let mut page = Page::open();
	page.good( "docs.create" , &create( "sum" )[ "input" ] );
	let made = page.save( "Kept" , &json!( {
		"cron": "0 0 1 1 *" , "input": { "steps": [ add_one( "sum" ) ] } , "collections": { "a": "change" } ,
	}));
	let id: Uuid = made[ "id" ].as_str().unwrap().parse().unwrap();
	// Its time comes while the host is off.
	page.host.stop();
	for instance in page.host.people.instances() {
		instance
			.database
			.update( |tx| {
				for ( place , mut one ) in tx.all::<Value>( SCHEDULES )? {
					if place.ends_with( id.as_bytes() ) {
						one[ "next" ] = json!( "2026-01-01T00:00:00Z" );
						tx.put( SCHEDULES , &place , &one )?;
						tx.delete_all( SCHEDULES_DUE , &[] )?;
						let at: Timestamp = "2026-01-01T00:00:00Z".parse()?;
						let at = u64::try_from( at.as_millisecond() )?;
						let place = [ &at.to_be_bytes()[ .. ] , &place ].concat();
						tx.put( SCHEDULES_DUE , &place , &() )?;
					}
				}
				Ok( () )
			})
			.unwrap();
	}
	let page = page.restart( |_| {} );
	page.host.schedules.round( Timestamp::now() );
	let ran = page.one( "Kept" );
	assert!( next_of( &ran ) > Timestamp::now() );
	// The job was saved with it, and goes on after the next stop.
	let page = page.restart( |_| {} );
	page.host.schedules.round( Timestamp::now() );
	assert_eq!( page.one( "Kept" )[ "job" ] , ran[ "job" ] );
	page.look_until( "the run" , || page.count( "sum" ) == 2 );
	assert_eq!( page.jobs().len() , 1 );
}

#[ test ]
fn what_is_refused() {
	let page = Page::open();
	let with = |more: Value| {
		let mut input =
			json!( { "name": "Wrong" , "lambda": "lambdas/work" , "cron": "0 8 * * *" } );
		for ( name , value ) in more.as_object().unwrap() {
			input[ name ] = value.clone();
		}
		input.as_object_mut().unwrap().retain( |_ , value| !value.is_null() );
		code( &page.send( "schedules.save" , &input ) ).to_owned()
	};
	for ( more , wanted ) in [
		( json!( { "cron": "61 * * * *" } ) , "bad_input" ) ,
		( json!( { "cron": "0 0 30 2 *" } ) , "bad_input" ) ,
		( json!( { "cron": null } ) , "bad_input" ) ,
		( json!( { "at": "2090-01-01T00:00:00Z" } ) , "bad_input" ) ,
		( json!( { "cron": null , "at": "2020-01-01T00:00:00Z" } ) , "bad_input" ) ,
		( json!( { "cron": null , "changes": "b" } ) , "not_listed" ) ,
		( json!( { "zone": "Nowhere/Here" } ) , "bad_input" ) ,
		( json!( { "name": "" } ) , "bad_input" ) ,
		( json!( { "input": "text" } ) , "bad_input" ) ,
		( json!( { "input": { "long": "x".repeat( 100_001 ) } } ) , "too_big" ) ,
		( json!( { "lambda": "lambdas/none" } ) , "not_listed" ) ,
		( json!( { "collections": { "b": "read" } } ) , "not_listed" ) ,
		( json!( { "collections": { "a": "own" } } ) , "bad_input" ) ,
	] {
		assert_eq!( with( more.clone() ) , wanted , "{more}" );
	}
	assert_eq!( page.good( "schedules.list" , &json!( {} ) )[ "items" ] , json!( [] ) );

	// A lambda can choose only from what its call reached, and one that nobody began makes none.
	let ask = |collections: Value| {
		json!( {
			"verb": "schedules.save" ,
			"input": {
				"name": "By a lambda" , "lambda": "lambdas/work" , "cron": "0 8 * * *" , "collections": collections ,
			} ,
		})
	};
	let done = |id: &str| {
		page.wait( id , &[ "finished" ] );
		page.of_job( "lambdas.result" , id )[ "result" ][ "value" ][ "answers" ].take()
	};
	let less = super::jobs::key_of( &page.host , &page.browser , "/test/less" );
	let steps = json!( [ ask( json!( { "a": "change" } ) ) , ask( json!( {} ) ) ] );
	let input = json!( { "lambda": "lambdas/work" , "input": { "steps": steps } } );
	let started = page.send_with( &less , &json!( { "verb": "lambdas.start" , "input": input } ) );
	let answers = done( started[ "job" ].as_str().unwrap() );
	assert_eq!( ( code( &answers[ 0 ] ) , code( &answers[ 1 ] ) ) , ( "not_listed" , "" ) , "{answers}" );
	let made = page.one( "By a lambda" );
	assert_eq!( made[ "collections" ] , json!( {} ) );
	let alone = json!( { "input": { "steps": [ ask( json!( {} ) ) ] } , "cron": "* * * * *" } );
	let alone = page.save( "Alone" , &alone );
	page.host.schedules.round( next_of( &alone ) );
	let answers = done( page.one( "Alone" )[ "job" ].as_str().unwrap() );
	assert_eq!( code( &answers[ 0 ] ) , "not_allowed" );
}

#[ test ]
fn changes_of_one() {
	let page = Page::open();
	let daily = json!( { "cron": "0  8 * * *" , "zone": "America/New_York" , "label": "Mail" } );
	let made = page.save( "mail" , &daily );
	assert_eq!( ( &made[ "cron" ] , &made[ "label" ] ) , ( &json!( "0 8 * * *" ) , &json!( "Mail" ) ) );
	// Again the same changes nothing, and there is only one of a name.
	assert_eq!( page.save( "mail" , &daily ) , made );
	let id = json!( { "id": made[ "id" ] } );
	page.good( "schedules.pause" , &id );
	let later = json!( { "cron": "0 9 * * *" , "zone": "America/New_York" , "label": "Mail" } );
	// Whoever paused it says when it goes on.
	let paused = page.save( "mail" , &later );
	assert_eq!( ( &paused[ "id" ] , &paused[ "paused" ] ) , ( &made[ "id" ] , &json!( "by_hand" ) ) );
	assert_eq!( paused[ "next_at" ] , Value::Null );
	let going = page.good( "schedules.resume" , &id );
	assert_eq!( going[ "paused" ] , Value::Null );
	page.good( "schedules.delete" , &id );
	assert_eq!( page.one( "mail" ) , Value::Null );

	let step = |direction: &str| page.good( &format!( "actions.{direction}" ) , &json!( {} ) );
	step( "undo" );
	assert_eq!( page.one( "mail" )[ "cron" ] , "0 9 * * *" );
	step( "undo" );
	assert_eq!( page.one( "mail" )[ "paused" ] , "by_hand" );
	step( "undo" );
	assert_eq!( page.one( "mail" )[ "cron" ] , "0 8 * * *" );
	step( "undo" );
	assert_eq!( page.one( "mail" )[ "paused" ] , Value::Null );
	step( "undo" );
	assert_eq!( page.one( "mail" ) , Value::Null );
	for _ in 0..5 {
		step( "redo" );
	}
	assert_eq!( page.one( "mail" ) , Value::Null );
	step( "undo" );
	assert_eq!( page.one( "mail" )[ "cron" ] , "0 9 * * *" );
}

#[ test ]
fn a_trigger_sees_what_changed() {
	let page = Page::open();
	page.good( "docs.create" , &create( "before" )[ "input" ] );
	page.good( "docs.create" , &create( "sum" )[ "input" ] );
	let on = json!( {
		"changes": "a" , "input": { "steps": [ add_one( "sum" ) ] } , "collections": { "a": "change" } ,
	});
	page.save( "On change" , &on );
	page.good( "docs.create" , &create( "new" )[ "input" ] );
	page.look_until( "the first run" , || page.count( "sum" ) == 2 );
	// It does not run for what was there before, nor for its own change.
	page.rest();
	assert_eq!( ( page.jobs().len() , page.count( "sum" ) ) , ( 1 , json!( 2 ) ) );
	page.good( "docs.delete" , &json!( { "collection": "a" , "id": "new" } ) );
	page.good( "docs.set" , &json!( { "collection": "a" , "id": "before" , "fields": { "y": 1 } } ) );
	page.rest();
	assert_eq!( page.count( "sum" ) , 4 );
	// The app may be closed to its person in between.
	let id = page.one( "On change" )[ "id" ].clone();
	page.good( "schedules.pause" , &json!( { "id": id } ) );
	page.good( "docs.create" , &create( "missed" )[ "input" ] );
	page.good( "schedules.resume" , &json!( { "id": id } ) );
	page.rest();
	assert_eq!( page.count( "sum" ) , 4 );
}

#[ test ]
fn two_that_set_each_other_off() {
	let page = Page::open();
	for name in [ "one" , "two" ] {
		page.good( "docs.create" , &create( name )[ "input" ] );
	}
	for ( name , other ) in [ ( "First" , "one" ) , ( "Second" , "two" ) ] {
		page.save(
			name ,
			&json!( {
				"changes": "a" , "input": { "steps": [ add_one( other ) ] } , "collections": { "a": "change" } ,
			}) ,
		);
	}
	page.good( "docs.create" , &create( "spark" )[ "input" ] );
	page.look_until( "a run" , || page.count( "one" ) != 1 );
	page.rest();
	let ran = page.jobs().len();
	assert!( ( 5..=40 ).contains( &ran ) , "{ran} runs" );
}

#[ test ]
fn a_flood_pauses_a_trigger() {
	let page = Page::open();
	page.save( "Flooded" , &json!( { "changes": "a" , "collections": { "a": "read" } } ) );
	for part in 0..4 {
		let changes: Vec<_> = ( 0..500 ).map( |at| create( &format!( "doc-{part}-{at}" ) ) ).collect();
		page.good( "docs.batch" , &json!( { "changes": changes } ) );
	}
	page.look_until( "the pause" , || page.one( "Flooded" )[ "paused" ] == "flood" );
	assert_eq!( page.jobs().len() , 0 );
	let told = page.screen( "notices.list" , &json!( {} ) ).to_string();
	assert!( told.contains( "Flooded" ) , "{told}" );
	// It goes on with what comes from now on.
	let id = page.one( "Flooded" )[ "id" ].clone();
	assert_eq!( page.good( "schedules.resume" , &json!( { "id": id } ) )[ "paused" ] , Value::Null );
	page.good( "docs.create" , &create( "after" )[ "input" ] );
	page.look_until( "a run" , || page.jobs().len() == 1 );
}

#[ test ]
fn many_failures_pause_it() {
	let page = Page::open();
	let steps = json!( { "steps": [ { "fail": "no_milk" } ] } );
	let mut one = page.save( "Failing" , &json!( { "cron": "* * * * *" , "input": steps } ) );
	let told =
		|| page.screen( "notices.list" , &json!( {} ) ).to_string().matches( "Failing" ).count() > 0;
	for run in 1..=10 {
		// How the last run ended can be saved just then, and it stays due.
		page.look_until( "it runs" , || {
			page.host.schedules.round( next_of( &one ) );
			page.one( "Failing" )[ "job" ] != one[ "job" ]
		});
		let job = page.one( "Failing" )[ "job" ].as_str().unwrap().to_owned();
		page.wait( &job , &[ "failed" ] );
		if run < 3 {
			sleep( Duration::from_millis( 200 ) );
			assert!( !told() , "told after {run}" );
		} else {
			page.look_until( "it is told" , told );
		}
		one = page.one( "Failing" );
	}
	page.look_until( "the pause" , || page.one( "Failing" )[ "paused" ] == "failed" );
	assert_eq!( page.jobs().len() , 10 );
}

/// A run that the host gave up when it started counts as one that failed.
#[ test ]
fn one_that_ended_the_host_is_told() {
	let page = Page::open();
	let input = json!( { "steps": [ { "until_cancelled": true } ] } );
	let one = page.save( "Heavy" , &json!( { "cron": "0 0 1 1 *" , "input": input } ) );
	page.host.schedules.round( next_of( &one ) );
	let job = page.one( "Heavy" )[ "job" ].as_str().unwrap().to_owned();
	page.wait( &job , &[ "running" ] );
	change_saved( &page , |one| one[ "failed" ] = 2.into() );
	let page = page.restart( |job| {
		job[ "state" ] = "running".into();
		job[ "crashes" ] = 2.into();
	});
	assert_eq!( page.wait( &job , &[ "failed" ] )[ "code" ] , "host_restarted" );
	let told = page.screen( "notices.list" , &json!( {} ) ).to_string();
	assert!( told.contains( "Heavy" ) , "{told}" );
}

/// Whoever loses the app loses what runs for them.
#[ test ]
fn an_app_that_is_closed_to_someone() {
	let page = Page::open();
	page.save( "On change" , &json!( { "changes": "a" , "collections": { "a": "read" } } ) );
	page.save( "Daily" , &json!( { "cron": "0 8 * * *" } ) );
	let daily = next_of( &page.one( "Daily" ) );
	// It goes away as a whole, which also the owner cannot open any more.
	let app = page.host.apps.in_instance( page.home().id )[ 0 ].0;
	let gone = page.screen( "apps.remove" , &json!( { "id": app.to_string() } ) );
	assert_eq!( code( &gone ) , "" , "{gone}" );
	page.host.schedules.round( daily );
	page.host.schedules.round( daily + seconds( 60 ) );
	let all = page.screen( "my_schedules.list" , &json!( {} ) );
	for one in all[ "result" ][ "items" ].as_array().unwrap() {
		assert!( one[ "name" ] == "On change" || one[ "paused" ] == "closed" , "{one}" );
	}
	assert_eq!( page.jobs().len() , 0 );
}

/// The screen of the host, where people have them all.
#[ test ]
fn ones_own() {
	let page = Page::open();
	let me = page.screen( "accounts.list" , &json!( {} ) )[ "result" ][ "items" ][ 0 ][ "id" ].take();
	let choices = page.screen( "my_schedules.choices" , &json!( { "account": me } ) );
	let app = &choices[ "result" ][ "apps" ][ 0 ];
	let names: Vec<_> = app[ "lambdas" ]
		.as_array()
		.unwrap_or_else( || panic!( "{choices}" ) )
		.iter()
		.map( |one| one[ "name" ].clone() )
		.collect();
	assert!( names.contains( &json!( "test/lambdas/work" ) ) , "{names:?}" );
	let input = json!( {
		"account": me , "app": app[ "id" ] , "name": "Own" , "lambda": "test/lambdas/work" ,
		"cron": "30 7 * * 1-5" , "zone": "Europe/Berlin" , "collections": { "a": "read" } ,
	});
	let made = page.screen( "my_schedules.save" , &input );
	assert_eq!( code( &made ) , "" , "{made}" );
	// A page does not see it.
	assert_eq!( page.one( "Own" ) , Value::Null );
	page.save( "Of a page" , &json!( { "cron": "0 8 * * *" } ) );
	let all = page.screen( "my_schedules.list" , &json!( {} ) );
	assert_eq!( all[ "result" ][ "items" ].as_array().unwrap().len() , 2 );
	let id = json!( { "id": made[ "result" ][ "id" ] } );
	let ran = page.screen( "my_schedules.run" , &id );
	page.wait( ran[ "result" ][ "job" ].as_str().unwrap_or_else( || panic!( "{ran}" ) ) , &[ "finished" ] );
	for ( verb , paused ) in [ ( "pause" , json!( "by_hand" ) ) , ( "resume" , Value::Null ) ] {
		page.screen( &format!( "my_schedules.{verb}" ) , &id );
		let all = page.screen( "my_schedules.list" , &json!( {} ) );
		let items = all[ "result" ][ "items" ].as_array().unwrap();
		assert_eq!( items.iter().find( |one| one[ "name" ] == "Own" ).unwrap()[ "paused" ] , paused );
	}
	let times = json!( { "cron": "30 7 * * 1-5" , "zone": "Europe/Berlin" } );
	let times = page.screen( "my_schedules.times" , &times );
	assert_eq!( times[ "result" ][ "times" ].as_array().unwrap().len() , 3 );
	assert_eq!( code( &page.screen( "my_schedules.delete" , &id ) ) , "" );
	assert_eq!( code( &page.screen( "my_schedules.delete" , &id ) ) , "not_found" );
}

/// A server of somebody else, which gives this answer to each request.
fn receiver( answers: &'static [ &'static str ] ) -> ( String , Receiver<String> ) {
	let listener = TcpListener::bind( ( "127.0.0.1" , 0 ) ).unwrap();
	let address = format!( "http://localhost:{}/hook" , listener.local_addr().unwrap().port() );
	let ( sender , got ) = channel();
	thread::spawn( move || {
		for at in 0.. {
			let ( mut stream , _ ) = listener.accept().unwrap();
			let ( mut text , mut part ) = ( String::new() , [ 0; 4096 ] );
			let is_whole = |text: &str| {
				let Some( ( head , body ) ) = text.split_once( "\r\n\r\n" ) else { return false };
				let size = head.lines().find_map( |line| line.strip_prefix( "Content-Length: " ) );
				size.is_none_or( |size| body.len() >= size.parse().unwrap() )
			};
			while !is_whole( &text ) {
				let size = stream.read( &mut part ).unwrap();
				if size == 0 {
					break;
				}
				text.push_str( &String::from_utf8_lossy( &part[ ..size ] ) );
			}
			let answer = answers[ at.min( answers.len() - 1 ) ];
			let _ = stream.write_all(
				format!( "HTTP/1.1 {answer}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n" )
					.as_bytes() ,
			);
			if sender.send( text ).is_err() {
				return;
			}
		}
	});
	( address , got )
}

#[ test ]
fn what_is_called_after_a_job() {
	let page = Page::open_with( |settings| {
		settings.sandboxes.private_addresses =
			vec![ "127.0.0.0/8".parse().unwrap() , "::1/128".parse().unwrap() ];
	});
	let instance = page.home().id.to_string();
	let ask = |verb: &str , more: Value| {
		let mut input = json!( { "instance": instance , "name": "there" } );
		input.as_object_mut().unwrap().extend( more.as_object().unwrap().clone() );
		page.screen( &format!( "webhooks.{verb}" ) , &input )
	};
	for address in [ "http://example.com" , "https://me@example.com" , "https://" , "ftp://a.b" ] {
		assert_eq!( code( &ask( "save" , json!( { "address": address } ) ) ) , "bad_input" , "{address}" );
	}
	let made = ask( "save" , json!( { "address": "https://example.com/a" } ) );
	let secret = made[ "result" ][ "secret" ].as_str().unwrap_or_else( || panic!( "{made}" ) ).to_owned();
	// It is shown once, and stays the same with a new address.
	assert_eq!(
		ask( "save" , json!( { "address": "https://example.com/b" } ) )[ "result" ][ "secret" ] ,
		Value::Null
	);
	let list = ask( "list" , json!( {} ) );
	assert_eq!( list[ "result" ][ "items" ][ 0 ][ "address" ] , "https://example.com/b" );
	assert!( !list.to_string().contains( &secret ) );

	let ( address , got ) = receiver( &[ "500 No" , "200 OK" ] );
	page.home().point_webhook( "there" , &address );
	let start = |callback: Value| {
		let input = json!( { "lambda": "lambdas/work" , "input": {} , "callback": callback } );
		page.send( "lambdas.start" , &input )
	};
	assert_eq!( code( &start( json!( { "webhook": "none" } ) ) ) , "not_found" );
	assert_eq!( code( &start( json!( { "lambda": "lambdas/none" } ) ) ) , "not_listed" );
	let id = start( json!( { "webhook": "there" } ) )[ "job" ].as_str().unwrap().to_owned();
	page.wait( &id , &[ "finished" ] );
	let now = Timestamp::now();
	page.host.webhooks.round( now );
	let first = got.recv_timeout( PATIENCE ).unwrap();
	// The first answer was an error, so it comes again, with the same ID.
	page.host.webhooks.round( now + seconds( 5 ) );
	assert!( got.try_recv().is_err() );
	page.host.webhooks.round( now + seconds( 11 ) );
	let second = got.recv_timeout( PATIENCE ).unwrap();
	let header = |text: &str , name: &str| {
		let line = text.lines().find_map( |line| line.strip_prefix( &format!( "{name}: " ) ) );
		line.unwrap_or_else( || panic!( "{text}" ) ).to_owned()
	};
	let message = header( &first , "webhook-id" );
	assert_eq!( header( &second , "webhook-id" ) , message );
	let body = second.split_once( "\r\n\r\n" ).unwrap().1;
	let told: Value = serde_json::from_str( body ).unwrap();
	assert_eq!( ( &told[ "type" ] , &told[ "data" ][ "job" ] ) , ( &json!( "job.ended" ) , &json!( id ) ) );
	assert_eq!( told[ "data" ][ "state" ] , "finished" );
	use base64::Engine as _;
	use base64::engine::general_purpose::STANDARD;
	let key = STANDARD.decode( secret.strip_prefix( "whsec_" ).unwrap() ).unwrap();
	let signed = format!( "{message}.{}.{body}" , header( &second , "webhook-timestamp" ) );
	let wanted = format!( "v1,{}" , STANDARD.encode( hmac_sha256( &key , signed.as_bytes() ) ) );
	assert_eq!( header( &second , "webhook-signature" ) , wanted );
	page.host.webhooks.round( now + seconds( 100_000 ) );
	assert!( got.try_recv().is_err() );

	// One that waits for a time that a clock far ahead has led to goes out as well.
	let home = page.home();
	let later = Timestamp::now() + seconds( 86400 * 300 );
	home.database.update( |tx| crate::hooks::leave( tx , "there" , "{}" , later ) ).unwrap();
	page.host.webhooks.round( Timestamp::now() );
	assert!( got.recv_timeout( PATIENCE ).is_ok() );

	// A lambda that is called with what came out.
	let id = start( json!( { "lambda": "lambdas/work" } ) )[ "job" ].as_str().unwrap().to_owned();
	page.wait( &id , &[ "finished" ] );
	page.look_until( "the next job" , || page.jobs().len() == 3 );

	// Nothing leads from an address that is allowed to another one.
	let ( home , at_home ) = receiver( &[ "200 OK" ] );
	let there: &'static str = format!( "302 Found\r\nLocation: {home}" ).leak();
	let ( address , got ) = receiver( vec![ there ].leak() );
	page.home().point_webhook( "there" , &address );
	let tried = ask( "test" , json!( {} ) );
	assert!( tried[ "result" ][ "wrong" ].as_str().unwrap().contains( "302" ) , "{tried}" );
	assert!( got.try_recv().is_ok() && at_home.try_recv().is_err() );
	assert_eq!( code( &ask( "remove" , json!( {} ) ) ) , "" );
	assert_eq!( ask( "list" , json!( {} ) )[ "result" ][ "items" ] , json!( [] ) );
}

/// Nothing at home can be reached unless the owner allowed it.
#[ test ]
fn a_webhook_to_an_address_at_home() {
	let page = Page::open();
	let instance = page.home();
	let input = json!( {
		"instance": instance.id.to_string() , "name": "home" , "address": "https://127.0.0.1/a" ,
	});
	page.screen( "webhooks.save" , &input );
	let ( address , got ) = receiver( &[ "200 OK" ] );
	for address in
		[ address.as_str() , "https://127.0.0.1/" , "https://[::1]/" , "https://169.254.169.254/" ]
	{
		instance.point_webhook( "home" , address );
		let tried = page.screen( "webhooks.test" , &input );
		let wrong = tried[ "result" ][ "wrong" ].as_str().unwrap_or_else( || panic!( "{tried}" ) );
		assert!( wrong.contains( "private address" ) , "{address}: {wrong}" );
	}
	assert!( got.try_recv().is_err() );
}

/// Somebody who is no admin has their own, for as long as they can open the app.
#[ test ]
fn those_of_somebody_else() {
	let page = Page::open();
	let home = page.home().id;
	let kim = Browser::signed_in_with(
		&page.host ,
		secret_of( &page.host.people.add_test_person( home , "Kim" ).address ) ,
	);
	let ask = |verb: &str , input: &Value| kim.send( &page.host , HOME , verb , input ).envelope();
	let account = ask( "accounts.list" , &json!( {} ) )[ "result" ][ "items" ][ 0 ][ "id" ].take();
	let all = page.host.people.accounts_of_instance( home ).unwrap();
	let id = all.into_iter().find( |( id , _ )| account == id.to_string() ).unwrap().0;
	page.host.people.set_test_role( id , Role::Viewer );
	let choices = ask( "my_schedules.choices" , &json!( { "account": account } ) );
	let app = choices[ "result" ][ "apps" ][ 0 ][ "id" ].clone();
	let input = json!( {
		"account": account , "app": app , "name": "Of Kim" , "lambda": "test/lambdas/work" ,
		"cron": "* * * * *" , "input": { "secret": 1 } ,
	});
	let made = ask( "my_schedules.save" , &input );
	assert_eq!( code( &made ) , "" , "{made}" );
	let made = made[ "result" ].clone();

	// An admin sees that it is there and can stop it, but not what it is given.
	let instance = home.to_string();
	let seen = || {
		let mut all = page.screen( "my_schedules.list" , &json!( { "instance": instance } ) );
		all[ "result" ][ "items" ][ 0 ].take()
	};
	let one = seen();
	assert_eq!( ( &one[ "name" ] , &one[ "person" ] ) , ( &json!( "Of Kim" ) , &json!( "Kim" ) ) );
	assert!( !one.to_string().contains( "secret" ) , "{one}" );
	assert_eq!(
		code( &ask( "my_schedules.list" , &json!( { "instance": instance } ) ) ) ,
		"role_too_low"
	);
	let other = json!( { "id": made[ "id" ] , "instance": instance } );
	assert_eq!( code( &page.screen( "my_schedules.pause" , &other ) ) , "" );
	assert_eq!( seen()[ "paused" ] , "by_hand" );
	assert_eq!( code( &ask( "my_schedules.resume" , &json!( { "id": made[ "id" ] } ) ) ) , "" );

	let limit = |off: Value| {
		let input = json!( { "instance": instance , "app": app , "off": off } );
		assert_eq!( code( &page.screen( "app_rights.save" , &input ) ) , "" );
	};
	limit( json!( [ account ] ) );
	page.host.schedules.round( next_of( &made ) );
	assert_eq!( seen()[ "paused" ] , "closed" );
	for verb in [ "resume" , "run" ] {
		let answer = ask( &format!( "my_schedules.{verb}" ) , &json!( { "id": made[ "id" ] } ) );
		assert_eq!( code( &answer ) , "not_possible" , "{answer}" );
	}
	limit( json!( [] ) );
	assert_eq!( code( &ask( "my_schedules.resume" , &json!( { "id": made[ "id" ] } ) ) ) , "" );
	assert_eq!( seen()[ "paused" ] , Value::Null );
}

/// What was due before the backup came back can have run then.
#[ test ]
fn after_a_backup_came_back() {
	let page = Page::open();
	page.save( "Daily" , &json!( { "cron": "0 8 * * *" } ) );
	let once = Timestamp::now() + seconds( 3600 );
	page.save( "Once" , &json!( { "at": once.to_string() } ) );
	let daily = next_of( &page.one( "Daily" ) );
	let later = daily.max( once ) + seconds( 60 );
	assert_eq!( after_restore( &page.home().database , later ).unwrap() , 2 );
	assert_eq!( page.one( "Once" ) , Value::Null );
	assert!( next_of( &page.one( "Daily" ) ) > later );
	page.host.schedules.round( later );
	assert_eq!( page.jobs().len() , 0 );
}

/// What a key makes reaches no more than the key.
#[ test ]
fn one_of_a_key() {
	let shell = Shell::open();
	let ( _ , key ) = shell.make( &shell.owner , json!( { "collections": { "a": false } } ) );
	let save = |collections: Value| {
		let input = json!( { "name": "Of a key" , "lambda": "test/lambdas/docs" , "cron": "0 8 * * *" , "collections": collections } );
		shell.code( &key , "schedules.save" , &input )
	};
	assert_eq!( save( json!( { "a": "read" } ) ) , "" );
	for collections in [ json!( { "a": "change" } ) , json!( { "c": "read" } ) ] {
		assert_ne!( save( collections ) , "" );
	}
}

fn change_saved( page: &Page , change: impl Fn( &mut Value ) ) {
	let home = page.home();
	home.database
		.update( |tx| {
			for ( place , mut one ) in tx.all::<Value>( SCHEDULES )? {
				change( &mut one );
				tx.put( SCHEDULES , &place , &one )?;
			}
			Ok( () )
		})
		.unwrap();
}

/// The clock is a year ahead for one round, and then right again.
#[ test ]
fn a_clock_far_ahead_silences_nothing() {
	let page = Page::open();
	page.save( "Each minute" , &json!( { "cron": "* * * * *" } ) );
	page.save(
		"Reminder" ,
		&json!( { "at": ( Timestamp::now() + seconds( 86400 * 100 ) ).to_string() } ) ,
	);
	page.host.schedules.round( Timestamp::now() + seconds( 86400 * 365 ) );
	let next = next_of( &page.one( "Each minute" ) );
	page.rest();
	let ran = page.jobs().len();
	for minute in 1..10 {
		page.host.schedules.round( Timestamp::now() + seconds( 60 * minute ) );
		page.rest();
	}
	assert!( page.jobs().len() > ran , "it is silent until {next}" );
}

/// There is no room for a moment while a schedule is due.
#[ test ]
fn a_disk_without_room_ends_no_schedule() {
	let page = Page::open();
	page.good( "docs.create" , &create( "sum" )[ "input" ] );
	let made = page.save( "Daily" , &json!( { "cron": "* * * * *" } ) );
	page.save( "Reminder" , &json!( { "at": ( Timestamp::now() + seconds( 30 ) ).to_string() } ) );
	let big = page.host.settings.data_dir.join( "big" );
	std::fs::File::create( &big ).unwrap().write_all( &vec![ 7; 955_000_000 ] ).unwrap();
	sleep( Duration::from_secs( 3 ) );
	page.host.schedules.round( next_of( &made ) + seconds( 60 ) );
	std::fs::remove_file( &big ).unwrap();
	sleep( Duration::from_secs( 3 ) );
	page.host.schedules.round( next_of( &made ) + seconds( 300 ) );
	assert_eq!( page.jobs().len() , 2 );
}

/// A reminder under the name of one whose run still goes on.
#[ test ]
fn one_for_a_single_time_waits_for_the_one_before() {
	let page = Page::open();
	let first = Timestamp::now() + seconds( 60 );
	let slow = json!( { "steps": [ { "sleep": 5 } ] } );
	page.save( "Reminder" , &json!( { "at": first.to_string() , "input": slow } ) );
	page.host.schedules.round( first );
	assert_eq!( page.jobs().len() , 1 );
	let second = Timestamp::now() + seconds( 90 );
	page.save( "Reminder" , &json!( { "at": second.to_string() , "input": { "steps": [] } } ) );
	page.host.schedules.round( second );
	page.rest();
	assert_eq!( page.jobs().len() , 1 , "it waits" );
	page.host.schedules.round( second + seconds( 10 ) );
	page.rest();
	assert_eq!( page.jobs().len() , 2 );
}

/// The trigger was made or ran last while the clock was an hour ahead.
#[ test ]
fn an_entry_is_found_after_the_clock_was_set_back() {
	use base64::Engine as _;
	use base64::engine::general_purpose::URL_SAFE_NO_PAD as TEXT;
	let page = Page::open();
	page.good( "docs.create" , &create( "party" )[ "input" ] );
	let id = Uuid::random().to_string();
	let public = TEXT.encode( crate::encryption::BoxKey::random().public().as_bytes() );
	page.good(
		"boxes.make" ,
		&json!( {
			"collection": "a" , "doc": "party" , "revision": 1 , "id": id , "public": public ,
			"key": TEXT.encode( [ 1; 32 ] ) , "lock": null ,
		}) ,
	);
	page.save( "Watch" , &json!( { "changes": "a" , "collections": { "a": "read" } } ) );
	page.rest();
	let before = page.jobs().len();
	let entry = || {
		let input = json!( { "box": id , "id": Uuid::random().to_string() , "sealed": TEXT.encode( vec![ 5; 2000 ] ) } );
		page.good( "entries.add" , &input );
	};
	entry();
	page.rest();
	assert_eq!( page.jobs().len() , before + 1 , "as it should be" );
	change_saved( &page , |one| {
		one[ "entries" ] = json!( ( Timestamp::now() + seconds( 3600 ) ).to_string() );
	});
	entry();
	page.rest();
	assert_eq!( page.jobs().len() , before + 2 , "the entry is missed" );
	// Each has a time of its own, because the trigger can look between two.
	change_saved( &page , |one| {
		one[ "entries" ] = json!( ( Timestamp::now() + seconds( 7200 ) ).to_string() );
	});
	entry();
	entry();
	let all = page.home().database.view( |tx| tx.all::<Value>( crate::store::BOX_ENTRIES ) ).unwrap();
	let times: std::collections::BTreeSet<_> =
		all.iter().map( |( _ , one )| one[ "at" ].to_string() ).collect();
	assert_eq!( times.len() , 4 );
	// Many at once run a few at a time, and each of them once.
	page.rest();
	let before = page.jobs().len();
	change_saved( &page , |one| {
		one[ "entries" ] = json!( ( Timestamp::now() + seconds( 7200 ) ).to_string() );
	});
	( 0..23 ).for_each( |_| entry() );
	page.rest();
	assert_eq!( page.jobs().len() , before + 23 );
	// Their times are ahead now. One that begins from now on takes none of them again.
	let by_id = json!( { "id": page.one( "Watch" )[ "id" ] } );
	page.good( "schedules.pause" , &by_id );
	page.good( "docs.create" , &create( "other" )[ "input" ] );
	page.host.schedules.round( Timestamp::now() );
	page.good( "schedules.resume" , &by_id );
	page.save( "Another" , &json!( { "changes": "a" , "collections": { "a": "read" } } ) );
	page.rest();
	assert_eq!( page.jobs().len() , before + 23 );
	entry();
	page.rest();
	assert_eq!( page.jobs().len() , before + 25 , "a new one is for both" );
}

/// The collection of one of them is gone for good.
#[ test ]
fn a_trigger_without_a_collection_is_in_nobodys_way() {
	let page = Page::open();
	page.save( "Doomed" , &json!( { "changes": "a" , "collections": { "a": "read" } } ) );
	page.rest();
	let home = page.home();
	let old = home.collections.find( "a" ).unwrap();
	let docs = &page.host.engine.host().docs;
	docs.remove_collection( &home , &old , Timestamp::now() ).unwrap();
	docs.purge_collection( &home , old.id , Timestamp::now() , None ).unwrap();
	let text = "name: a\nnew_docs: {encryption: host-readable}\n";
	home.collections.add( text , &home.database ).unwrap();
	page.save( "Living" , &json!( { "changes": "a" , "collections": { "a": "read" } } ) );
	page.good( "docs.create" , &create( "two" )[ "input" ] );
	page.look_until( "the other one runs" , || page.jobs().len() == 1 );
	page.look_until( "the first is paused" , || page.one( "Doomed" )[ "paused" ] == "closed" );
	assert_eq!( page.one( "Living" )[ "paused" ] , Value::Null );
}

/// The entry of a drop box goes at once, as somebody made a doc of it.
#[ test ]
fn a_doc_made_of_an_entry_is_noticed() {
	use base64::Engine as _;
	use base64::engine::general_purpose::URL_SAFE_NO_PAD as TEXT;
	let page = Page::open();
	page.good( "docs.create" , &create( "party" )[ "input" ] );
	let id = Uuid::random().to_string();
	let public = TEXT.encode( crate::encryption::BoxKey::random().public().as_bytes() );
	page.good(
		"boxes.make" ,
		&json!( {
			"collection": "a" , "doc": "party" , "revision": 1 , "id": id , "public": public ,
			"key": TEXT.encode( [ 1; 32 ] ) , "lock": null ,
		}) ,
	);
	page.save( "Watch" , &json!( { "changes": "a" , "collections": { "a": "read" } } ) );
	let entry = Uuid::random().to_string();
	let input = json!( { "box": id , "id": entry , "sealed": TEXT.encode( vec![ 5; 2000 ] ) } );
	page.good( "entries.add" , &input );
	page.rest();
	let before = page.jobs().len();
	page.good( "docs.create" , &create( "guest" )[ "input" ] );
	page.good( "entries.delete" , &json!( { "box": id , "ids": [ entry ] } ) );
	page.rest();
	assert_eq!( page.jobs().len() , before + 1 );
}

/// The trash is cleared one after the other, so the owner can bring back one that is on the list.
#[ test ]
fn what_came_back_meanwhile_is_not_deleted() {
	let page = Page::open();
	let ( home , host ) = ( page.home() , &page.host );
	let text = "name: small\nnew_docs: {encryption: host-readable}\n";
	let small = home.collections.add( text , &home.database ).unwrap();
	let other = host.people.instance( super::add_instance( &host.people ) ).unwrap();
	let app = host.apps.shown().unwrap()[ 0 ].id;
	let keeping = Keeping::new( Arc::clone( &host.engine ) , Duration::from_hours( 24 * 30 ) ).unwrap();
	let docs = &host.engine.host().docs;
	let remove = || {
		let newest = home.collections.by_id( small.id ).unwrap();
		docs.remove_collection( &home , &newest , Timestamp::now() ).unwrap();
		host.people.put_away( &other , Timestamp::now() ).unwrap();
		host.apps.remove( app , Timestamp::now() ).unwrap();
		[ small.id , other.id , app ]
	};
	let is_there = || {
		let folder = host.settings.data_dir.join( "apps" ).join( app.to_string() );
		[
			home.collections.by_id( small.id ).is_some() ,
			host.people.instance( other.id ).is_some_and( |one| one.removed().is_none() ) ,
			host.apps.shown().unwrap().iter().any( |one| one.id == app ) && folder.exists() ,
		]
	};
	let listed = remove().map( |id| keeping.find( id ).unwrap() );
	assert_eq!( is_there() , [ false; 3 ] );
	for one in &listed {
		keeping.restore( one.id ).unwrap().unwrap();
	}
	assert_eq!( listed.each_ref().map( |one| keeping.purge_one( one ).unwrap() ) , [ false; 3 ] );
	assert_eq!( is_there() , [ true; 3 ] );
	// Nor if it was removed once more.
	remove();
	assert_eq!( listed.each_ref().map( |one| keeping.purge_one( one ).unwrap() ) , [ false; 3 ] );
	for one in &listed {
		keeping.purge( one.id ).unwrap();
	}
	assert_eq!( is_there() , [ false; 3 ] );
	assert!( listed.iter().all( |one| keeping.find( one.id ).is_err() ) );
}

/// Each of two people has a trigger that changes a doc which a mirror keeps the same for both.
#[ test ]
fn two_on_either_side_of_a_mirror() {
	let page = Page::open();
	page.good( "docs.create" , &create( "sum" )[ "input" ] );
	let instance = *page.host.people.instance_names().values().next().unwrap();
	let kim = page.host.people.add_test_person( instance , "Kim" );
	let kim = Someone::new( &page.host , secret_of( &kim.address ) );
	let good = |mut answer: Value| {
		assert_eq!( code( &answer ) , "" , "{answer}" );
		answer[ "result" ].take()
	};
	let as_kim = |verb: &str , input: Value| good( kim.shell( &page.host , verb , &input ) );
	let as_owner = |verb: &str , input: Value| good( page.screen( verb , &input ) );
	let own = as_owner( "accounts.list" , json!( {} ) )[ "items" ][ 0 ][ "id" ].take();
	let kims = as_kim( "accounts.list" , json!( {} ) )[ "items" ][ 0 ][ "id" ].take();
	as_owner( "copies.switch" , json!( { "account": kims , "is_on": true } ) );
	let what = json!( { "kind": "all" } ).to_string();
	let offer =
		json!( { "from": own , "to": kims , "what": what , "name": "All" , "two_way": true } );
	let id = as_owner( "mirrors.offer" , offer )[ "id" ].take();
	as_kim( "mirrors.accept" , json!( { "id": id , "account": kims } ) );
	as_owner( "mirrors.accept" , json!( { "id": id , "account": own } ) );
	page.host.carrying.mirror_round( Timestamp::now() ).unwrap();

	let theirs = || {
		let input = json!( { "collection": "a" } );
		good( kim.page( &page.host , "docs.list" , &input ) )[ "items" ][ 0 ].take()
	};
	let on = |id: &Value| {
		json!( {
			"name": "On change" , "lambda": "lambdas/work" , "changes": "a" ,
			"input": { "steps": [ add_one( id.as_str().unwrap() ) ] } , "collections": { "a": "change" } ,
		})
	};
	page.good( "schedules.save" , &on( &json!( "sum" ) ) );
	good( kim.page( &page.host , "schedules.save" , &on( &theirs()[ "id" ] ) ) );
	page.good( "docs.set" , &json!( { "collection": "a" , "id": "sum" , "fields": { "y": 1 } } ) );

	// Until nothing has changed for a while, also with the mirror at work.
	let ( started , mut quiet , mut before ) = ( Instant::now() , Instant::now() , Value::Null );
	while quiet.elapsed() < Duration::from_secs( 5 ) {
		assert!( started.elapsed() < 2 * PATIENCE , "they set each other off for ever" );
		page.host.carrying.mirror_round( Timestamp::now() ).unwrap();
		page.host.schedules.round( Timestamp::now() );
		let now = page.count( "sum" );
		if now != before {
			( quiet , before ) = ( Instant::now() , now );
		}
		sleep( Duration::from_millis( 100 ) );
	}
	// Both ran, more than once, and each run counts on both sides.
	let sum = before.as_i64().unwrap();
	assert!( ( 4..=40 ).contains( &sum ) , "{sum}" );
	assert_eq!( theirs()[ "data" ][ "x" ] , before );
}
