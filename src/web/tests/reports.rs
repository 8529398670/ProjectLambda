//! Reports of problems, from sending one to forgetting it.

use jiff::{ SignedDuration , Timestamp };
use serde_json::{ Value , json };

use super::Host;
use super::accounts::{ Someone , with_two };
use crate::encryption::Uuid;

fn code( answer: &Value ) -> &str {
	answer[ "error" ][ "code" ].as_str().unwrap_or_default()
}

fn list( host: &Host , who: &Someone ) -> Vec<Value> {
	let list = who.shell( host , "reports.list" , &json!( {} ) );
	list[ "result" ][ "items" ].as_array().unwrap_or_else( || panic!( "{list}" ) ).clone()
}

fn told( host: &Host , who: &Someone ) -> String {
	who.shell( host , "notices.list" , &json!( {} ) )[ "result" ][ "items" ].to_string()
}

#[ test ]
fn a_report_from_sending_to_forgetting() {
	let ( host , owner , kim ) = with_two();
	let home = *host.people.instance_names().values().next().unwrap();
	let request = Uuid::random().to_string();
	let input = json!( {
		"instance": home.to_string() , "app": host.apps.in_instance( home )[ 0 ].0.to_string() ,
		"message": "The board is empty" , "link": "/test" , "browser": "Firefox" ,
		"versions": [ "test/pages/one 1" ] , "errors": [ format!( "host_error {request}" ) , "offline" ] ,
		"picture": "_9j_4A" ,
	});
	let sent = kim.shell( &host , "reports.send" , &input );
	assert_eq!( code( &sent ) , "" , "{sent}" );
	assert!( told( &host , &owner ).contains( "Kim reports a problem with Test" ) );
	assert_eq!( list( &host , &kim ).len() , 0 );
	let found = list( &host , &owner );
	assert_eq!( found[ 0 ][ "errors" ][ 0 ] , json!( { "code": "host_error" , "request": request } ) );
	assert_eq!( found[ 0 ][ "errors" ][ 1 ] , json!( { "code": "offline" , "request": null } ) );
	let id = &found[ 0 ][ "id" ];
	let picture = owner.shell( &host , "reports.picture" , &json!( { "id": id } ) );
	assert_eq!( picture[ "result" ][ "picture" ] , "_9j_4A" );
	for verb in [ "reports.picture" , "reports.answer" ] {
		let tried = kim.shell( &host , verb , &json!( { "id": id , "text": "Mine" } ) );
		assert_eq!( code( &tried ) , "not_found" );
	}

	// What is wrong is refused, and somebody else's instance too.
	for ( field , value ) in [
		( "message" , json!( "" ) ) ,
		( "message" , json!( "a".repeat( 4001 ) ) ) ,
		( "picture" , json!( "PHN2Zz4" ) ) ,
		( "errors" , json!( vec![ "a"; 21 ] ) ) ,
	] {
		let mut wrong = input.clone();
		wrong[ field ] = value;
		assert_eq!( code( &kim.shell( &host , "reports.send" , &wrong ) ) , "bad_input" , "{field}" );
	}
	let mut wrong = input.clone();
	wrong[ "instance" ] = json!( host.people.add_test_instance().id.to_string() );
	assert_eq!( code( &kim.shell( &host , "reports.send" , &wrong ) ) , "not_found" );

	// An answer and the end of it are told, and count for everybody.
	let answer = json!( { "id": id , "text": "It is back" } );
	assert_eq!( code( &owner.shell( &host , "reports.answer" , &answer ) ) , "" );
	assert!( told( &host , &kim ).contains( "It is back" ) );
	host.reports.drop_old( Timestamp::now() + SignedDuration::from_hours( 24 * 400 ) ).unwrap();
	assert_eq!( list( &host , &owner ).len() , 1 );
	let closing = json!( { "id": id , "closes": true } );
	assert_eq!( code( &owner.shell( &host , "reports.answer" , &closing ) ) , "" );
	assert_eq!( code( &owner.shell( &host , "reports.answer" , &closing ) ) , "not_possible" );
	assert!( told( &host , &kim ).contains( "closed your report" ) );
	host.reports.drop_old( Timestamp::now() + SignedDuration::from_hours( 24 * 29 ) ).unwrap();
	assert_eq!( list( &host , &owner ).len() , 1 );
	host.reports.drop_old( Timestamp::now() + SignedDuration::from_hours( 24 * 31 ) ).unwrap();
	assert_eq!( list( &host , &owner ).len() , 0 );

	let codes: Vec<_> = ( 0..25 ).map( |_| kim.shell( &host , "reports.send" , &input ) ).collect();
	assert_eq!( codes.iter().filter( |one| code( one ) == "too_many_requests" ).count() , 5 );
}
