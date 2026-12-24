//! What is wrong with a page or a lambda, or good to know about it, with where that is.

use std::fmt;

use crate::repos::SETTINGS;
use crate::yaml::Problem;

#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub struct Note {
	pub place: Place ,
	/// 0 if it is about no line of its own.
	pub line: usize ,
	pub message: String ,
}

#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub enum Place {
	/// The page or the lambda as a whole.
	Folder ,
	/// One of its files, by the path in its folder.
	File( String ) ,
	/// The `config.yaml` of the whole repo.
	Defaults ,
}

impl Note {
	#[ must_use ]
	pub fn new( place: Place , line: usize , message: impl Into<String> ) -> Self {
		Self { place , line , message: message.into() }
	}

	/// One about a line of the settings, which can be in either of two files.
	#[ must_use ]
	pub fn of_settings( problem: Problem ) -> Self {
		let ( is_default , Problem { line , message } ) = problem.settle();
		let place = if is_default { Place::Defaults } else { Place::File( SETTINGS.to_owned() ) };
		Self { place , line , message }
	}
}

impl fmt::Display for Note {
	fn fmt( &self , out: &mut fmt::Formatter<'_> ) -> fmt::Result {
		match &self.place {
			Place::Folder => {}
			Place::File( path ) => write!( out , "{path}: " )? ,
			Place::Defaults => write!( out , "{SETTINGS} of the repo: " )? ,
		}
		if self.line > 0 {
			write!( out , "line {}: " , self.line )?;
		}
		out.write_str( &self.message )
	}
}

/// Everything because of which a page or a lambda cannot be used.
#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub struct Notes( pub Vec<Note> );

impl From<Note> for Notes {
	fn from( note: Note ) -> Self {
		Self( vec![ note ] )
	}
}

impl From<String> for Notes {
	fn from( message: String ) -> Self {
		Note::new( Place::Folder , 0 , message ).into()
	}
}

impl From<&str> for Notes {
	fn from( message: &str ) -> Self {
		message.to_owned().into()
	}
}

impl fmt::Display for Notes {
	fn fmt( &self , out: &mut fmt::Formatter<'_> ) -> fmt::Result {
		for ( at , note ) in self.0.iter().enumerate() {
			let before = if at == 0 { "" } else { "; " };
			write!( out , "{before}{note}" )?;
		}
		Ok( () )
	}
}
