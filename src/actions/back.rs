//! Takes back what notes say. `shell/js/back.js` has the same rules, and `tests/alike/undo.json`
//! checks both.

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
	let mut back = Back { data: data.clone() , done: Vec::new() , clashes: Vec::new() };
	let mut is_there = was_there;
	for change in changes {
		match change {
			Change::Made | Change::Restored => is_there = false ,
			Change::Deleted => is_there = true ,
			_ if !is_there => back.clashes.push( Clash { path: None , value: None } ) ,
			Change::Fields( fields ) => {
				let mut done = Vec::new();
				for field in fields.iter().rev() {
					done.extend( back.field( field ) );
				}
				if !done.is_empty() {
					back.done.push( Change::Fields( done ) );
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
	let ( data , mut changes , mut clashes ) = ( back.data , back.done , back.clashes );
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
		clashes.truncate( 1 );
	} else if !was_there {
		changes.insert( 0 , Change::Restored );
	}
	Outcome { is_there , data , changes , clashes }
}

struct Back {
	data: Object ,
	done: Vec<Change> ,
	clashes: Vec<Clash> ,
}

impl Back {
	fn clash( &mut self , path: &Path ) {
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
		self.done.push( Change::Number { path: path.clone() , by , before: now , after: new , made } );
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
			let plain: Vec<_> = list.iter().map( Json::plain ).collect();
			for ( _ , item ) in items.iter().rev() {
				let item = item.plain();
				let found = ( 0..plain.len() ).rev().find( |at| !taken[ *at ] && plain[ *at ] == item );
				if let Some( at ) = found {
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
		self.done.push( Change::Items {
			is_added: false ,
			path ,
			items ,
			length ,
			made: 0 ,
			is_new: false ,
		} );
	}

	/// Puts back items that were taken out: where they were, or at the end if the list is another
	/// one since.
	fn put_in( &mut self , path: &Path , items: &[ ( usize , Json ) ] , length: usize ) {
		let ( mut list , is_new ) = match self.data_at( path ) {
			Some( Some( Json::List( list ) ) ) => ( list , false ) ,
			Some( None ) => ( Vec::new() , true ) ,
			_ => return self.clash( path ) ,
		};
		if items.is_empty() && !is_new {
			return;
		}
		let is_same_length = list.len() == length;
		let mut put = Vec::new();
		for ( at , item ) in items {
			let at = if is_same_length { ( *at ).min( list.len() ) } else { list.len() };
			list.insert( at , item.clone() );
			put.push( ( at , item.clone() ) );
		}
		let length = list.len();
		let made = self.write( path , Some( &Json::List( list ) ) , 0 );
		let ( path , items ) = ( path.clone() , put );
		self.done.push( Change::Items { is_added: true , path , items , length , made , is_new } );
	}
}
