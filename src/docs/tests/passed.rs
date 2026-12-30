//! An undo that gives up writes back the action as it was when it looked.

use std::thread;

use serde_json::json;

use super::Host;
use super::undo::send_in;
use crate::actions;
use crate::encryption::Uuid;
use crate::store::{ ACTION_PARTS , ACTIONS };

#[ test ]
fn an_undo_that_gives_up_keeps_what_came_meanwhile() {
	assert_eq!( rounds() , ( 0 , 0 ) , "wrong counts, and histories of other docs that went" );
}

fn rounds() -> ( u32 , u32 ) {
	let host = Host::new();
	let ( mut wrong , mut lost ) = ( 0 , 0 );
	let rounds = 30;
	for round in 0..rounds {
		let group = Uuid::random();
		let more = json!( { "part_of": group.to_string() } );
		let create = |id: String| {
			let input = json!( { "collection": "cards" , "id": id , "data": { "n": 1 } } );
			send_in( &host , "docs.create" , &input , &more ).unwrap();
		};
		create( format!( "a{round}" ) );
		// As a lambda does that sent a mail.
		host.instance
			.database
			.update( |tx| {
				let found = tx.get::<actions::Action>( ACTIONS , group.as_bytes() )?.unwrap();
				actions::save( tx , group , &actions::Action { is_outside: true , ..found } )
			})
			.unwrap();
		thread::scope( |scope| {
			scope.spawn( || {
				for at in 0..4 {
					create( format!( "b{round}-{at}" ) );
				}
			});
			host.send( "actions.undo" , &json!( { "action": group.to_string() } ) ).unwrap_err();
		});
		let ( counted , there ) = host
			.instance
			.database
			.view( |tx| {
				let action = tx.get::<actions::Action>( ACTIONS , group.as_bytes() )?.unwrap();
				let there = tx.places( ACTION_PARTS , group.as_bytes() , None , usize::MAX )?.len();
				Ok( ( action.parts , there as u64 ) )
			})
			.unwrap();
		wrong += u32::from( counted != there );
		// Only the first doc goes for good. The others are still there, and so is their history.
		let first = json!( { "collection": "cards" , "id": format!( "a{round}" ) } );
		host.send( "docs.delete" , &first ).unwrap();
		host.send( "docs.purge" , &first ).unwrap();
		let left = host
			.instance
			.database
			.view( |tx| tx.places( ACTION_PARTS , group.as_bytes() , None , usize::MAX ) )
			.unwrap()
			.len() as u64;
		lost += u32::from( left != there - 1 );
	}
	( wrong , lost )
}
