//! Which docs a query wants.

use std::cmp::Ordering;
use std::collections::{ BTreeSet , HashSet };
use std::time::Instant;

use super::order::Ranked;
use super::text::{ fold , words };
use super::{ Row , in_time , need , path , wrong };
use crate::docs::paths::Path;
use crate::json::{ Json , Object };
use crate::wire::Failure;

const MOST_CONDITIONS: usize = 100;
const DEEPEST: usize = 10;

#[ derive( Clone , Debug ) ]
pub( super ) enum Condition {
	All( Vec<Self> ) ,
	Any( Vec<Self> ) ,
	One { field: Path , if_missing: Option<Json> , test: Test } ,
}

#[ derive( Clone , Debug ) ]
pub( super ) enum Test {
	/// Both hold the value as `Json::plain` writes it.
	Is( String ) ,
	IsNot( String ) ,
	In( HashSet<String> ) ,
	/// Takes what compares to the value in one of these ways.
	Than( Ranked , &'static [ Ordering ] ) ,
	/// The value for a list, and the folded one for a text.
	Contains( String , Option<String> ) ,
	StartsWith( String ) ,
	IsMissing ,
}

impl Condition {
	pub fn read( value: &Json ) -> Result<Self , Failure> {
		Self::read_at( value , 0 , &mut 0 )
	}

	fn read_at( value: &Json , depth: usize , count: &mut usize ) -> Result<Self , Failure> {
		let wrong = |message: &str| wrong( "where" , message );
		let Json::Object( object ) = value else {
			return Err( wrong( "A condition must be an object." ) );
		};
		let mut inside = |list: &Json| {
			let Json::List( list ) = list else { return Err( wrong( "and and or must be lists." ) ) };
			if depth == DEEPEST {
				return Err( wrong( "Conditions can be nested 10 deep at most." ) );
			}
			list.iter().map( |one| Self::read_at( one , depth + 1 , count ) ).collect()
		};
		match ( object.get( "and" ) , object.get( "or" ) , object.get( "field" ) ) {
			( Some( list ) , None , None ) => inside( list ).map( Self::All ) ,
			( None , Some( list ) , None ) => inside( list ).map( Self::Any ) ,
			( None , None , Some( _ ) ) => {
				*count += 1;
				if *count > MOST_CONDITIONS {
					return Err( wrong( "There can be 100 conditions at most." ) );
				}
				let field = path( object , "where" )?.0;
				let if_missing = object.get( "if_missing" ).cloned();
				Ok( Self::One { field , if_missing , test: Test::read( object )? } )
			}
			_ => Err( wrong( "A condition needs one of field, and and or." ) ) ,
		}
	}

	pub fn fields<'a>( &'a self , found: &mut Vec<&'a Path> ) {
		match self {
			Self::All( list ) | Self::Any( list ) => list.iter().for_each( |one| one.fields( found ) ) ,
			Self::One { field , .. } => found.push( field ) ,
		}
	}

	/// Whether a doc is wanted. It has to be known before `ends`, because each condition can
	/// take long with a long text.
	pub fn takes( &self , row: &impl Row , ends: Instant ) -> Result<bool , Failure> {
		let ( list , settles ) = match self {
			Self::All( list ) => ( list , false ) ,
			Self::Any( list ) => ( list , true ) ,
			Self::One { field , if_missing , test } => {
				in_time( ends )?;
				return Ok( test.takes( row.value( field ).or( if_missing.as_ref() ) ) );
			}
		};
		for one in list {
			if one.takes( row , ends )? == settles {
				return Ok( settles );
			}
		}
		Ok( !settles )
	}
}

impl Test {
	fn read( condition: &Object ) -> Result<Self , Failure> {
		let wrong = |message: &str| wrong( "where" , message );
		let Json::Text( op ) = need( condition , "op" , "where" )? else {
			return Err( wrong( "op must be a text." ) );
		};
		if op == "is_missing" {
			// Whoever sends false would get the opposite of what they want.
			if condition.contains_key( "value" ) {
				return Err( wrong( "is_missing takes no value." ) );
			}
			return Ok( Self::IsMissing );
		}
		let value = need( condition , "value" , "where" )?;
		let than = |orders| match value {
			Json::Number( _ ) | Json::Text( _ ) => Ok( Self::Than( Ranked::new( value ) , orders ) ) ,
			_ => Err( wrong( "Only a number or a text can be over or under another." ) ) ,
		};
		match ( op.as_str() , value ) {
			( "is" , _ ) => Ok( Self::Is( value.plain() ) ) ,
			( "is_not" , _ ) => Ok( Self::IsNot( value.plain() ) ) ,
			( "over" , _ ) => than( &[ Ordering::Greater ] ) ,
			( "under" , _ ) => than( &[ Ordering::Less ] ) ,
			( "at_least" , _ ) => than( &[ Ordering::Greater , Ordering::Equal ] ) ,
			( "at_most" , _ ) => than( &[ Ordering::Less , Ordering::Equal ] ) ,
			( "contains" , Json::Text( text ) ) => {
				Ok( Self::Contains( value.plain() , Some( fold( text ) ) ) )
			}
			( "contains" , _ ) => Ok( Self::Contains( value.plain() , None ) ) ,
			( "starts_with" , Json::Text( text ) ) => Ok( Self::StartsWith( fold( text ) ) ) ,
			( "starts_with" , _ ) => Err( wrong( "starts_with needs a text." ) ) ,
			( "in" , Json::List( list ) ) => Ok( Self::In( list.iter().map( Json::plain ).collect() ) ) ,
			( "in" , _ ) => Err( wrong( "in needs a list." ) ) ,
			_ => Err( wrong( "There is no such op." ) ) ,
		}
	}

	/// A field that is missing matches nothing else than `IsMissing`.
	fn takes( &self , value: Option<&Json> ) -> bool {
		let Some( value ) = value else { return matches!( self , Self::IsMissing ) };
		match ( self , value ) {
			( Self::IsMissing , _ ) => false ,
			( Self::Is( want ) , _ ) => value.plain() == *want ,
			( Self::IsNot( want ) , _ ) => value.plain() != *want ,
			( Self::In( list ) , _ ) => list.contains( &value.plain() ) ,
			( Self::Than( other , orders ) , _ ) => {
				let value = Ranked::new( value );
				value.rank() == other.rank() && orders.contains( &value.compare( other ) )
			}
			( Self::Contains( _ , Some( part ) ) , Json::Text( text ) ) => fold( text ).contains( part ) ,
			( Self::Contains( want , _ ) , Json::List( list ) ) => {
				list.iter().any( |item| item.plain() == *want )
			}
			( Self::StartsWith( start ) , Json::Text( text ) ) => fold( text ).starts_with( start ) ,
			_ => false ,
		}
	}
}

/// Finds words in fields.
#[ derive( Clone , Debug ) ]
pub( super ) struct Search {
	words: Vec<String> ,
	pub fields: Vec<Path> ,
}

impl Search {
	/// Without `fields`, it takes those that the collection keeps for searching.
	pub fn read( search: &Object , usual: &[ Path ] ) -> Result<Self , Failure> {
		let wrong = |message: &str| wrong( "search" , message );
		let Json::Text( text ) = need( search , "text" , "search" )? else {
			return Err( wrong( "text must be a text." ) );
		};
		let mut fields = match search.get( "fields" ) {
			None | Some( Json::Null ) => usual.to_vec() ,
			Some( Json::List( list ) ) if list.len() <= MOST_CONDITIONS => {
				let read = |one: &Json| match one {
					Json::Text( path ) => Path::parse( path ).map_err( |message| wrong( &message ) ) ,
					_ => Err( wrong( "fields must be a list of texts." ) ) ,
				};
				list.iter().map( read ).collect::<Result<Vec<_> , _>>()?
			}
			Some( _ ) => return Err( wrong( "fields must be a list of 100 at most." ) ) ,
		};
		if fields.is_empty() {
			return Err( wrong(
				"The collection has no indexes.text, so say which fields to search." ,
			) );
		}
		// One that is there twice would only cost more.
		let mut seen = BTreeSet::new();
		fields.retain( |field| seen.insert( field.clone() ) );
		let words = words( text );
		if words.len() > MOST_CONDITIONS {
			return Err( wrong( "A search can have 100 words at most." ) );
		}
		Ok( Self { words , fields } )
	}

	/// Every word has to be the start of one in any of the fields.
	pub fn takes( &self , row: &impl Row ) -> bool {
		if self.words.is_empty() {
			return true;
		}
		let there: Vec<_> = self.fields.iter().map( |field| row.words( field ) ).collect();
		// The words of a field are sorted, so the first that is not before it settles it.
		let has = |words: &[ String ] , want: &String| {
			let at = words.partition_point( |word| word < want );
			words.get( at ).is_some_and( |word| word.starts_with( want.as_str() ) )
		};
		self.words.iter().all( |want| there.iter().any( |words| has( words , want ) ) )
	}
}
