//! The paths that name one field of a doc.

use std::fmt;

use super::DEEPEST;
use crate::json::{ Json , Object };

/// The names to follow from the top of a doc. There is always at least one.
#[ derive( Clone , Debug , PartialEq , Eq , PartialOrd , Ord ) ]
pub struct Path( Vec<String> );

/// Shown as a JSON Pointer, whichever way it was written.
impl fmt::Display for Path {
	fn fmt( &self , out: &mut fmt::Formatter<'_> ) -> fmt::Result {
		self.0
			.iter()
			.try_for_each( |name| write!( out , "/{}" , name.replace( '~' , "~0" ).replace( '/' , "~1" ) ) )
	}
}

impl Path {
	/// Reads a path. One that starts with a slash is a JSON Pointer, and any other
	/// is the name of a field at the top.
	///
	/// # Errors
	///
	/// With one sentence for the person who sent it.
	pub fn parse( text: &str ) -> Result<Self , String> {
		let Some( pointer ) = text.strip_prefix( '/' ) else {
			return Ok( Self( vec![ text.to_owned() ] ) );
		};
		// More would make a doc that is nested too deep.
		if pointer.split( '/' ).count() >= DEEPEST {
			return Err( "A path has too many names in it.".to_owned() );
		}
		let names: Option<_> = pointer.split( '/' ).map( unescape ).collect();
		names.map( Self ).ok_or_else( || format!( "In the path {text}, a ~ needs a 0 or 1 after it." ) )
	}

	/// The field at the top with this name.
	#[ must_use ]
	pub fn at_top( name: &str ) -> Self {
		Self( vec![ name.to_owned() ] )
	}

	/// The field with this name in the object that is here.
	#[ must_use ]
	pub fn inside( &self , name: &str ) -> Self {
		Self( self.0.iter().cloned().chain( [ name.to_owned() ] ).collect() )
	}

	/// How many objects on the way to the field are not there.
	#[ must_use ]
	pub fn missing( &self , data: &Object ) -> usize {
		let ( _ , parents ) = self.split();
		let mut object = data;
		for ( at , name ) in parents.iter().enumerate() {
			match object.get( name ) {
				None => return parents.len() - at ,
				Some( Json::Object( inside ) ) => object = inside ,
				Some( _ ) => return 0 ,
			}
		}
		0
	}

	/// Takes out the `most` innermost objects on the way, as far as nothing is in them.
	pub fn prune( &self , data: &mut Object , most: usize ) {
		for left in ( 1..self.0.len() ).rev().take( most ) {
			let object = Self( self.0[ ..left ].to_vec() );
			match object.get( data ) {
				Ok( Some( Json::Object( inside ) ) ) if inside.is_empty() => {
					object.remove( data ).expect( "it is there" );
				}
				_ => return ,
			}
		}
	}

	/// Finds the object the field is in, and the field's own name.
	fn split( &self ) -> ( &str , &[ String ] ) {
		let ( last , parents ) = self.0.split_last().expect( "a path has a name" );
		( last , parents )
	}

	fn blocked( &self ) -> String {
		format!( "The path {self} goes through something that is not an object." )
	}

	/// Finds a field, if it is there.
	///
	/// # Errors
	///
	/// If something on the way is not an object.
	pub fn get<'a>( &self , data: &'a Object ) -> Result<Option<&'a Json> , String> {
		let ( last , parents ) = self.split();
		let mut object = data;
		for name in parents {
			match object.get( name ) {
				None => return Ok( None ) ,
				Some( Json::Object( inside ) ) => object = inside ,
				Some( _ ) => return Err( self.blocked() ) ,
			}
		}
		Ok( object.get( last ) )
	}

	/// Writes a field, and makes the objects on the way that are not there.
	///
	/// # Errors
	///
	/// If something on the way is not an object.
	pub fn set( &self , data: &mut Object , value: Json ) -> Result<() , String> {
		let ( last , parents ) = self.split();
		let mut object = data;
		for name in parents {
			let next =
				object.entry( name.clone() ).or_insert_with( || Json::Object( Object::default() ) );
			let Json::Object( inside ) = next else { return Err( self.blocked() ) };
			object = inside;
		}
		object.insert( last.to_owned() , value );
		Ok( () )
	}

	/// Removes a field. It is no error if there is none.
	///
	/// # Errors
	///
	/// As `set`.
	pub fn remove( &self , data: &mut Object ) -> Result<() , String> {
		let ( last , parents ) = self.split();
		let mut object = data;
		for name in parents {
			match object.get_mut( name ) {
				None => return Ok( () ) ,
				Some( Json::Object( inside ) ) => object = inside ,
				Some( _ ) => return Err( self.blocked() ) ,
			}
		}
		object.remove( last );
		Ok( () )
	}
}

/// Reads one name of a JSON Pointer, where `~1` is a slash and `~0` a tilde.
fn unescape( name: &str ) -> Option<String> {
	let mut parts = name.split( '~' );
	let mut read = parts.next()?.to_owned();
	for part in parts {
		let ( letter , rest ) = match part.as_bytes().first()? {
			b'0' => ( '~' , &part[ 1.. ] ) ,
			b'1' => ( '/' , &part[ 1.. ] ) ,
			_ => return None ,
		};
		read.push( letter );
		read.push_str( rest );
	}
	Some( read )
}

/// Checks that no path is the same as another or inside it, because then the order
/// would matter, and the fields of an object have none.
///
/// # Errors
///
/// With one sentence for the person who sent them.
pub fn check_apart<'a>( paths: impl Iterator<Item = &'a Path> ) -> Result<() , String> {
	let mut sorted: Vec<_> = paths.collect();
	// This puts whatever is inside a path right after it.
	sorted.sort_unstable();
	match sorted.windows( 2 ).find( |pair| pair[ 1 ].0.starts_with( &pair[ 0 ].0 ) ) {
		Some( pair ) => Err( format!( "The paths {} and {} overlap." , pair[ 0 ] , pair[ 1 ] ) ) ,
		None => Ok( () ) ,
	}
}

#[ cfg( test ) ]
mod tests {
	use super::*;

	fn object( text: &str ) -> Object {
		match Json::parse( text.as_bytes() ).unwrap() {
			Json::Object( object ) => object ,
			other => panic!( "{other}" ) ,
		}
	}

	#[ test ]
	fn what_a_path_names() {
		for ( text , names ) in [
			( "title" , &[ "title" ][ .. ] ) ,
			( "" , &[ "" ] ) ,
			( "a/b" , &[ "a/b" ] ) ,
			( "a~1b" , &[ "a~1b" ] ) ,
			( "a.b" , &[ "a.b" ] ) ,
			( "/" , &[ "" ] ) ,
			( "//" , &[ "" , "" ] ) ,
			( "/a" , &[ "a" ] ) ,
			( "/a/" , &[ "a" , "" ] ) ,
			( "/a/b" , &[ "a" , "b" ] ) ,
			( "/a~1b/c~0d" , &[ "a/b" , "c~d" ] ) ,
			// The ~0 is read once, so this is no slash.
			( "/~01" , &[ "~1" ] ) ,
			( "/~0~1~0" , &[ "~/~" ] ) ,
			( "/list/0" , &[ "list" , "0" ] ) ,
			( "/é 🌍" , &[ "é 🌍" ] ) ,
		] {
			assert_eq!( Path::parse( text ).unwrap().0 , names , "{text}" );
		}
		for text in [ "/~" , "/a~" , "/~2" , "/a~b" , "/~~0" , "/~é" ] {
			assert!( Path::parse( text ).is_err() , "{text}" );
		}
		assert!( Path::parse( &"/a".repeat( DEEPEST - 1 ) ).is_ok() );
		assert!( Path::parse( &"/a".repeat( DEEPEST ) ).is_err() );
	}

	#[ test ]
	fn set_and_remove() {
		const BLOCKED: &str = "blocked";
		for ( before , path , set , removed ) in [
			( r"{}" , "a" , r#"{"a":1}"# , r"{}" ) ,
			( r"{}" , "" , r#"{"":1}"# , r"{}" ) ,
			( r"{}" , "/" , r#"{"":1}"# , r"{}" ) ,
			( r"{}" , "/a/b" , r#"{"a":{"b":1}}"# , r"{}" ) ,
			( r#"{"a":{}}"# , "/a/" , r#"{"a":{"":1}}"# , r#"{"a":{}}"# ) ,
			( r#"{"a":{"b":2,"c":3}}"# , "/a/b" , r#"{"a":{"b":1,"c":3}}"# , r#"{"a":{"c":3}}"# ) ,
			( r#"{"a":{"b":2}}"# , "a" , r#"{"a":1}"# , r"{}" ) ,
			( r#"{"a":[2]}"# , "/a" , r#"{"a":1}"# , r"{}" ) ,
			( r#"{"a":[2]}"# , "/a/0" , BLOCKED , BLOCKED ) ,
			( r#"{"a":2}"# , "/a/b" , BLOCKED , BLOCKED ) ,
			( r#"{"a":null}"# , "/a/b" , BLOCKED , BLOCKED ) ,
			( r#"{"a":{"b":"text"}}"# , "/a/b/c/d" , BLOCKED , BLOCKED ) ,
			( r#"{"a/b":{"c~d":2}}"# , "/a~1b/c~0d" , r#"{"a/b":{"c~d":1}}"# , r#"{"a/b":{}}"# ) ,
		] {
			let path = Path::parse( path ).unwrap();
			let shown = |outcome: Result<() , String> , data| {
				outcome.map_or_else( |_| BLOCKED.to_owned() , |()| Json::Object( data ).to_string() )
			};
			let mut data = object( before );
			let outcome = path.set( &mut data , Json::Number( "1".to_owned() ) );
			assert_eq!( shown( outcome , data ) , set , "set {path} in {before}" );
			let mut data = object( before );
			let outcome = path.remove( &mut data );
			assert_eq!( shown( outcome , data ) , removed , "remove {path} from {before}" );
		}
	}

	#[ test ]
	fn paths_that_overlap() {
		for ( paths , apart ) in [
			( &[][ .. ] , true ) ,
			( &[ "a" ] , true ) ,
			( &[ "a" , "b" , "/c/d" , "/c/e" ] , true ) ,
			( &[ "/a/b" , "/ab" , "/a/bc" ] , true ) ,
			// A name with a slash is not a path with two names.
			( &[ "a/b" , "a" ] , true ) ,
			( &[ "a" , "/a" ] , false ) ,
			( &[ "" , "/" ] , false ) ,
			( &[ "/a/b" , "a" ] , false ) ,
			( &[ "/a/b/c" , "/a!" , "/x" , "/a" ] , false ) ,
		] {
			let paths: Vec<_> = paths.iter().map( |path| Path::parse( path ).unwrap() ).collect();
			assert_eq!( check_apart( paths.iter() ).is_ok() , apart , "{paths:?}" );
		}
	}
}
