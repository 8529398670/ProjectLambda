//! Work inside a write that has to come to an end.

use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use jiff::{ SignedDuration , Timestamp };
use serde_json::{ Value , json };

use super::Host;
use super::lists::Crew;
use super::undo::{ send_in , send_in_as };
use crate::actions;
use crate::encryption::Uuid;
use crate::store::{ ACTION_PARTS , ACTIONS };

/// Whether something ends within ten seconds. If not, its thread goes on until the process ends.
fn ends( work: impl FnOnce() -> String + Send + 'static ) -> Option<String> {
	let ( done , wait ) = mpsc::channel();
	thread::spawn( move || drop( done.send( work() ) ) );
	wait.recv_timeout( Duration::from_secs( 10 ) ).ok()
}

fn settings( crew: &Crew , encryption: &str ) {
	let text = format!( "name: cards\nnew_docs: {{encryption: {encryption}}}" );
	let instance = &crew.host().instance;
	let old = instance.collections.find( "cards" ).unwrap();
	instance.collections.change( &old , &text , &instance.database ).unwrap().unwrap();
}

/// One batch changes a doc that the host can read, and then closes it.
fn close_in_batch( with_change: bool ) -> Option<String> {
	ends( move || {
		let crew = Crew::new();
		settings( &crew , "host-readable" );
		let by = "page one";
		let host = crew.host();
		let create = json!( { "collection": "cards" , "id": "a" , "data": { "n": 1 } } );
		let made = host.send_as( by , "docs.create" , &create ).unwrap();
		let doc: Uuid = made[ "uuid" ].as_str().unwrap().parse().unwrap();
		settings( &crew , "end-to-end" );
		let revision = if with_change { 3 } else { 2 };
		let body = (
			vec![ 1; crate::encryption::WRAPPED_KEY_SIZE ] ,
			vec![ 3; 20 + crate::encryption::BODY_GROWS ] ,
		);
		let mut change = crew.change_with( super::ONE , ( "a" , doc , revision ) , None , body );
		change.input[ "closes" ] = true.into();
		let set = json!( { "verb": "docs.set" , "input": {
			"collection": "cards" , "id": "a" , "fields": { "n": 2 } } } );
		let put = json!( { "verb": "docs.put" , "input": change.input } );
		let changes: Vec<Value> = if with_change { vec![ set , put ] } else { vec![ put ] };
		let more = json!( { "action_id": change.action.to_string() } );
		let done = send_in_as( by , host , "docs.batch" , &json!( { "changes": changes } ) , &more );
		format!( "{done:?}" )
	})
}

#[ test ]
fn a_doc_is_closed_alone() {
	let done = close_in_batch( false ).unwrap();
	assert!( done.starts_with( "Ok" ) , "{done}" );
}

#[ test ]
fn a_doc_is_changed_and_closed_in_one_batch() {
	let done = close_in_batch( true ).expect( "the write ends" );
	assert!( done.contains( "bad_input" ) , "{done}" );
}

/// An action as the version before left it, when an undo gave up while something joined it.
fn sweep_counted_wrong( is_wrong: bool ) -> Option<String> {
	ends( move || {
		let host = Host::new();
		let group = Uuid::random();
		let more = json!( { "part_of": group.to_string() } );
		let create = |collection: &str| {
			let input = json!( { "collection": collection , "id": "a" , "data": { "n": 1 } } );
			send_in( &host , "docs.create" , &input , &more ).unwrap();
		};
		let database = &host.instance.database;
		let find = || {
			database
				.view( |tx| Ok( tx.get::<actions::Action>( ACTIONS , group.as_bytes() )?.unwrap() ) )
		};
		create( "cards" );
		let before = find().unwrap();
		create( "boards" );
		if is_wrong {
			let old = actions::Action { is_passed: true , ..before };
			database
				.update( |tx| {
					actions::find( tx , group )?;
					actions::save( tx , group , &old )
				})
				.unwrap();
		}
		let id = |name: &str| host.instance.collections.find( name ).unwrap().id;
		// What was done in the cards is kept for less long than in the boards.
		let now = Timestamp::now() + SignedDuration::from_secs( 5 );
		let ends = [ ( id( "cards" ) , now ) , ( id( "boards" ) , now - SignedDuration::from_hours( 1 ) ) ];
		actions::sweep( database , &ends.into() ).unwrap();
		let left = database
			.view( |tx| tx.places( ACTION_PARTS , group.as_bytes() , None , usize::MAX ) )
			.unwrap();
		format!( "{} left, {} counted" , left.len() , find().unwrap().parts )
	})
}

#[ test ]
fn a_sweep_ends() {
	assert_eq!( sweep_counted_wrong( false ).unwrap() , "1 left, 1 counted" );
}

#[ test ]
fn a_sweep_ends_with_an_older_count() {
	let left = sweep_counted_wrong( true ).expect( "the sweep ends" );
	assert!( left.starts_with( "1 left" ) , "{left}" );
}
