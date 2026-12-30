//! How docs and files were after an action, and going back to that.

use std::collections::BTreeMap;

use serde_json::{ Value , json };

use super::files::Own;
use super::undo::{ redo , send_in , undo };
use super::{ Host , code };
use crate::actions;
use crate::encryption::Uuid;

const IDS: [ &str; 5 ] = [ "a" , "b" , "c" , "d" , "e" ];

/// The same made-up numbers in every run.
struct Dice( u64 );

impl Dice {
	fn roll( &mut self , sides: usize ) -> usize {
		self.0 ^= self.0 << 13;
		self.0 ^= self.0 >> 7;
		self.0 ^= self.0 << 17;
		usize::try_from( self.0 % sides as u64 ).unwrap()
	}
}

/// Everything that a page can read, now or after an action.
fn state( host: &Host , at: Option<&str> ) -> Value {
	let read = |verb: &str , mut input: Value| {
		if let Some( at ) = at {
			input[ "at" ] = at.into();
		}
		// The memory for answers is that of all tests that run at the same time.
		for _ in 0..600 {
			match host.send( verb , &input ) {
				Err( failure ) if failure.code == "too_many_requests" => {
					std::thread::sleep( std::time::Duration::from_millis( 100 ) );
				}
				answer => return answer.unwrap() ,
			}
		}
		panic!( "there was no memory for a minute" )
	};
	let got = read( "docs.get" , json!( { "collection": "cards" , "ids": IDS } ) );
	let ids = got[ "items" ].as_array().unwrap().iter().map( |doc| doc[ "id" ].as_str().unwrap() );
	let files: BTreeMap<_ , _> = ids
		.map( |id| ( id , read( "files.list" , json!( { "collection": "cards" , "doc": id } ) ) ) )
		.collect();
	json!( {
		"files": files ,
		"got": got ,
		"listed": read( "docs.list" , json!( { "collection": "cards" } ) ) ,
		"found": read(
			"docs.query" ,
			json!( { "collection": "cards" , "where": { "field": "n" , "op": "at_least" , "value": 3 } , "sort": [ { "field": "n" , "descending": true } ] , "count": true } ) ,
		) ,
	})
}

/// Does something with a doc or a file, and says whether that worked.
fn change( host: &Host , dice: &mut Dice , files: &mut Vec<Own> , action: &str ) -> bool {
	let id = IDS[ dice.roll( IDS.len() ) ];
	let ( n , item ) = ( dice.roll( 9 ) , dice.roll( 4 ) );
	let more = json!( { "action_id": action , "view": "/here" } );
	if dice.roll( 8 ) == 0 {
		let own = Own::new( 40 );
		if host.send( "files.start" , &own.start( id ) ).is_err() {
			return false;
		}
		for ( at , piece ) in own.pieces().iter().enumerate() {
			host.piece( own.id , at , piece ).unwrap();
		}
		let input = json!( { "file": own.id.to_string() } );
		send_in( host , "files.finish" , &input , &more ).unwrap();
		files.push( own );
		return true;
	}
	if !files.is_empty() && dice.roll( 5 ) == 0 {
		let own = &files[ dice.roll( files.len() ) ];
		let mut input = json!( { "file": own.id.to_string() } );
		let verb = [ "files.rename" , "files.delete" , "files.restore" ][ dice.roll( 3 ) ];
		if verb == "files.rename" {
			input[ "info" ] = own.info( &format!( "{n}{item}.txt" ) ).into();
		}
		return send_in( host , verb , &input , &more ).is_ok();
	}
	let ( verb , rest ) = match dice.roll( 12 ) {
		0 | 1 => ( "docs.create" , json!( { "data": { "n": n , "l": [ item ] , "t": id } } ) ) ,
		2 => ( "docs.replace" , json!( { "data": { "n": n , "x": { "y": item } } } ) ) ,
		3 => (
			"docs.set" ,
			json!( { "fields": { "/x/z": n } , "delete_at": "2999-01-01T00:00:00Z" } ) ,
		) ,
		4 | 5 => ( "docs.set" , json!( { "fields": { "n": n , "/x/y": item } } ) ) ,
		6 => ( "docs.remove" , json!( { "fields": [ "/x/y" , "l" ] } ) ) ,
		7 => ( "docs.add_to_number" , json!( { "field": "n" , "by": 0.1 } ) ) ,
		8 => ( "docs.add_to_list" , json!( { "field": "l" , "items": [ item , n ] } ) ) ,
		9 => ( "docs.remove_from_list" , json!( { "field": "l" , "items": [ item ] } ) ) ,
		10 => ( "docs.delete" , json!( {} ) ) ,
		_ => ( "docs.restore" , json!( {} ) ) ,
	};
	let mut input = json!( { "collection": "cards" , "id": id } );
	input.as_object_mut().unwrap().extend( rest.as_object().unwrap().clone() );
	send_in( host , verb , &input , &more ).is_ok()
}

/// What of a state can come back. A doc that comes back has another revision and time.
fn contents( state: &Value ) -> Value {
	let docs = state[ "got" ][ "items" ].as_array().unwrap().iter();
	let docs: BTreeMap<_ , _> = docs
		.map( |doc| {
			let part = [ "uuid" , "data" , "delete_at" ].map( |name| doc.get( name ).cloned() );
			( doc[ "id" ].as_str().unwrap() , part )
		})
		.collect();
	json!( { "docs": docs , "files": state[ "files" ] } )
}

fn go_back( host: &Host , action: &str ) -> u64 {
	let group = json!( { "part_of": Uuid::random().to_string() } );
	let ( mut cursor , mut steps ) = ( Value::Null , 0 );
	loop {
		let input = json!( { "action": action , "cursor": cursor } );
		let done = send_in( host , "actions.go_back" , &input , &group ).unwrap();
		assert_eq!( done[ "clashes" ] , json!( [] ) );
		( cursor , steps ) = ( done[ "next" ].clone() , steps + 1 );
		if cursor.is_null() {
			return steps;
		}
	}
}

#[ test ]
fn every_state_of_500_changes() {
	let host = Host::new();
	let ( mut dice , mut files , mut states ) = ( Dice( 7 ) , Vec::new() , Vec::new() );
	while states.len() < 500 {
		let turn = dice.roll( 12 );
		let action = Uuid::random().to_string();
		let is_done = match turn {
			0 | 1 => {
				send_in( &host , "actions.undo" , &json!( {} ) , &json!( { "action_id": action } ) )
					.is_ok()
			}
			2 => send_in( &host , "actions.redo" , &json!( {} ) , &json!( { "action_id": action } ) )
				.is_ok() ,
			_ => change( &host , &mut dice , &mut files , &action ) ,
		};
		if is_done {
			states.push( ( action , state( &host , None ) ) );
		}
	}
	let host = host.reopen();
	for ( number , ( action , was ) ) in states.iter().enumerate() {
		// One that changed nothing left no part, so there is nothing to ask about.
		match host.send( "docs.list" , &json!( { "collection": "cards" , "at": action } ) ) {
			Ok( _ ) => assert_eq!( state( &host , Some( action ) ) , *was , "after change {number}" ) ,
			Err( failure ) => assert_eq!( failure.code , "not_kept" ) ,
		}
	}

	// Going back to any of them, and taking that back.
	for at in [ 480 , 333 , 60 , 5 ] {
		let ( action , was ) = &states[ at ];
		let before = state( &host , None );
		let look = host.send( "actions.look_back" , &json!( { "action": action } ) ).unwrap();
		assert_eq!( ( &look[ "clashes" ] , &look[ "is_outside" ] ) , ( &json!( [] ) , &json!( false ) ) );
		assert!( look[ "count" ].as_u64().unwrap() > 0 );
		go_back( &host , action );
		assert_eq!( contents( &state( &host , None ) ) , contents( was ) , "back to change {at}" );
		let look = host.send( "actions.look_back" , &json!( { "action": action } ) ).unwrap();
		assert_eq!( look[ "count" ] , 0 );
		while undo( &host )[ "more" ] == true {}
		assert_eq!( contents( &state( &host , None ) ) , contents( &before ) );
		// What it was in between is there too.
		assert_eq!( state( &host , Some( action ) ) , *was );
	}
}

#[ test ]
fn what_was_done_is_listed() {
	let host = Host::new();
	let act = |label: &str| json!( { "action_id": Uuid::random().to_string() , "label": label , "view": "/x" } );
	for ( id , label ) in [ ( "a" , "One" ) , ( "b" , "Two" ) , ( "a" , "Three" ) , ( "c" , "Four" ) ] {
		let input = json!( { "collection": "cards" , "id": id , "fields": { "title": label } , "create": true } );
		send_in( &host , "docs.set" , &input , &act( label ) ).unwrap();
	}
	undo( &host );
	let list = |input: Value| {
		let answer = host.send( "actions.list" , &input ).unwrap();
		let items = answer[ "items" ].as_array().unwrap().iter();
		let labels: Vec<_> =
			items.map( |one| one[ "label" ].as_str().unwrap_or( "-" ).to_owned() ).collect();
		( labels , answer )
	};
	let ( labels , answer ) = list( json!( {} ) );
	assert_eq!( labels , [ "-" , "Four" , "Three" , "Two" , "One" ] );
	let items = &answer[ "items" ];
	assert_eq!(
		( &items[ 0 ][ "undoes" ][ "action" ] , &items[ 1 ][ "is_undone" ] ) ,
		( &items[ 1 ][ "action" ] , &json!( true ) )
	);
	assert_eq!(
		( &items[ 2 ][ "docs" ][ 0 ][ "name" ] , &items[ 2 ][ "doc_count" ] ) ,
		( &json!( "Three" ) , &json!( 1 ) )
	);
	assert_eq!( list( json!( { "collection": "cards" , "id": "a" } ) ).0 , [ "Three" , "One" ] );
	let ( labels , answer ) = list( json!( { "limit": 2 } ) );
	assert_eq!( labels , [ "-" , "Four" ] );
	assert_eq!( list( json!( { "before": answer[ "next" ] } ) ).0 , [ "Three" , "Two" , "One" ] );
	assert!( list( json!( { "to": "2020-01-01T00:00:00Z" } ) ).0.is_empty() );
	assert!( list( json!( { "from": "2999-01-01T00:00:00Z" } ) ).0.is_empty() );
	// Nobody else hears of it, and a lambda does not ask.
	let others = host.send_as( "page other" , "actions.list" , &json!( {} ) ).unwrap();
	assert_eq!( others[ "items" ] , json!( [] ) );
	let input = json!( { "action": items[ 3 ][ "action" ] } );
	// They have nothing that could go back to there.
	let done = host.send_as( "page other" , "actions.go_back" , &input ).unwrap();
	assert_eq!( done[ "changed" ] , json!( [] ) );
	assert_eq!( code( host.send_as( "lambda one" , "actions.go_back" , &input ) ) , "not_allowed" );
}

#[ test ]
fn a_large_step_back_goes_on_where_it_stopped() {
	let host = Host::new();
	host.card( "first" , &json!( { "n": 0 } ) );
	let first = host.send( "actions.list" , &json!( {} ) ).unwrap()[ "items" ][ 0 ][ "action" ].take();
	for number in 0..11 {
		host.card( &format!( "c{number}" ) , &json!( {} ) );
	}
	let most = super::LIMITS.batch;
	assert_eq!( go_back( &host , first.as_str().unwrap() ) , 11_u64.div_ceil( most ) );
	let list = |host: &Host| {
		let all = host.send( "docs.list" , &json!( { "collection": "cards" } ) ).unwrap();
		all[ "items" ].as_array().unwrap().len()
	};
	assert_eq!( list( &host ) , 1 );
	let shown = host.send( "actions.list" , &json!( { "limit": 1 } ) ).unwrap()[ "items" ][ 0 ].take();
	assert_eq!( ( &shown[ "doc_count" ] , shown[ "back_to" ].is_string() ) , ( &json!( 11 ) , true ) );
	while undo( &host )[ "more" ] == true {}
	assert_eq!( list( &host ) , 12 );
	while redo( &host )[ "more" ] == true {}
	assert_eq!( list( &host ) , 1 );

	// It stops in between, and someone asks for it again.
	while undo( &host )[ "more" ] == true {}
	host.send( "actions.go_back" , &json!( { "action": first } ) ).unwrap();
	let host = host.reopen();
	go_back( &host , first.as_str().unwrap() );
	assert_eq!( list( &host ) , 1 );
}

#[ test ]
fn what_someone_else_changed_stays() {
	let host = Host::new();
	host.card( "a" , &json!( { "n": 1 , "t": "x" } ) );
	let first = host.send( "actions.list" , &json!( {} ) ).unwrap()[ "items" ][ 0 ][ "action" ].take();
	let set = |fields: Value| {
		let input = json!( { "collection": "cards" , "id": "a" , "fields": fields } );
		host.send( "docs.set" , &input ).unwrap();
	};
	set( json!( { "n": 2 , "t": "y" } ) );
	set( json!( { "n": 5 } ) );
	// Another app of the same person did the last one.
	let last =
		host.send( "actions.list" , &json!( { "limit": 1 } ) ).unwrap()[ "items" ][ 0 ][ "action" ].take();
	let last: Uuid = last.as_str().unwrap().parse().unwrap();
	host.instance.database.update( |tx| actions::give_away( tx , last , Uuid( [ 9; 16 ] ) ) ).unwrap();
	let input = json!( { "action": first } );
	let look = host.send( "actions.look_back" , &input ).unwrap();
	assert_eq!( ( &look[ "count" ] , &look[ "clashes" ][ 0 ][ "field" ] ) , ( &json!( 1 ) , &json!( "/n" ) ) );
	let done = host.send( "actions.go_back" , &input ).unwrap();
	assert_eq!( done[ "clashes" ].as_array().unwrap().len() , 1 );
	assert_eq!( host.data( "a" ) , json!( { "n": 5 , "t": "x" } ) );
	// The past is what it was for everyone.
	let was = host
		.send( "docs.get" , &json!( { "collection": "cards" , "id": "a" , "at": first } ) )
		.unwrap();
	assert_eq!( was[ "data" ] , json!( { "n": 1 , "t": "x" } ) );
}

#[ test ]
fn what_is_not_kept_is_not_made_up() {
	let host = Host::new();
	host.card( "a" , &json!( { "n": 1 } ) );
	host.card( "b" , &json!( { "n": 1 } ) );
	let all = host.send( "actions.list" , &json!( {} ) ).unwrap();
	let [ second , first ] = [ 0 , 1 ].map( |at| all[ "items" ][ at ][ "action" ].clone() );
	let get = |at: &Value , id: &str| {
		host.send( "docs.get" , &json!( { "collection": "cards" , "id": id , "at": at } ) )
	};
	assert_eq!( code( get( &first , "b" ) ) , "not_found" );
	// What is gone for good was never there.
	for verb in [ "docs.delete" , "docs.purge" ] {
		host.send( verb , &json!( { "collection": "cards" , "id": "b" } ) ).unwrap();
	}
	assert_eq!( get( &first , "a" ).unwrap()[ "data" ] , json!( { "n": 1 } ) );
	assert_eq!( code( get( &second , "a" ) ) , "not_kept" );
	host.send( "docs.set" , &json!( { "collection": "cards" , "id": "a" , "fields": { "n": 2 } } ) )
		.unwrap();
	assert_eq!( get( &first , "a" ).unwrap()[ "data" ] , json!( { "n": 1 } ) );
	assert_eq!( code( get( &json!( Uuid::random().to_string() ) , "a" ) ) , "not_kept" );
	assert_eq!( code( get( &json!( "x" ) , "a" ) ) , "bad_input" );
	// Of a time that is swept, only what came after it is known.
	let ends = [ ( host.instance.collections.find( "cards" ).unwrap().id , jiff::Timestamp::now() ) ];
	actions::sweep( &host.instance.database , &ends.into() ).unwrap();
	assert_eq!( code( get( &first , "a" ) ) , "not_kept" );
}
