//! The verbs of the settings screens.

use serde_json::{ Value , json };

use super::line::with_key;
use super::releases::{ Releasing , Repo };
use super::sign_in::{ Browser , finish , secret_of , with_app };
use super::{ HOME , Host , Setup };
use crate::manage;

/// The browser of the owner.
struct Owner<'a> {
	host: &'a Host ,
	browser: Browser ,
}

impl<'a> Owner<'a> {
	fn new( host: &'a Host ) -> Self {
		Self { host , browser: Browser::signed_in( host ) }
	}

	fn ask( &self , verb: &str , input: &Value ) -> Value {
		self.browser.send( self.host , HOME , verb , input ).envelope()
	}

	/// The result of a verb that has to work.
	fn get( &self , verb: &str , input: &Value ) -> Value {
		let mut answer = self.ask( verb , input );
		assert_eq!( answer[ "error" ] , Value::Null , "{verb} {input}" );
		answer[ "result" ].take()
	}

	fn code( &self , verb: &str , input: &Value ) -> String {
		self.ask( verb , input )[ "error" ][ "code" ].as_str().unwrap_or_default().to_owned()
	}

	/// The key of a page of an app.
	fn key_of( &self , path: &str ) -> String {
		let opened = self.get( "session.open_page" , &json!( { "path": path } ) );
		opened[ "key" ].as_str().unwrap().to_owned()
	}

	fn page( &self , key: &str , verb: &str , input: &Value ) -> Value {
		let body = with_key( &json!( { "verb": verb , "input": input } ).to_string() , key );
		self.browser.ask( self.host , &[ ( "Origin" , HOME ) ] , &body ).envelope()
	}
}

fn first_problem( answer: &Value ) -> &str {
	answer[ "problems" ][ 0 ][ "message" ].as_str().unwrap_or_default()
}

#[ test ]
fn only_the_owner_manages_the_host() {
	let host = with_app();
	let owner = Owner::new( &host );
	let id = *host.people.instance_names().values().next().unwrap();
	let link = host.people.add_test_person( id , "Kim" );
	let other = Browser::signed_in_with( &host , secret_of( &link.address ) );
	let key = owner.key_of( "/test" );
	let verbs: Vec<_> = manage::verb_names().collect();
	assert!( verbs.len() > 25 );
	for verb in verbs {
		let refused = other.send( &host , HOME , verb , &json!( {} ) ).envelope();
		assert_eq!( refused[ "error" ][ "code" ] , "not_allowed" , "{verb}: {refused}" );
		assert_eq!( owner.page( &key , verb , &json!( {} ) )[ "error" ][ "code" ] , "not_allowed" , "{verb}" );
		for key in [ "lambda-key" , "page-key" ] {
			let headers = [ ( "Authorization" , format!( "Bearer {key}" ) ) ];
			let headers = headers.each_ref().map( |( name , value )| ( *name , value.as_str() ) );
			let body = json!( { "verb": verb , "input": {} } ).to_string();
			let answer = host.send_as_lambda( "POST" , "/_host/api" , &headers , body.as_bytes() );
			assert_ne!( answer.status , 200 , "{verb} with {key}" );
		}
		assert_ne!( owner.code( verb , &json!( {} ) ) , "not_allowed" , "{verb}" );
	}
	// Everyone has their own jobs.
	assert_eq!( other.send( &host , HOME , "jobs.list" , &json!( {} ) ).code() , "" );
}

#[ test ]
fn the_form_and_the_text_of_an_app() {
	let host = with_app();
	let owner = Owner::new( &host );
	let all = owner.get( "apps.all" , &json!( {} ) );
	let ( id , before ) = ( all[ "items" ][ 0 ][ "id" ].clone() , all[ "items" ][ 0 ][ "text" ].clone() );
	assert!( all[ "pages" ].as_array().unwrap().contains( &json!( "test/pages/start" ) ) );
	assert_eq!( all[ "items" ][ 0 ][ "has_before" ] , false );

	let changes = json!( [
		{ "path": [ "name" ] , "value": "Other: name" } ,
		{ "path": [ "listed" ] , "value": false } ,
		{ "path": [ "pages" , "/more" ] , "value": "test/pages/start" } ,
	] );
	let looked =
		owner.get( "apps.look" , &json!( { "id": id , "text": before , "changes": changes } ) );
	assert_eq!( looked[ "problems" ] , json!( [] ) );
	assert_eq!( looked[ "fields" ][ "listed" ] , false );
	// Nothing is saved yet.
	assert_eq!( owner.get( "apps.all" , &json!( {} ) )[ "items" ][ 0 ][ "text" ] , before );
	let saved = owner.get(
		"apps.save" ,
		&json!( { "id": id , "text": before , "changes": changes , "base": before } ) ,
	);
	assert_eq!( saved[ "app" ][ "name" ] , "Other: name" , "{saved}" );
	let now = owner.get( "apps.all" , &json!( {} ) )[ "items" ][ 0 ].take();
	assert_eq!( ( &now[ "text" ] , &now[ "id" ] ) , ( &looked[ "text" ] , &id ) );
	// Whoever still has the old text in front of them changes nothing.
	let late = json!( { "id": id , "text": before , "base": before } );
	assert_eq!( owner.code( "apps.save" , &late ) , "changed" );

	// It goes back, and on again.
	for ( base , wanted ) in [ ( &now[ "text" ] , &before ) , ( &before , &now[ "text" ] ) ] {
		owner.get( "apps.go_back" , &json!( { "id": id , "base": base } ) );
		assert_eq!( owner.get( "apps.all" , &json!( {} ) )[ "items" ][ 0 ][ "text" ] , *wanted );
	}

	// With another slug it is still the same app.
	let slug = json!( [ { "path": [ "slug" ] , "value": "new-place" } ] );
	let input =
		json!( { "id": id , "text": now[ "text" ] , "changes": slug , "base": now[ "text" ] } );
	assert_eq!( owner.get( "apps.save" , &input )[ "app" ][ "slug" ] , "new-place" );
	assert_eq!( owner.code( "session.open_page" , &json!( { "path": "/test" } ) ) , "not_found" );
	owner.key_of( "/new-place" );

	let wrong = json!( [ { "path": [ "pages" , "/more" ] , "value": "test/pages/nothing" } ] );
	let looked = owner.get( "apps.look" , &json!( { "text": before , "changes": wrong } ) );
	assert!( first_problem( &looked ).contains( "pages" ) , "{looked}" );
	let new = json!( { "text": "" , "changes": [
		{ "path": [ "name" ] , "value": "Second" } ,
		{ "path": [ "slug" ] , "value": "new-place" } ,
		{ "path": [ "instances" ] , "value": [ "home" ] } ,
		{ "path": [ "pages" , "/" ] , "value": "test/pages/start" } ,
	] } );
	let taken = owner.get( "apps.save" , &new );
	assert!( first_problem( &taken ).contains( "another app has the slug" ) , "{taken}" );
	assert_eq!( owner.get( "apps.all" , &json!( {} ) )[ "items" ].as_array().unwrap().len() , 1 );

	owner.get( "apps.remove" , &json!( { "id": id } ) );
	assert_eq!( owner.get( "apps.all" , &json!( {} ) )[ "items" ] , json!( [] ) );
	assert_eq!( owner.code( "apps.remove" , &json!( { "id": id } ) ) , "not_found" );
	assert_eq!( owner.code( "session.open_page" , &json!( { "path": "/new-place" } ) ) , "not_found" );
	assert_eq!( owner.get( "apps.save" , &new )[ "problems" ] , json!( [] ) );
}

#[ test ]
fn collections_change_and_go() {
	let host = with_app();
	let owner = Owner::new( &host );
	let key = owner.key_of( "/test" );
	let set = |id: &str , title: &str| {
		let fields = json!( { "title": title } );
		let input =
			json!( { "collection": "cards" , "id": id , "create": true , "fields": fields } );
		owner.page( &key , "docs.set" , &input )[ "error" ].take()
	};
	let find = |name: &str| {
		let mut all = owner.get( "collections.all" , &json!( {} ) );
		let items = all[ "items" ].as_array_mut().unwrap();
		items.iter_mut().find( |one| one[ "name" ] == name ).unwrap().take()
	};
	assert_eq!( set( "a" , "one" ) , Value::Null );
	let query = json!( { "collection": "cards" , "where": { "field": "title" , "op": "is" , "value": "two" } } );
	assert_eq!( owner.page( &key , "docs.query" , &query )[ "error" ] , Value::Null );
	let cards = find( "cards" );
	let place =
		|one: &Value| json!( { "instance": one[ "instance" ][ "id" ] , "id": one[ "id" ] } );
	let count = owner.get( "collections.count" , &place( &cards ) );
	assert_eq!( ( &count[ "docs" ] , &count[ "files" ] ) , ( &json!( 1 ) , &json!( 0 ) ) );
	assert_eq!( count[ "sealed" ] , 0 );
	assert!( count[ "bytes" ].as_u64().unwrap() > 100 );

	let change = |one: &Value , path: &[ &str ] , value: Value| {
		let mut input = place( one );
		input[ "text" ] = one[ "text" ].clone();
		input[ "base" ] = one[ "text" ].clone();
		input[ "changes" ] = json!( [ { "path": path , "value": value } ] );
		owner.get( "collections.save" , &input )
	};
	let done = change( &cards , &[ "indexes" , "filter" ] , json!( [ "title" ] ) );
	assert_eq!( done[ "problems" ] , json!( [] ) );
	// What was saved before the index is found with it too.
	assert_eq!( set( "b" , "two" ) , Value::Null );
	let found = owner.page( &key , "docs.query" , &query );
	assert_eq!( found[ "result" ][ "items" ].as_array().unwrap().len() , 1 , "{found}" );

	let used = change( &find( "cards" ) , &[ "name" ] , json!( "other" ) );
	assert!( first_problem( &used ).contains( "test/pages/start" ) , "{used}" );
	assert_eq!( owner.code( "collections.remove" , &place( &cards ) ) , "not_allowed" );

	let id = &cards[ "instance" ][ "id" ];
	let made = json!( { "instance": id , "text": "name: spare\n" } );
	assert_eq!( owner.get( "collections.save" , &made )[ "problems" ] , json!( [] ) );
	assert!( first_problem( &owner.get( "collections.save" , &made ) ).contains( "already" ) );
	let spare = find( "spare" );
	assert_eq!( change( &spare , &[ "name" ] , json!( "more" ) )[ "problems" ] , json!( [] ) );
	owner.get( "collections.remove" , &place( &spare ) );
	assert_eq!( owner.code( "collections.count" , &place( &spare ) ) , "not_found" );

	// Once the app is gone, nothing uses it, and it goes with its docs.
	let app = owner.get( "apps.all" , &json!( {} ) )[ "items" ][ 0 ][ "id" ].take();
	owner.get( "apps.remove" , &json!( { "id": app } ) );
	assert_eq!( find( "cards" )[ "used_by" ] , json!( [] ) );
	owner.get( "collections.remove" , &place( &cards ) );
	assert_eq!( owner.code( "collections.count" , &place( &cards ) ) , "not_found" );

	// All of it can come back.
	let removed = || {
		let mut all = owner.get( "trash.list" , &json!( {} ) );
		all[ "items" ].take().as_array().unwrap().clone()
	};
	let named = |one: &Value| format!( "{} {}" , one[ "kind" ] , one[ "name" ] ).replace( '"' , "" );
	let mut names: Vec<_> = removed().iter().map( named ).collect();
	names.sort();
	assert_eq!( names , [ "app Test" , "collection cards" , "collection more" ] );
	for one in removed() {
		let done = owner.get( "trash.restore" , &json!( { "id": one[ "id" ] } ) );
		assert_eq!( done , json!( { "problem": null } ) , "{one}" );
	}
	assert_eq!( removed() , [ Value::Null; 0 ] );
	assert_eq!( owner.get( "collections.count" , &place( &find( "cards" ) ) )[ "docs" ] , 2 );
	let key = owner.key_of( "/test" );
	let found = owner.page( &key , "docs.query" , &query );
	assert_eq!( found[ "result" ][ "items" ].as_array().unwrap().len() , 1 , "{found}" );

	// Nothing old is kept where everything is thrown away, so that is asked first.
	let cards = find( "cards" );
	let delete = json!( { "collection": "cards" , "id": "a" } );
	assert_eq!( owner.page( &key , "docs.delete" , &delete )[ "error" ] , Value::Null );
	let size = || {
		let now = owner.get( "collections.count" , &place( &cards ) );
		( now[ "copy_bytes" ].as_u64().unwrap() , now[ "trash_bytes" ].as_u64().unwrap() )
	};
	assert!( size().1 > 0 );
	owner.get( "trash.shorten" , &json!( { "trash": true } ) );
	assert_eq!( size() , ( 0 , 0 ) );
	assert_eq!( owner.code( "trash.shorten" , &json!( {} ) ) , "bad_input" );
	let mut input = place( &cards );
	input[ "text" ] = cards[ "text" ].clone();
	input[ "base" ] = cards[ "text" ].clone();
	input[ "changes" ] = json!( [
		{ "path": [ "delete_after" ] , "value": "1d" } , { "path": [ "throwaway" ] , "value": true } ,
	] );
	assert_eq!( owner.code( "collections.save" , &input ) , "not_sure" );
	input[ "is_sure" ] = true.into();
	assert_eq!( owner.get( "collections.save" , &input )[ "problems" ] , json!( [] ) );

	owner.get( "apps.remove" , &json!( { "id": app } ) );
	owner.get( "collections.remove" , &place( &cards ) );
	for one in removed() {
		owner.get( "trash.purge" , &json!( { "id": one[ "id" ] } ) );
		assert_eq!( owner.code( "trash.restore" , &json!( { "id": one[ "id" ] } ) ) , "not_found" );
	}
	let instance = host.people.instance( id.as_str().unwrap().parse().unwrap() ).unwrap();
	for bucket in [ crate::store::DOC_META , crate::store::DOC_IDS , crate::store::DOC_CHANGES ] {
		let left = instance.database.view( |tx| tx.all::<Value>( bucket ) ).unwrap();
		assert!( left.is_empty() , "{left:?}" );
	}
}

#[ test ]
fn a_token_is_only_shown_when_asked_for() {
	let repo = Repo::new();
	repo.lambda( "add" , "one" );
	repo.commit();
	let all = Releasing::new( &repo );
	let text = format!(
		"address: {HOME}\nrepos:\n  # Mine.\n  apps:\n    address: \"{}\"\n    token: very-private-token\n" ,
		repo.address()
	);
	std::fs::write( &all.host.settings.file , text ).unwrap();
	let host = &all.host;
	finish_in( host );
	let owner = Owner::new( host );
	let input =
		json!( { "name": "apps" , "webhook_secret": "very-private-hook" , "check_every": 120 } );
	assert_eq!( owner.get( "repos.change" , &input )[ "problem" ] , Value::Null );
	all.turn();
	for verb in manage::verb_names().filter( |verb| *verb != "repos.show" ) {
		let answer = owner.ask( verb , &json!( { "name": "none" } ) ).to_string();
		assert!( !answer.contains( "very-private" ) , "{verb}: {answer}" );
	}
	let shown = owner.get( "repos.all" , &json!( {} ) )[ "items" ][ 0 ].take();
	assert_eq!( ( &shown[ "has_token" ] , &shown[ "check_every" ] ) , ( &json!( true ) , &json!( 120 ) ) );
	for ( secret , value ) in
		[ ( "token" , "very-private-token" ) , ( "webhook_secret" , "very-private-hook" ) ]
	{
		let input = json!( { "name": "apps" , "secret": secret } );
		assert_eq!( owner.get( "repos.show" , &input )[ "value" ] , value );
	}
	assert_eq!(
		owner.code( "repos.show" , &json!( { "name": "apps" , "secret": "address" } ) ) ,
		"bad_input"
	);
	// A token never goes along to another server.
	for ( address , stays ) in [ ( "https://127.0.0.1:1/a" , false ) , ( "https://127.0.0.1:1/b" , true ) ] {
		if stays {
			owner.get(
				"repos.change" ,
				&json!( { "name": "apps" , "token": "very-private-token" } ) ,
			);
		}
		let input = json!( { "name": "apps" , "address": address } );
		assert_eq!( owner.get( "repos.change" , &input )[ "problem" ] , Value::Null );
		let text = std::fs::read_to_string( &host.settings.file ).unwrap();
		assert_eq!( text.contains( "very-private-token" ) , stays , "{text}" );
	}
	let back = json!( { "name": "apps" , "address": repo.address() } );
	assert_eq!( owner.get( "repos.change" , &back )[ "problem" ] , Value::Null );
	// An empty one takes it away, and what is wrong changes nothing.
	assert_eq!(
		owner.get( "repos.change" , &json!( { "name": "apps" , "token": "" } ) )[ "problem" ] ,
		Value::Null
	);
	let wrong = owner.get( "repos.change" , &json!( { "name": "apps" , "address": "nowhere" } ) );
	assert!( wrong[ "problem" ].as_str().unwrap().contains( "Nothing was changed" ) , "{wrong}" );
	let text = std::fs::read_to_string( &host.settings.file ).unwrap();
	assert!( text.contains( "# Mine." ) && !text.contains( "very-private-token" ) , "{text}" );

	let list = owner.get( "releases.list" , &json!( {} ) );
	let piece = &list[ "pieces" ][ 0 ];
	assert_eq!( ( &piece[ "name" ] , &piece[ "stays" ] ) , ( &json!( "apps/lambdas/add" ) , &json!( false ) ) );
	assert_eq!( piece[ "versions" ][ 0 ][ "id" ] , piece[ "live" ] );
	assert_eq!( list[ "repos" ][ 0 ][ "releases" ][ 0 ][ "parts" ][ 0 ][ "state" ] , "live" );

	// Once it is gone, so is what came from it.
	assert_eq!( owner.get( "repos.remove" , &json!( { "name": "apps" } ) )[ "problem" ] , Value::Null );
	all.turn();
	assert_eq!( owner.get( "repos.all" , &json!( {} ) )[ "items" ] , json!( [] ) );
	assert!( host.apps.pieces().all().is_empty() );
	// It comes back with its settings.
	let removed = owner.get( "trash.list" , &json!( {} ) );
	let one = &removed[ "items" ][ 0 ];
	assert_eq!( ( &one[ "kind" ] , &one[ "name" ] ) , ( &json!( "repo" ) , &json!( "apps" ) ) );
	assert!( !removed.to_string().contains( "private" ) , "{removed}" );
	let back = owner.get( "trash.restore" , &json!( { "id": one[ "id" ] } ) );
	assert_eq!( back[ "problem" ] , Value::Null );
	let mut again = owner.get( "repos.all" , &json!( {} ) );
	assert_eq!( again[ "items" ][ 0 ][ "check_every" ] , 120 , "{again}" );
	assert_eq!( again[ "items" ].take().as_array().unwrap().len() , 1 );
	assert_eq!( owner.get( "trash.list" , &json!( {} ) )[ "items" ] , json!( [] ) );
}

/// Finishes the setup of a host that is there already.
pub( super ) fn finish_in( host: &Host ) {
	let input = json!( { "name": "Sam" , "instance": "Home" } );
	assert_eq!( Browser::signed_in( host ).send( host , HOME , "setup.finish" , &input ).code() , "" );
}

#[ test ]
fn what_needs_the_owner() {
	let repo = Repo::new();
	repo.lambda( "good" , "one" );
	repo.broken( "bad" );
	repo.commit();
	let all = Releasing::new( &repo );
	finish_in( &all.host );
	all.turn();
	let owner = Owner::new( &all.host );
	let items = owner.get( "attention.list" , &json!( {} ) )[ "items" ].take();
	// It has a place for backups, but nobody has saved the keys, and nobody is told anything.
	let kinds: Vec<_> =
		items.as_array().unwrap().iter().map( |item| item[ "kind" ].as_str().unwrap() ).collect();
	assert_eq!( kinds , [ "keys" , "release" , "senders" ] );
	assert_eq!(
		( &items[ 1 ][ "kind" ] , &items[ 1 ][ "name" ] ) ,
		( &json!( "release" ) , &json!( "apps/lambdas/bad" ) )
	);
	assert!( items[ 1 ][ "reason" ].as_str().unwrap().contains( "exit code 7" ) , "{items}" );

	let later = |kind: &str , time: &str| {
		owner.code( "attention.put_off" , &json!( { "kind": kind , "name": "" , "for": time } ) )
	};
	assert_eq!( later( "senders" , "week" ) , "" );
	assert_eq!( later( "senders" , "year" ) , "bad_input" );
	// It is over already.
	assert_eq!( later( "disk" , "day" ) , "" );
	let left = owner.get( "attention.list" , &json!( {} ) );
	assert_eq!( ( left[ "items" ].as_array().unwrap().len() , &left[ "later" ] ) , ( 2 , &json!( 1 ) ) );
}

#[ test ]
fn logs_times_and_usage() {
	let host = finish( Host::start( Setup::WithLambdas ) );
	let owner = Owner::new( &host );
	let id = *host.people.instance_names().values().next().unwrap();
	let instance = host.people.instance( id ).unwrap();
	instance.collections.add( "name: cards\n" , &instance.database ).unwrap();
	drop( instance );
	host.apps.add( include_str!( "../../../tests/browser/app.yaml" ) ).unwrap().unwrap();
	let key = owner.key_of( "/test" );
	for number in 0..25 {
		let input = json!( { "message": format!( "Line {number}" ) , "level": "warn" , "fields": { "n": number } } );
		assert_eq!( owner.page( &key , "logs.write" , &input )[ "error" ] , Value::Null );
	}
	let mut seen = Vec::new();
	let mut cursor = Value::Null;
	loop {
		let input =
			json!( { "text": "line" , "level": "warn" , "limit": 10 , "cursor": cursor } );
		let mut answer = owner.get( "logs.read" , &input );
		seen.append( answer[ "items" ].as_array_mut().unwrap() );
		cursor = answer[ "next" ].take();
		if cursor == "" {
			break;
		}
	}
	let numbers: Vec<_> = seen.iter().map( |line| line[ "fields" ][ "n" ].as_u64().unwrap() ).collect();
	assert_eq!( numbers , ( 0..25 ).rev().collect::<Vec<_>>() );
	let first = &seen[ 0 ];
	assert_eq!( ( &first[ "name" ] , &first[ "kind" ] ) , ( &json!( "test/pages/start" ) , &json!( "page" ) ) );
	let of = |input: Value| owner.get( "logs.read" , &input )[ "items" ].as_array().unwrap().len();
	assert_eq!( of( json!( { "request": first[ "request" ] } ) ) , 1 );
	assert_eq!( of( json!( { "piece": first[ "instance" ][ "id" ] } ) ) , 0 );
	assert_eq!( of( json!( { "until": "2020-01-01T00:00:00Z" } ) ) , 0 );
	assert_eq!( owner.code( "logs.read" , &json!( { "cursor": "1-2" } ) ) , "bad_input" );

	let call = json!( { "lambda": "test/lambdas/echo" , "input": { "a": 1 } } );
	let answer = owner.page( &key , "lambdas.call" , &call );
	assert_eq!( answer[ "error" ] , Value::Null );
	let times = owner.get( "logs.times" , &json!( {} ) );
	assert_eq!(
		( &times[ "items" ][ 0 ][ "name" ] , &times[ "items" ][ 0 ][ "calls" ] ) ,
		( &json!( "test/lambdas/echo" ) , &json!( 1 ) )
	);
	assert_eq!( times[ "items" ][ 0 ][ "advice" ] , json!( [] ) );

	let usage = owner.get( "host.usage" , &json!( {} ) );
	let kinds: Vec<_> = usage[ "disk" ][ "parts" ]
		.as_array()
		.unwrap()
		.iter()
		.map( |part| part[ "kind" ].as_str().unwrap() )
		.collect();
	for kind in [ "instance" , "tests" , "logs" , "versions" , "images" , "rest" ] {
		assert!( kinds.contains( &kind ) , "{kind} is missing in {kinds:?}" );
	}
	assert!( usage[ "disk" ][ "left" ].as_u64().unwrap() > 0 );
}

#[ test ]
fn a_change_of_the_settings_goes_back() {
	let host = with_app();
	let owner = Owner::new( &host );
	let take = |direction: &str| owner.ask( "settings.undo" , &json!( { "direction": direction } ) );
	let texts = || {
		let apps = owner.get( "apps.all" , &json!( {} ) );
		let collections = owner.get( "collections.all" , &json!( {} ) );
		let list = |all: &Value| -> Vec<String> {
			let mut texts: Vec<_> = all[ "items" ]
				.as_array()
				.unwrap()
				.iter()
				.map( |one| one[ "text" ].to_string() )
				.collect();
			texts.sort();
			texts
		};
		( list( &apps ) , list( &collections ) )
	};
	assert_eq!( take( "undo" )[ "error" ][ "code" ] , "nothing_to_undo" );

	let mut states = vec![ texts() ];
	let instance = owner.get( "collections.all" , &json!( {} ) )[ "instances" ][ 0 ][ "id" ].clone();
	let app = owner.get( "apps.all" , &json!( {} ) )[ "items" ][ 0 ].clone();
	let text = app[ "text" ].as_str().unwrap();
	let changed = format!( "{text}description: Changed\n" );
	owner.get( "apps.save" , &json!( { "id": app[ "id" ] , "base": text , "text": changed } ) );
	states.push( texts() );
	// One that changes nothing is no step.
	owner.get( "apps.save" , &json!( { "id": app[ "id" ] , "base": changed , "text": changed } ) );
	let made = owner
		.get( "collections.save" , &json!( { "instance": instance , "text": "name: plants\n" } ) );
	states.push( texts() );
	let more = "name: plants\nkeep_trash: 5d\n";
	owner.get(
		"collections.save" ,
		&json!( { "instance": instance , "id": made[ "id" ] , "base": "name: plants\n" , "text": more } ) ,
	);
	states.push( texts() );
	owner.get( "collections.remove" , &json!( { "instance": instance , "id": made[ "id" ] } ) );
	states.push( texts() );
	owner.get( "apps.remove" , &json!( { "id": app[ "id" ] } ) );
	states.push( texts() );

	for _ in 0..2 {
		for state in states.iter().rev().skip( 1 ) {
			let done = take( "undo" );
			assert_eq!( done[ "error" ] , Value::Null , "{done}" );
			assert_eq!( texts() , *state );
		}
		assert_eq!( take( "undo" )[ "error" ][ "code" ] , "nothing_to_undo" );
		for state in &states[ 1.. ] {
			let done = take( "redo" );
			assert_eq!( done[ "error" ] , Value::Null , "{done}" );
			assert_eq!( texts() , *state );
		}
		assert_eq!( take( "redo" )[ "error" ][ "code" ] , "nothing_to_undo" );
	}

	// The list of them, and all at once back to a point and again.
	let shown = owner.get( "settings.changes" , &json!( {} ) );
	let shown = shown[ "items" ].as_array().unwrap();
	let said: Vec<_> = shown
		.iter()
		.map( |one| format!( "{} {}" , one[ "kind" ] , one[ "what" ] ).replace( '"' , "" ) )
		.collect();
	let wanted = [
		"app removed" ,
		"collection removed" ,
		"collection changed" ,
		"collection added" ,
		"app changed" ,
	];
	assert_eq!( said , wanted );
	let all = |direction: &str , to: &Value| {
		owner.get( "settings.undo" , &json!( { "direction": direction , "to": to } ) )
	};
	assert_eq!( all( "undo" , &shown[ 3 ][ "number" ] ) , json!( { "count": 3 , "passed": 0 } ) );
	assert_eq!( texts() , states[ 2 ] );
	assert_eq!( all( "redo" , &shown[ 0 ][ "number" ] ) , json!( { "count": 3 , "passed": 0 } ) );
	assert_eq!( texts() , *states.last().unwrap() );

	// What is gone for good is passed over, and then what came before it is next.
	owner.get( "trash.purge" , &json!( { "id": app[ "id" ] } ) );
	assert_eq!( take( "undo" )[ "error" ][ "code" ] , "cannot_undo" );
	assert_eq!( take( "undo" )[ "result" ][ "name" ] , "plants" );
	// Something new ends what could be done again.
	owner.get( "collections.save" , &json!( { "instance": instance , "text": "name: other\n" } ) );
	assert_eq!( take( "redo" )[ "error" ][ "code" ] , "nothing_to_undo" );
}

#[ test ]
fn a_change_of_a_repo_goes_back() {
	let repo = Repo::new();
	repo.lambda( "add" , "one" );
	repo.commit();
	let all = Releasing::new( &repo );
	let text = format!(
		"address: {HOME}\nrepos:\n  apps:\n    address: \"{}\"\n    token: first-token\n" ,
		repo.address()
	);
	std::fs::write( &all.host.settings.file , text ).unwrap();
	finish_in( &all.host );
	let owner = Owner::new( &all.host );
	let take = |direction: &str| {
		let done = owner.get( "settings.undo" , &json!( { "direction": direction } ) );
		assert_eq!( done[ "name" ] , "apps" );
		all.turn();
	};
	// How often it is looked at, and which token the file has.
	let state = || {
		let shown = owner.get( "repos.all" , &json!( {} ) );
		let every = shown.pointer( "/items/0/check_every" ).and_then( Value::as_u64 );
		let text = std::fs::read_to_string( &all.host.settings.file ).unwrap();
		let tokens = [ "first-token" , "second-token" ].map( |token| text.contains( token ) );
		( every , tokens )
	};
	let mut states = vec![ state() ];
	let input = json!( { "name": "apps" , "token": "second-token" , "check_every": 120 } );
	assert_eq!( owner.get( "repos.change" , &input )[ "problem" ] , Value::Null );
	states.push( state() );
	assert_eq!( states[ 1 ] , ( Some( 120 ) , [ false , true ] ) );
	assert_eq!( owner.get( "repos.remove" , &json!( { "name": "apps" } ) )[ "problem" ] , Value::Null );
	states.push( state() );
	for _ in 0..2 {
		for state_then in states.iter().rev().skip( 1 ) {
			take( "undo" );
			assert_eq!( state() , *state_then );
		}
		for state_then in &states[ 1.. ] {
			take( "redo" );
			assert_eq!( state() , *state_then );
		}
	}
}
