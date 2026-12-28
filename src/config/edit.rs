//! Changes one setting in the text of a `config.yaml` and leaves every other byte
//! as it is, comments included. The settings screens and `host add-repo` use it.
//!
//! The text is read twice: by `yaml` for what it says, and here for where each
//! thing is. The new text is read again at the end and must say what the old one
//! said with just this change, or nothing is given back.

use saphyr_parser::{ Event , Marker , Parser , ScalarStyle , Span , StrInput };

use crate::yaml::{ self , Entry , Node , Problem , Value };

/// What a setting gets.
#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub enum New {
	Text( String ) ,
	/// A number, or `true` or `false`, which is written without quotes.
	Plain( String ) ,
	List( Vec<New> ) ,
	Map( Vec<( String , New )> ) ,
}

/// Gives the text with one setting changed, or without it if `new` is `None`.
/// `path` is the keys down to it, such as `["repos", "apps", "token"]`.
///
/// A value is written in flow style on one line, and keys that are missing are
/// made. Removing a key that is not there gives the text back as it was.
///
/// # Errors
///
/// If the text is not a file that `yaml::parse` takes, if the path goes through a
/// list or a single value, or if the result would not be what was asked for.
pub fn change( text: &str , path: &[ &str ] , new: Option<&New> ) -> Result<String , Problem> {
	if path.is_empty() {
		return Err( problem( "a setting needs a path" ) );
	}
	let mut want = yaml::parse( text )?;
	expect( &mut want , path , new )?;
	let root = Spans::read( text )?;
	let nl = if text.contains( "\r\n" ) { "\r\n" } else { "\n" };
	let mut result = text.to_owned();
	let planner = Planner { text , nl };
	if let Some( edit ) = planner.root( &root , path , new )? {
		result.replace_range( edit.from..edit.to , &edit.with );
	}
	let got = yaml::parse( &result )
		.map_err( |wrong| problem( format!( "the change would make the file wrong: {wrong}" ) ) )?;
	if !same( &want.value , &got.value ) {
		return Err( problem(
			"the change would not give what was asked for, so nothing was changed" ,
		));
	}
	Ok( result )
}

/// Gives what a text says under a key of the first level, for putting it into another text.
///
/// # Errors
///
/// If the text is not a file that `yaml::parse` takes.
pub fn read( text: &str , key: &str ) -> Result<Option<New> , Problem> {
	let Value::Map( entries ) = yaml::parse( text )?.value else { return Ok( None ) };
	Ok( entries.iter().find( |entry| entry.key == key ).map( |entry| to_new( &entry.node ) ) )
}

fn to_new( node: &Node ) -> New {
	match &node.value {
		Value::Empty => New::Map( Vec::new() ) ,
		Value::Text( text ) if node.is_plain => New::Plain( text.clone() ) ,
		Value::Text( text ) => New::Text( text.clone() ) ,
		Value::List( items ) => New::List( items.iter().map( to_new ).collect() ) ,
		Value::Map( entries ) => {
			New::Map( entries.iter().map( |one| ( one.key.clone() , to_new( &one.node ) ) ).collect() )
		}
	}
}

fn problem( message: impl Into<String> ) -> Problem {
	Problem { line: 0 , message: message.into() }
}

/// What the tree has to be after the change, worked out on the tree itself.
fn expect( node: &mut Node , path: &[ &str ] , new: Option<&New> ) -> Result<() , Problem> {
	let [ key , rest @ .. ] = path else { return Ok( () ) };
	if matches!( node.value , Value::Empty ) {
		if new.is_none() {
			return Ok( () );
		}
		node.value = Value::Map( Vec::new() );
	}
	let Value::Map( entries ) = &mut node.value else {
		return Err( problem( format!(
			"{key} cannot be set, because what is above it is not a map"
		)));
	};
	let at = entries.iter().position( |entry| entry.key == *key );
	match ( at , new ) {
		( Some( at ) , _ ) if !rest.is_empty() => return expect( &mut entries[ at ].node , rest , new ) ,
		( Some( at ) , Some( new ) ) => entries[ at ].node.value = to_value( new ) ,
		( Some( at ) , None ) => drop( entries.remove( at ) ) ,
		( None , Some( new ) ) => {
			let node = Node { line: 0 , value: to_value( &build( rest , new ) ) , is_plain: false };
			entries.push( Entry { key: ( *key ).to_owned() , line: 0 , node } );
		}
		( None , None ) => {}
	}
	Ok( () )
}

fn to_value( new: &New ) -> Value {
	let node = |new: &New| Node { line: 0 , value: to_value( new ) , is_plain: false };
	let entry = |( key , new ): &( String , New )| Entry { key: key.clone() , line: 0 , node: node( new ) };
	match new {
		New::Text( text ) | New::Plain( text ) => Value::Text( text.clone() ) ,
		New::List( items ) => Value::List( items.iter().map( node ).collect() ) ,
		New::Map( pairs ) => Value::Map( pairs.iter().map( entry ).collect() ) ,
	}
}

/// What is below a missing key, as maps down to the setting.
fn build( path: &[ &str ] , new: &New ) -> New {
	path.iter().rev().fold( new.clone() , |inner , key| New::Map( vec![ ( ( *key ).to_owned() , inner ) ] ) )
}

/// Whether two trees say the same, without their line numbers. An empty map is
/// the same as nothing, which is what is left of a map without its last key.
fn same( one: &Value , other: &Value ) -> bool {
	match ( one , other ) {
		( Value::Empty , Value::Empty ) => true ,
		( Value::Text( one ) , Value::Text( other ) ) => one == other ,
		( Value::List( one ) , Value::List( other ) ) => {
			one.len() == other.len()
				&& one.iter().zip( other ).all( |( one , other )| same( &one.value , &other.value ) )
		}
		( Value::Map( one ) , Value::Map( other ) ) => {
			one.len() == other.len()
				&& one.iter().zip( other ).all( |( one , other )| {
					one.key == other.key && same( &one.node.value , &other.node.value )
				})
		}
		( Value::Map( entries ) , Value::Empty ) | ( Value::Empty , Value::Map( entries ) ) => {
			entries.is_empty()
		}
		_ => false ,
	}
}

/// How a setting is written in a flow collection.
fn flow( new: &New ) -> String {
	match new {
		New::Text( text ) => scalar( text , false ) ,
		New::Plain( text ) => text.clone() ,
		New::List( items ) => {
			format!( "[{}]" , items.iter().map( flow ).collect::<Vec<_>>().join( ", " ) )
		}
		New::Map( pairs ) => {
			let pairs: Vec<_> = pairs.iter().map( |( key , value )| pair( key , value ) ).collect();
			format!( "{{{}}}" , pairs.join( ", " ) )
		}
	}
}

fn pair( key: &str , value: &New ) -> String {
	format!( "{}: {}" , scalar( key , true ) , flow( value ) )
}

/// A text as it is, if that is clearly the same text in a block and in a flow
/// collection and is not read as something else. Otherwise a JSON string.
fn scalar( text: &str , key: bool ) -> String {
	let letter =
		|one: char| one.is_alphanumeric() || "_-./@+%=".contains( one ) || ( one == ':' && !key );
	let words = [ "null" , "true" , "false" , "yes" , "no" , "on" , "off" , "y" , "n" ];
	let plain = text.chars().all( letter )
		&& !text.starts_with( [ '-' , '@' , '%' , '=' , ':' ] )
		&& !text.starts_with( "..." )
		&& !text.ends_with( ':' )
		&& !text.is_empty()
		&& !words.contains( &text.to_lowercase().as_str() );
	if plain {
		return text.to_owned();
	}
	let mut out = String::from( "\"" );
	for one in text.chars() {
		match one {
			'"' => out.push_str( "\\\"" ) ,
			'\\' => out.push_str( "\\\\" ) ,
			'\n' => out.push_str( "\\n" ) ,
			'\r' => out.push_str( "\\r" ) ,
			'\t' => out.push_str( "\\t" ) ,
			one if one.is_control() || matches!( one , '\u{2028}' | '\u{2029}' | '\u{feff}' ) => {
				out.push_str( &format!( "\\u{:04x}" , u32::from( one ) ) );
			}
			one => out.push( one ) ,
		}
	}
	out.push( '"' );
	out
}

/// One replacement in the text.
struct Edit {
	from: usize ,
	to: usize ,
	with: String ,
}

impl Edit {
	fn new( from: usize , to: usize , with: impl Into<String> ) -> Edit {
		Edit { from , to , with: with.into() }
	}
}

struct Planner<'a> {
	text: &'a str ,
	/// The line end this file uses.
	nl: &'a str ,
}

impl Planner<'_> {
	fn root(
		&self ,
		root: &Part ,
		path: &[ &str ] ,
		new: Option<&New> ,
	) -> Result<Option<Edit> , Problem> {
		let ( Kind::Null , Some( new ) ) = ( &root.kind , new ) else {
			return match &root.kind {
				Kind::Map { .. } => self.map( root , path , new ) ,
				Kind::Null => Ok( None ) ,
				_ => Err( problem( "the file is not a map" ) ) ,
			};
		};
		if root.start != root.end {
			let value = flow( &build( path , new ) );
			return Ok( Some( Edit::new( root.start , root.end , value ) ) );
		}
		// An empty file, or one with only comments: the setting goes at the end.
		let [ key , rest @ .. ] = path else { return Ok( None ) };
		let end = self.text.len();
		let lead = if end > 0 && !self.text.ends_with( '\n' ) { self.nl } else { "" };
		let with = format!( "{lead}{}{}" , pair( key , &build( rest , new ) ) , self.nl );
		Ok( Some( Edit { from: end , to: end , with } ) )
	}

	/// Plans a change at `path` in a map. There is nothing to do if a key to remove is missing.
	fn map( &self , map: &Part , path: &[ &str ] , new: Option<&New> ) -> Result<Option<Edit> , Problem> {
		let ( Kind::Map { flow: is_flow , pairs } , [ key , rest @ .. ] ) = ( &map.kind , path ) else {
			return Ok( None );
		};
		let Some( found ) = pairs.iter().find( |found| found.key == *key ) else {
			return Ok( new.map( |new| self.insert( map , pairs , &pair( key , &build( rest , new ) ) ) ) );
		};
		if rest.is_empty() {
			return match new {
				Some( new ) => Ok( Some( self.set( found , &flow( new ) ) ) ) ,
				None => self.remove( found , *is_flow ).map( Some ) ,
			};
		}
		match &found.value.kind {
			Kind::Map { .. } => self.map( &found.value , rest , new ) ,
			Kind::Null => Ok( new.map( |new| self.set( found , &flow( &build( rest , new ) ) ) ) ) ,
			_ => Err( problem( format!( "{key} holds no map, so nothing can be set in it" ) ) ) ,
		}
	}

	/// Puts a new `key: value` into a map: before its `}`, or on a line of its own.
	fn insert( &self , map: &Part , pairs: &[ Pair ] , written: &str ) -> Edit {
		if matches!( map.kind , Kind::Map { flow: true , .. } ) {
			let ( at , comma ) =
				pairs.last().map_or( ( map.start + 1 , "" ) , |last| ( last.value.end , ", " ) );
			return Edit::new( at , at , format!( "{comma}{written}" ) );
		}
		let indent = self.indent( pairs[ 0 ].start );
		let nl = self.nl;
		let ( at , with ) = match self.text[ map.end.. ].find( '\n' ) {
			Some( at ) => ( map.end + at + 1 , format!( "{indent}{written}{nl}" ) ) ,
			None => ( self.text.len() , format!( "{nl}{indent}{written}" ) ) ,
		};
		Edit::new( at , at , with )
	}

	/// Replaces the value of a key, and leaves the comment after it alone.
	fn set( &self , found: &Pair , written: &str ) -> Edit {
		let value = &found.value;
		let gap = &self.text[ found.colon_end..value.start ];
		if value.start == value.end {
			Edit::new( value.start , value.start , format!( " {written}" ) )
		} else if !gap.contains( '\n' ) {
			Edit::new( value.start , value.end , written )
		} else if gap.contains( '#' ) {
			// A comment is between them, so the value keeps a line, deeper than the key.
			let from = line_start( self.text , value.start );
			Edit::new( from , value.end , format!( "{}  {written}" , self.indent( found.start ) ) )
		} else {
			Edit::new( found.colon_end , value.end , format!( " {written}" ) )
		}
	}

	/// Takes a key out with its value: whole lines in a block map, and the comma
	/// that belongs to it in a flow map.
	fn remove( &self , found: &Pair , is_flow: bool ) -> Result<Edit , Problem> {
		let text = self.text;
		let end = found.value.end;
		if !is_flow {
			let from = line_start( text , found.start );
			if !text[ from..found.start ].trim().is_empty() {
				return Err( problem( format!(
					"{} cannot be removed from the middle of a line" ,
					found.key
				)));
			}
			let to = text[ end.. ].find( '\n' ).map_or( text.len() , |at| end + at + 1 );
			return Ok( Edit::new( from , to , "" ) );
		}
		if let Some( after ) = text[ end.. ].trim_start().strip_prefix( ',' ) {
			// Its own comma, and the space up to the next key.
			let next = after.trim_start();
			let to = text.len() - if next.starts_with( '#' ) { after } else { next }.len();
			return Ok( Edit::new( found.start , to , "" ) );
		}
		let before = text[ ..found.start ].trim_end();
		let from = if before.ends_with( ',' ) { before.len() - 1 } else { found.start };
		Ok( Edit::new( from , end , "" ) )
	}

	/// The white space before a key, as it has to be before the keys next to it.
	fn indent( &self , at: usize ) -> String {
		let line = &self.text[ line_start( self.text , at )..at ];
		line.chars().map( |one| if one == '\t' { '\t' } else { ' ' } ).collect()
	}
}

fn line_start( text: &str , at: usize ) -> usize {
	text[ ..at ].rfind( '\n' ).map_or( 0 , |line| line + 1 )
}

/// A thing in the text, from its first byte to just after its last one.
struct Part {
	start: usize ,
	end: usize ,
	kind: Kind ,
}

enum Kind {
	/// A null, or nothing. With `start == end` nothing is written, and `start` is where it would go.
	Null ,
	Text ,
	List ,
	Map {
		flow: bool ,
		pairs: Vec<Pair> ,
	} ,
}

struct Pair {
	key: String ,
	/// Where the key starts.
	start: usize ,
	/// Just after the `:`, or after the key if it has none.
	colon_end: usize ,
	value: Part ,
}

/// Reads where everything is. The parser says where things start, but its ends of
/// collections, and of quoted texts, can lie past a comment, so each end is found again.
struct Spans<'a> {
	text: &'a str ,
	parser: Parser<'a , StrInput<'a>> ,
	/// The byte of each character, and the length: the parser counts characters.
	bytes: Vec<usize> ,
}

impl<'a> Spans<'a> {
	fn read( text: &'a str ) -> Result<Part , Problem> {
		let mut bytes: Vec<usize> = text.char_indices().map( |( at , _ )| at ).collect();
		bytes.push( text.len() );
		let mut spans = Spans { text , parser: Parser::new_from_str( text ) , bytes };
		let ( event , span ) = loop {
			let next = spans.next()?;
			if !matches!( next.0 , Event::StreamStart | Event::DocumentStart( _ ) | Event::Nothing ) {
				break next;
			}
		};
		let part = match event {
			Event::StreamEnd | Event::DocumentEnd => None ,
			event => Some( spans.part( event , span )? ) ,
		};
		let nothing = Part { start: text.len() , end: text.len() , kind: Kind::Null };
		Ok( part.filter( |part| part.start != part.end ).unwrap_or( nothing ) )
	}

	fn next( &mut self ) -> Result<( Event<'a> , Span ) , Problem> {
		match self.parser.next_event() {
			None => Ok( ( Event::StreamEnd , Span::empty( Marker::new( 0 , 0 , 0 ) ) ) ) ,
			Some( Ok( next ) ) => Ok( next ) ,
			Some( Err( error ) ) => {
				Err( Problem { line: error.marker().line() , message: error.info().to_owned() } )
			}
		}
	}

	fn at( &self , index: usize ) -> usize {
		self.bytes[ index.min( self.bytes.len() - 1 ) ]
	}

	/// Just after the `}` or `]` that follows `from`, past commas and comments.
	fn close( &self , from: usize ) -> usize {
		let mut rest = &self.text[ from.. ];
		loop {
			rest = rest.trim_start_matches( |one: char| one == ',' || one.is_whitespace() );
			match rest.strip_prefix( '#' ) {
				Some( comment ) => rest = comment.split_once( '\n' ).map_or( "" , |( _ , more )| more ) ,
				None => return ( self.text.len() - rest.len() + 1 ).min( self.text.len() ) ,
			}
		}
	}

	/// Where a scalar that starts at `start` ends.
	fn scalar_end( &self , style: ScalarStyle , start: usize , span: Span ) -> usize {
		let bytes = self.text.as_bytes();
		if matches!( style , ScalarStyle::SingleQuoted | ScalarStyle::DoubleQuoted ) {
			let ( quote , mut at ) = ( bytes[ start ] , start + 1 );
			while at < bytes.len() {
				let twice = bytes.get( at + 1 ) == Some( &quote );
				if ( quote == b'"' && bytes[ at ] == b'\\' )
					|| ( quote == b'\'' && bytes[ at ] == quote && twice )
				{
					at += 1;
				} else if bytes[ at ] == quote {
					return at + 1;
				}
				at += 1;
			}
			return bytes.len();
		}
		start + self.text[ start..self.at( span.end.index() ).max( start ) ].trim_end().len()
	}

	fn part( &mut self , event: Event<'a> , span: Span ) -> Result<Part , Problem> {
		let start = self.at( span.start.index() );
		let flow =
			self.text.as_bytes().get( start ).is_some_and( |byte| matches!( byte , b'[' | b'{' ) );
		match event {
			Event::Scalar( text , style , .. ) => {
				let plain = style == ScalarStyle::Plain;
				let end = if plain && text.is_empty() {
					start
				} else {
					self.scalar_end( style , start , span )
				};
				let null = plain && matches!( &*text , "" | "~" | "null" | "Null" | "NULL" );
				Ok( Part { start , end , kind: if null { Kind::Null } else { Kind::Text } } )
			}
			Event::SequenceStart( .. ) => {
				let mut end = start;
				loop {
					let ( event , span ) = self.next()?;
					if event == Event::SequenceEnd {
						let end = if flow { self.close( end.max( start + 1 ) ) } else { end };
						return Ok( Part { start , end , kind: Kind::List } );
					}
					end = self.part( event , span )?.end;
				}
			}
			Event::MappingStart( .. ) => {
				let mut pairs: Vec<Pair> = Vec::new();
				loop {
					let ( event , span ) = self.next()?;
					let ( key , style ) = match event {
						Event::MappingEnd => {
							let last = pairs.last().map_or( start , |last| last.value.end );
							let end =
								if flow { self.close( last.max( start + 1 ) ) } else { last };
							return Ok( Part { start , end , kind: Kind::Map { flow , pairs } } );
						}
						Event::Scalar( key , style , .. ) => ( key.into_owned() , style ) ,
						_ => return Err( problem( "a key must be one word" ) ) ,
					};
					let key_start = self.at( span.start.index() );
					let key_end = self.scalar_end( style , key_start , span );
					let colon = self.text[ key_end.. ].trim_start().strip_prefix( ':' );
					let colon_end =
						colon.map_or( key_end , |after| self.text.len() - after.len() );
					let ( event , span ) = self.next()?;
					let mut value = self.part( event , span )?;
					if matches!( value.kind , Kind::Null ) && value.start == value.end {
						( value.start , value.end ) = ( colon_end , colon_end );
					}
					pairs.push( Pair { key , start: key_start , colon_end , value } );
				}
			}
			_ => Err( problem( "this is not valid YAML" ) ) ,
		}
	}
}

#[ cfg( test ) ]
mod tests {
	use super::*;

	const EXAMPLE: &str = include_str!( "../../config/config.example.yaml" );

	fn text( value: &str ) -> New {
		New::Text( value.to_owned() )
	}

	fn done( before: &str , path: &[ &str ] , new: Option<&New> , after: &str ) {
		assert_eq!( change( before , path , new ).as_deref() , Ok( after ) , "{before:?} {path:?}" );
	}

	fn set( before: &str , path: &[ &str ] , new: &New , after: &str ) {
		done( before , path , Some( new ) , after );
	}

	fn remove( before: &str , path: &[ &str ] , after: &str ) {
		done( before , path , None , after );
	}

	#[ test ]
	fn values_are_replaced_and_comments_stay() {
		set( "a: 1  # keep\nb: 2\n" , &[ "a" ] , &text( "5" ) , "a: 5  # keep\nb: 2\n" );
		set( "a: \"x\"  # c\n" , &[ "a" ] , &text( "a b" ) , "a: \"a b\"  # c\n" );
		set( "a: 'it''s' # c\nb: 1\n" , &[ "a" ] , &text( "x" ) , "a: x # c\nb: 1\n" );
		set( "a: ~ # c\n" , &[ "a" ] , &text( "5" ) , "a: 5 # c\n" );
		set( "a: 1\n" , &[ "a" ] , &New::List( vec![ text( "x" ) , text( "" ) ] ) , "a: [x, \"\"]\n" );
		set( "a: one\n  two  # c\nb: 1\n" , &[ "a" ] , &text( "x" ) , "a: x  # c\nb: 1\n" );
		set( "a: |\n  text\n  more\nb: 1\n" , &[ "a" ] , &text( "x" ) , "a: x\nb: 1\n" );
		set( "a: {x: 1, y: 2}  # c\n" , &[ "a" , "y" ] , &text( "7" ) , "a: {x: 1, y: 7}  # c\n" );
		let repo = New::Map( vec![
			( "address".into() , text( "https://x/y.git" ) ) ,
			( "token".into() , text( "a b" ) ) ,
		]);
		set(
			"repos:  # c\n  apps:\n    address: x\n    token: y\n  other: 1\nz: 1\n" ,
			&[ "repos" , "apps" ] ,
			&repo ,
			"repos:  # c\n  apps: {address: https://x/y.git, token: \"a b\"}\n  other: 1\nz: 1\n" ,
		);
		let list = New::List( vec![ text( "a" ) , text( "b c" ) ] );
		set( "hosts:\n  - a\n  - b\nz: 1\n" , &[ "hosts" ] , &list , "hosts: [a, \"b c\"]\nz: 1\n" );
		set( "hosts:\n- a\nz: 1\n" , &[ "hosts" ] , &list , "hosts: [a, \"b c\"]\nz: 1\n" );
		set(
			"hosts:  # c\n  - a\nz: 1\n" ,
			&[ "hosts" ] ,
			&list ,
			"hosts:  # c\n  [a, \"b c\"]\nz: 1\n" ,
		);
		set( "a: {b: 1}\n" , &[ "a" ] , &New::Map( vec![] ) , "a: {}\n" );
	}

	#[ test ]
	fn missing_keys_are_added() {
		let before = "a: 1  # c\nb:\n  c: 2  # d\n  e: 3\n\n# tail\nz: 1\n";
		set(
			before ,
			&[ "b" , "f" ] ,
			&text( "9" ) ,
			"a: 1  # c\nb:\n  c: 2  # d\n  e: 3\n  f: 9\n\n# tail\nz: 1\n" ,
		);
		set( "a: 1\n# tail\n" , &[ "b" ] , &text( "2" ) , "a: 1\nb: 2\n# tail\n" );
		set( "a: 1" , &[ "b" ] , &text( "2" ) , "a: 1\nb: 2" );
		set(
			"a:\n  b: [1,\n    2]  # c\nz: 1\n" ,
			&[ "a" , "c" ] ,
			&text( "3" ) ,
			"a:\n  b: [1,\n    2]  # c\n  c: 3\nz: 1\n" ,
		);
		set(
			"a:\n    b: 1\n    c:\n" ,
			&[ "a" , "d" ] ,
			&text( "3" ) ,
			"a:\n    b: 1\n    c:\n    d: 3\n" ,
		);
		set( "a: {x: 1}  # c\n" , &[ "a" , "w" ] , &text( "2" ) , "a: {x: 1, w: 2}  # c\n" );
		set( "a: {}\n" , &[ "a" , "w" ] , &text( "2" ) , "a: {w: 2}\n" );
		set( "a: { }\n" , &[ "a" , "w" ] , &text( "2" ) , "a: {w: 2 }\n" );
		set( "a: {x: 1,}\n" , &[ "a" , "w" ] , &text( "2" ) , "a: {x: 1, w: 2,}\n" );
		set(
			"a: {x: 1,\n  z: 2  # c\n}\n" ,
			&[ "a" , "w" ] ,
			&text( "2" ) ,
			"a: {x: 1,\n  z: 2, w: 2  # c\n}\n" ,
		);
		set(
			"a: 1\r\nb:\r\n  c: 2\r\n" ,
			&[ "b" , "d" ] ,
			&text( "3" ) ,
			"a: 1\r\nb:\r\n  c: 2\r\n  d: 3\r\n" ,
		);
		set( "é: ü  # 日本\nb: 1\n" , &[ "c" ] , &text( "日本" ) , "é: ü  # 日本\nb: 1\nc: 日本\n" );
		set( "é: 'ü' # 日本\nb: ü\n" , &[ "b" ] , &text( "1" ) , "é: 'ü' # 日本\nb: 1\n" );
		set( "é: 'ü' # 日本\nb: ü\n" , &[ "é" ] , &text( "1" ) , "é: 1 # 日本\nb: ü\n" );
	}

	#[ test ]
	fn missing_and_empty_parents_are_made() {
		let token = text( "x" );
		let path = [ "repos" , "apps" , "token" ];
		set( "repos:\n" , &path , &token , "repos: {apps: {token: x}}\n" );
		set( "repos:" , &path , &token , "repos: {apps: {token: x}}" );
		set( "repos:  # c\nz: 1\n" , &path , &token , "repos: {apps: {token: x}}  # c\nz: 1\n" );
		set( "repos: ~ # c\nz: 1\n" , &path , &token , "repos: {apps: {token: x}} # c\nz: 1\n" );
		set( "repos: {}\n" , &path , &token , "repos: {apps: {token: x}}\n" );
		set( "repos:\n  apps:\n" , &path , &token , "repos:\n  apps: {token: x}\n" );
		set( "a: 1\n" , &path , &token , "a: 1\nrepos: {apps: {token: x}}\n" );
		set( "" , &[ "a" , "b" ] , &token , "a: {b: x}\n" );
		set( "# c" , &[ "a" ] , &token , "# c\na: x\n" );
		set( "# c\n" , &[ "a" ] , &token , "# c\na: x\n" );
		set( "---\n" , &[ "a" ] , &token , "---\na: x\n" );
		set( "\r\n" , &[ "a" ] , &token , "\r\na: x\r\n" );
		set( "~\n" , &[ "a" ] , &token , "{a: x}\n" );
	}

	#[ test ]
	fn keys_are_removed() {
		remove( "# own\na: 1  # c\nb: 2\n" , &[ "a" ] , "# own\nb: 2\n" );
		remove( "a:\n  x: 1  # c\n  # in\n  y: 2\n# own\nb: 3\n" , &[ "a" ] , "# own\nb: 3\n" );
		remove( "a:\n  - x\n  # in\n  - y  # c\nb: 3\n" , &[ "a" ] , "b: 3\n" );
		remove( "a: |\n  text\n  more\n\nb: 3\n" , &[ "a" ] , "\nb: 3\n" );
		remove( "a: 1\nb: 2" , &[ "b" ] , "a: 1\n" );
		remove( "a: 1\r\nb:\r\n  c: 2\r\n" , &[ "a" ] , "b:\r\n  c: 2\r\n" );
		remove( "a:\n  b: 1  # c\nz: 1\n" , &[ "a" , "b" ] , "a:\nz: 1\n" );
		remove( "a: 1\n" , &[ "a" ] , "" );
		remove( "# c\na:\n" , &[ "a" ] , "# c\n" );
		remove( "k: {a: 1, b: 2, c: 3}  # c\n" , &[ "k" , "a" ] , "k: {b: 2, c: 3}  # c\n" );
		remove( "k: {a: 1, b: 2, c: 3}  # c\n" , &[ "k" , "b" ] , "k: {a: 1, c: 3}  # c\n" );
		remove( "k: {a: 1, b: 2, c: 3}  # c\n" , &[ "k" , "c" ] , "k: {a: 1, b: 2}  # c\n" );
		remove( "k: {a: 1}  # c\n" , &[ "k" , "a" ] , "k: {}  # c\n" );
		remove( "k: {a: 1,}\n" , &[ "k" , "a" ] , "k: {}\n" );
		remove( "k: {a: 1, b: 2,}\n" , &[ "k" , "b" ] , "k: {a: 1, }\n" );
		remove( "k: {a: 1,\n    b: 2,  # c\n  }\n" , &[ "k" , "b" ] , "k: {a: 1,\n      # c\n  }\n" );
		remove( "k: {a: 1,\n    b: 2}\n" , &[ "k" , "b" ] , "k: {a: 1}\n" );
		remove( "k: {a, b: 2}\n" , &[ "k" , "a" ] , "k: {b: 2}\n" );
	}

	#[ test ]
	fn removing_what_is_not_there_changes_nothing() {
		for before in
			[ "a: 1\n" , "a: 1" , "a:\n" , "a: ~\nb: {c: 1}\r\n" , "# c\n" , "" , "k: {a: 1}\n" ]
		{
			remove( before , &[ "x" ] , before );
		}
		remove( "a:\n" , &[ "a" , "x" ] , "a:\n" );
		remove( "a: {b: 1}\n" , &[ "a" , "x" , "y" ] , "a: {b: 1}\n" );
	}

	#[ test ]
	fn texts_are_written_plain_only_when_that_is_safe() {
		for ( given , written ) in [
			( "x" , "x" ) ,
			( "5" , "5" ) ,
			( "https://x/y.git" , "https://x/y.git" ) ,
			( "./data" , "./data" ) ,
			( "é" , "é" ) ,
			( "" , "\"\"" ) ,
			( "null" , "\"null\"" ) ,
			( "~" , "\"~\"" ) ,
			( "True" , "\"True\"" ) ,
			( "a b" , "\"a b\"" ) ,
			( "x: y" , "\"x: y\"" ) ,
			( "a:" , "\"a:\"" ) ,
			( "#x" , "\"#x\"" ) ,
			( "a,b" , "\"a,b\"" ) ,
			( "[x]" , "\"[x]\"" ) ,
			( "{x}" , "\"{x}\"" ) ,
			( "-" , "\"-\"" ) ,
			( "*x" , "\"*x\"" ) ,
			( "line\nbreak\t" , "\"line\\nbreak\\t\"" ) ,
			( "q\"u\\" , "\"q\\\"u\\\\\"" ) ,
			( "\u{7}" , "\"\\u0007\"" ) ,
		] {
			let after = format!( "a: {written}\n" );
			set( "a: 1\n" , &[ "a" ] , &text( given ) , &after );
			let tree = yaml::parse( &after ).unwrap();
			assert!(
				matches!( &tree.value , Value::Map( entries ) if matches!( &entries[ 0 ].node.value , Value::Text( got ) if got == given ) )
			);
		}
		set( "" , &[ "a b" ] , &text( "x" ) , "\"a b\": x\n" );
		set( "" , &[ "a:b" ] , &text( "x" ) , "\"a:b\": x\n" );
		set( "" , &[ "a" ] , &text( "a:b" ) , "a: a:b\n" );
		set( "k: {}\n" , &[ "k" , "a" ] , &text( "a:b" ) , "k: {a: a:b}\n" );
	}

	#[ test ]
	fn what_cannot_be_done_is_refused() {
		let new = text( "x" );
		for ( before , path ) in [
			( "a: [1]\n" , &[ "a" , "b" ][ .. ] ) ,
			( "a: 1\n" , &[ "a" , "b" ] ) ,
			( "a:\n  - b: 1\n" , &[ "a" , "b" ] ) ,
			( "a: [\n" , &[ "b" ] ) ,
			( "a: 1\na: 2\n" , &[ "b" ] ) ,
			( "a: &x 1\nb: *x\n" , &[ "c" ] ) ,
			( "a: 1\n---\nb: 1\n" , &[ "c" ] ) ,
			( "- a\n" , &[ "b" ] ) ,
			( "a: 1\n" , &[] ) ,
		] {
			assert!( change( before , path , Some( &new ) ).is_err() , "{before:?}" );
			assert!( change( before , path , None ).is_err() , "{before:?}" );
		}
	}

	const FLOWS: &str = "# Settings\naddress: \"https://example.com\"   # the one address\n\
		listen: {port: 7363, trusted_proxies: [127.0.0.1, \"::1\"]}  # where\n\
		repos:  # none yet\n\
		sandboxes:\n\
		\x20 runner: process\n\
		\x20 nested: {memory: 2GB,\n\
		\x20     depth: 5,   # inner\n\
		\x20     }\n\
		\x20 hosts:\n\
		\x20 - one.example\n\
		\x20 - \"two.example\"  # second\n\
		\x20 # on its own\n\
		\x20 - three.example\n\
		docs: |\n\
		\x20 a block\n\
		\x20 text\n\
		note: one\n\
		\x20 two   # tail\n\
		empty: ~\n";

	const UNICODE: &str = "# R\u{e9}glages \u{65e5}\u{672c}\n\"cl\u{e9}\": \u{e9}t\u{e9}   # \u{e7}a\n\
		liste: [\u{e9}, \"\u{fc} \u{f6}\"]  # fin\n\
		sous:\n\
		\x20 a: 'it''s'  # quote\n\
		\x20 \"b c\": ~\n\
		\x20 d:\n\
		\x20   e: 1  # deep\n\
		last: \u{65e5}\u{672c}";

	const SPARSE: &str = "a:\n  # first\n  b: 1\n\n  # between\n  c:\n    - x  # item\n    # own\n    - y\n\
		d: {}   # empty\ne:\n  f:    # no value\n  g: []\n# the end\n";

	/// A small generator, so that the same changes are tried at every run.
	struct Rng( u64 );

	impl Rng {
		fn below( &mut self , most: usize ) -> usize {
			self.0 ^= self.0 << 13;
			self.0 ^= self.0 >> 7;
			self.0 ^= self.0 << 17;
			usize::try_from( self.0 % most as u64 ).unwrap_or( 0 )
		}

		fn pick<'a>( &mut self , from: &[ &'a str ] ) -> &'a str {
			from[ self.below( from.len() ) ]
		}

		fn setting( &mut self , depth: usize ) -> New {
			const TEXTS: [ &str; 14 ] = [
				"x" ,
				"5" ,
				"null" ,
				"" ,
				"a b" ,
				"x: y" ,
				"#c" ,
				"https://x/y.git" ,
				"\u{e9} \u{fc}" ,
				"line\nbreak" ,
				"- dash" ,
				"a,b" ,
				"a:b" ,
				"\"dq\" 'q'" ,
			];
			match if depth == 0 { 0 } else { self.below( 3 ) } {
				0 => New::Text( self.pick( &TEXTS ).to_owned() ) ,
				1 => New::List( ( 0..self.below( 3 ) ).map( |_| self.setting( depth - 1 ) ).collect() ) ,
				_ => {
					let keys = [ "k1" , "k 2" , "\u{e9}" , "a:b" , "true" ];
					let first = self.below( keys.len() );
					let count = self.below( 3 );
					let pairs = ( 0..count ).map( |at| keys[ ( first + at ) % keys.len() ] );
					New::Map(
						pairs.map( |key| ( key.to_owned() , self.setting( depth - 1 ) ) ).collect() ,
					)
				}
			}
		}
	}

	/// Where every comment starts and what it says.
	fn comments( text: &str ) -> Vec<( usize , String )> {
		let mut found = Vec::new();
		let ( mut quote , mut before ) = ( None , '\n' );
		let mut chars = text.char_indices();
		while let Some( ( at , one ) ) = chars.next() {
			match ( quote , one ) {
				( _ , '\n' ) => quote = None ,
				( None , '"' | '\'' ) => quote = Some( one ) ,
				( Some( open ) , _ ) if open == one => quote = None ,
				( None , '#' ) if before.is_whitespace() => {
					let line = text[ at.. ].lines().next().unwrap_or_default();
					found.push( ( at , line.trim_end().to_owned() ) );
					chars.by_ref().take_while( |( _ , rest )| *rest != '\n' ).for_each( drop );
					before = '\n';
					quote = None;
					continue;
				}
				_ => {}
			}
			before = one;
		}
		found
	}

	fn locate<'a>( part: &'a Part , path: &[ &str ] ) -> Option<( bool , &'a Pair )> {
		let ( Kind::Map { flow , pairs } , [ key , rest @ .. ] ) = ( &part.kind , path ) else {
			return None;
		};
		let found = pairs.iter().find( |pair| pair.key == *key )?;
		if rest.is_empty() { Some( ( *flow , found ) ) } else { locate( &found.value , rest ) }
	}

	/// The paths of every entry, and whether it holds a map, and whether it is empty.
	fn paths( node: &Node , above: &mut Vec<String> , found: &mut Vec<( Vec<String> , bool , bool )> ) {
		let Value::Map( entries ) = &node.value else { return };
		for entry in entries {
			above.push( entry.key.clone() );
			let value = &entry.node.value;
			found.push( (
				above.clone() ,
				matches!( value , Value::Map( _ ) ) ,
				matches!( value , Value::Empty ) ,
			));
			paths( &entry.node , above , found );
			above.pop();
		}
	}

	#[ test ]
	fn three_hundred_changes_keep_the_meaning_and_the_comments() {
		let crlf = SPARSE.replace( '\n' , "\r\n" );
		let files = [ EXAMPLE , FLOWS , UNICODE , SPARSE , &crlf ];
		let mut now: Vec<String> = files.iter().map( |file| ( *file ).to_owned() ).collect();
		let mut rng = Rng( 0x2545_f491_4f6c_dd1d );
		for round in 0..300 {
			let which = rng.below( files.len() );
			if round % 7 == 0 {
				now[ which ] = files[ which ].to_owned();
			}
			let old = now[ which ].clone();
			let tree = yaml::parse( &old ).unwrap();
			let mut found = Vec::new();
			paths( &tree , &mut Vec::new() , &mut found );
			let maps: Vec<Vec<String>> =
				found.iter().filter( |one| one.1 ).map( |one| one.0.clone() ).collect();
			let full = |rng: &mut Rng , from: &[ Vec<String> ]| -> Vec<String> {
				if from.is_empty() || rng.below( 5 ) == 0 {
					vec![]
				} else {
					from[ rng.below( from.len() ) ].clone()
				}
			};
			let mut new = Some( rng.setting( 2 ) );
			let kind = rng.below( 6 );
			let mut path;
			if kind <= 1 && !found.is_empty() {
				path = found[ rng.below( found.len() ) ].0.clone();
				if kind == 1 {
					new = None;
				}
			} else if kind == 4 && found.iter().any( |one| one.2 ) {
				let empty: Vec<_> = found.iter().filter( |one| one.2 ).collect();
				path = empty[ rng.below( empty.len() ) ].0.clone();
				path.push( "sub".to_owned() );
			} else {
				path = full( &mut rng , &maps );
				path.push( format!( "{}{round}" , rng.pick( &[ "fresh" , "k " , "\u{e9}" ] ) ) );
				if kind == 3 {
					path.push( "deeper".to_owned() );
				}
				if kind == 5 {
					new = None;
					path.push( "nothing".to_owned() );
				}
			}
			let names: Vec<&str> = path.iter().map( String::as_str ).collect();
			let result = change( &old , &names , new.as_ref() )
				.unwrap_or_else( |wrong| panic!( "{wrong}: {names:?} {new:?}\n{old}" ) );
			let mut want = tree.clone();
			expect( &mut want , &names , new.as_ref() ).unwrap();
			let got = yaml::parse( &result ).unwrap();
			assert!( same( &want.value , &got.value ) , "{names:?} {new:?}\n{old}\n{result}" );
			if kind == 5 {
				assert_eq!( result , old );
			}
			// Everything that is not the changed value stays, comments included.
			let root = Spans::read( &old ).unwrap();
			let hole = match locate( &root , &names ) {
				Some( ( true , one ) ) if new.is_none() => ( one.start , one.value.end ) ,
				Some( ( false , one ) ) if new.is_none() => {
					let end = old[ one.value.end.. ]
						.find( '\n' )
						.map_or( old.len() , |at| one.value.end + at );
					( line_start( &old , one.start ) , end )
				}
				Some( ( _ , one ) ) => ( one.value.start , one.value.end ) ,
				None => ( 0 , 0 ) ,
			};
			let mut after: Vec<String> =
				comments( &result ).into_iter().map( |one| one.1 ).collect();
			for ( at , comment ) in comments( &old ) {
				if at >= hole.0 && at < hole.1.max( hole.0 ) {
					continue;
				}
				let place = after.iter().position( |other| *other == comment );
				assert!(
					place.is_some() ,
					"{comment:?} is gone: {names:?} {new:?}\n{old}\n{result}"
				);
				after.remove( place.unwrap_or_default() );
			}
			if round % 2 == 0 {
				now[ which ] = result;
			}
		}
	}
}
