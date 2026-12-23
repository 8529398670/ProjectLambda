//! A collection's own `config.yaml`.

use super::Encryption;
use crate::config::reader::{ Reader , Section };
use crate::docs::paths::Path;
use crate::indexes::Fields;
use crate::names;
use crate::yaml::{ self , Problem };

const NOT_YET: [ &str; 11 ] = [
	"written_by" ,
	"can_add" ,
	"storage" ,
	"join_saves" ,
	"keep_copies" ,
	"keep_undo" ,
	"keep_trash" ,
	"delete_after" ,
	"throwaway" ,
	"offline" ,
	"clash" ,
];
const NOT_YET_NEW_DOCS: [ &str; 3 ] = [ "seen_by" , "others_can" , "group" ];

/// How many fields can be indexed.
const MOST_INDEXES: usize = 20;

/// What the file says.
#[ derive( Debug ) ]
pub( super ) struct Settings {
	pub name: String ,
	pub indexes: Fields ,
	pub encryption: Encryption ,
}

/// Reads the file, and gives the warnings about it too.
///
/// A setting this host does not have yet is a mistake and not a warning. Whoever
/// wrote it counts on it.
///
/// # Errors
///
/// With everything that is wrong in the file.
pub( super ) fn parse( text: &str ) -> Result<( Settings , Vec<Problem> ) , Vec<Problem>> {
	let node = yaml::parse( text ).map_err( |problem| vec![ problem ] )?;
	let reader = Reader::default();
	let top = reader.open( "" , Some( &node ) );
	let new_docs = top.child( "new_docs" );
	for ( section , later ) in [ ( &top , &NOT_YET[ .. ] ) , ( &new_docs , &NOT_YET_NEW_DOCS ) ] {
		for ( key , _ ) in section.keys().filter( |( key , _ )| later.contains( key ) ) {
			section.wrong( key , "is not supported yet" );
		}
	}

	let name = top.text( "name" , "" );
	if !names::is_plain( &name ) {
		top.wrong( "name" , "must be a name with only lowercase letters, digits, - and _" );
	}
	let encryption = match new_docs.text( "encryption" , "end-to-end" ).as_str() {
		"host-readable" => Encryption::HostReadable ,
		"end-to-end" => Encryption::EndToEnd ,
		other => {
			let help = format!( "must be end-to-end or host-readable, not {other:?}" );
			new_docs.wrong( "encryption" , &help );
			Encryption::EndToEnd
		}
	};
	new_docs.finish();
	let indexes = top.child( "indexes" );
	let fields =
		Fields { filter: read_fields( &indexes , "filter" ) , text: read_fields( &indexes , "text" ) };
	if fields.filter.len() + fields.text.len() > MOST_INDEXES {
		top.wrong( "indexes" , &format!( "can have {MOST_INDEXES} fields at most" ) );
	}
	indexes.finish();
	top.finish();
	let ( warnings , problems ) = reader.finish();
	if problems.is_empty() {
		Ok( ( Settings { name , indexes: fields , encryption } , warnings ) )
	} else {
		Err( problems )
	}
}

fn read_fields( indexes: &Section , key: &str ) -> Vec<Path> {
	let mut fields = Vec::new();
	for ( text , line ) in indexes.list( key ).unwrap_or_default() {
		let wrong = |message| indexes.reader().add( Problem { line , message } );
		match Path::parse( &text ) {
			Ok( field ) if fields.contains( &field ) => {
				wrong( format!( "indexes.{key} has {text} twice" ) );
			}
			Ok( field ) => fields.push( field ) ,
			Err( problem ) => wrong( problem ) ,
		}
	}
	fields
}

#[ cfg( test ) ]
mod tests {
	use super::*;

	#[ test ]
	fn good_files() {
		let ( settings , warnings ) =
			parse( "name: cards\nnew_docs: {encryption: host-readable}\n" ).unwrap();
		assert!( settings.indexes.is_empty() );
		assert_eq!( settings.encryption , Encryption::HostReadable );
		for text in [ "name: a" , "name: a\nnew_docs: {encryption: end-to-end}" ] {
			assert_eq!( parse( text ).unwrap().0.encryption , Encryption::EndToEnd );
		}
		assert_eq!( ( settings.name.as_str() , warnings.len() ) , ( "cards" , 0 ) );
		let ( _ , warnings ) = parse(
			"name: my-cards_2\nother: 1\nnew_docs:\n  encryption: host-readable\n  more: 1" ,
		)
		.unwrap();
		let mut lines: Vec<_> = warnings.iter().map( |warning| warning.line ).collect();
		lines.sort_unstable();
		assert_eq!( lines , [ 2 , 5 ] );
		let text = "name: a\nnew_docs: {encryption: host-readable}\nindexes:\n  filter: [due, /a/b]\n  text: [due]";
		let ( settings , warnings ) = parse( text ).unwrap();
		let shown = |fields: &[ Path ]| fields.iter().map( ToString::to_string ).collect::<Vec<_>>();
		assert_eq!( shown( &settings.indexes.filter ) , [ "/due" , "/a/b" ] );
		assert_eq!( ( shown( &settings.indexes.text ) , warnings.len() ) , ( vec![ "/due".to_owned() ] , 0 ) );
	}

	#[ test ]
	fn every_mistake_names_its_line() {
		const GOOD: &str = "new_docs: {encryption: host-readable}\n";
		for ( text , line , says ) in [
			( GOOD.to_owned() , 0 , "name must be" ) ,
			( format!( "{GOOD}name: My Cards" ) , 2 , "name must be" ) ,
			( format!( "{GOOD}name: [a]" ) , 2 , "name must be" ) ,
			( "name: cards\nnew_docs: {encryption: none}".to_owned() , 2 , "not \"none\"" ) ,
			(
				format!( "{GOOD}name: cards\nwritten_by: [a]" ) ,
				3 ,
				"written_by is not supported yet" ,
			) ,
			( format!( "{GOOD}name: cards\nindexes: {{text: a}}" ) , 3 , "must be a list" ) ,
			( format!( "{GOOD}name: cards\nindexes: {{text: [a, /a]}}" ) , 3 , "twice" ) ,
			( format!( "{GOOD}name: cards\nindexes: {{filter: [/a~]}}" ) , 3 , "needs a 0 or 1" ) ,
			(
				format!(
					"{GOOD}name: cards\nindexes: {{filter: [{}]}}" ,
					( 0..21 ).map( |at| format!( "a{at}" ) ).collect::<Vec<_>>().join( "," )
				) ,
				3 ,
				"20 fields at most" ,
			) ,
			(
				"name: cards\nnew_docs:\n  encryption: host-readable\n  seen_by: group"
					.to_owned() ,
				4 ,
				"new_docs.seen_by is not supported yet" ,
			) ,
			( "name: a\nname: b".to_owned() , 2 , "twice" ) ,
			( "- a".to_owned() , 1 , "keys and values" ) ,
		] {
			let problems = parse( &text ).unwrap_err();
			let found =
				problems.iter().any( |one| one.line == line && one.message.contains( says ) );
			assert!( found , "{text}: {problems:?}" );
		}
	}
}
