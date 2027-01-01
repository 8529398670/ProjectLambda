//! What each person did, and how it is taken back. Every change of a doc or a file is a part of
//! one action.

mod back;
mod note;
mod store;
#[ cfg( test ) ]
mod tests;

use serde::{ Deserialize , Serialize };

use crate::wire::{ Call , Kind , Reach };

pub use back::{ Clash , Outcome , Taking , take_back };
pub use note::{ Change , How , Note , name_of };
#[ cfg( test ) ]
pub use store::give_away;
pub use store::{
	About , Action , BUCKETS , Before , Empty , Everyones , FileChange , Given , Going , Had , Kept ,
	LARGEST , LambdaCall , Maker , Moment , Numbered , Origin , Part , Recorder , SealedNote , Share ,
	Shared , Subject , before , carry , each_part , find , forget , forget_rest , hold_parts , is_any ,
	is_changed_after , is_going , is_left , keep_only , keys_in , last_number , left , mark_back , newest ,
	next , note , of_doc , parts , permits_of , read_changes , save , save_stack , settle , size_of , skip ,
	stack , sweep ,
};

/// The verbs whose changes can be taken back, as a page calls them. What they do in a collection
/// for throwaway docs cannot, and neither can what a lambda does elsewhere.
pub const TAKEN_BACK: &[ &str ] = &[
	"docs.add_to_list" ,
	"docs.add_to_number" ,
	"docs.batch" ,
	"docs.create" ,
	"docs.delete" ,
	"docs.go_back" ,
	"docs.remove" ,
	"docs.remove_from_list" ,
	"docs.replace" ,
	"docs.restore" ,
	"docs.set" ,
	"docs.waited" ,
	"files.delete" ,
	"files.put" ,
	"files.rename" ,
	"files.restore" ,
	"lambdas.call" ,
	"lambdas.start" ,
	"schedules.delete" ,
	"schedules.pause" ,
	"schedules.resume" ,
	"schedules.save" ,
];

/// Which way one goes through what was done.
#[ derive( Clone , Copy , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
pub enum Direction {
	Undo ,
	Redo ,
}

impl Origin {
	/// Whose changes those of a call are.
	#[ must_use ]
	pub fn of( call: &Call , reach: &Reach ) -> Self {
		let run = reach.run.as_ref();
		let above = run.map( |run| run.about.part_of.unwrap_or( run.action_id ) );
		// What a lambda says for itself comes first, and then what started it.
		let mut about = run.map_or_else( || call.about.clone() , |run| run.about.clone() );
		if call.about.label.is_some() {
			about.label.clone_from( &call.about.label );
		}
		if call.caller.kind() == Kind::Key {
			about.browser.clone_from( &reach.name );
		}
		Self {
			account: reach.account ,
			app: reach.app ,
			maker: match reach.key {
				Some( key ) => Maker::Key( key ) ,
				None if call.caller.kind() == Kind::Lambda => Maker::Lambda ,
				None => Maker::Page ,
			} ,
			group: call.about.part_of.or( above ).unwrap_or( call.action_id ) ,
			undoes: about.undoes ,
			about ,
			is_closed: reach.is_keyed ,
			back_to: None ,
			depth: reach.alone.map_or( 0 , |alone| alone.depth ) ,
		}
	}
}

impl About {
	/// What a lambda gets that runs for this call.
	#[ must_use ]
	pub fn below( call: &Call , reach: &Reach ) -> Self {
		let origin = Origin::of( call , reach );
		Self { part_of: Some( origin.group ) , ..origin.about }
	}
}
