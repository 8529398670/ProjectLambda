//! How much time and memory it takes to go back through the changes of a doc.

use std::cell::{ Cell , RefCell };

use super::LONGEST_WAIT;
use crate::room::{ Asker , Held , Share , Turn , Turns };
use crate::wire::Failure;

/// How much of one doc is gone through at most to take back what changed in it, in bytes: its size for
/// each change. In an undo everybody else in the instance waits as long as it takes.
const MOST_WORK: usize = 500_000_000;

/// How much longer a value takes, in bytes. A list of small numbers takes far longer than a text of
/// the same size.
const VALUE_WORK: usize = 50;

/// How much longer an object takes than another value, in bytes.
const OBJECT_WORK: usize = 400;

/// What a value takes in memory besides its text, in bytes, and what an object takes besides that.
/// Each object that is not empty has room for a few fields from the start, however few it has.
const VALUE_MEMORY: usize = 60;
const OBJECT_MEMORY: usize = 1400;

/// The same for an object of the host in a note, which is there only once.
const OWN_MEMORY: usize = 700;

/// How much memory the changes of one doc can take, in bytes, where all of them are needed at once.
/// The doc itself has to fit into [`Share::Answers`] beside them.
const MOST_KEPT: usize = 80_000_000;

/// The work of finding one change on the disk.
pub( super ) const CHANGE_WORK: usize = 2000;

/// How much work of [`MOST_WORK`] one call does at any time. For more it needs a turn.
const LIGHT: usize = 20_000_000;

/// How heavy the notes of some changes are.
#[ derive( Clone , Copy , Debug , Default ) ]
pub( super ) struct Weight {
	count: usize ,
	/// The work for the largest one.
	largest: usize ,
	/// The memory for that one, and for all of them.
	one: usize ,
	all: usize ,
}

/// How many values there are at most in a doc of this size, as [`Json::count`] counts them. The
/// shortest is an empty object with a comma, which counts as four.
///
/// [`Json::count`]: crate::json::Json::count
pub( super ) fn most_values( body: usize ) -> usize {
	body.saturating_mul( 4 ) / 3 + 4
}

/// How deep the objects are that the host itself makes in a note: the note, its changes, and their
/// fields or items. What people saved is deeper.
const OWN_DEPTH: usize = 5;

/// What is in a note.
#[ derive( Debug , Default , PartialEq , Eq ) ]
struct Inside {
	/// Those that people saved, with their objects. A field or an item of the host counts as one.
	values: usize ,
	/// The objects that people saved.
	objects: usize ,
	/// Those of the host. They take room only while the note is read.
	own: usize ,
}

impl Inside {
	/// Counts without reading it into memory.
	fn of( note: &str ) -> Self {
		let ( mut found , mut depth , mut bytes ) = ( Self::default() , 0_usize , note.bytes() );
		while let Some( byte ) = bytes.next() {
			match byte {
				b'"' => loop {
					match bytes.next() {
						Some( b'\\' ) => drop( bytes.next() ) ,
						Some( b'"' ) | None => break ,
						Some( _ ) => {}
					}
				} ,
				b'{' | b'[' => {
					if byte == b'{' && depth < OWN_DEPTH {
						found.own += 1;
					} else {
						found.values += 1;
						found.objects += usize::from( byte == b'{' );
					}
					depth += 1;
				}
				b'}' | b']' => depth = depth.saturating_sub( 1 ) ,
				// There is one after each value but the last one inside another.
				b',' if depth != OWN_DEPTH => found.values += 1 ,
				_ => {}
			}
		}
		found
	}
}

impl Weight {
	/// Changes whose notes take this much, before any of them is read. There is one only if that is
	/// too much already.
	pub fn beyond( bytes: u64 ) -> Option<Self> {
		// No two of them are gone through for less than the work of all.
		let is_beyond = bytes > 2 * MOST_WORK as u64;
		is_beyond.then_some( Self {
			count: 1 ,
			largest: usize::MAX ,
			one: usize::MAX ,
			all: usize::MAX ,
		})
	}

	pub fn add( &mut self , note: &str ) {
		let Inside { values , objects , own } = Inside::of( note );
		let kept = 2 * note.len() + VALUE_MEMORY * values + OBJECT_MEMORY * objects;
		let work = note.len() + VALUE_WORK * values + OBJECT_WORK * ( objects + own );
		self.count += 1;
		self.largest = self.largest.max( work );
		self.one = self.one.max( kept + OWN_MEMORY * own );
		self.all = self.all.saturating_add( kept );
	}

	/// One that only the shell can open. The host never goes through what it says.
	pub fn add_sealed( &mut self , size: u64 ) {
		self.count += 1;
		let size = usize::try_from( size ).unwrap_or( usize::MAX );
		self.all = self.all.saturating_add( size.saturating_mul( 2 ) );
	}

	/// What it takes to go through them in a doc of this size, with so many values in it.
	pub fn work( &self , body: usize , values: usize ) -> usize {
		// The doc can have been larger in between, but then a change says what it lost.
		let body = body.saturating_add( VALUE_WORK.saturating_mul( values ) );
		self.count.saturating_mul( body.saturating_add( self.largest ) )
	}

	/// The same for whoever may need a turn for it. What takes much memory needs one too.
	pub fn effort( &self , body: usize ) -> usize {
		self.work( body , most_values( body ) ).max( self.one )
	}

	pub fn is_too_much( &self , body: usize , values: usize ) -> bool {
		self.work( body , values ) > MOST_WORK
	}

	/// Whether they do not fit into memory together. One always does, as a call has a limit.
	pub fn is_too_large( &self ) -> bool {
		self.count > 1 && self.all > MOST_KEPT
	}

	/// Takes the memory for them, for as long as this is there: for all of them if they are kept, and
	/// otherwise for one at a time.
	pub fn hold( &self , is_kept: bool ) -> Result<Held , Failure> {
		let mut held = Held::of( Share::Answers );
		// One is read after the other, also if all are kept.
		let bytes = if is_kept { self.all.saturating_add( self.one ) } else { self.one };
		if held.grow_behind_others( bytes.min( MOST_KEPT ) ) {
			Ok( held )
		} else {
			Err( Failure::no_room() )
		}
	}
}

/// What one call has done of that. Only a few do a lot of it at once, and people take turns.
pub( super ) struct Effort<'a> {
	turns: &'a Turns ,
	asker: Asker ,
	work: Cell<usize> ,
	turn: RefCell<Option<Turn<'a>>> ,
}

impl<'a> Effort<'a> {
	pub fn new( turns: &'a Turns , asker: Asker ) -> Self {
		Self { turns , asker , work: Cell::new( 0 ) , turn: RefCell::new( None ) }
	}

	/// Waits for a turn if the call needs one now. This comes before a doc is opened, so that those
	/// that wait hold nothing that others need.
	pub fn spend( &self , work: usize ) -> Result<() , Failure> {
		self.work.set( self.work.get().saturating_add( work ) );
		let mut turn = self.turn.borrow_mut();
		if self.work.get() > LIGHT && turn.is_none() {
			let taken = self.turns.take( self.asker , LONGEST_WAIT );
			*turn = Some( taken.map_err( |_| Failure::no_room() )? );
		}
		Ok( () )
	}
}

#[ cfg( test ) ]
mod tests {
	use super::*;
	use crate::actions::{ Change , Note };
	use crate::json::Json;

	/// A note that says a field was this before.
	fn of_field( before: &str ) -> String {
		format!(
			r#"{{"changes":[{{"fields":[{{"before":{before},"made":0,"path":"l"}}],"kind":"fields"}}],"name":"a"}}"#
		)
	}

	#[ test ]
	fn each_value_and_object_counts() {
		let of = |before: &str| {
			let ( all , empty ) = ( Inside::of( &of_field( before ) ) , Inside::of( &of_field( "0" ) ) );
			assert_eq!( ( all.own , empty.objects ) , ( 3 , 0 ) );
			( all.values - empty.values , all.objects )
		};
		assert_eq!( of( r#"{"a":1}"# ) , ( 1 , 1 ) );
		assert_eq!( of( r#"[{"a":{"b":1}},{"c":2}]"# ) , ( 5 , 3 ) );
		// What is inside a text is no value.
		assert_eq!( of( r#"["{[,\"{[,","\\"]"# ) , ( 2 , 0 ) );
		for text in [ "[{},{},{}]" , "[[],[],[]]" , "{}" , "[0,0,0]" , r#"{"":{"":{}}}"# ] {
			let count = Json::parse( text.as_bytes() ).unwrap().count();
			assert!( count <= most_values( text.len() ) , "{text}" );
		}
	}

	/// The depth is that of a real note.
	#[ test ]
	fn an_item_is_one_value() {
		let items = ( 0..100 ).map( |at| ( at , Json::from( 7_u64 ) ) ).collect();
		let path = crate::docs::paths::Path::at_top( "l" );
		let change =
			Change::Items { is_added: true , path , items , length: 100 , made: 0 , is_new: false };
		let note = Note { label: None , name: "a".to_owned() , changes: vec![ change ] };
		let found = Inside::of( &note.write() );
		assert!( found.own == 102 && found.objects == 0 && found.values < 110 , "{found:?}" );
	}

	#[ test ]
	fn small_objects_weigh_what_they_take() {
		let list = of_field( &format!( "[{}0]" , r#"{"a":1},"#.repeat( 19_000 ) ) );
		let mut weight = Weight::default();
		weight.add( &list );
		assert!( !weight.is_too_large() && !weight.is_too_much( list.len() , 0 ) );
		for _ in 0..20 {
			weight.add( &list );
		}
		assert!( weight.is_too_large() );
		// A long text full of such signs is light.
		let text = of_field( &format!( "\"{}\"" , "{[,".repeat( 300_000 ) ) );
		let mut weight = Weight::default();
		( 0..40 ).for_each( |_| weight.add( &text ) );
		assert!( !weight.is_too_large() && !weight.is_too_much( text.len() , 1 ) );
	}
}
