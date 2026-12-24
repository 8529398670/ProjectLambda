use serde_json::Value;

use super::super::client::send;
use super::{ Releasing , Repo };
use crate::config::load_file;
use crate::releases::Order;
use crate::runner::Built;

impl Releasing {
	/// Has the engine do something, as a command would.
	fn order( &self , order: Order ) -> Value {
		std::thread::scope( |scope| {
			let answer = scope.spawn( || self.engine().order( order ).unwrap().to_string() );
			while !answer.is_finished() {
				self.finish( "2026-01-01T12:00:00+00:00[UTC]" );
			}
			serde_json::from_str( &answer.join().unwrap() ).unwrap()
		} )
	}

	fn go_back( &self , name: &str , commit: Option<&str> ) -> Value {
		let commit = commit.map( str::to_owned );
		self.order( Order::GoBack { name: format!( "apps/{name}" ) , commit } )
	}
}

#[ test ]
fn going_back_and_on() {
	let repo = Repo::new();
	repo.page( "board" , "one" , "lambdas/add" );
	repo.lambda( "add" , "one" );
	let first = repo.commit();
	let all = Releasing::new( &repo );
	all.turn();
	let none = all.go_back( "lambdas/add" , None );
	assert_eq!( none[ "problem" ] , "there is no version before this one" );
	repo.page( "board" , "two" , "lambdas/add" );
	repo.lambda( "add" , "two" );
	let second = repo.commit();
	all.turn();
	let back = all.go_back( "lambdas/add" , None );
	assert_eq!( back[ "commit" ] , first[ ..10 ] );
	assert_eq!( back[ "others" ] , serde_json::json!( [ "apps/pages/board" ] ) );
	assert_eq!( all.commit( "lambdas/add" ) , first );
	assert_eq!( all.commit( "pages/board" ) , second );

	// New commits leave it alone, and a page that calls it says so.
	repo.page( "board" , "three" , "lambdas/add" );
	repo.lambda( "add" , "three" );
	let third = repo.commit();
	all.turn();
	assert_eq!( all.commit( "lambdas/add" ) , first );
	assert_eq!( all.state( "lambdas/add" ) , format!( "held it stays on {}" , &first[ ..10 ] ) );
	assert_eq!( all.commit( "pages/board" ) , third );
	let state = all.state( "pages/board" );
	assert!(
		state.contains( "it calls apps/lambdas/add, which stays on an older version" ) ,
		"{state}"
	);

	assert_eq!( all.go_back( "lambdas/add" , Some( &second[ ..8 ] ) )[ "commit" ] , second[ ..10 ] );
	assert_eq!( all.commit( "lambdas/add" ) , second );
	let wrong = all.go_back( "lambdas/add" , Some( "0123456789" ) );
	assert_eq!( wrong[ "problem" ] , "there is no commit 0123456789" );
	let wrong = all.go_back( "lambdas/add" , Some( "main" ) );
	assert!( wrong[ "problem" ].as_str().unwrap().contains( "at least 7 signs" ) );

	let followed = all.order( Order::Follow { name: "apps/lambdas/add".to_owned() } );
	assert_eq!( followed , serde_json::json!( {} ) );
	all.turn();
	assert_eq!( all.commit( "lambdas/add" ) , third );
	assert_eq!( all.state( "lambdas/add" ) , "live" );
	let none = all.order( Order::Follow { name: "apps/lambdas/none".to_owned() } );
	assert_eq!( none[ "problem" ] , "there is no apps/lambdas/none" );
}

#[ test ]
fn a_pin() {
	let repo = Repo::new();
	repo.lambda( "add" , "one" );
	let first = repo.commit();
	let all = Releasing::new( &repo );
	all.turn();
	repo.lambda( "add" , "two" );
	repo.write( "lambdas/add/config.yaml" , &format!( "timeout: 20s\npin: \"{first}\"\n" ) );
	repo.commit();
	all.turn();
	assert_eq!( all.commit( "lambdas/add" ) , first );
	assert_eq!( all.state( "lambdas/add" ) , format!( "held it is pinned to {}" , &first[ ..10 ] ) );
	repo.write( "lambdas/add/config.yaml" , "pin: \"0123456789\"\n" );
	repo.commit();
	all.turn();
	let state = all.state( "lambdas/add" );
	assert!( state.starts_with( "failed its pin does not work: there is no commit" ) , "{state}" );
	assert_eq!( all.commit( "lambdas/add" ) , first );
	repo.write( "lambdas/add/config.yaml" , "timeout: 20s\n" );
	let last = repo.commit();
	all.turn();
	assert_eq!( all.commit( "lambdas/add" ) , last );
}

#[ test ]
fn images() {
	let repo = Repo::new();
	repo.lambda( "add" , "one" );
	repo.write( "lambdas/add/Dockerfile" , "FROM alpine\n" );
	repo.commit();
	let all = Releasing::new( &repo );
	let failed = || Built::Failed( "no network".to_owned() );
	all.seen.outcomes.lock().unwrap().push( failed() );
	all.turn();
	assert_eq!(
		all.state( "lambdas/add" ) ,
		"failed its image is not built: no network. It said: it is only a test"
	);
	// What failed is tried again only when the owner says so.
	all.turn();
	assert!( all.live( "lambdas/add" ).is_none() );
	let build = || Order::Build { name: "apps/lambdas/add".to_owned() , is_fresh: false };
	let report = all.order( build() );
	assert_eq!( report[ "problem" ] , Value::Null , "{report}" );
	assert_eq!( all.state( "lambdas/add" ) , "live" );
	let image = || all.live( "lambdas/add" ).unwrap().image.unwrap();
	let first = image();
	assert_eq!( all.order( build() )[ "problem" ] , Value::Null );
	let second = image();
	assert_ne!( second , first );

	// One that is old is built again in a night, and stays if that fails.
	all.finish( "2100-01-01T12:00:00+00:00[UTC]" );
	assert_eq!( image() , second );
	all.seen.outcomes.lock().unwrap().push( failed() );
	all.finish( "2100-01-01T03:00:00+00:00[UTC]" );
	assert_eq!( image() , second );
	assert!( all.state( "lambdas/add" ).contains( "it has its old image" ) );
	all.finish( "2100-01-02T03:00:00+00:00[UTC]" );
	assert_ne!( image() , second );
}

#[ test ]
fn webhooks() {
	let repo = Repo::new();
	repo.lambda( "add" , "one" );
	repo.commit();
	let all = Releasing::new( &repo );
	all.turn();
	repo.lambda( "add" , "two" );
	let second = repo.commit();
	let noon = "2026-01-01T12:00:00+00:00[UTC]";
	let ask = |name: &str , method: &str , signature: &str| {
		let headers = [ ( "X-Hub-Signature-256" , signature ) , ( "Content-Type" , "application/json" ) ];
		send( &all.host , method , &format!( "/_host/hooks/repo/{name}" ) , &headers , b"Hello, World!" )
			.status
	};
	// From the documentation of GitHub.
	let good = "sha256=757107ea0eb2509fc211221cce984b8a37570b6d7586c22c46f4379c8b043e17";
	let other = good.replace( '5' , "6" );
	assert_eq!( ask( "apps" , "POST" , &other ) , 403 );
	assert_eq!( ask( "apps" , "POST" , "" ) , 403 );
	assert_eq!( ask( "none" , "POST" , good ) , 403 );
	assert_eq!( ask( "apps" , "GET" , good ) , 405 );
	// The next look would be in an hour.
	all.finish( noon );
	assert_ne!( all.commit( "lambdas/add" ) , second );
	assert_eq!( ask( "apps" , "POST" , good ) , 202 );
	all.finish( noon );
	assert_eq!( all.commit( "lambdas/add" ) , second );
}

#[ test ]
fn adding_a_repo() {
	let ( repo , more ) = ( Repo::new() , Repo::new() );
	repo.lambda( "add" , "one" );
	repo.commit();
	let all = Releasing::new( &repo );
	all.turn();
	let add = |name: &str , address: &str| all.engine().add_repo( name , address , None ).unwrap();
	let empty = add( "more" , &more.address() ).unwrap_err();
	assert!( empty.contains( "Nothing was changed" ) , "{empty}" );
	assert!( add( "apps" , "https://example.com/a" ).unwrap_err().contains( "already" ) );
	assert!( add( "More" , "https://example.com/a" ).unwrap_err().contains( "lowercase" ) );
	assert!( add( "more" , "http://example.com/a" ).unwrap_err().contains( "https://" ) );
	assert!( add( "more" , "https://me:word@example.com/a" ).unwrap_err().contains( "password" ) );
	more.lambda( "film" , "one" );
	more.commit();
	let file = &all.host.settings.file;
	// One that nobody can change by hand any more would be worse than none.
	let before = std::fs::read_to_string( file ).unwrap();
	std::fs::write(
		file ,
		format!( "{before}# The repos.\nrepos:\n  apps: {{address: \"{}\"}}\n" , repo.address() ) ,
	)
	.unwrap();
	add( "more" , &more.address() ).unwrap();
	all.turn();
	assert_eq!( all.host.apps.pieces().all().len() , 2 );
	let text = std::fs::read_to_string( file ).unwrap();
	assert!( text.starts_with( &before ) && text.contains( "# The repos." ) , "{text}" );
	assert_eq!( load_file( file ).unwrap().0.repos.len() , 2 );
}
