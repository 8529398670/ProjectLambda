//! What is known of a file besides its contents: its name, its type and its size. It is sealed
//! with the file's key, so for an end-to-end doc only its account and its lambdas can read it.

use crate::json::{ Json , Object };
use crate::wire::Failure;

/// The longest name, in characters.
const LONGEST_NAME: usize = 255;
const LONGEST_KIND: usize = 100;

/// What a file has if nobody says what it is.
const ANY_KIND: &str = "application/octet-stream";

/// The small copies that a picture can have.
pub const COPIES: [ &str; 2 ] = [ "medium" , "small" ];

#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub struct Info {
	/// Only for people. It is never a path.
	pub name: String ,
	/// Such as `image/png`.
	pub kind: String ,
	/// In bytes. It is sealed too, so a file that was cut off is noticed.
	pub size: u64 ,
	/// All of it as it was sealed, with what only the shell reads.
	all: Object ,
}

impl Info {
	pub fn new( name: &str , kind: Option<&str> , size: u64 ) -> Result<Self , Failure> {
		let kind = kind.unwrap_or( ANY_KIND ).to_owned();
		check_name( name )?;
		check_kind( &kind )?;
		Ok( Self { name: name.to_owned() , kind , size , all: Object::new() } )
	}

	/// Reads what was sealed.
	pub fn read( raw: &[ u8 ] ) -> Result<Self , Failure> {
		let wrong = || Failure::bad_input( "info" , "This does not describe a file." );
		let Ok( Json::Object( all ) ) = Json::parse( raw ) else { return Err( wrong() ) };
		let text = |name: &str| match all.get( name ) {
			Some( Json::Text( text ) ) => Ok( text.clone() ) ,
			_ => Err( wrong() ) ,
		};
		let ( name , kind ) = ( text( "name" )? , text( "type" )? );
		let size = match all.get( "size" ) {
			Some( Json::Number( digits ) ) => digits.parse().map_err( |_| wrong() )? ,
			_ => return Err( wrong() ) ,
		};
		check_name( &name )?;
		check_kind( &kind )?;
		Ok( Self { name , kind , size , all } )
	}

	/// Says which copy of which file it is, so that the host cannot pass off another one.
	pub fn copy_of( mut self , original: &str , copy: &str ) -> Self {
		self.all.insert( "copy_of".to_owned() , original.into() );
		self.all.insert( "copy".to_owned() , copy.into() );
		self
	}

	pub fn write( &self ) -> String {
		let mut all = self.all.clone();
		all.insert( "name".to_owned() , self.name.as_str().into() );
		all.insert( "type".to_owned() , self.kind.as_str().into() );
		all.insert( "size".to_owned() , self.size.into() );
		Json::Object( all ).to_string()
	}
}

/// A name has letters and signs. What would make it a path, or hide what it is, is refused.
pub fn check_name( name: &str ) -> Result<() , Failure> {
	let is_bad = |sign: char| {
		sign.is_control()
			|| matches!( sign , '/' | '\\' )
			// They turn the direction of what follows, so a name can look like another.
			|| matches!( sign , '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}' )
	};
	let length = name.chars().count();
	if ( 1..=LONGEST_NAME ).contains( &length )
		&& !name.contains( is_bad )
		&& !name.trim().is_empty()
		&& !matches!( name , "." | ".." )
	{
		return Ok( () );
	}
	let message = "The name of a file has 1 to 255 letters and signs, and no slashes.";
	Err( Failure::bad_input( "name" , message ) )
}

fn check_kind( kind: &str ) -> Result<() , Failure> {
	let good = |part: &str| {
		!part.is_empty()
			&& part
				.bytes()
				.all( |byte| byte.is_ascii_alphanumeric() || b"!#$&^_.+-".contains( &byte ) )
	};
	let is_good = kind.len() <= LONGEST_KIND
		&& kind.split_once( '/' ).is_some_and( |( one , other )| good( one ) && good( other ) );
	let wrong = || Failure::bad_input( "type" , "type must be a type such as image/png." );
	is_good.then_some( () ).ok_or_else( wrong )
}

#[ cfg( test ) ]
mod tests {
	use super::*;

	#[ test ]
	fn names_and_types() {
		for good in [ "a" , "Ünlocked 🔑.txt" , "..." , " a b " , &"x".repeat( 255 ) ] {
			assert!( check_name( good ).is_ok() , "{good}" );
		}
		for bad in [ "" , " " , "." , ".." , "a/b" , "a\\b" , "a\nb" , "a\0" , "a\u{202e}gpj.exe" ] {
			assert!( check_name( bad ).is_err() , "{bad:?}" );
		}
		assert!( check_name( &"x".repeat( 256 ) ).is_err() );
		assert!( check_kind( "image/svg+xml" ).is_ok() );
		for bad in [ "" , "image" , "image/" , "a/b/c" , "text/html; charset=utf-8" , "a/b\r\n" ] {
			assert!( check_kind( bad ).is_err() , "{bad:?}" );
		}
	}

	#[ test ]
	fn what_the_shell_adds_stays() {
		let raw = br#"{"changed":17,"name":"a","size":3,"type":"a/b"}"#;
		let mut info = Info::read( raw ).unwrap();
		assert_eq!( ( info.name.as_str() , info.size ) , ( "a" , 3 ) );
		info.name = "b".to_owned();
		assert_eq!( info.write() , r#"{"changed":17,"name":"b","size":3,"type":"a/b"}"# );
		for bad in
			[ "" , "[]" , r#"{"name":"a","type":"a/b"}"# , r#"{"name":"a","type":"a/b","size":-1}"# ]
		{
			assert!( Info::read( bad.as_bytes() ).is_err() , "{bad}" );
		}
	}
}
