//! Counts the notes, and the words in them.

mod host;

use std::io;

use host::{ Failure , Host };
use serde_json::{ Value , json };

fn run( _input: &Value , host: &Host ) -> Result<Value , Failure> {
	let notes = host.list( "notes" )?;
	// Any page or lambda can write a doc, so a field can be missing.
	let text =
		|note: &Value , name: &str| note[ "data" ][ name ].as_str().unwrap_or_default().to_owned();
	let words: usize = notes
		.iter()
		.flat_map( |note| [ text( note , "title" ) , text( note , "text" ) ] )
		.map( |text| text.split_whitespace().count() )
		.sum();
	Ok( json!( { "notes": notes.len() , "words": words } ) )
}

fn main() {
	let answer = match serde_json::from_reader::<_ , Value>( io::stdin() ) {
		Ok( call ) => match run( &call[ "input" ] , &Host( &call[ "context" ] ) ) {
			Ok( result ) => json!( { "result": result } ) ,
			Err( Failure( error ) ) => json!( { "error": error } ) ,
		} ,
		Err( error ) => panic!( "the call is not JSON: {error}" ) ,
	};
	println!( "{answer}" );
}
