//! Lambdas that reach every public site: the host lets them do nothing but bring files.

use serde_json::{ Value , json };

use super::jobs::key_of;
use super::line::with_key;
use super::rights::every_verb;
use super::sign_in::{ Browser , with_app };
use super::{ HOME , Host };

struct Page {
	host: Host ,
	browser: Browser ,
	key: String ,
}

impl Page {
	/// The page of the test app, with two docs.
	fn open() -> Self {
		let host = with_app();
		let browser = Browser::signed_in( &host );
		let key = key_of( &host , &browser , "/test" );
		let page = Self { host , browser , key };
		for id in [ "mine" , "other" ] {
			let input =
				json!( { "collection": "cards" , "id": id , "data": { "title": "private" } } );
			assert_eq!( code( &page.send( "docs.create" , &input ) ) , "" );
		}
		page
	}

	fn send( &self , verb: &str , input: &Value ) -> Value {
		let request = json!( { "verb": verb , "input": input } ).to_string();
		let body = with_key( &request , &self.key );
		self.browser.ask( &self.host , &[ ( "Origin" , HOME ) ] , &body ).envelope()
	}

	fn call( &self , lambda: &str , input: &Value , into: Option<&str> ) -> Value {
		let mut input = json!( { "lambda": lambda , "input": input } );
		if let Some( doc ) = into {
			input[ "into" ] = json!( { "collection": "cards" , "doc": doc } );
		}
		self.send( "lambdas.call" , &input )
	}

	/// What came of each step, and the context.
	fn fetch( &self , steps: &Value , into: Option<&str> ) -> ( Vec<Value> , Value ) {
		let mut answer = self.call( "lambdas/fetcher" , &json!( { "steps": steps } ) , into );
		assert_eq!( code( &answer ) , "" , "{answer}" );
		let answers = answer[ "result" ][ "answers" ].as_array().unwrap().clone();
		( answers , answer[ "result" ][ "context" ].take() )
	}

	fn files( &self , doc: &str ) -> Vec<Value> {
		let input = json!( { "collection": "cards" , "doc": doc } );
		self.send( "files.list" , &input )[ "result" ][ "items" ].as_array().unwrap().clone()
	}
}

fn code( answer: &Value ) -> &str {
	answer[ "error" ][ "code" ].as_str().unwrap_or_default()
}

#[ test ]
fn it_does_nothing_but_bring_files() {
	let page = Page::open();
	let before = page.send( "files.list" , &json!( { "collection": "cards" , "doc": "mine" } ) );
	assert_eq!( code( &before ) , "" , "{before}" );

	// Every verb there is, with what most of them ask for first.
	let input = json!( { "collection": "cards" , "id": "mine" , "name": "x" , "data": {} } );
	let verbs = every_verb();
	let steps: Vec<_> =
		verbs.iter().map( |verb| json!( { "verb": verb , "input": input } ) ).collect();
	let ( answers , context ) = page.fetch( &json!( steps ) , Some( "mine" ) );
	for ( verb , answer ) in verbs.iter().zip( &answers ) {
		let may = matches!( *verb , "files.details" | "files.read" | "files.start" | "logs.write" )
			|| verb.starts_with( "run." );
		// Some verbs are for no lambda at all, and those say so themselves.
		let refused = answer.is_string() && answer != "bad_input" && answer != "not_a_job";
		assert!( may || refused , "{verb}: {answer}" );
		assert!( may || !answer.to_string().contains( "private" ) , "{verb}: {answer}" );
	}
	let doc = page.send( "docs.get" , &json!( { "collection": "cards" , "id": "mine" } ) );
	assert_eq!( doc[ "result" ][ "data" ] , json!( { "title": "private" } ) );

	// It does not hear for whom it works.
	let names: Vec<_> = context.as_object().unwrap().keys().map( String::as_str ).collect();
	assert_eq!( names , [ "action_id" , "address" , "deadline" , "lambda" , "request_id" ] );
}

#[ test ]
fn its_files_go_to_the_one_doc() {
	let page = Page::open();
	let elsewhere = json!( { "collection": "cards" , "doc": "other" } );
	let steps = json!( [
		{ "put": "found it" } , { "get": "last" } , { "put": "more" , "about": elsewhere } ,
	]);
	let ( answers , _ ) = page.fetch( &steps , Some( "mine" ) );
	assert_eq!( answers[ 1 ] , "found it" );
	let files = page.files( "mine" );
	assert!( page.files( "other" ).is_empty() , "{answers:?}" );
	assert_eq!( files.len() , 2 , "{files:?}" );
	assert!( !answers[ 0 ].to_string().contains( "mine" ) , "{}" , answers[ 0 ] );

	// The next call does not see what an earlier one brought, although it knows the ID.
	let id = files[ 0 ][ "id" ].as_str().unwrap();
	let ( answers , _ ) = page.fetch( &json!( [ { "get": id } ] ) , Some( "mine" ) );
	assert_eq!( answers[ 0 ] , "no_file" );
	// And without a doc there is nowhere to put anything.
	let ( answers , _ ) = page.fetch( &json!( [ { "put": "lost" } , { "get": id } ] ) , None );
	assert!( answers.iter().all( |answer| answer.is_string() ) , "{answers:?}" );
	assert_eq!( page.files( "mine" ).len() , files.len() );
}

#[ test ]
fn who_can_name_a_doc() {
	let page = Page::open();
	let nothing = json!( {} );
	assert_eq!( code( &page.call( "lambdas/fetcher" , &nothing , Some( "none" ) ) ) , "not_found" );
	assert_eq!( code( &page.call( "lambdas/echo" , &nothing , Some( "mine" ) ) ) , "bad_input" );
	let read_only = json!( {
		"lambda": "lambdas/fetcher" , "into": { "collection": "reports" , "doc": "mine" } ,
	});
	assert_eq!( code( &page.send( "lambdas.call" , &read_only ) ) , "not_allowed" );
	assert_eq!( code( &page.send( "lambdas.start" , &read_only ) ) , "not_allowed" );
}

#[ test ]
fn no_host_that_does_not_know_itself() {
	let page = Page::open();
	page.host.home.forget();
	let answer = page.call( "lambdas/fetcher" , &json!( {} ) , None );
	assert_eq!( ( code( &answer ) , &answer[ "status" ] ) , ( "home_unknown" , &json!( 503 ) ) );
	// The others need no such thing.
	assert_eq!( code( &page.call( "lambdas/echo" , &json!( {} ) , None ) ) , "" );
}
