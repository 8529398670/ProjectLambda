//! How much an app is used, with every way in, and the calls that failed.

use std::sync::Arc;
use std::time::Duration;

use serde_json::{ Value , json };

use super::accounts::with_two;
use super::{ HOME , Host };
use crate::encryption::Uuid;
use crate::links::Visit;
use crate::links::text::Kind;
use crate::schedules::Alone;
use crate::wire::{ Caller , Failure , Reach };

fn code( answer: &Value ) -> &str {
	answer[ "error" ][ "code" ].as_str().unwrap_or_default()
}

/// What something with this reach counts, done twice and once in vain.
fn use_it( host: &Host , change: &dyn Fn( &mut Reach ) -> bool , base: ( Uuid , Uuid , Uuid ) ) {
	for failure in
		[ None , Some( Failure::host_failed() ) , Some( Failure::too_busy( Duration::from_secs( 1 ) ) ) ]
	{
		let mut reach = Reach { app: base.2 , ..Reach::nothing( base.0 , base.1 ) };
		let is_lambda = change( &mut reach );
		let ( counts , id ) = ( host.people.counts() , Uuid::random() );
		if is_lambda {
			counts.ran( id , &reach , Uuid::random() , failure.as_ref() );
		} else {
			let reach = Arc::new( reach );
			let caller =
				if reach.visit.is_some() { Caller::Visitor( reach ) } else { Caller::Key( reach ) };
			counts.ended( id , &caller , failure.as_ref() );
		}
	}
}

#[ test ]
fn a_day_with_every_way_in() {
	let ( host , owner , kim ) = with_two();
	let home = *host.people.instance_names().values().next().unwrap();
	let app = host.apps.in_instance( home )[ 0 ].0;
	let account = host.people.accounts_of_instance( home ).unwrap()[ 0 ].0;
	let open = kim.browser.send( &host , HOME , "session.open_page" , &json!( { "path": "/test" } ) );
	assert_eq!( code( &open.envelope() ) , "" );
	let list = || {
		let found =
			owner.shell( &host , "app_usage.list" , &json!( { "instance": home.to_string() } ) );
		found[ "result" ][ "items" ][ 0 ].clone()
	};
	let before = list();
	let missing = json!( { "collection": "cards" , "id": "nothing" } );
	let failed = kim.page( &host , "docs.get" , &missing );
	assert_eq!( code( &failed ) , "not_found" );

	let base = ( home , account , app );
	let visit =
		Visit { link: account , kind: Kind::View , lambdas: false , drop: None , handshake: None };
	use_it(
		&host ,
		&|reach| {
			reach.key = Some( Uuid::random() );
			false
		} ,
		base ,
	);
	use_it(
		&host ,
		&|reach| {
			reach.visit = Some( Arc::new( visit.clone() ) );
			false
		} ,
		base ,
	);
	for is_hook in [ false , true ] {
		let alone = Alone { id: Uuid::random() , depth: 0 , is_hook , right: None , by: None };
		use_it(
			&host ,
			&|reach| {
				reach.alone = Some( alone );
				true
			} ,
			base ,
		);
	}
	// What is tried for a new version counts for nothing, and the same for the test instance.
	let tests = host.people.instances().into_iter().find( |one| one.is_test ).unwrap().id;
	use_it(
		&host ,
		&|reach| {
			reach.key = Some( Uuid::random() );
			false
		} ,
		( tests , account , app ) ,
	);

	let now = list();
	assert_eq!( now[ "people_7" ].as_u64().unwrap() , before[ "people_7" ].as_u64().unwrap() );
	assert!( now[ "who" ].to_string().contains( "Kim" ) , "{now}" );
	let more =
		|of: &str| now[ "pages" ][ of ].as_u64().unwrap() - before[ "pages" ][ of ].as_u64().unwrap();
	assert_eq!( ( more( "calls" ) , more( "errors" ) ) , ( 1 , 1 ) );
	let three = json!( { "calls": 3 , "errors": 1 } );
	assert_eq!(
		now[ "others" ] ,
		json!( { "keys": three , "links": three , "schedules": three , "webhooks": three } )
	);

	// Each failed call is there once, with whose it was and without what it said.
	let errors = owner.shell( &host , "errors.list" , &json!( { "instance": home.to_string() } ) );
	let errors = errors[ "result" ][ "items" ].as_array().unwrap().clone();
	assert_eq!( errors.len() , 5 , "{errors:?}" );
	let own = errors.iter().find( |one| one[ "code" ] == "not_found" ).unwrap();
	assert_eq!( ( &own[ "name" ] , &own[ "app" ] ) , ( &json!( "Kim" ) , &json!( "Test" ) ) );
	assert_eq!( own[ "request" ] , failed[ "request_id" ] );
	let one = json!( { "instance": home.to_string() , "request": own[ "request" ] } );
	let one = owner.shell( &host , "errors.list" , &one );
	assert_eq!( one[ "result" ][ "items" ].as_array().unwrap().len() , 1 );

	// Counting has only begun, so nothing can be called unused.
	let unused = owner.shell( &host , "app_usage.unused" , &json!( {} ) );
	assert_eq!( unused[ "result" ][ "items" ] , json!( [] ) , "{unused}" );
	for verb in [ "app_usage.list" , "app_usage.unused" , "errors.list" ] {
		let tried = kim.shell( &host , verb , &json!( { "instance": home.to_string() } ) );
		assert_ne!( code( &tried ) , "" , "{verb}" );
	}
}
