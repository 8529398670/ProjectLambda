//! A `config.yaml` as a screen has it: a text, and what a form changes in it. Both end up as one
//! text, which is what is checked and saved.

use anyhow::Result;

use crate::config::edit::{ self , New };
use crate::json::Json;
use crate::wire::{ Failure , Input };
use crate::yaml::{ self , Problem };

/// What an input has of it.
pub( super ) struct Draft {
	pub text: String ,
	/// Why the changes of the form do not work.
	pub problem: Option<Problem> ,
}

impl Draft {
	/// Reads the text, and changes it as `changes` says: a list of `path` and `value`. A value of
	/// null takes the setting away.
	pub fn read( input: &Input ) -> Result<Self , Failure> {
		let mut text = input.optional_text( "text" )?.unwrap_or_default().to_owned();
		if input.value( "changes" ).is_none() {
			return Ok( Self { text , problem: None } );
		}
		for change in input.objects( "changes" )? {
			let path: Vec<_> = change.list( "path" )?.iter().map( key ).collect::<Result<_ , _>>()?;
			let new = change.value( "value" ).map( to_new );
			match edit::change( &text , &path , new.as_ref() ) {
				Ok( changed ) => text = changed ,
				Err( problem ) => return Ok( Self { text , problem: Some( problem ) } ) ,
			}
		}
		Ok( Self { text , problem: None } )
	}

	/// What the screen needs of it: the text, its fields, and what is wrong with it.
	pub fn show( &self , found: Result<Vec<Problem> , Vec<Problem>> ) -> Json {
		let fields = yaml::parse( &self.text ).map_or( Json::Null , |node| node.to_json() );
		let ( warnings , mut problems ) = match found {
			Ok( warnings ) => ( warnings , Vec::new() ) ,
			Err( problems ) => ( Vec::new() , problems ) ,
		};
		if let Some( problem ) = &self.problem {
			problems.insert( 0 , problem.clone() );
		}
		Json::object( [
			( "text" , self.text.as_str().into() ) ,
			( "fields" , fields ) ,
			( "warnings" , show( &warnings ) ) ,
			( "problems" , show( &problems ) ) ,
		] )
	}
}

/// The answer of a verb that saves: nothing is wrong, or nothing was saved.
pub( super ) fn show( problems: &[ Problem ] ) -> Json {
	let lines = problems.iter().map( |problem| {
		Json::object( [
			( "line" , ( problem.line as u64 ).into() ) ,
			( "message" , problem.message.as_str().into() ) ,
		] )
	} );
	Json::List( lines.collect() )
}

fn key( part: &Json ) -> Result<&str , Failure> {
	match part {
		Json::Text( key ) => Ok( key ) ,
		_ => Err( Failure::bad_input( "changes" , "A path is a list of texts." ) ) ,
	}
}

fn to_new( value: &Json ) -> New {
	match value {
		Json::Null => New::Text( String::new() ) ,
		Json::Bool( yes ) => New::Plain( yes.to_string() ) ,
		Json::Number( digits ) => New::Plain( digits.clone() ) ,
		Json::Text( text ) => New::Text( text.clone() ) ,
		Json::List( list ) => New::List( list.iter().map( to_new ).collect() ) ,
		Json::Object( object ) => {
			New::Map( object.iter().map( |( key , value )| ( key.clone() , to_new( value ) ) ).collect() )
		}
	}
}
