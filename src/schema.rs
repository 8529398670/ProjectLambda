//! What a lambda takes and gives, as JSON Schema 2020-12. The host knows the part of it that it
//! checks, and refuses a schema with anything else, so that none promises what nobody looks at.

use std::cmp::Ordering;
use std::fmt;
use std::sync::Arc;

use regex::{ Regex , RegexBuilder };

use crate::json::number::compare;
use crate::json::{ Json , Object };

/// How deep a schema, or a value with one that refers to itself, can go.
const DEEPEST: usize = 64;
/// How many schemas one check can go through. With `anyOf` in `anyOf` it could be any number.
const MOST_STEPS: usize = 1_000_000;
/// The largest one, in bytes of JSON.
const LARGEST: usize = 64_000;
/// How much memory one pattern can take, in bytes.
const LARGEST_PATTERN: usize = 1_000_000;

const TYPES: [ &str; 7 ] = [ "null" , "boolean" , "object" , "array" , "number" , "integer" , "string" ];

/// What says something to people and nothing to a check.
const TOLD: [ &str; 6 ] = [ "$schema" , "title" , "description" , "default" , "examples" , "$defs" ];

/// One that was read and is good.
#[ derive( Clone , Debug ) ]
pub struct Schema {
	text: Json ,
	patterns: Arc<Vec<( String , Regex )>> ,
}

impl PartialEq for Schema {
	fn eq( &self , other: &Self ) -> bool {
		self.text == other.text
	}
}

impl Eq for Schema {}

/// What is wrong with a value, and where. The place is written like `cards.3.title`.
#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub struct Wrong {
	pub place: String ,
	pub why: String ,
}

impl fmt::Display for Wrong {
	fn fmt( &self , out: &mut fmt::Formatter<'_> ) -> fmt::Result {
		if self.place.is_empty() {
			write!( out , "It {}." , self.why )
		} else {
			write!( out , "{} {}." , self.place , self.why )
		}
	}
}

impl Schema {
	/// Reads one.
	///
	/// # Errors
	///
	/// With what is wrong, as the end of a sentence about it.
	pub fn read( text: &Json ) -> Result<Self , String> {
		if text.to_string().len() > LARGEST {
			return Err( format!( "is larger than {} KB" , LARGEST / 1000 ) );
		}
		let mut patterns = Vec::new();
		look( text , text , &mut patterns , 0 )?;
		Ok( Self { text: text.clone() , patterns: Arc::new( patterns ) } )
	}

	#[ must_use ]
	pub fn to_json( &self ) -> &Json {
		&self.text
	}

	/// Checks a value.
	///
	/// # Errors
	///
	/// With the first thing that is wrong.
	pub fn check( &self , value: &Json ) -> Result<() , Wrong> {
		let mut check = Check { schema: self , place: Vec::new() , depth: 0 , steps: 0 };
		check.one( &self.text , value )
	}
}

fn wrong_in( key: &str , what: &str ) -> String {
	format!( "has {key}, which {what}" )
}

fn whole( value: &Json ) -> Option<u64> {
	let Json::Number( digits ) = value else { return None };
	digits.parse().ok()
}

/// Looks through a schema, and collects its patterns.
fn look(
	top: &Json ,
	schema: &Json ,
	patterns: &mut Vec<( String , Regex )> ,
	depth: usize ,
) -> Result<() , String> {
	if depth > DEEPEST {
		return Err( "goes too deep".to_owned() );
	}
	let fields = match schema {
		Json::Bool( _ ) => return Ok( () ) ,
		Json::Object( fields ) => fields ,
		_ => return Err( "must have keys and values under it".to_owned() ) ,
	};
	for ( key , value ) in fields {
		let mut below = |one: &Json| look( top , one , patterns , depth + 1 );
		match key.as_str() {
			"$defs" | "properties" => {
				let Json::Object( all ) = value else {
					return Err( wrong_in( key , "must have names and schemas under it" ) );
				};
				all.values().try_for_each( below )?;
			}
			"items" | "additionalProperties" => below( value )? ,
			"anyOf" => match value {
				Json::List( all ) if !all.is_empty() => all.iter().try_for_each( below )? ,
				_ => return Err( wrong_in( key , "must be a list of schemas" ) ) ,
			} ,
			"type" => {
				let is_known = |one: &Json| matches!( one , Json::Text( one ) if TYPES.contains( &one.as_str() ) );
				let good = match value {
					Json::List( all ) => !all.is_empty() && all.iter().all( is_known ) ,
					one => is_known( one ) ,
				};
				if !good {
					return Err( wrong_in(
						key ,
						&format!( "must be one of {}" , TYPES.join( ", " ) ) ,
					));
				}
			}
			"required" => {
				let is_name = |one: &Json| matches!( one , Json::Text( _ ) );
				if !matches!( value , Json::List( all ) if all.iter().all( is_name ) ) {
					return Err( wrong_in( key , "must be a list of names" ) );
				}
			}
			"enum" => {
				if !matches!( value , Json::List( all ) if !all.is_empty() ) {
					return Err( wrong_in( key , "must be a list of values" ) );
				}
			}
			"const" => {}
			"minimum" | "maximum" | "exclusiveMinimum" | "exclusiveMaximum" => {
				if !matches!( value , Json::Number( _ ) ) {
					return Err( wrong_in( key , "must be a number" ) );
				}
			}
			"minLength" | "maxLength" | "minItems" | "maxItems" | "minProperties"
			| "maxProperties" => {
				if whole( value ).is_none() {
					return Err( wrong_in( key , "must be a whole number" ) );
				}
			}
			"uniqueItems" => {
				if !matches!( value , Json::Bool( _ ) ) {
					return Err( wrong_in( key , "must be true or false" ) );
				}
			}
			"pattern" => {
				let Json::Text( text ) = value else {
					return Err( wrong_in( key , "must be a text" ) );
				};
				let made = RegexBuilder::new( text ).size_limit( LARGEST_PATTERN ).build();
				let made = made.map_err( |_| {
					wrong_in( key , &format!( "is not one that the host knows: {text}" ) )
				})?;
				if !patterns.iter().any( |( known , _ )| known == text ) {
					patterns.push( ( text.clone() , made ) );
				}
			}
			"$ref" => {
				let Json::Text( to ) = value else {
					return Err( wrong_in( key , "must be a text" ) );
				};
				if find( top , to ).is_none() {
					let help = format!(
						"must be a place in the same file such as #/$defs/card, not {to}"
					);
					return Err( wrong_in( key , &help ) );
				}
			}
			told if TOLD.contains( &told ) => {}
			_ => return Err( wrong_in( key , "this host does not check" ) ) ,
		}
	}
	Ok( () )
}

/// What a `$ref` leads to: the schema itself, or one of its `$defs`.
fn find<'a>( top: &'a Json , to: &str ) -> Option<&'a Json> {
	if to == "#" {
		return Some( top );
	}
	let name = to.strip_prefix( "#/$defs/" )?;
	let Json::Object( top ) = top else { return None };
	let Json::Object( all ) = top.get( "$defs" )? else { return None };
	all.get( name )
}

struct Check<'a> {
	schema: &'a Schema ,
	place: Vec<String> ,
	depth: usize ,
	steps: usize ,
}

impl Check<'_> {
	fn wrong( &self , why: impl Into<String> ) -> Wrong {
		Wrong { place: self.place.join( "." ) , why: why.into() }
	}

	fn at( &mut self , name: &str , schema: &Json , value: &Json ) -> Result<() , Wrong> {
		self.place.push( name.to_owned() );
		self.one( schema , value )?;
		self.place.pop();
		Ok( () )
	}

	fn one( &mut self , schema: &Json , value: &Json ) -> Result<() , Wrong> {
		self.depth += 1;
		self.steps += 1;
		if self.depth > DEEPEST || self.steps > MOST_STEPS {
			return Err( self.wrong( "has too much in it to be checked" ) );
		}
		match schema {
			Json::Bool( false ) => return Err( self.wrong( "cannot be there" ) ) ,
			Json::Object( fields ) => self.fields( fields , value )? ,
			_ => {}
		}
		self.depth -= 1;
		Ok( () )
	}

	fn fields( &mut self , schema: &Object , value: &Json ) -> Result<() , Wrong> {
		if let Some( Json::Text( to ) ) = schema.get( "$ref" )
			&& let Some( found ) = find( &self.schema.text , to )
		{
			self.one( found , value )?;
		}
		if let Some( wanted ) = schema.get( "type" ) {
			let names: Vec<_> = match wanted {
				Json::List( all ) => all.iter().collect() ,
				one => vec![ one ] ,
			};
			let is = |name: &&Json| matches!( name , Json::Text( name ) if is_of_type( value , name ) );
			if !names.iter().any( is ) {
				let names: Vec<_> = names.iter().map( |name| name.plain() ).collect();
				return Err( self.wrong( format!( "must be of the type {}" , names.join( " or " ) ) ) );
			}
		}
		if let Some( Json::List( all ) ) = schema.get( "enum" )
			&& !all.iter().any( |one| is_same( one , value ) )
		{
			let all: Vec<_> = all.iter().take( 20 ).map( Json::to_string ).collect();
			return Err( self.wrong( format!( "must be one of {}" , all.join( ", " ) ) ) );
		}
		if let Some( only ) = schema.get( "const" )
			&& !is_same( only , value )
		{
			return Err( self.wrong( format!( "must be {only}" ) ) );
		}
		match value {
			Json::Number( number ) => self.number( schema , number )? ,
			Json::Text( text ) => self.text( schema , text )? ,
			Json::List( list ) => self.list( schema , list )? ,
			Json::Object( object ) => self.object( schema , object )? ,
			_ => {}
		}
		if let Some( Json::List( all ) ) = schema.get( "anyOf" ) {
			let ( place , depth ) = ( self.place.len() , self.depth );
			let mut last = None;
			for one in all {
				match self.one( one , value ) {
					Ok( () ) => return Ok( () ) ,
					Err( wrong ) => last = Some( wrong ) ,
				}
				self.place.truncate( place );
				self.depth = depth;
			}
			// With only one, what is wrong with it says more.
			return Err( match last {
				Some( wrong ) if all.len() == 1 => wrong ,
				_ => self.wrong( "is none of what it can be" ) ,
			});
		}
		Ok( () )
	}

	fn number( &self , schema: &Object , number: &str ) -> Result<() , Wrong> {
		for ( key , good , words ) in [
			( "minimum" , &[ Ordering::Greater , Ordering::Equal ][ .. ] , "at least" ) ,
			( "maximum" , &[ Ordering::Less , Ordering::Equal ] , "at most" ) ,
			( "exclusiveMinimum" , &[ Ordering::Greater ] , "more than" ) ,
			( "exclusiveMaximum" , &[ Ordering::Less ] , "less than" ) ,
		] {
			if let Some( Json::Number( limit ) ) = schema.get( key )
				&& !good.contains( &compare( number , limit ) )
			{
				return Err( self.wrong( format!( "must be {words} {limit}" ) ) );
			}
		}
		Ok( () )
	}

	/// Checks how many there are of something.
	fn count( &self , schema: &Object , what: &str , count: usize , words: &str ) -> Result<() , Wrong> {
		let limit = |start: &str| schema.get( &format!( "{start}{what}" ) ).and_then( whole );
		let count = count as u64;
		if let Some( least ) = limit( "min" ).filter( |least| count < *least ) {
			return Err( self.wrong( format!( "must have at least {least} {words}" ) ) );
		}
		if let Some( most ) = limit( "max" ).filter( |most| count > *most ) {
			return Err( self.wrong( format!( "must have at most {most} {words}" ) ) );
		}
		Ok( () )
	}

	fn text( &self , schema: &Object , text: &str ) -> Result<() , Wrong> {
		self.count( schema , "Length" , text.chars().count() , "characters" )?;
		if let Some( Json::Text( pattern ) ) = schema.get( "pattern" ) {
			let known = self.schema.patterns.iter().find( |( known , _ )| known == pattern );
			if !known.is_some_and( |( _ , pattern )| pattern.is_match( text ) ) {
				return Err( self.wrong( format!( "must match {pattern}" ) ) );
			}
		}
		Ok( () )
	}

	fn list( &mut self , schema: &Object , list: &[ Json ] ) -> Result<() , Wrong> {
		self.count( schema , "Items" , list.len() , "items" )?;
		if schema.get( "uniqueItems" ) == Some( &Json::Bool( true ) ) {
			for ( at , one ) in list.iter().enumerate() {
				self.steps += at;
				if self.steps > MOST_STEPS {
					return Err( self.wrong( "has too much in it to be checked" ) );
				}
				if list[ ..at ].iter().any( |other| is_same( one , other ) ) {
					return Err( self.wrong( "must not have the same item twice" ) );
				}
			}
		}
		if let Some( each ) = schema.get( "items" ) {
			for ( at , one ) in list.iter().enumerate() {
				self.at( &at.to_string() , each , one )?;
			}
		}
		Ok( () )
	}

	fn object( &mut self , schema: &Object , object: &Object ) -> Result<() , Wrong> {
		self.count( schema , "Properties" , object.len() , "fields" )?;
		if let Some( Json::List( names ) ) = schema.get( "required" ) {
			for name in names {
				if let Json::Text( name ) = name
					&& !object.contains_key( name )
				{
					self.place.push( name.clone() );
					return Err( self.wrong( "is missing" ) );
				}
			}
		}
		let known = match schema.get( "properties" ) {
			Some( Json::Object( known ) ) => Some( known ) ,
			_ => None ,
		};
		let others = schema.get( "additionalProperties" );
		for ( name , value ) in object {
			if let Some( one ) = known.and_then( |known| known.get( name ) ).or( others ) {
				self.at( name , one , value )?;
			}
		}
		Ok( () )
	}
}

fn is_of_type( value: &Json , name: &str ) -> bool {
	match value {
		Json::Null => name == "null" ,
		Json::Bool( _ ) => name == "boolean" ,
		Json::Text( _ ) => name == "string" ,
		Json::List( _ ) => name == "array" ,
		Json::Object( _ ) => name == "object" ,
		Json::Number( digits ) => name == "number" || name == "integer" && is_whole( digits ) ,
	}
}

/// Whether nothing but zeros comes after the point, also where it is moved by an exponent.
fn is_whole( digits: &str ) -> bool {
	let ( number , exponent ) = digits.split_once( [ 'e' , 'E' ] ).unwrap_or( ( digits , "0" ) );
	let ( before , after ) = number.split_once( '.' ).unwrap_or( ( number , "" ) );
	let after = after.trim_end_matches( '0' );
	let is_zero = |text: &str| text.bytes().all( |byte| matches!( byte , b'0' | b'-' ) );
	if after.is_empty() && is_zero( before ) {
		return true;
	}
	let Ok( exponent ) = exponent.parse::<i64>() else { return !exponent.starts_with( '-' ) };
	if exponent >= 0 {
		return after.len() as i64 <= exponent;
	}
	let zeros = before.len() - before.trim_end_matches( '0' ).len();
	after.is_empty() && zeros as i64 >= -exponent
}

/// Whether two values are the same, where 1 and 1.0 are too.
fn is_same( one: &Json , other: &Json ) -> bool {
	match ( one , other ) {
		( Json::Number( one ) , Json::Number( other ) ) => compare( one , other ) == Ordering::Equal ,
		( Json::List( one ) , Json::List( other ) ) => {
			one.len() == other.len()
				&& one.iter().zip( other ).all( |( one , other )| is_same( one , other ) )
		}
		( Json::Object( one ) , Json::Object( other ) ) => {
			one.len() == other.len()
				&& one.iter().all( |( name , value )| {
					other.get( name ).is_some_and( |other| is_same( value , other ) )
				})
		}
		_ => one == other ,
	}
}

#[ cfg( test ) ]
mod tests {
	use std::time::{ Duration , Instant };

	use super::*;

	fn json( text: &str ) -> Json {
		Json::parse( text.as_bytes() ).unwrap()
	}

	fn schema( text: &str ) -> Schema {
		Schema::read( &json( text ) ).unwrap()
	}

	#[ test ]
	fn values() {
		for ( text , good , bad ) in [
			( r#"{"type":"string"}"# , &[ r#""a""# ][ .. ] , &[ "1" , "null" , "[]" ][ .. ] ) ,
			( r#"{"type":["string","null"]}"# , &[ r#""""# , "null" ] , &[ "false" ] ) ,
			(
				r#"{"type":"integer"}"# ,
				&[ "1" , "1.0" , "-3" , "1.5e1" , "10e-1" , "0.0" , "0e-9" ] ,
				&[ "1.5" , "15e-1" , r#""1""# ] ,
			) ,
			(
				r#"{"minimum":1,"exclusiveMaximum":3.5}"# ,
				&[ "1" , "3.4" , r#""a""# ] ,
				&[ "0.9" , "3.5" , "3.50" ] ,
			) ,
			(
				r#"{"minLength":2,"maxLength":3}"# ,
				&[ r#""éé""# , r#""👩👩👩""# ] ,
				&[ r#""é""# , r#""abcd""# ] ,
			) ,
			( r#"{"enum":["todo",1]}"# , &[ r#""todo""# , "1.0" ] , &[ r#""done""# , "2" ] ) ,
			( r#"{"const":{"a":[1]}}"# , &[ r#"{"a":[1.0]}"# ] , &[ r#"{"a":[1,2]}"# , "{}" ] ) ,
			( r#"{"pattern":"^a+$"}"# , &[ r#""aa""# , "1" ] , &[ r#""ab""# ] ) ,
			(
				r#"{"items":{"type":"number"},"maxItems":2}"# ,
				&[ "[]" , "[1,2]" ] ,
				&[ r#"[1,"a"]"# , "[1,2,3]" ] ,
			) ,
			( r#"{"uniqueItems":true}"# , &[ "[1,2]" ] , &[ "[1,1.0]" ] ) ,
			(
				r#"{"properties":{"a":{"type":"string"}},"required":["a"],"additionalProperties":false}"# ,
				&[ r#"{"a":""}"# ] ,
				&[ "{}" , r#"{"a":1}"# , r#"{"a":"","b":1}"# ] ,
			) ,
			(
				r#"{"anyOf":[{"type":"string"},{"minimum":3,"type":"number"}]}"# ,
				&[ r#""a""# , "3" ] ,
				&[ "2" , "[]" ] ,
			) ,
			(
				r##"{"$ref":"#/$defs/tree","$defs":{"tree":{"type":"object","properties":{"in":{"$ref":"#/$defs/tree"}},"additionalProperties":false}}}"## ,
				&[ r#"{"in":{"in":{}}}"# ] ,
				&[ r#"{"in":{"in":1}}"# ] ,
			) ,
			( "true" , &[ "1" ] , &[] ) ,
			( "false" , &[] , &[ "1" ] ) ,
		] {
			let schema = schema( text );
			for one in good {
				assert_eq!( schema.check( &json( one ) ) , Ok( () ) , "{text} {one}" );
			}
			for one in bad {
				assert!( schema.check( &json( one ) ).is_err() , "{text} {one}" );
			}
		}
	}

	#[ test ]
	fn the_place_is_named() {
		let schema = schema(
			r#"{"properties":{"cards":{"items":{"properties":{"title":{"type":"string"}},"required":["title"]}}}}"# ,
		);
		let wrong = |text: &str| schema.check( &json( text ) ).unwrap_err().to_string();
		assert_eq!(
			wrong( r#"{"cards":[{"title":"a"},{"title":1}]}"# ) ,
			"cards.1.title must be of the type \"string\"."
		);
		assert_eq!( wrong( r#"{"cards":[{}]}"# ) , "cards.0.title is missing." );
	}

	#[ test ]
	fn what_the_host_does_not_check_is_refused() {
		for text in [
			"1" ,
			r#"{"type":"text"}"# ,
			r#"{"type":[]}"# ,
			r#"{"format":"email"}"# ,
			r#"{"properties":{"a":{"oneOf":[]}}}"# ,
			r#"{"anyOf":[]}"# ,
			r#"{"required":[1]}"# ,
			r#"{"minLength":-1}"# ,
			r#"{"minimum":"1"}"# ,
			r#"{"pattern":"(a"}"# ,
			r#"{"pattern":"(?=a)"}"# ,
			r#"{"pattern":"(((a{1000}){1000}){1000})"}"# ,
			r##"{"$ref":"#/$defs/none"}"## ,
			r#"{"$ref":"https://example.com/a.json"}"# ,
		] {
			assert!( Schema::read( &json( text ) ).is_err() , "{text}" );
		}
	}

	#[ test ]
	fn none_takes_long() {
		let is_quick = |schema: &Schema , value: &Json| {
			let began = Instant::now();
			assert!( schema.check( value ).is_err() );
			assert!( began.elapsed() < Duration::from_secs( 5 ) , "{:?}" , began.elapsed() );
		};
		is_quick( &schema( r#"{"pattern":"^(a+)+$"}"# ) , &Json::from( "a".repeat( 100_000 ) + "b" ) );
		// Each round has twice as many as the one before, and none of them is right.
		let twice = r##"{"$ref":"#","anyOf":[{"$ref":"#"},{"$ref":"#"}]}"##;
		is_quick( &schema( twice ) , &json( "1" ) );
		let more = r##"{"$defs":{"a":{"anyOf":[{"items":{"$ref":"#/$defs/a"},"type":"array"},{"items":{"$ref":"#/$defs/a"},"type":"array","minItems":1}]}},"$ref":"#/$defs/a"}"##;
		is_quick( &schema( more ) , &json( &format!( "{}1{}" , "[".repeat( 25 ) , "]".repeat( 25 ) ) ) );
		let list = ( 0..100_000 ).map( |one: u64| Json::from( one ) ).collect();
		is_quick( &schema( r#"{"uniqueItems":true}"# ) , &Json::List( list ) );
	}
}
