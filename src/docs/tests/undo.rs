//! Undo and redo of docs and files that the host can open, and what it checks of the others.

use serde_json::{ Value , json };

use super::sealed::{ A , Shell };
use super::{ Host , code };
use crate::actions;
use crate::encryption::Uuid;
use crate::store::{ ACTION_NOTES , ACTION_PARTS , ACTIONS , ACTIONS_BY , ACTIONS_OF_DOC };
use crate::wire::{ Failure , Sent };

/// Sends a request that says what it is a part of.
pub fn send_in( host: &Host , verb: &str , input: &Value , more: &Value ) -> Result<Value , Failure> {
	send_in_as( "page one" , host , verb , input , more )
}

pub fn send_in_as(
	key: &str ,
	host: &Host ,
	verb: &str ,
	input: &Value ,
	more: &Value ,
) -> Result<Value , Failure> {
	let mut body = json!( { "verb": verb , "input": input } );
	for ( name , value ) in more.as_object().unwrap() {
		body[ name ] = value.clone();
	}
	let sent = Sent {
		body: body.to_string().into_bytes() ,
		bearer: Some( key.to_owned() ) ,
		..Sent::default()
	};
	let result = host.dispatcher.answer( sent ).outcome?;
	Ok( serde_json::from_str( &result.to_string() ).unwrap() )
}

pub fn undo( host: &Host ) -> Value {
	host.send( "actions.undo" , &json!( {} ) ).unwrap()
}

pub fn redo( host: &Host ) -> Value {
	host.send( "actions.redo" , &json!( {} ) ).unwrap()
}

fn set( host: &Host , id: &str , fields: &Value ) {
	host.send( "docs.set" , &json!( { "collection": "cards" , "id": id , "fields": fields } ) )
		.unwrap();
}

fn is_there( host: &Host , id: &str ) -> bool {
	host.send( "docs.get" , &json!( { "collection": "cards" , "id": id } ) ).is_ok()
}

fn count( host: &Host , bucket: crate::store::Bucket ) -> usize {
	host.instance.database.view( |tx| tx.places( bucket , &[] , None , usize::MAX ) ).unwrap().len()
}

#[ test ]
fn every_kind_of_change_goes_back_and_again() {
	let host = Host::new();
	let nothing = host.send( "actions.undo" , &json!( {} ) );
	assert_eq!( code( nothing ) , "nothing_to_undo" );
	host.card( "a" , &json!( { "title": "Milk" , "n": 1 , "l": [ 1 , 2 ] } ) );
	let mut states = vec![ Value::Null , host.data( "a" ) ];
	for ( verb , more ) in [
		( "docs.set" , json!( { "fields": { "/x/y": 1 , "title": "Bread" } } ) ) ,
		( "docs.replace" , json!( { "data": { "title": "Tea" , "n": 4 } } ) ) ,
		( "docs.add_to_number" , json!( { "field": "n" , "by": 0.1 } ) ) ,
		( "docs.add_to_list" , json!( { "field": "l" , "items": [ 5 , 6 ] } ) ) ,
		( "docs.remove_from_list" , json!( { "field": "l" , "items": [ 5 ] } ) ) ,
		( "docs.remove" , json!( { "fields": [ "n" ] } ) ) ,
		( "docs.go_back" , json!( {} ) ) ,
		( "docs.delete" , json!( {} ) ) ,
		( "docs.restore" , json!( {} ) ) ,
	] {
		let mut input = json!( { "collection": "cards" , "id": "a" } );
		input.as_object_mut().unwrap().extend( more.as_object().unwrap().clone() );
		if verb == "docs.go_back" {
			// The saves of one person are joined, so the doc has an old copy only after this.
			host.send( "docs.delete" , &input ).unwrap();
			host.send( "docs.restore" , &input ).unwrap();
			undo( &host );
			undo( &host );
			let copies = host.send( "docs.copies" , &input ).unwrap();
			input[ "revision" ] = copies[ "items" ][ 0 ][ "revision" ].clone();
			host.send( verb , &input ).unwrap();
			// It may be what it was, and then there is nothing to take back.
			if host.data( "a" ) == *states.last().unwrap() {
				continue;
			}
		} else {
			host.send( verb , &input ).unwrap();
		}
		states.push( if is_there( &host , "a" ) { host.data( "a" ) } else { Value::Null } );
	}
	let now = |host: &Host| if is_there( host , "a" ) { host.data( "a" ) } else { Value::Null };
	for _ in 0..2 {
		for wanted in states.iter().rev().skip( 1 ) {
			let done = undo( &host );
			assert_eq!( ( &done[ "more" ] , &done[ "clashes" ] ) , ( &json!( false ) , &json!( [] ) ) );
			assert_eq!( now( &host ) , *wanted );
		}
		assert_eq!( code( host.send( "actions.undo" , &json!( {} ) ) ) , "nothing_to_undo" );
		for wanted in states.iter().skip( 1 ) {
			redo( &host );
			assert_eq!( now( &host ) , *wanted );
		}
		assert_eq!( code( host.send( "actions.redo" , &json!( {} ) ) ) , "nothing_to_undo" );
	}
}

#[ test ]
fn what_belongs_together_goes_back_together() {
	let host = Host::new();
	let group = json!( {
		"part_of": Uuid::random().to_string() , "label": "Clear the board" , "view": "/board/1" ,
	});
	for id in [ "a" , "b" , "c" ] {
		let input = json!( { "collection": "cards" , "id": id , "data": { "title": id } } );
		send_in( &host , "docs.create" , &input , &group ).unwrap();
	}
	set( &host , "a" , &json!( { "x": 1 } ) );
	let next = host.send( "actions.next" , &json!( { "direction": "undo" } ) ).unwrap();
	assert_eq!( ( &next[ "label" ] , &next[ "names" ] ) , ( &Value::Null , &json!( [ "a" ] ) ) );
	undo( &host );
	let next = host.send( "actions.next" , &json!( { "direction": "undo" } ) ).unwrap();
	assert_eq!( next[ "label" ] , "Clear the board" );
	assert_eq!( ( &next[ "view" ] , &next[ "names" ] ) , ( &json!( "/board/1" ) , &json!( [ "c" , "b" , "a" ] ) ) );
	assert_eq!( undo( &host )[ "changed" ].as_array().unwrap().len() , 3 );
	assert!( ![ "a" , "b" , "c" ].iter().any( |id| is_there( &host , id ) ) );

	// It is undone, so what comes later begins another one, and all of that is together again.
	for id in [ "d" , "e" ] {
		let input = json!( { "collection": "cards" , "id": id , "data": {} } );
		send_in( &host , "docs.create" , &input , &group ).unwrap();
	}
	assert_eq!( code( host.send( "actions.redo" , &json!( {} ) ) ) , "nothing_to_undo" );
	undo( &host );
	assert!( !is_there( &host , "d" ) && !is_there( &host , "e" ) );
	redo( &host );
	assert!( is_there( &host , "d" ) && is_there( &host , "e" ) );
}

#[ test ]
fn a_clash_changes_nothing_until_the_rest_is_wanted() {
	let host = Host::new();
	for id in [ "a" , "b" , "c" ] {
		host.card( id , &json!( { "n": 1 } ) );
	}
	let changes: Vec<_> = [ "a" , "b" , "c" ]
		.iter()
		.map( |id| json!( { "verb": "docs.set" , "input": { "collection": "cards" , "id": id , "fields": { "n": 2 } } } ) )
		.collect();
	host.send( "docs.batch" , &json!( { "changes": changes } ) ).unwrap();
	// A lambda of someone else would do this. Here it is the same person in another action.
	let action =
		host.send( "actions.next" , &json!( { "direction": "undo" } ) ).unwrap()[ "action" ].take();
	set( &host , "b" , &json!( { "n": 3 } ) );
	assert_eq!( code( host.send( "actions.undo" , &json!( { "action": action } ) ) ) , "changed" );
	undo( &host );
	let other = json!( { "collection": "cards" , "id": "b" , "fields": { "n": 9 } } );
	host.send_as( "lambda one" , "docs.set" , &other ).unwrap();
	// That one is next now, so it goes to where nobody takes it back.
	host.instance
		.database
		.update( |tx| {
			let ( id , found ) = actions::next(
				tx ,
				super::ONE ,
				Uuid( [ 0; 16 ] ) ,
				None ,
				actions::Direction::Undo ,
				&actions::Empty::default() ,
			)?
			.unwrap();
			actions::save( tx , id , &actions::Action { is_passed: true , ..found } )
		})
		.unwrap();
	let failure = host.send( "actions.undo" , &json!( {} ) ).unwrap_err();
	assert_eq!( ( failure.status , &*failure.code ) , ( 412 , "changed" ) );
	assert_eq!(
		failure.details[ "clashes" ].to_string() ,
		r#"[{"collection":"cards","field":"/n","id":"b","name":"","value":9}]"#
	);
	assert_eq!( host.data( "a" ) , json!( { "n": 2 } ) );
	let done = host.send( "actions.undo" , &json!( { "skip_clashes": true } ) ).unwrap();
	assert_eq!( done[ "clashes" ].as_array().unwrap().len() , 1 );
	let data = [ "a" , "b" , "c" ].map( |id| host.data( id )[ "n" ].clone() );
	assert_eq!( data , [ json!( 1 ) , json!( 9 ) , json!( 1 ) ] );
	redo( &host );
	let data = [ "a" , "b" , "c" ].map( |id| host.data( id )[ "n" ].clone() );
	assert_eq!( data , [ json!( 2 ) , json!( 9 ) , json!( 2 ) ] );
}

#[ test ]
fn a_large_one_goes_on_where_it_stopped() {
	let host = Host::new();
	let group = json!( { "part_of": Uuid::random().to_string() } );
	let most = super::LIMITS.batch;
	let count = most * 2 + 3;
	for part in 0..3 {
		let ids = ( part * most..count.min( ( part + 1 ) * most ) ).map( |id| {
			let input = json!( { "collection": "cards" , "id": format!( "c{id}" ) , "data": { "n": id } } );
			json!( { "verb": "docs.create" , "input": input } )
		});
		let input = json!( { "changes": ids.collect::<Vec<_>>() } );
		send_in( &host , "docs.batch" , &input , &group ).unwrap();
	}
	assert_eq!( undo( &host )[ "more" ] , true );
	// The host stops in between.
	let host = host.reopen();
	assert_eq!( undo( &host )[ "more" ] , true );
	assert_eq!( undo( &host )[ "more" ] , false );
	let list = json!( { "collection": "cards" } );
	assert_eq!( host.send( "docs.list" , &list ).unwrap()[ "items" ] , json!( [] ) );
	assert_eq!( code( host.send( "actions.undo" , &json!( {} ) ) ) , "nothing_to_undo" );
	while redo( &host )[ "more" ] == true {}
	assert!( is_there( &host , "c0" ) && is_there( &host , &format!( "c{}" , count - 1 ) ) );
	assert_eq!( code( host.send( "actions.redo" , &json!( {} ) ) ) , "nothing_to_undo" );
}

#[ test ]
fn nothing_is_left_of_what_is_gone_for_good() {
	let host = Host::new();
	host.card( "a" , &json!( { "title": "secret" } ) );
	host.card( "b" , &json!( {} ) );
	set( &host , "a" , &json!( { "title": "other" } ) );
	host.send( "docs.delete" , &json!( { "collection": "cards" , "id": "a" } ) ).unwrap();
	undo( &host );
	redo( &host );
	host.send( "docs.purge" , &json!( { "collection": "cards" , "id": "a" } ) ).unwrap();
	for bucket in [ ACTIONS , ACTION_PARTS , ACTION_NOTES , ACTIONS_BY , ACTIONS_OF_DOC ] {
		assert_eq!( count( &host , bucket ) , 1 , "{bucket:?}" );
	}
	undo( &host );
	assert!( !is_there( &host , "b" ) );

	// What was kept for long enough goes too.
	let ends = [ ( host.instance.collections.find( "cards" ).unwrap().id , jiff::Timestamp::now() ) ];
	actions::sweep( &host.instance.database , &ends.into() ).unwrap();
	for bucket in [ ACTIONS , ACTION_PARTS , ACTION_NOTES , ACTIONS_BY , ACTIONS_OF_DOC ] {
		assert_eq!( count( &host , bucket ) , 0 , "{bucket:?}" );
	}
}

#[ test ]
fn the_note_of_a_sealed_doc_is_checked() {
	let shell = Shell::new();
	let good = shell.change( "cards" , "a" , A , 1 , false );
	for ( name , wanted ) in [ ( "note" , "bad_input" ) , ( "note_signature" , "bad_input" ) ] {
		let mut change = shell.change( "cards" , "a" , A , 1 , false );
		change.input.as_object_mut().unwrap().remove( name );
		assert_eq!( code( shell.send_as( "page one" , &change ) ) , wanted );
	}
	let mut change = shell.change( "cards" , "a" , A , 1 , false );
	change.input[ "note" ] = shell.change( "cards" , "a" , A , 1 , false ).input[ "body" ].clone();
	assert_eq!( code( shell.send_as( "page one" , &change ) ) , "bad_signature" );
	shell.send_as( "page one" , &good ).unwrap();

	let given = shell.host.send( "actions.undo" , &json!( {} ) ).unwrap();
	let doc = &given[ "docs" ][ 0 ];
	assert_eq!( ( &doc[ "uuid" ] , &doc[ "parts" ] ) , ( &json!( A.to_string() ) , &json!( 1 ) ) );
	assert_eq!( doc[ "notes" ][ 0 ][ "note" ] , good.input[ "note" ] );
	assert!( doc.get( "was" ).is_none() , "it is not in the trash" );
	assert!( is_there( &shell.host , "a" ) , "the shell has to do it" );

	// The shell deletes the doc, as a part of the undo.
	let mut change = shell.change( "cards" , "a" , A , 2 , true );
	let mut send = |parts: u64| {
		change.input[ "parts" ] = parts.into();
		let entry = json!( { "verb": "docs.put" , "input": change.input } );
		let undoes = json!( {
			"action": given[ "action" ] , "standing": given[ "standing" ] , "direction": "undo" ,
		});
		let more = json!( { "action_id": change.action.to_string() } );
		let input = json!( { "changes": [ entry ] , "undoes": undoes } );
		send_in( &shell.host , "docs.batch" , &input , &more )
	};
	assert_eq!( code( send( 2 ) ) , "changed" , "there is more to take back than it thinks" );
	assert_eq!( send( 1 ).unwrap()[ "more" ] , false );
	assert!( !is_there( &shell.host , "a" ) );
	let again = shell.host.send( "actions.redo" , &json!( {} ) ).unwrap();
	assert_eq!( again[ "docs" ][ 0 ][ "was" ][ "sealed" ][ "body" ] , good.input[ "body" ] );
	let next = shell.host.send( "actions.next" , &json!( { "direction": "redo" } ) ).unwrap();
	assert_eq!( next[ "action" ] , given[ "action" ] );
	assert_eq!( code( shell.host.send( "actions.undo" , &json!( {} ) ) ) , "nothing_to_undo" );
}

#[ test ]
fn only_pages_take_things_back() {
	let host = Host::new();
	host.card( "a" , &json!( {} ) );
	for verb in [ "actions.next" , "actions.undo" , "actions.redo" ] {
		let input = json!( { "direction": "undo" } );
		assert_eq!( code( host.send_as( "lambda one" , verb , &input ) ) , "not_allowed" );
		assert_eq!( code( host.send_as( "page other" , verb , &input ) ) , "nothing_to_undo" );
	}
	let entry = json!( { "verb": "docs.undo" , "input": { "uuid": A.to_string() } } );
	assert_eq!( code( host.send( "docs.batch" , &json!( { "changes": [ entry ] } ) ) ) , "bad_input" );
}
