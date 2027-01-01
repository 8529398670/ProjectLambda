//! Maintenance in both modes, for everybody who can ask for something.

use std::path::Path;
use std::thread::sleep;
use std::time::Duration;

use jiff::{ SignedDuration , Timestamp };
use serde_json::{ Value , json };

use super::accounts::{ Someone , with_two };
use super::api_keys::Shell;
use super::jobs::Page;
use super::sign_in::Browser;
use super::{ HOME , Host , going };
use crate::encryption::Uuid;

fn code( answer: &Value ) -> &str {
	answer[ "error" ][ "code" ].as_str().unwrap_or_default()
}

fn in_minutes( minutes: i64 ) -> String {
	( Timestamp::now() + SignedDuration::from_mins( minutes ) ).to_string()
}

fn plan( host: &Host , who: &Someone , mode: &str , starts: i64 , ends: i64 ) -> Value {
	let input =
		json!( { "mode": mode , "starts": in_minutes( starts ) , "ends": in_minutes( ends ) } );
	who.shell( host , "maintenance.plan" , &input )
}

fn save( host: &Host , who: &Someone ) -> Value {
	let id = Uuid::random().to_string();
	let input =
		json!( { "collection": "cards" , "id": id , "create": true , "fields": { "n": 1 } } );
	who.page( host , "docs.set" , &input )
}

fn read( host: &Host , who: &Someone ) -> Value {
	who.page( host , "docs.list" , &json!( { "collection": "cards" } ) )
}

#[ test ]
fn everybody_reads_and_nobody_but_the_owner_changes() {
	let ( host , owner , kim ) = with_two();
	assert_eq!( code( &plan( &host , &kim , "closed" , 0 , 10 ) ) , "not_allowed" );
	assert_eq!( code( &kim.shell( &host , "maintenance.end" , &json!( {} ) ) ) , "not_allowed" );

	// Nothing happens before its time.
	assert_eq!( code( &plan( &host , &owner , "closed" , 5 , 10 ) ) , "" );
	assert_eq!( code( &save( &host , &kim ) ) , "" );

	let planned = plan( &host , &owner , "read_only" , -1 , 10 );
	assert_eq!( code( &planned ) , "" , "{planned}" );
	assert_eq!( code( &read( &host , &kim ) ) , "" );
	let refused = save( &host , &kim );
	assert_eq!( code( &refused ) , "read_only_now" , "{refused}" );
	assert_eq!( refused[ "status" ] , 503 );
	assert_eq!( refused[ "error" ][ "retry_after" ] , 60 );
	assert_eq!( refused[ "error" ][ "details" ][ "ends" ] , planned[ "result" ][ "ends" ] );
	assert_eq!( code( &save( &host , &owner ) ) , "" );
	// Opening a page is no change, whoever does it.
	let opened = kim.browser.send( &host , HOME , "session.open_page" , &json!( { "path": "/test" } ) );
	assert_eq!( code( &opened.envelope() ) , "" );

	assert_eq!( code( &owner.shell( &host , "maintenance.end" , &json!( {} ) ) ) , "" );
	assert_eq!( code( &save( &host , &kim ) ) , "" );
}

#[ test ]
fn a_closed_host_lets_only_the_owner_in() {
	let ( host , owner , kim ) = with_two();
	assert_eq!( code( &plan( &host , &owner , "closed" , -1 , 10 ) ) , "" );
	for answer in [ read( &host , &kim ) , save( &host , &kim ) , kim.shell( &host , "apps.list" , &json!( {} ) ) ]
	{
		assert_eq!( code( &answer ) , "closed_now" , "{answer}" );
	}
	assert_eq!( code( &kim.shell( &host , "session.me" , &json!( {} ) ) ) , "" );
	assert_eq!( code( &read( &host , &owner ) ) , "" );
	assert_eq!( code( &save( &host , &owner ) ) , "" );

	// It ends by itself, with nobody doing anything.
	host.people.run_out_maintenance();
	assert_eq!( code( &save( &host , &kim ) ) , "" );

	// It is there again after a restart.
	assert_eq!( code( &plan( &host , &owner , "closed" , -1 , 10 ) ) , "" );
	let repo = Path::new( env!( "CARGO_MANIFEST_DIR" ) ).join( "tests/browser/repo" );
	let host = host.restart( &repo );
	let again = |who: Someone| Someone { browser: who.browser.without_line() , key: who.key };
	let ( owner , kim ) = ( again( owner ) , again( kim ) );
	assert_eq!( code( &kim.shell( &host , "apps.list" , &json!( {} ) ) ) , "closed_now" );
	assert_eq!( code( &owner.shell( &host , "maintenance.end" , &json!( {} ) ) ) , "" );
	assert_eq!( code( &kim.shell( &host , "apps.list" , &json!( {} ) ) ) , "" );
}

#[ test ]
fn it_always_has_an_end() {
	let ( host , owner , _ ) = with_two();
	let no_end = owner.shell( &host , "maintenance.plan" , &json!( { "mode": "closed" } ) );
	for answer in [
		no_end ,
		plan( &host , &owner , "closed" , 10 , 5 ) ,
		plan( &host , &owner , "closed" , -10 , -5 ) ,
		plan( &host , &owner , "closed" , 0 , 8 * 24 * 60 ) ,
		plan( &host , &owner , "closed" , 400 * 24 * 60 , 400 * 24 * 60 + 5 ) ,
		plan( &host , &owner , "slow" , 0 , 5 ) ,
	] {
		assert_eq!( code( &answer ) , "bad_input" , "{answer}" );
	}
}

/// Plans one at once, and has the jobs look at it.
fn rest_now( host: &Host , owner: &Browser ) {
	let input =
		json!( { "mode": "closed" , "starts": in_minutes( -1 ) , "ends": in_minutes( 10 ) } );
	let planned = owner.send( host , HOME , "maintenance.plan" , &input ).envelope();
	assert_eq!( code( &planned ) , "" , "{planned}" );
	host.jobs.look_at_maintenance();
}

fn end_now( host: &Host , owner: &Browser ) {
	let ended = owner.send( host , HOME , "maintenance.end" , &json!( {} ) ).envelope();
	assert_eq!( code( &ended ) , "" , "{ended}" );
	host.jobs.look_at_maintenance();
	host.jobs.look_for_room();
}

#[ test ]
fn jobs_rest_and_go_on_afterwards() {
	let page = Page::open();
	let steps = json!( [
		{ "verb": "run.save" , "input": { "note": "far" } } ,
		{ "verb": "run.progress" , "input": { "done": 0.1 } } ,
		{ "until_cancelled": true } ,
	]);
	let id = page.start( "lambdas/work" , &steps );
	page.wait_for_progress( &id );
	rest_now( &page.host , &page.browser );
	assert_eq!( page.wait( &id , &[ "waiting" ] )[ "try" ] , 1 );
	page.host.jobs.look_for_room();
	assert_eq!( page.status( &id )[ "state" ] , "waiting" );

	// The owner can look whether everything works.
	let look = page.start( "lambdas/work" , &json!( [] ) );
	page.wait( &look , &[ "finished" ] );
	assert_eq!( page.status( &id )[ "state" ] , "waiting" );

	// It has not ended, so somebody can still cancel it or wait.
	end_now( &page.host , &page.browser );
	assert_eq!( page.wait( &id , &[ "running" ] )[ "try" ] , 2 );
	sleep( Duration::from_millis( 500 ) );
	assert_eq!( page.status( &id )[ "state" ] , "running" , "it was told to stop again" );
	page.of_job( "lambdas.cancel" , &id );
	page.wait( &id , &[ "cancelled" ] );

	// One that rests can be cancelled, and the host can start again meanwhile.
	let ( one , two ) = ( page.start( "lambdas/work" , &steps ) , page.start( "lambdas/work" , &steps ) );
	page.wait_for_progress( &one );
	page.wait_for_progress( &two );
	rest_now( &page.host , &page.browser );
	page.wait( &one , &[ "waiting" ] );
	page.wait( &two , &[ "waiting" ] );
	page.of_job( "lambdas.cancel" , &one );
	assert_eq!( page.status( &one )[ "state" ] , "cancelled" );
	let page = page.restart( |job| {
		if job[ "state" ] == "waiting" {
			assert_eq!( job[ "crashes" ] , 0 );
		}
	});
	sleep( Duration::from_millis( 500 ) );
	assert_eq!( page.status( &two )[ "state" ] , "waiting" );
	end_now( &page.host , &page.browser );
	page.wait( &two , &[ "running" ] );
	page.of_job( "lambdas.cancel" , &two );
	page.wait( &two , &[ "cancelled" ] );
}

#[ test ]
fn a_schedule_runs_once_afterwards() {
	let shell = Shell::open_with( going::repo() );
	let ( _ , key ) = shell.make( &shell.owner , json!( {} ) );
	let at = going::save( &shell , &key , "Often" , &json!( { "cron": "* * * * *" } ) );
	rest_now( &shell.host , &shell.owner );
	for more in 0..3 {
		shell.host.schedules.round( at + SignedDuration::from_mins( more ) );
	}
	assert_eq!( going::jobs( &shell , &shell.owner ).len() , 0 );
	end_now( &shell.host , &shell.owner );
	let later = at + SignedDuration::from_mins( 3 );
	shell.host.schedules.round( later );
	shell.host.schedules.round( later );
	going::rest( &shell , &shell.owner );
	assert_eq!( going::jobs( &shell , &shell.owner ).len() , 1 );
}

fn notes( host: &Host , who: &Someone ) -> Vec<String> {
	let counted = who.shell( host , "notices.count" , &json!( {} ) );
	let first = who.shell( host , "session.me" , &json!( {} ) );
	assert_eq!( counted[ "result" ][ "notes" ] , first[ "result" ][ "notes" ] );
	let all = first[ "result" ][ "notes" ].as_array().unwrap();
	all.iter().map( |one| one[ "text" ].as_str().unwrap().to_owned() ).collect()
}

fn first_note( host: &Host , who: &Someone ) -> Value {
	who.shell( host , "session.me" , &json!( {} ) )[ "result" ][ "notes" ][ 0 ].clone()
}

#[ test ]
fn announcements_for_everybody_and_for_some() {
	let ( host , owner , kim ) = with_two();
	let home = *host.people.instance_names().values().next().unwrap();
	let far = host.people.add_test_instance().id;
	let someone = |instance , name: &str , role: &str| {
		let link = host.people.add_test_person( instance , name );
		let all = host.people.accounts_of_instance( instance ).unwrap();
		let account = all.into_iter().find( |( _ , own )| own == name ).unwrap().0;
		let input = json!( { "instance": instance.to_string() , "account": account.to_string() , "role": role } );
		assert_eq!( code( &owner.shell( &host , "members.set_role" , &input ) ) , "" );
		Browser::signed_in_with( &host , super::sign_in::secret_of( &link.address ) )
	};
	let admin = someone( home , "Ada" , "instance-admin" );
	let plain = someone( home , "Bo" , "admin" );
	let away = someone( far , "Cy" , "instance-admin" );
	let as_shell =
		|who: &Browser , verb: &str , input: &Value| who.send( &host , HOME , verb , input ).envelope();

	let id = Uuid::random().to_string();
	let all = json!( { "id": id , "text": "  Hello\n all " , "tells": true } );
	for who in [ &admin , &plain , &away ] {
		assert_eq!( code( &as_shell( who , "notes.save" , &all ) ) , "not_allowed" );
		assert_eq!( code( &as_shell( who , "notes.list" , &json!( {} ) ) ) , "not_allowed" );
	}
	assert_eq!( code( &owner.shell( &host , "notes.save" , &all ) ) , "" );
	assert_eq!( notes( &host , &kim ) , [ "Hello all" ] );

	// An instance admin has those of their own, and nobody else can touch them.
	let own_id = Uuid::random().to_string();
	let own = json!( { "id": own_id , "instance": home.to_string() , "text": "Only here" } );
	assert_eq!( code( &as_shell( &plain , "notes.save" , &own ) ) , "role_too_low" );
	assert_eq!( code( &as_shell( &away , "notes.save" , &own ) ) , "not_found" );
	assert_eq!( code( &as_shell( &admin , "notes.save" , &own ) ) , "" );
	assert_eq!( notes( &host , &kim ).len() , 2 );
	let there = as_shell( &away , "session.me" , &json!( {} ) );
	assert_eq!( there[ "result" ][ "notes" ].as_array().unwrap().len() , 1 , "{there}" );
	let theft = json!( { "id": id , "instance": home.to_string() , "text": "Mine" } );
	assert_eq!( code( &as_shell( &admin , "notes.save" , &theft ) ) , "not_found" );
	as_shell( &admin , "notes.remove" , &json!( { "id": id , "instance": home.to_string() } ) );
	as_shell( &away , "notes.remove" , &json!( { "id": own_id , "instance": far.to_string() } ) );
	assert_eq!( notes( &host , &kim ).len() , 2 );

	// It goes out once, and to everybody once.
	let notes_loop = crate::notes::Notes {
		people: std::sync::Arc::clone( &host.people ) ,
		live: std::sync::Arc::clone( &host.live ) ,
	};
	let mut shown = std::collections::BTreeSet::new();
	notes_loop.look( &mut shown ).unwrap();
	notes_loop.look( &mut shown ).unwrap();
	let list = kim.shell( &host , "notices.list" , &json!( {} ) );
	let told = list[ "result" ][ "items" ].as_array().unwrap().iter();
	assert_eq!( told.filter( |one| one[ "text" ] == "Hello all" ).count() , 1 , "{list}" );

	// Closed for one person, on every device of theirs, until the text is another.
	let close = json!( { "id": id , "mark": first_note( &host , &kim )[ "mark" ] } );
	kim.shell( &host , "notes.close" , &json!( { "id": id , "mark": "of something else" } ) );
	assert_eq!( notes( &host , &kim ).len() , 2 );
	kim.shell( &host , "notes.close" , &close );
	assert_eq!( notes( &host , &kim ) , [ "Only here" ] );
	assert_eq!( notes( &host , &owner ).len() , 2 );
	let other = json!( { "id": id , "text": "Hello again" , "only": [ far.to_string() ] } );
	assert_eq!( code( &owner.shell( &host , "notes.save" , &other ) ) , "" );
	assert_eq!( notes( &host , &kim ) , [ "Only here" ] );
	let back = json!( { "id": id , "text": "Hello again" } );
	assert_eq!( code( &owner.shell( &host , "notes.save" , &back ) ) , "" );
	assert_eq!( notes( &host , &kim ).len() , 2 );

	// Before its start and after its end there is nothing.
	for ( starts , ends ) in [ ( 5 , 10 ) , ( -10 , 1 ) ] {
		let input = json!( {
			"id": id , "text": "Hello later" , "starts": in_minutes( starts ) , "ends": in_minutes( ends ) ,
		});
		assert_eq!( code( &owner.shell( &host , "notes.save" , &input ) ) , "" );
		assert_eq!( notes( &host , &kim ).len() , if starts > 0 { 1 } else { 2 } );
	}
	let long = json!( { "id": id , "text": "a".repeat( 501 ) } );
	assert_eq!( code( &owner.shell( &host , "notes.save" , &long ) ) , "bad_input" );
	owner.shell( &host , "notes.remove" , &json!( { "id": id } ) );
	host.people.clean_notes().unwrap();
	assert_eq!( notes( &host , &kim ) , [ "Only here" ] );
}

#[ test ]
fn maintenance_is_announced() {
	let ( host , owner , kim ) = with_two();
	let now = |who: &Someone| {
		who.shell( &host , "session.me" , &json!( {} ) )[ "result" ][ "maintenance" ].clone()
	};
	assert_eq!( now( &kim ) , Value::Null );
	plan( &host , &owner , "closed" , 60 , 90 );
	let first = now( &kim );
	assert_eq!( ( &first[ "stage" ] , &first[ "is_closed" ] ) , ( &json!( "planned" ) , &json!( false ) ) );
	kim.shell( &host , "notes.close" , &json!( { "id": first[ "id" ] , "mark": first[ "mark" ] } ) );
	assert_eq!( now( &kim )[ "is_closed" ] , true );
	// It comes once more shortly before.
	plan( &host , &owner , "closed" , 10 , 90 );
	assert_eq!( ( &now( &kim )[ "stage" ] , &now( &kim )[ "is_closed" ] ) , ( &json!( "soon" ) , &json!( false ) ) );
	plan( &host , &owner , "closed" , -1 , 90 );
	assert_eq!( now( &kim )[ "stage" ] , "on" );
}
