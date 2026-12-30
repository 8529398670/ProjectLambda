//! Takes back what notes say. `shell/js/back.js` has the same rules, and `tests/alike/undo.json`
//! checks both.

use std::collections::{ BTreeSet , HashMap };

use super::note::{ Change , Field , is_same };
use crate::docs::paths::Path;
use crate::json::{ Json , Object , add , negate };

/// Something that cannot go back, because someone changed it since.
#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub struct Clash {
	/// Without one it is the whole doc, which is not there any more.
	pub path: Option<Path> ,
	/// What is there now.
	pub value: Option<Json> ,
}

/// A doc after that.
#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub struct Outcome {
	pub is_there: bool ,
	pub data: Object ,
	/// For the note of this change, so that it can be taken back too.
	pub changes: Vec<Change> ,
	/// What was left as it is.
	pub clashes: Vec<Clash> ,
}

/// Takes back all changes of one doc. The first is the last one that was made. If the doc is
/// deleted, `data` is what would come back.
#[ must_use ]
pub fn take_back<'a>(
	changes: impl IntoIterator<Item = &'a Change> ,
	was_there: bool ,
	data: &Object ,
) -> Outcome {
	let mut taking = Taking::new( was_there , data );
	for change in changes {
		taking.take( change );
	}
	taking.end()
}

/// Takes back one change after the other, so that not all of them have to be in memory.
pub struct Taking {
	back: Back ,
	was_there: bool ,
	is_there: bool ,
}

impl Taking {
	#[ must_use ]
	pub fn new( was_there: bool , data: &Object ) -> Self {
		let back = Back {
			data: data.clone() ,
			done: Some( Vec::new() ) ,
			clashes: Vec::new() ,
			clashed: BTreeSet::new() ,
		};
		Self { back , was_there , is_there: was_there }
	}

	/// For whoever does not need to know how this can be taken back itself. That takes as much memory
	/// as all of the changes.
	#[ must_use ]
	pub fn without_changes( mut self ) -> Self {
		self.back.done = None;
		self
	}

	pub fn take( &mut self , change: &Change ) {
		let back = &mut self.back;
		match change {
			Change::Made | Change::Restored => self.is_there = false ,
			Change::Deleted => self.is_there = true ,
			_ if !self.is_there => {
				if back.clashes.iter().all( |clash| clash.path.is_some() ) {
					back.clashes.push( Clash { path: None , value: None } );
				}
			}
			Change::Fields( fields ) => {
				let mut done = Vec::new();
				for field in fields.iter().rev() {
					let field = back.field( field );
					if back.done.is_some() {
						done.extend( field );
					}
				}
				if !done.is_empty() {
					back.note( Change::Fields( done ) );
				}
			}
			Change::Number { path , by , before , after , made } => {
				back.number( path , by , before.as_ref() , after.as_ref() , *made );
			}
			Change::Items { is_added: true , path , items , length , made , is_new } => {
				back.take_out( path , items , *length , is_new.then_some( *made ) );
			}
			Change::Items { path , items , length , .. } => back.put_in( path , items , *length ) ,
		}
	}

	#[ must_use ]
	pub fn end( self ) -> Outcome {
		let Self { back , was_there , is_there } = self;
		let ( data , mut clashes ) = ( back.data , back.clashes );
		let mut changes = back.done.unwrap_or_default();
		if was_there && !is_there {
			// It can come back as it was.
			return Outcome {
				is_there ,
				data: Object::new() ,
				changes: vec![ Change::Deleted ] ,
				clashes: Vec::new() ,
			};
		}
		// In a doc that is there each clash is about a field, and otherwise about all of it.
		clashes.retain( |clash| clash.path.is_some() == is_there );
		if !is_there {
			changes.clear();
		} else if !was_there {
			changes.insert( 0 , Change::Restored );
		}
		Outcome { is_there , data , changes , clashes }
	}
}

struct Back {
	data: Object ,
	/// How this can be taken back itself, if somebody needs that.
	done: Option<Vec<Change>> ,
	clashes: Vec<Clash> ,
	/// The fields of those. Each has what is there now, so once is enough.
	clashed: BTreeSet<Path> ,
}

impl Back {
	fn note( &mut self , change: Change ) {
		if let Some( done ) = &mut self.done {
			done.push( change );
		}
	}

	fn clash( &mut self , path: &Path ) {
		if !self.clashed.insert( path.clone() ) {
			return;
		}
		let value = self.data_at( path ).unwrap_or_default();
		self.clashes.push( Clash { path: Some( path.clone() ) , value } );
	}

	/// What a field has now. Without the outer one, something on the way is no object.
	fn data_at( &self , path: &Path ) -> Option<Option<Json>> {
		path.get( &self.data ).ok().map( Option::<&Json>::cloned )
	}

	/// Writes a field or takes it out, and gives how many objects were made on the way.
	fn write( &mut self , path: &Path , value: Option<&Json> , made: usize ) -> usize {
		if let Some( value ) = value {
			let missing = path.missing( &self.data );
			path.set( &mut self.data , value.clone() ).expect( "it was looked at" );
			return missing;
		}
		path.remove( &mut self.data ).expect( "it was looked at" );
		path.prune( &mut self.data , made );
		0
	}

	fn field( &mut self , Field { path , before , after , made }: &Field ) -> Option<Field> {
		let now = self.data_at( path );
		let is = |other: &Option<Json>| {
			now.as_ref().is_some_and( |now| is_same( now.as_ref() , other.as_ref() ) )
		};
		// Someone may have done it already.
		if is( before ) {
			return None;
		}
		if !is( after ) {
			self.clash( path );
			return None;
		}
		let made = self.write( path , before.as_ref() , *made );
		Some( Field { path: path.clone() , before: now.flatten() , after: before.clone() , made } )
	}

	fn number(
		&mut self ,
		path: &Path ,
		by: &str ,
		before: Option<&Json> ,
		after: Option<&Json> ,
		made: usize ,
	) {
		let by = negate( by );
		let Some( now ) = self.data_at( path ) else { return self.clash( path ) };
		let new = if is_same( now.as_ref() , after ) {
			// Exactly, as adding rounds.
			before.cloned()
		} else {
			match &now {
				// Whoever took the field out took the number along.
				None => return ,
				Some( Json::Number( digits ) ) => match add( digits , &by ) {
					Some( sum ) => Some( Json::Number( sum ) ) ,
					None => return self.clash( path ) ,
				} ,
				Some( _ ) => return self.clash( path ) ,
			}
		};
		let made = self.write( path , new.as_ref() , made );
		self.note( Change::Number { path: path.clone() , by , before: now , after: new , made } );
	}

	/// Takes out items that were added, and no others equal to them. With `made`, the list was
	/// made for them.
	fn take_out(
		&mut self ,
		path: &Path ,
		items: &[ ( usize , Json ) ] ,
		length: usize ,
		made: Option<usize> ,
	) {
		let list = match self.data_at( path ) {
			Some( Some( Json::List( list ) ) ) => list ,
			Some( None ) => return ,
			_ => return self.clash( path ) ,
		};
		let is_at = |( at , item ): &( usize , Json )| is_same( list.get( *at ) , Some( item ) );
		let mut taken = vec![ false; list.len() ];
		if list.len() == length && items.iter().all( is_at ) {
			for ( at , _ ) in items {
				taken[ *at ] = true;
			}
		} else {
			// Where each is, the last one at the end.
			let mut places: HashMap<_ , Vec<usize>> = HashMap::new();
			for ( at , item ) in list.iter().enumerate() {
				places.entry( item.plain() ).or_default().push( at );
			}
			for ( _ , item ) in items {
				if let Some( at ) = places.get_mut( &item.plain() ).and_then( Vec::pop ) {
					taken[ at ] = true;
				}
			}
		}
		let ( mut gone , mut left ) = ( Vec::new() , Vec::new() );
		for ( at , item ) in list.into_iter().enumerate() {
			if taken[ at ] { gone.push( ( at , item ) ) } else { left.push( item ) }
		}
		let length = left.len();
		match made {
			Some( made ) if left.is_empty() => drop( self.write( path , None , made ) ) ,
			_ if gone.is_empty() => return ,
			_ => drop( self.write( path , Some( &Json::List( left ) ) , 0 ) ) ,
		}
		let ( path , items ) = ( path.clone() , gone );
		self.note( Change::Items { is_added: false , path , items , length , made: 0 , is_new: false } );
	}

	/// Puts back items that were taken out: where they were, or at the end if the list is another
	/// one since.
	fn put_in( &mut self , path: &Path , items: &[ ( usize , Json ) ] , length: usize ) {
		let ( list , is_new ) = match self.data_at( path ) {
			Some( Some( Json::List( list ) ) ) => ( list , false ) ,
			Some( None ) => ( Vec::new() , true ) ,
			_ => return self.clash( path ) ,
		};
		if items.is_empty() && !is_new {
			return;
		}
		let ( length_before , is_same_length ) = ( list.len() , list.len() == length );
		// They are in the order of the list, so each has its place once all before it are there.
		let ( mut put , mut all ) = ( Vec::new() , Vec::with_capacity( list.len() + items.len() ) );
		let mut old = list.into_iter();
		for ( at , item ) in items {
			let before = if is_same_length { at.saturating_sub( all.len() ) } else { usize::MAX };
			all.extend( old.by_ref().take( before ) );
			put.push( ( all.len() , item.clone() ) );
			all.push( item.clone() );
		}
		all.extend( old );
		let ( list , length ) = ( all , put.len() + length_before );
		let made = self.write( path , Some( &Json::List( list ) ) , 0 );
		let ( path , items ) = ( path.clone() , put );
		self.note( Change::Items { is_added: true , path , items , length , made , is_new } );
	}
}
