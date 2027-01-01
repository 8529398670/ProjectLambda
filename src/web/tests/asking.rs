//! Asking for access, for what is there, what is not, and what is somewhere else.

use std::time::{ Duration , Instant };

use jiff::{ SignedDuration , Timestamp };
use serde_json::{ Value , json };

use super::accounts::{ Someone , with_two };
use super::sign_in::Browser;
use super::{ HOME , Host };
use crate::encryption::Uuid;

fn code( answer: &Value ) -> &str {
	answer[ "error" ][ "code" ].as_str().unwrap_or_default()
}

fn ask( host: &Host , who: &Someone , link: &str ) -> Duration {
	let started = Instant::now();
	let answer = who.shell( host , "asking.ask" , &json!( { "link": link , "message": "Please" } ) );
	let took = started.elapsed();
	assert_eq!( ( code( &answer ) , &answer[ "result" ] ) , ( "" , &Value::Null ) , "{answer}" );
	took
}

fn asks( host: &Host , who: &Someone ) -> Vec<Value> {
	host.asking.look( Timestamp::now() ).unwrap();
	let list = who.shell( host , "asking.list" , &json!( {} ) );
	list[ "result" ][ "items" ].as_array().unwrap_or_else( || panic!( "{list}" ) ).clone()
}

fn told( host: &Host , who: &Someone , part: &str ) -> usize {
	let list = who.shell( host , "notices.list" , &json!( {} ) );
	let items = list[ "result" ][ "items" ].as_array().unwrap().iter();
	items.filter( |one| one[ "text" ].as_str().unwrap().contains( part ) ).count()
}

/// Opens the app of the tests only to some.
fn limit( host: &Host , owner: &Someone , instance: Uuid ) {
	let app = host.apps.in_instance( instance )[ 0 ].0;
	let input = json!( {
		"instance": instance.to_string() , "app": app.to_string() , "is_limited": true ,
		"people": [] , "groups": [] , "off": [] ,
	});
	let saved = owner.shell( host , "app_rights.save" , &input );
	assert_eq!( code( &saved ) , "" , "{saved}" );
}

#[ test ]
fn the_same_answer_whatever_is_there() {
	let ( host , owner , kim ) = with_two();
	let home = *host.people.instance_names().values().next().unwrap();
	limit( &host , &owner , home );
	let doc =
		json!( { "collection": "cards" , "id": "secret-card" , "create": true , "fields": {} } );
	assert_eq!( code( &owner.page( &host , "docs.set" , &doc ) ) , "" );
	let links = [
		"/test" ,
		"/nothing" ,
		"/test/~nowhere/" ,
		"https://elsewhere.example/test" ,
		"/test?card=secret-card" ,
		&format!( "{HOME}/test" ) ,
	];
	let times: Vec<_> = links.iter().map( |link| ask( &host , &kim , link ) ).collect();
	for took in &times {
		let range = Duration::from_millis( 300 )..Duration::from_millis( 420 );
		assert!( range.contains( took ) , "{times:?}" );
	}
	// Only whoever can let somebody in hears of it, and only of what is there.
	let found = asks( &host , &owner );
	let what: Vec<_> = found.iter().map( |one| one[ "link" ].as_str().unwrap() ).collect();
	assert_eq!( what , [ links[ 0 ] , links[ 4 ] , links[ 5 ] ] , "{found:?}" );
	assert_eq!( found[ 0 ][ "what" ] , "app" );
	assert_eq!( asks( &host , &kim ).len() , 0 );
	assert_eq!( told( &host , &owner , "Kim asks" ) , 3 );
	assert_eq!( told( &host , &kim , "" ) , 0 );

	// Not twice on a day, and not more than ten.
	ask( &host , &kim , "/test" );
	assert_eq!( asks( &host , &owner ).len() , 3 );
	for at in 0..8 {
		ask( &host , &kim , &format!( "/test?{at}" ) );
	}
	assert_eq!( asks( &host , &owner ).len() , 3 + 10 - links.len() );

	// Nobody else can do anything about one, and what was dropped is not told.
	let id = json!( { "id": found[ 1 ][ "id" ] } );
	assert_eq!( code( &kim.shell( &host , "asking.let_in" , &id ) ) , "not_found" );
	assert_eq!( code( &kim.shell( &host , "asking.drop" , &id ) ) , "not_found" );
	assert_eq!( code( &owner.shell( &host , "asking.drop" , &id ) ) , "" );
	assert_eq!( code( &owner.shell( &host , "asking.let_in" , &id ) ) , "not_found" );
	assert_eq!( told( &host , &kim , "" ) , 0 );

	let id = json!( { "id": found[ 0 ][ "id" ] } );
	let done = owner.shell( &host , "asking.let_in" , &id );
	assert_eq!( code( &done ) , "" , "{done}" );
	let opened = kim.browser.send( &host , HOME , "session.open_page" , &json!( { "path": "/test" } ) );
	assert_eq!( code( &opened.envelope() ) , "" );
	assert!( told( &host , &kim , "You can open now" ) > 0 );
	assert!( asks( &host , &owner ).len() < 7 );

	// The day after there can be another one, and everything ends.
	let later = Timestamp::now() + SignedDuration::from_hours( 24 * 31 );
	host.asking.look( later ).unwrap();
	assert_eq!( asks( &host , &owner ).len() , 0 );
}

#[ test ]
fn a_doc_is_for_whoever_can_share_it() {
	let ( host , owner , kim ) = with_two();
	let home = *host.people.instance_names().values().next().unwrap();
	let ada = host.people.add_test_person( home , "Ada" );
	let ada = Someone::new( &host , super::sign_in::secret_of( &ada.address ) );
	let doc = json!( { "collection": "cards" , "id": "a-card" , "create": true , "fields": {} } );
	assert_eq!( code( &ada.page( &host , "docs.set" , &doc ) ) , "" );
	ask( &host , &kim , "/test?card=a-card" );
	ask( &host , &kim , "/test?card=no-card" );
	// The owner of the host is not told that this card exists.
	assert_eq!( asks( &host , &owner ).len() , 0 );
	let found = asks( &host , &ada );
	assert_eq!( found.len() , 1 , "{found:?}" );
	assert_eq!( ( &found[ 0 ][ "what" ] , &found[ 0 ][ "doc" ][ "id" ] ) , ( &json!( "doc" ) , &json!( "a-card" ) ) );
	let id = json!( { "id": found[ 0 ][ "id" ] } );
	assert_eq!( code( &ada.shell( &host , "asking.let_in" , &id ) ) , "not_possible" );
	assert_eq!( told( &host , &ada , "that you can share" ) , 1 );
}

#[ test ]
fn somebody_of_another_instance_gets_a_place() {
	let ( host , owner , _ ) = with_two();
	let far = host.people.add_test_instance().id;
	let link = host.people.add_test_person( far , "Cy" );
	let cy = Browser::signed_in_with( &host , super::sign_in::secret_of( &link.address ) );
	let cy = Someone { browser: cy , key: String::new() };
	ask( &host , &cy , "/test" );
	let found = asks( &host , &owner );
	assert_eq!( found[ 0 ][ "what" ] , "place" , "{found:?}" );
	let done = owner.shell( &host , "asking.let_in" , &json!( { "id": found[ 0 ][ "id" ] } ) );
	assert_eq!( code( &done ) , "" , "{done}" );
	let opened = cy.browser.send( &host , HOME , "session.open_page" , &json!( { "path": "/test" } ) );
	assert_eq!( code( &opened.envelope() ) , "" );
	assert_eq!( told( &host , &cy , "You can open now" ) , 1 );
}
