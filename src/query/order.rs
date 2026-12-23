//! The order of values, which filters, sorting and groups share.

use std::cmp::Ordering;

use super::text::{ fold , folded_most };
use crate::json::{ Json , compare_numbers };

/// A value with what is needed to compare it.
#[ derive( Clone , Debug ) ]
pub( super ) struct Ranked {
	pub value: Json ,
	/// The folded form of a text.
	folded: String ,
}

impl Ranked {
	/// Takes a value. All lists and objects are equal in the order, so of those only
	/// that it is one is kept.
	pub fn new( value: &Json ) -> Self {
		match value {
			Json::Text( text ) => Self { value: value.clone() , folded: fold( text ) } ,
			Json::List( _ ) | Json::Object( _ ) => {
				Self { value: Json::List( Vec::new() ) , folded: String::new() }
			}
			_ => Self { value: value.clone() , folded: String::new() } ,
		}
	}

	/// Takes a value to show later, so nothing of it is left out.
	pub fn whole( value: &Json ) -> Self {
		Self { value: value.clone() , ..Self::new( value ) }
	}

	/// About how much memory it takes, in bytes.
	pub fn size( &self ) -> usize {
		let value = match &self.value {
			Json::Text( text ) | Json::Number( text ) => text.len() ,
			_ => 0 ,
		};
		value + self.folded.len() + 100
	}

	/// The most memory that `new` can need for a value, in bytes.
	pub fn new_takes( value: &Json ) -> usize {
		match value {
			Json::Text( text ) => text.len() + folded_most( text ) ,
			Json::Number( digits ) => digits.len() ,
			_ => 0 ,
		}
	}

	/// How much memory it takes if it was made by `whole`.
	pub fn whole_size( &self ) -> usize {
		self.value.takes() + self.value.texts() + self.folded.len()
	}

	/// Null, false, true, numbers, texts, then lists and objects.
	pub fn rank( &self ) -> u8 {
		match self.value {
			Json::Null => 0 ,
			Json::Bool( false ) => 1 ,
			Json::Bool( true ) => 2 ,
			Json::Number( _ ) => 3 ,
			Json::Text( _ ) => 4 ,
			Json::List( _ ) | Json::Object( _ ) => 5 ,
		}
	}

	/// Compares texts by their folded form and then as they are, both by code point.
	pub fn compare( &self , other: &Self ) -> Ordering {
		match ( &self.value , &other.value ) {
			( Json::Number( one ) , Json::Number( other ) ) => compare_numbers( one , other ) ,
			( Json::Text( one ) , Json::Text( two ) ) => {
				self.folded.cmp( &other.folded ).then_with( || one.cmp( two ) )
			}
			_ => self.rank().cmp( &other.rank() ) ,
		}
	}
}
