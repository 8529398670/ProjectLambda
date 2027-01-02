//! A second person with an account of their own in the same instance, who knows every ID
//! of the owner. Nothing makes one yet, so the test does.

use std::sync::Arc;
use std::thread;
use std::time::{ Duration , Instant };

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::{ Value , json };

use super::line::new_device;
use super::sign_in::{ Browser , link , secret_of , with_app };
use super::{ HOME , Host };
use crate::disk::Space;
use crate::encryption::{ FileKey , Uuid , seal_file_info };
use crate::json::Object;
use crate::retries::{ self , Repeat , Retries };
use crate::room::Asker;
use crate::runner::ProcessRunner;
use crate::store::{ FILES , WriteTx };
use crate::wire::{ Failure , Input , Reach };

/// One of them, with the first page of the app open.
pub( super ) struct Someone {
	pub browser: Browser ,
	pub key: String ,
}

/// A host with its owner and somebody else.
pub( super ) fn with_two() -> ( Host , Someone , Someone ) {
	let host = with_app();
	let owner = Someone::new( &host , &link( &host ) );
	let instance = *host.people.instance_names().values().next().unwrap();
	let other = host.people.add_test_person( instance , "Kim" );
	let other = Someone::new( &host , secret_of( &other.address ) );
	( host , owner , other )
}

impl Someone {
	pub fn new( host: &Host , link: &str ) -> Self {
		let mut someone =
			Self { browser: Browser::signed_in_with( host , link ) , key: String::new() };
		someone.open( host , "/test" );
		someone
	}

	/// Goes on in another page of the app.
	pub fn open( &mut self , host: &Host , path: &str ) {
		let opened =
			self.browser.send( host , HOME , "session.open_page" , &json!( { "path": path } ) );
		self.key = opened.envelope()[ "result" ][ "key" ].as_str().unwrap().to_owned();
	}

	/// Calls a verb as the shell.
	pub fn shell( &self , host: &Host , verb: &str , input: &Value ) -> Value {
		self.browser.send( host , HOME , verb , input ).envelope()
	}

	/// Calls a verb as the page.
	pub fn page( &self , host: &Host , verb: &str , input: &Value ) -> Value {
		let body = json!( {
			"verb": verb , "input": input , "key": self.key , "action_id": Uuid::random().to_string() ,
		});
		self.browser.ask( host , &[ ( "Origin" , HOME ) ] , &body.to_string() ).envelope()
	}

	/// Everything that they can see, without what is new each time.
	fn sees( &self , host: &Host ) -> Vec<Value> {
		let all = |verb , input| self.page( host , verb , &input )[ "result" ].take();
		let own = |verb| self.shell( host , verb , &json!( {} ) )[ "result" ].take();
		let mut seen = vec![
			all( "docs.list" , json!( { "collection": "cards" } ) ) ,
			all( "docs.changes" , json!( { "collection": "cards" } ) )[ "items" ].take() ,
			all( "docs.query" , json!( { "collection": "cards" , "count": true } ) ) ,
			all( "people.me" , json!( {} ) ) ,
			own( "apps.list" ) ,
			own( "session.me" ) ,
			own( "devices.list" ) ,
		];
		// It has the time of the last call.
		for device in seen.last_mut().unwrap()[ "devices" ].as_array_mut().unwrap() {
			device.as_object_mut().unwrap().remove( "used_at" );
		}
		seen
	}
}

/// A page that sends far more than the host can do is only in the way of its own person.
#[ test ]
fn a_page_that_asks_for_too_much() {
	let ( host , greedy , other ) = with_two();
	let id = *host.people.instance_names().values().next().unwrap();
	let instance = host.people.instance( id ).unwrap();
	let turn = instance.database.turn( Asker::HOST , Duration::from_secs( 5 ) ).unwrap();
	let save = |who: &Someone , id: &str| {
		let input = json!( { "collection": "cards" , "id": id , "create": true , "fields": { "n": 1 } } );
		who.page( &host , "docs.set" , &input )
	};
	thread::scope( |scope| {
		let ( save , greedy ) = ( &save , &greedy );
		let many: Vec<_> =
			( 0..60 ).map( |at| scope.spawn( move || save( greedy , &format!( "g{at}" ) ) ) ).collect();
		thread::sleep( Duration::from_millis( 500 ) );
		// Every save waits now.
		let started = Instant::now();
		assert_eq!( other.shell( &host , "session.me" , &json!( {} ) )[ "error" ] , Value::Null );
		Browser::signed_in( &host );
		assert!( started.elapsed() < Duration::from_secs( 3 ) , "{:?}" , started.elapsed() );
		drop( turn );
		assert_eq!( save( &other , "o" )[ "error" ] , Value::Null );
		for one in many {
			assert_eq!( one.join().unwrap()[ "error" ] , Value::Null );
		}
	});
}

/// A page that sends as much as it can leaves enough memory for the largest request of another.
#[ test ]
#[ ignore = "it takes memory that the tests beside it need, so it runs by itself" ]
fn a_page_that_sends_too_much() {
	let ( host , greedy , other ) = with_two();
	let id = *host.people.instance_names().values().next().unwrap();
	let instance = host.people.instance( id ).unwrap();
	let turn = instance.database.turn( Asker::HOST , Duration::from_secs( 5 ) ).unwrap();
	let save = |who: &Someone , name: &str| {
		let change = |at| {
			let input = json!( {
				"collection": "cards" , "id": format!( "{name}{at}" ) , "create": true ,
				"fields": { "t": "a".repeat( 900_000 ) } ,
			});
			json!( { "verb": "docs.set" , "input": input } )
		};
		let changes: Vec<_> = ( 0..6 ).map( change ).collect();
		who.page( &host , "docs.batch" , &json!( { "changes": changes } ) )[ "error" ][ "code" ].take()
	};
	thread::scope( |scope| {
		let ( save , greedy , other ) = ( &save , &greedy , &other );
		let many: Vec<_> =
			( 0..12 ).map( |at| scope.spawn( move || save( greedy , &format!( "g{at}-" ) ) ) ).collect();
		thread::sleep( Duration::from_secs( 2 ) );
		let good = scope.spawn( move || save( other , "o" ) );
		thread::sleep( Duration::from_secs( 1 ) );
		drop( turn );
		assert_eq!( good.join().unwrap() , Value::Null );
		let codes: Vec<_> = many.into_iter().map( |one| one.join().unwrap() ).collect();
		assert!( codes.contains( &Value::Null ) , "{codes:?}" );
		assert!( codes.contains( &json!( "too_many_requests" ) ) , "{codes:?}" );
	});
}

/// The UUID of a new file, and what begins it in the doc of the owner.
pub( super ) fn new_file() -> ( String , Value ) {
	let key = FileKey::random();
	let id = key.id();
	let info = json!( { "name": "Owner words" , "type": "text/plain" , "size": 5 } ).to_string();
	let info = URL_SAFE_NO_PAD.encode( seal_file_info( &key , id , info.as_bytes() ) );
	let start = json!( {
		"collection": "cards" , "doc": "mine" , "id": id.to_string() , "size": 5 , "info": info ,
		"file_key": key.reveal() ,
	});
	( id.to_string() , start )
}

#[ test ]
fn every_verb_with_the_ids_of_someone_else() {
	let host = with_app();
	let owner = Someone::new( &host , &link( &host ) );
	let data = json!( { "title": "Owner words" , "n": 1 , "list": [ 1 ] } );
	let made = owner.page(
		&host ,
		"docs.create" ,
		&json!( { "collection": "cards" , "id": "mine" , "data": data } ) ,
	);
	let doc = made[ "result" ][ "uuid" ].as_str().unwrap().to_owned();
	let ( file , start ) = new_file();
	let begun = owner.page( &host , "files.start" , &start );
	assert_eq!( begun[ "error" ] , Value::Null , "{begun}" );
	let files = json!( { "collection": "cards" , "doc": "mine" } );
	let files_before = owner.page( &host , "files.list" , &files )[ "result" ].take();
	let new_link = owner.shell( &host , "session.new_link" , &json!( {} ) );
	let made_link = secret_of( new_link[ "result" ][ "link" ].as_str().unwrap() ).to_owned();
	let before = owner.sees( &host );
	let devices = before.last().unwrap()[ "devices" ].as_array().unwrap();
	let session = devices[ 0 ][ "id" ].as_str().unwrap().to_owned();

	let instance = *host.people.instance_names().values().next().unwrap();
	let other = host.people.add_test_person( instance , "Kim" );
	let other = Someone::new( &host , secret_of( &other.address ) );
	let account = before[ 3 ][ "id" ].as_str().unwrap();
	let sign = new_device().1[ "sign" ].take();

	let mut answers = Vec::new();
	let mut tried = Vec::new();
	for id in [ "mine" , &doc ] {
		let on = |more: Value| {
			let mut input = json!( { "collection": "cards" , "id": id } );
			input.as_object_mut().unwrap().extend( more.as_object().unwrap().clone() );
			input
		};
		let changes = [
			( "docs.set" , on( json!( { "fields": { "title": "Kim" } } ) ) ) ,
			( "docs.replace" , on( json!( { "data": { "title": "Kim" } } ) ) ) ,
			( "docs.add_to_number" , on( json!( { "field": "n" , "by": 1 } ) ) ) ,
			( "docs.add_to_list" , on( json!( { "field": "list" , "items": [ 2 ] } ) ) ) ,
			( "docs.remove_from_list" , on( json!( { "field": "list" , "items": [ 1 ] } ) ) ) ,
			( "docs.delete" , on( json!( {} ) ) ) ,
			( "docs.remove" , on( json!( { "fields": [ "title" ] } ) ) ) ,
		];
		let read = [
			( "docs.get" , on( json!( {} ) ) ) ,
			( "docs.copies" , on( json!( {} ) ) ) ,
			( "docs.go_back" , on( json!( { "revision": 1 } ) ) ) ,
			( "docs.restore" , on( json!( {} ) ) ) ,
			( "docs.purge" , on( json!( {} ) ) ) ,
			( "docs.give" , on( json!( { "account": account } ) ) ) ,
			( "docs.move" , on( json!( { "list": doc } ) ) ) ,
			( "docs.key" , on( json!( {} ) ) ) ,
			( "docs.open_up" , on( json!( { "revision": 1 , "key": "A".repeat( 43 ) } ) ) ) ,
		];
		for ( verb , input ) in changes.iter().chain( &read ) {
			let answer = other.page( &host , verb , input );
			assert_eq!( answer[ "error" ][ "code" ] , "not_found" , "{verb} {id}: {answer}" );
			tried.push( *verb );
		}
		for ( verb , input ) in &changes {
			let batch = json!( { "changes": [ { "verb": verb , "input": input } ] } );
			let answer = other.page( &host , "docs.batch" , &batch );
			assert_eq!( answer[ "error" ][ "code" ] , "not_found" , "batch, {verb} {id}: {answer}" );
		}
	}
	for ( verb , input , codes ) in [
		( "files.start" , new_file().1 , &[ "not_found" ][ .. ] ) ,
		( "files.start" , start , &[ "not_found" , "id_taken" ] ) ,
		( "files.list" , files.clone() , &[ "not_found" ] ) ,
		( "files.details" , json!( { "file": file } ) , &[ "no_file" ] ) ,
		( "files.arrived" , json!( { "file": file } ) , &[ "no_file" ] ) ,
		(
			"files.trim" ,
			json!( { "file": file , "size": 1 , "info": "AAAA" } ) ,
			&[ "no_file" , "bad_input" ] ,
		) ,
		( "files.finish" , json!( { "file": file } ) , &[ "no_file" ] ) ,
		( "files.rename" , json!( { "file": file , "info": "AAAA" } ) , &[ "no_file" , "bad_input" ] ) ,
		( "files.cancel" , json!( { "file": file } ) , &[ "no_file" ] ) ,
		( "files.delete" , json!( { "file": file } ) , &[ "no_file" ] ) ,
		( "files.restore" , json!( { "file": file } ) , &[ "no_file" ] ) ,
		( "files.purge" , json!( { "file": file } ) , &[ "no_file" ] ) ,
		// What these two carry has no place here. The tests of docs try them with it.
		( "files.send" , json!( { "file": file , "piece": 0 , "hash": "x" } ) , &[ "bad_request" ] ) ,
		( "files.read" , json!( { "file": file , "piece": 0 } ) , &[ "not_supported" ] ) ,
	] {
		let answer = other.page( &host , verb , &input );
		let code = answer[ "error" ][ "code" ].as_str().unwrap_or_default();
		assert!( codes.contains( &code ) , "{verb}: {answer}" );
		answers.push( answer );
		tried.push( verb );
	}
	let input = json!( { "lambda": "lambdas/echo" , "input": { "by": "owner" } } );
	let job = owner.page( &host , "lambdas.start" , &input );
	for verb in [ "status" , "result" , "cancel" , "log" , "follow" ] {
		let verb = format!( "lambdas.{verb}" );
		let answer = other.page( &host , &verb , &json!( { "id": job[ "job" ] } ) );
		assert_eq!( answer[ "error" ][ "code" ] , "no_job" , "{verb}: {answer}" );
	}
	tried.extend( [
		"lambdas.status" ,
		"lambdas.result" ,
		"lambdas.cancel" ,
		"lambdas.log" ,
		"lambdas.follow" ,
	]);
	// An ID is there once in a collection, whoever has it.
	let same = json!( { "collection": "cards" , "id": "mine" , "data": {} } );
	answers.push( other.page( &host , "docs.create" , &same ) );
	assert_eq!( answers.last().unwrap()[ "error" ][ "code" ] , "id_taken" );
	let cards = json!( { "collection": "cards" } );
	let after = |field: &str , value: Value| json!( { "collection": "cards" , field: value } );
	let whole = json!( {
		"id": "mine" , "uuid": doc , "collection": "cards" , "revision": 2 , "deleted": true , "key": "AAAA" ,
		"key_number": 1 , "body": "AAAA" , "signature": "AAAA" ,
	});
	let mine = json!( { "name": "Owner words" , "lambda": "lambdas/echo" , "cron": "0 8 * * *" } );
	let schedule = owner.page( &host , "schedules.save" , &mine );
	let schedule = schedule[ "result" ][ "id" ].as_str().unwrap_or_else( || panic!( "{schedule}" ) );
	let calls = json!( { "lambda": "lambdas/docs" , "input": { "requests": [
		{ "verb": "docs.list" , "input": cards } ,
		{ "verb": "docs.query" , "input": { "collection": "cards" , "search": { "text": "owner" , "fields": [ "title" ] } } } ,
	]}});
	for ( verb , input ) in [
		( "docs.list" , cards.clone() ) ,
		( "docs.list" , after( "cursor" , json!( "00000000-0000-0000-0000-000000000000" ) ) ) ,
		( "docs.query" , after( "search" , json!( { "text": "owner" , "fields": [ "title" ] } ) ) ) ,
		( "docs.query" , after( "count" , json!( true ) ) ) ,
		( "docs.trash" , cards.clone() ) ,
		( "actions.next" , json!( { "direction": "undo" } ) ) ,
		( "actions.list" , json!( {} ) ) ,
		( "actions.list" , after( "id" , json!( "mine" ) ) ) ,
		( "actions.look_back" , json!( { "action": doc } ) ) ,
		( "actions.go_back" , json!( { "action": doc } ) ) ,
		( "docs.since" , after( "at" , json!( doc ) ) ) ,
		( "docs.list" , after( "at" , json!( doc ) ) ) ,
		( "actions.undo" , json!( {} ) ) ,
		( "actions.redo" , json!( {} ) ) ,
		( "docs.purge" , after( "all" , json!( true ) ) ) ,
		( "files.trash" , cards.clone() ) ,
		( "files.purge" , after( "all" , json!( true ) ) ) ,
		( "lists.read" , json!( { "lists": [ { "id": doc } ] } ) ) ,
		(
			"lists.save" ,
			json!( { "text": "{}" , "signature": "AAAA" , "key_number": 1 , "keys": [] } ) ,
		) ,
		( "people.keys" , json!( { "accounts": [ doc ] } ) ) ,
		( "people.find" , json!( { "ids": [ doc ] } ) ) ,
		( "lists.due" , json!( {} ) ) ,
		( "escrow.wanted" , json!( {} ) ) ,
		( "lists.keys" , json!( { "list": doc , "allowed": false } ) ) ,
		( "rights.read" , json!( {} ) ) ,
		(
			"rights.save" ,
			json!( { "list": { "text": "{}" , "signature": "AAAA" , "key_number": 1 } , "rights": [] , "subkeys": [] } ) ,
		) ,
		( "escrow.save" , json!( { "keys": [ { "id": doc , "number": 1 , "sealed": "AAAA" } ] } ) ) ,
		( "links.list" , json!( {} ) ) ,
		( "links.list" , json!( { "list": doc } ) ) ,
		( "links.stop" , json!( { "id": doc } ) ) ,
		( "links.keys" , json!( { "id": doc , "from": 1 , "to": 1 , "key": "AAAA" } ) ) ,
		(
			"links.make" ,
			json!( { "text": "{}" , "signature": "AAAA" , "key_number": 1 , "secret": "AAAA" } ) ,
		) ,
		( "boxes.make" , after( "id" , json!( "mine" ) ) ) ,
		( "boxes.list" , after( "id" , json!( "mine" ) ) ) ,
		( "boxes.close" , json!( { "box": doc } ) ) ,
		( "entries.add" , json!( { "box": doc , "id": doc , "sealed": "AAAA" } ) ) ,
		( "entries.list" , json!( { "box": doc } ) ) ,
		( "entries.delete" , json!( { "box": doc , "ids": [ doc ] } ) ) ,
		( "live.open" , json!( {} ) ) ,
		( "live.join" , after( "stream" , json!( doc ) ) ) ,
		( "live.leave" , json!( { "stream": doc , "place": doc } ) ) ,
		( "channels.send" , after( "stream" , json!( doc ) ) ) ,
		( "groups.list" , json!( {} ) ) ,
		(
			"notices.send" ,
			json!( { "to": doc , "title": "Hi" , "doc": { "collection": "cards" , "id": "mine" } } ) ,
		) ,
		( "groups.rename" , json!( { "id": doc , "name": "Mine" } ) ) ,
		( "groups.delete" , json!( { "id": doc } ) ) ,
		( "groups.join" , json!( { "id": doc , "into": doc } ) ) ,
		( "groups.joined" , json!( {} ) ) ,
		( "groups.join_due" , json!( { "id": doc } ) ) ,
		( "groups.part" , json!( { "id": doc } ) ) ,
		( "groups.parted" , json!( { "id": doc } ) ) ,
		( "docs.shared_before" , json!( {} ) ) ,
		( "docs.forget_before" , json!( { "uuid": doc } ) ) ,
		(
			"groups.move" ,
			json!( {
				"from": { "text": "{}" , "signature": "AAAA" , "key_number": 1 , "keys": [] } ,
				"to": { "text": "{}" , "signature": "AAAA" , "key_number": 1 , "keys": [] } ,
			}) ,
		) ,
		( "docs.changes" , after( "after" , json!( "" ) ) ) ,
		( "docs.batch" , json!( { "changes": [ { "verb": "docs.put" , "input": whole } ] } ) ) ,
		(
			"docs.waited" ,
			json!( { "batches": [ { "changes": [ { "verb": "docs.put" , "input": whole } ] } ] } ) ,
		) ,
		(
			"collections.sign_mode" ,
			json!( {
				"collection": "cards" , "mode": "end-to-end" , "number": 1 , "key_number": 1 , "signature": "AAAA" ,
			}) ,
		) ,
		( "lambdas.call" , calls.clone() ) ,
		( "lambdas.start" , calls ) ,
		( "lambdas.describe" , json!( {} ) ) ,
		( "lambdas.jobs" , json!( {} ) ) ,
		(
			"schedules.save" ,
			json!( { "name": "Mine" , "lambda": "lambdas/echo" , "cron": "0 8 * * *" } ) ,
		) ,
		( "schedules.list" , json!( {} ) ) ,
		( "schedules.run" , json!( { "id": schedule } ) ) ,
		( "schedules.pause" , json!( { "id": schedule } ) ) ,
		( "schedules.resume" , json!( { "id": schedule } ) ) ,
		( "schedules.delete" , json!( { "id": schedule } ) ) ,
		( "services.list" , json!( {} ) ) ,
		( "logs.write" , json!( { "message": "owner" } ) ) ,
		( "people.me" , json!( {} ) ) ,
		( "host.describe" , json!( {} ) ) ,
	] {
		answers.push( other.page( &host , verb , &input ) );
		tried.push( verb );
	}
	tried.extend( [ "docs.create" , "docs.put" ] );
	let described = other.page( &host , "host.describe" , &json!( {} ) );
	for verb in described[ "result" ][ "verbs" ].as_array().unwrap() {
		let verb = verb.as_str().unwrap();
		assert!( tried.contains( &verb ) || verb.starts_with( "test." ) , "{verb} was not tried" );
	}

	for ( verb , input , code ) in [
		// Everybody gets their own list, and what is private below is not in it.
		( "owner.read" , json!( { "from": 1 } ) , "" ) ,
		( "owner.publish" , json!( { "text": "{}" , "signature": "AAAA" } ) , "not_allowed" ) ,
		( "restores.read" , json!( { "person": doc } ) , "not_allowed" ) ,
		( "restores.make" , json!( { "person": doc } ) , "not_allowed" ) ,
		( "invites.waiting" , json!( {} ) , "" ) ,
		(
			"people.trust" ,
			json!( { "person": doc , "account": account , "number": 1 , "hash": "AAAA" , "signature": "AAAA" } ) ,
			"not_found" ,
		) ,
		(
			"person.vouch" ,
			json!( { "person": doc , "account": account , "number": 1 , "signature": "AAAA" } ) ,
			"not_found" ,
		) ,
		(
			"invites.make" ,
			json!( { "id": doc , "account": account , "number": 1 , "key": "AAAA" } ) ,
			"not_found" ,
		) ,
		( "devices.end" , json!( { "id": session } ) , "not_found" ) ,
		( "session.new_app_link" , json!( { "address": HOME } ) , "not_found" ) ,
		( "session.new_pass" , json!( { "address": HOME , "sign": sign } ) , "not_found" ) ,
		( "setup.finish" , json!( { "name": "Kim" , "instance": "Kim" } ) , "not_allowed" ) ,
		( "app_keys.read" , json!( {} ) , "" ) ,
		( "app_keys.save" , json!( { "app_keys": "AAAA" , "number": 1 } ) , "" ) ,
		( "owner.save" , json!( { "text": "{}" , "signature": "AAAA" } ) , "" ) ,
		( "apps.list" , json!( {} ) , "" ) ,
		( "session.me" , json!( {} ) , "" ) ,
		( "devices.list" , json!( {} ) , "" ) ,
		( "devices.end" , json!( { "others": true } ) , "" ) ,
	] {
		let answer = other.shell( &host , verb , &input );
		if !code.is_empty() {
			assert_eq!( answer[ "error" ][ "code" ] , code , "{verb}: {answer}" );
		}
		answers.push( answer );
	}

	// Whoever has the owner's link gets in, but its ID alone is not enough.
	let guess = format!( "{}.{}" , made_link.rsplit_once( '.' ).unwrap().0 , "A".repeat( 43 ) );
	for verb in [ "links.look" , "links.use" ] {
		assert_eq!(
			other.shell( &host , verb , &json!( { "link": guess } ) )[ "error" ][ "code" ] ,
			"not_found"
		);
	}

	// A page key works only in the browser it was made for.
	let stolen = Someone { browser: other.browser.clone() , key: owner.key.clone() };
	answers.push( stolen.page( &host , "docs.list" , &cards ) );
	assert_eq!( answers.last().unwrap()[ "error" ][ "code" ] , "key_expired" );

	for answer in answers {
		let text = answer.to_string();
		for private in [ "Owner words" , &doc , &session , account , "Sam" ] {
			assert!( !text.contains( private ) , "{private} is in {text}" );
		}
	}
	assert_eq!( owner.sees( &host ) , before );
	assert_eq!( owner.page( &host , "files.list" , &files )[ "result" ] , files_before );
}

/// What one of them locks is in nobody else's way.
#[ test ]
fn each_account_has_its_own_locks() {
	let ( host , owner , other ) = with_two();
	let take =
		json!( { "verb": "locks.take" , "input": { "collection": "cards" , "name": "board" } } );
	let run = |who: &Someone , requests: Value| {
		let input = json!( { "lambda": "lambdas/docs" , "input": { "requests": requests } } );
		who.page( &host , "lambdas.call" , &input )[ "result" ][ "answers" ].take()
	};
	thread::scope( |scope| {
		let held = scope.spawn( || run( &other , json!( [ &take , { "sleep": 4 } ] ) ) );
		thread::sleep( Duration::from_secs( 2 ) );
		assert_eq!( run( &owner , json!( [ &take ] ) )[ 0 ][ "status" ] , 200 );
		assert_eq!( run( &other , json!( [ &take ] ) )[ 0 ][ "error" ][ "code" ] , "lock_taken" );
		assert_eq!( held.join().unwrap()[ 0 ][ "status" ] , 200 );
	});
}

/// Only the ID of a doc can be there, because the host keeps it readable.
#[ test ]
fn a_job_is_about_docs_and_nothing_else() {
	let ( host , _ , other ) = with_two();
	let start = |id: &str| {
		let about = json!( [ { "collection": "cards" , "id": id } ] );
		other.page(
			&host ,
			"lambdas.start" ,
			&json!( { "lambda": "lambdas/echo" , "about": about } ) ,
		)
	};
	assert!( start( "a.b-c" )[ "job" ].is_string() );
	for id in [ "private words" , "" , &"x".repeat( 129 ) ] {
		assert_eq!( start( id )[ "error" ][ "code" ] , "bad_input" , "{id}" );
	}
}

/// A call without keys never gets what one with keys gave, whatever their retry key is.
#[ test ]
fn what_came_from_sealed_docs_is_not_given_to_an_open_call() {
	let host = with_app();
	let instance = *host.people.instance_names().values().next().unwrap();
	let runner = Arc::new( ProcessRunner::default() );
	let space = Space::new( &host.settings.data_dir , host.settings.disk , runner );
	let settings = retries::Settings { keep: Duration::from_secs( 60 ) , space };
	let retries = Arc::new( Retries::new( settings , Arc::clone( &host.people ) ) );
	let input = Input::from( Object::new() );
	let account = Uuid::random();
	let begin = |is_keyed: bool| {
		let mut reach = Reach::nothing( instance , account );
		reach.is_keyed = is_keyed;
		retries.begin( &reach , "lambdas.call" , "same" , &input )
	};
	let Ok( Repeat::No( first ) ) = begin( true ) else { panic!( "it was not made before" ) };
	first.finish( &Ok( "private".into() ) , false );
	assert!( matches!( begin( true ) , Ok( Repeat::Done { .. } ) ) );
	let refused = begin( false ).err().unwrap();
	assert_eq!( refused.downcast::<Failure>().unwrap().code , "other_request" );
}

/// Until the lambda has sent all of a file, nobody can say that it is whole.
#[ test ]
fn a_page_cannot_finish_the_file_of_a_lambda() {
	let host = with_app();
	let owner = Someone::new( &host , &link( &host ) );
	owner.page(
		&host ,
		"docs.create" ,
		&json!( { "collection": "cards" , "id": "mine" , "data": {} } ) ,
	);
	let ( file , start ) = new_file();
	assert_eq!( owner.page( &host , "files.start" , &start )[ "error" ] , Value::Null );
	let instance = *host.people.instance_names().values().next().unwrap();
	let place = file.parse::<Uuid>().unwrap();
	let as_of_a_lambda = |tx: &WriteTx| {
		let mut record: Value = tx.get( FILES , place.as_bytes() )?.unwrap();
		( record[ "is_from_lambda" ] , record[ "size" ] ) = ( true.into() , 0.into() );
		tx.put( FILES , place.as_bytes() , &record )
	};
	host.people.instance( instance ).unwrap().database.update( as_of_a_lambda ).unwrap();
	let answer = owner.page( &host , "files.finish" , &json!( { "file": file } ) );
	assert_eq!( answer[ "error" ][ "message" ] , "A lambda still sends this file." );
}

#[ test ]
fn guessing_a_link_for_visitors() {
	let ( host , owner , other ) = with_two();
	let guess = |who: &Someone , id: &str , secret: &str| {
		let input = json!( { "path": "/test" , "id": id , "secret": secret } );
		who.shell( &host , "links.open" , &input )[ "error" ][ "code" ].take()
	};
	let id = Uuid::random().to_string();
	let secret = URL_SAFE_NO_PAD.encode( [ 1; 32 ] );
	// One that never was, half a secret and no ID at all are the same thing.
	for ( id , secret ) in [ ( &*id , &*secret ) , ( &*id , "AAAA" ) , ( "none" , &*secret ) ] {
		assert_eq!( guess( &other , id , secret ) , "not_found" );
	}
	// It does not matter which link it is, or who is signed in.
	for _ in 3..120 {
		assert_eq!( guess( &other , &Uuid::random().to_string() , &secret ) , "not_found" );
	}
	assert_eq!( guess( &other , &id , &secret ) , "too_many_requests" );
	assert_eq!( guess( &owner , &id , &secret ) , "too_many_requests" );
	// What they do in their own name goes on.
	assert!( other.shell( &host , "session.me" , &json!( {} ) )[ "error" ].is_null() );
}
