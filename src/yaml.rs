//! YAML as a tree with line numbers, so that every mistake in a file can be
//! pointed at. Values stay as they were written: `1.10` is not a number here.

use std::collections::HashSet;

use saphyr_parser::{ Event , Parser , ScalarStyle };

use crate::json::Json;

/// How deep a file can be nested.
const DEEPEST: usize = 64;

/// The largest file, in bytes.
pub const MOST: u64 = 1_000_000;

/// How much of a key a message shows.
const SHOWN: usize = 100;

/// Something wrong in a file. `line` is 0 when there is no line to point at, such
/// as for a key that is missing.
#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub struct Problem {
	pub line: usize ,
	pub message: String ,
}

impl std::fmt::Display for Problem {
	fn fmt( &self , out: &mut std::fmt::Formatter<'_> ) -> std::fmt::Result {
		if self.line > 0 {
			write!( out , "line {}: " , self.line )?;
		}
		out.write_str( &self.message )
	}
}

impl std::error::Error for Problem {}

#[ derive( Clone , Debug ) ]
pub struct Node {
	pub line: usize ,
	pub value: Value ,
	/// Whether it is a text without quotes, which can also mean a number.
	pub is_plain: bool ,
}

#[ derive( Clone , Debug ) ]
pub enum Value {
	/// Nothing, or a null.
	Empty ,
	Text( String ) ,
	List( Vec<Node> ) ,
	/// The keys in the order of the file, each only once.
	Map( Vec<Entry> ) ,
}

#[ derive( Clone , Debug ) ]
pub struct Entry {
	pub key: String ,
	pub line: usize ,
	pub node: Node ,
}

impl Node {
	/// What it is in JSON.
	#[ must_use ]
	pub fn to_json( &self ) -> Json {
		match &self.value {
			Value::Empty => Json::Null ,
			Value::Text( text ) => match Json::parse( text.as_bytes() ) {
				Ok( value @ ( Json::Number( _ ) | Json::Bool( _ ) ) ) if self.is_plain => value ,
				_ => text.as_str().into() ,
			} ,
			Value::List( list ) => Json::List( list.iter().map( Self::to_json ).collect() ) ,
			Value::Map( entries ) => Json::Object(
				entries.iter().map( |entry| ( entry.key.clone() , entry.node.to_json() ) ).collect() ,
			) ,
		}
	}

	/// Moves it and everything in it down by some lines.
	fn move_down( &mut self , lines: usize ) {
		self.line += lines;
		match &mut self.value {
			Value::Empty | Value::Text( _ ) => {}
			Value::List( list ) => list.iter_mut().for_each( |one| one.move_down( lines ) ) ,
			Value::Map( entries ) => {
				for entry in entries {
					entry.line += lines;
					entry.node.move_down( lines );
				}
			}
		}
	}
}

/// Added to the lines of a file with defaults, so that they are told from those of the file
/// that has the rest.
const DEFAULTS: usize = 1 << 32;

impl Problem {
	/// After `with_defaults`: whether it is in the file with the defaults, and where it is in
	/// its own file.
	#[ must_use ]
	pub fn settle( self ) -> ( bool , Self ) {
		let is_default = self.line >= DEFAULTS;
		let line = if is_default { self.line - DEFAULTS } else { self.line };
		( is_default , Self { line , message: self.message } )
	}
}

/// Adds what only `defaults` has, as far as `counts` takes the key.
#[ must_use ]
pub fn with_defaults( mut own: Node , mut defaults: Node , counts: impl Fn( &str ) -> bool ) -> Node {
	defaults.move_down( DEFAULTS );
	if matches!( own.value , Value::Empty ) {
		own.value = Value::Map( Vec::new() );
	}
	if let ( Value::Map( own ) , Value::Map( defaults ) ) = ( &mut own.value , defaults.value ) {
		for entry in defaults {
			if counts( &entry.key ) && own.iter().all( |other| other.key != entry.key ) {
				own.push( entry );
			}
		}
	}
	own
}

/// Reads a file with one document. An empty file is `Value::Empty`.
///
/// # Errors
///
/// With the first thing that is not YAML, or not a kind of it that is used here.
pub fn parse( text: &str ) -> Result<Node , Problem> {
	if text.len() as u64 > MOST {
		return Err( problem( 0 , format!( "it is larger than {} MB" , MOST / 1_000_000 ) ) );
	}
	let mut reader = Reader { parser: Parser::new_from_str( text ) };
	let mut result = Node { line: 1 , value: Value::Empty , is_plain: false };
	let mut documents = 0;
	loop {
		let ( event , line ) = reader.next()?;
		match event {
			Event::StreamEnd => return Ok( result ) ,
			Event::StreamStart
			| Event::DocumentStart( _ )
			| Event::DocumentEnd
			| Event::Nothing => {}
			_ if documents > 0 => {
				return Err( problem( line , "a file can hold only one document" ) );
			}
			event => {
				documents += 1;
				result = reader.node( event , line , 0 )?;
			}
		}
	}
}

fn problem( line: usize , message: impl Into<String> ) -> Problem {
	Problem { line , message: message.into() }
}

struct Reader<'a> {
	parser: Parser<'a , saphyr_parser::StrInput<'a>> ,
}

impl<'a> Reader<'a> {
	fn next( &mut self ) -> Result<( Event<'a> , usize ) , Problem> {
		match self.parser.next_event() {
			None => Ok( ( Event::StreamEnd , 0 ) ) ,
			Some( Ok( ( event , span ) ) ) => Ok( ( event , span.start.line() ) ) ,
			Some( Err( error ) ) => Err( problem( error.marker().line() , error.info() ) ) ,
		}
	}

	fn node( &mut self , event: Event<'a> , line: usize , depth: usize ) -> Result<Node , Problem> {
		if depth > DEEPEST {
			return Err( problem( line , "this is nested too deep" ) );
		}
		let is_plain = matches!( event , Event::Scalar( _ , ScalarStyle::Plain , .. ) );
		let value = match event {
			Event::Scalar( text , style , _ , _ ) => {
				let empty = matches!( &*text , "" | "~" | "null" | "Null" | "NULL" );
				match style {
					ScalarStyle::Plain if empty => Value::Empty ,
					_ => Value::Text( text.into_owned() ) ,
				}
			}
			Event::SequenceStart( .. ) => {
				let mut list = Vec::new();
				loop {
					let ( event , line ) = self.next()?;
					if event == Event::SequenceEnd {
						break Value::List( list );
					}
					list.push( self.node( event , line , depth + 1 )? );
				}
			}
			Event::MappingStart( .. ) => self.map( depth )? ,
			Event::Alias( _ ) => return Err( problem( line , "an alias (*) cannot be used here" ) ) ,
			_ => return Err( problem( line , "this is not valid YAML" ) ) ,
		};
		Ok( Node { line , value , is_plain } )
	}

	fn map( &mut self , depth: usize ) -> Result<Value , Problem> {
		let mut entries: Vec<Entry> = Vec::new();
		let mut keys = HashSet::new();
		loop {
			let ( event , line ) = self.next()?;
			let key = match event {
				Event::MappingEnd => return Ok( Value::Map( entries ) ) ,
				Event::Scalar( key , .. ) => key.into_owned() ,
				_ => return Err( problem( line , "a key must be one word" ) ) ,
			};
			if !keys.insert( key.clone() ) {
				let key: String = key.chars().take( SHOWN ).collect();
				return Err( problem( line , format!( "{key} is there twice" ) ) );
			}
			let ( event , value_line ) = self.next()?;
			let node = self.node( event , value_line , depth + 1 )?;
			entries.push( Entry { key , line , node } );
		}
	}
}

#[ cfg( test ) ]
mod tests {
	use super::*;

	#[ test ]
	fn a_file() {
		let text = "# first\na: 1.10\nb:\n  c: [x, \"\", ~]\n  d: \"null\"\ne:\n";
		let Value::Map( top ) = parse( text ).unwrap().value else { panic!() };
		let seen: Vec<_> = top.iter().map( |entry| ( entry.key.as_str() , entry.line ) ).collect();
		assert_eq!( seen , [ ( "a" , 2 ) , ( "b" , 3 ) , ( "e" , 6 ) ] );
		assert!( matches!( &top[ 0 ].node.value , Value::Text( text ) if text == "1.10" ) );
		let Value::Map( inner ) = &top[ 1 ].node.value else { panic!() };
		let Value::List( list ) = &inner[ 0 ].node.value else { panic!() };
		assert!( matches!( &list[ 1 ].value , Value::Text( text ) if text.is_empty() ) );
		assert!( matches!( &list[ 2 ].value , Value::Empty ) );
		assert!( matches!( &inner[ 1 ].node.value , Value::Text( text ) if text == "null" ) );
		assert_eq!( inner[ 1 ].node.line , 5 );
		assert!( matches!( top[ 2 ].node.value , Value::Empty ) );
		for nothing in [ "" , "# only a comment\n" , "---\n" ] {
			assert!( matches!( parse( nothing ).unwrap().value , Value::Empty ) );
		}
	}

	#[ test ]
	fn what_is_refused_names_its_line() {
		for ( text , line ) in [
			( "a: 1\na: 2" , 2 ) ,
			( "a: {b: 1,\nb: 2}" , 2 ) ,
			( "a: &x 1\nb: *x" , 2 ) ,
			( "a: 1\n---\nb: 1" , 3 ) ,
			( "? [a]\n: 1" , 1 ) ,
		] {
			assert_eq!( parse( text ).map( |_| () ).unwrap_err().line , line , "{text}" );
		}
		assert!( parse( &"[".repeat( 1000 ) ).is_err() );
		assert!( parse( "a: [1" ).is_err() );
		let long = format!( "{0}: 1\n{0}: 2" , "k".repeat( 900 ) );
		assert!( parse( &long ).unwrap_err().message.len() < 200 );
		// So many keys are read in one go, and more is no file with settings.
		let many: String = ( 0..60_000 ).map( |at| format!( "k{at}: {at}\n" ) ).collect();
		assert!( parse( &many ).is_ok() );
		assert!( parse( &"a".repeat( 1_000_001 ) ).is_err() );
	}
}
