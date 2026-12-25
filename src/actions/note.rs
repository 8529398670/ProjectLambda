//! What a note says: how one change of a doc is taken back. `shell/js/back.js` has the same
//! for docs that the host cannot open, and `tests/alike/undo.json` checks both.

use anyhow::{ Context as _ , Result , bail };

use crate::docs::paths::Path;
use crate::json::{ Json , Object };

/// How long the name of a doc is at most, in characters.
const LONGEST_NAME: usize = 100;

/// About one new revision of a doc.
#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub struct Note {
	/// What the page calls it.
	pub label: Option<String> ,
	/// What the doc was called.
	pub name: String ,
	/// In the order in which they were made.
	pub changes: Vec<Change> ,
}

impl Note {
	/// What was done to the doc, in one word.
	#[ must_use ]
	pub fn kind( &self ) -> &'static str {
		match self.changes.last() {
			Some( Change::Made ) => "made" ,
			Some( Change::Deleted ) => "deleted" ,
			Some( Change::Restored ) => "restored" ,
			_ => "changed" ,
		}
	}
}

/// One thing that was done to a doc.
#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub enum Change {
	Made ,
	Deleted ,
	Restored ,
	Fields( Vec<Field> ) ,
	Number {
		path: Path ,
		by: String ,
		/// Without one there was no such field.
		before: Option<Json> ,
		after: Option<Json> ,
		/// How many objects on the way were made for it.
		made: usize ,
	} ,
	/// Items that came into a list, or went out of it, each with its place there.
	Items {
		is_added: bool ,
		path: Path ,
		items: Vec<( usize , Json )> ,
		/// How long the list was after that.
		length: usize ,
		made: usize ,
		/// Whether the list itself was made for them.
		is_new: bool ,
	} ,
}

#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub struct Field {
	pub path: Path ,
	pub before: Option<Json> ,
	pub after: Option<Json> ,
	pub made: usize ,
}

/// What a verb does, as far as a note has to know it.
#[ derive( Clone , Debug ) ]
pub enum How {
	Made ,
	Deleted ,
	Restored ,
	/// All of it can be another.
	Whole ,
	Fields( Vec<Path> ) ,
	Number {
		path: Path ,
		by: String ,
	} ,
	Added( Path ) ,
	Removed( Path ) ,
}

pub( super ) fn is_same( one: Option<&Json> , other: Option<&Json> ) -> bool {
	one == other || one.map( Json::plain ) == other.map( Json::plain )
}

impl How {
	/// Says what became different.
	#[ must_use ]
	pub fn changes( self , before: &Object , after: &Object ) -> Vec<Change> {
		match self {
			Self::Made => vec![ Change::Made ] ,
			Self::Deleted => vec![ Change::Deleted ] ,
			Self::Restored => vec![ Change::Restored ] ,
			Self::Whole => {
				let mut names: Vec<_> = before.keys().chain( after.keys() ).collect();
				names.sort_unstable();
				names.dedup();
				fields(
					names.into_iter().map( |name| Path::at_top( name ) ).collect() ,
					before ,
					after ,
				)
			}
			Self::Fields( mut paths ) => {
				paths.sort_unstable();
				fields( paths , before , after )
			}
			Self::Number { path , by } => {
				let made = path.missing( before );
				let ( before , after ) = ( value( &path , before ) , value( &path , after ) );
				if is_same( before.as_ref() , after.as_ref() ) {
					return Vec::new();
				}
				vec![ Change::Number { path , by , before , after , made } ]
			}
			Self::Added( path ) => {
				let ( old , new ) = ( list( &path , before ) , list( &path , after ).unwrap_or_default() );
				let ( is_new , count ) = ( old.is_none() , old.unwrap_or_default().len() );
				let items: Vec<_> = new.iter().cloned().enumerate().skip( count ).collect();
				if items.is_empty() && !is_new {
					return Vec::new();
				}
				let ( length , made ) = ( new.len() , path.missing( before ) );
				vec![ Change::Items { is_added: true , path , items , length , made , is_new } ]
			}
			Self::Removed( path ) => {
				let old = list( &path , before ).unwrap_or_default();
				let new = list( &path , after ).unwrap_or_default();
				// What stayed has its order, and nothing that went is equal to it.
				let mut left = new.iter().peekable();
				let is_gone = |item: &Json| {
					let stays =
						left.peek().is_some_and( |next| is_same( Some( next ) , Some( item ) ) );
					if stays {
						left.next();
					}
					!stays
				};
				let mut is_gone = is_gone;
				let items: Vec<_> = old
					.iter()
					.cloned()
					.enumerate()
					.filter( |( _ , item )| is_gone( item ) )
					.collect();
				if items.is_empty() {
					return Vec::new();
				}
				let length = new.len();
				vec![ Change::Items {
					is_added: false ,
					path ,
					items ,
					length ,
					made: 0 ,
					is_new: false ,
				} ]
			}
		}
	}
}

fn value( path: &Path , data: &Object ) -> Option<Json> {
	path.get( data ).ok().flatten().cloned()
}

fn list<'a>( path: &Path , data: &'a Object ) -> Option<&'a [ Json ]> {
	match path.get( data ) {
		Ok( Some( Json::List( list ) ) ) => Some( list ) ,
		_ => None ,
	}
}

fn fields( paths: Vec<Path> , before: &Object , after: &Object ) -> Vec<Change> {
	// Which objects on the way were there when each field was written.
	let mut there = before.clone();
	let mut fields = Vec::new();
	for path in paths {
		let ( old , new ) = ( value( &path , before ) , value( &path , after ) );
		let made = if new.is_some() { path.missing( &there ) } else { 0 };
		if new.is_some() {
			// It could be written before, so it can be here.
			let _ = path.set( &mut there , Json::Null );
		}
		if !is_same( old.as_ref() , new.as_ref() ) {
			fields.push( Field { path , before: old , after: new , made } );
		}
	}
	if fields.is_empty() { Vec::new() } else { vec![ Change::Fields( fields ) ] }
}

/// What a doc is called in a list: the field that its collection says, or one that is usually
/// the name, or the first text in it.
#[ must_use ]
pub fn name_of( data: &Object , field: Option<&Path> ) -> String {
	fn text( value: Option<&Json> ) -> Option<&str> {
		match value {
			Some( Json::Text( text ) ) if !text.trim().is_empty() => Some( text ) ,
			_ => None ,
		}
	}
	fn first( value: &Json ) -> Option<&str> {
		match value {
			Json::Object( object ) => object.values().find_map( first ) ,
			Json::List( list ) => list.iter().find_map( first ) ,
			other => text( Some( other ) ) ,
		}
	}
	let own = field.and_then( |field| text( field.get( data ).ok().flatten() ) );
	let usual = || [ "title" , "name" , "text" ].iter().find_map( |name| text( data.get( *name ) ) );
	let name = own.or_else( usual ).or_else( || data.values().find_map( first ) ).unwrap_or_default();
	let line = name.trim().split( '\n' ).next().unwrap_or_default().trim_end();
	if line.chars().count() <= LONGEST_NAME {
		return line.to_owned();
	}
	let cut: String = line.chars().take( LONGEST_NAME ).collect();
	format!( "{}…" , cut.trim_end() )
}

impl Note {
	/// As it is saved.
	#[ must_use ]
	pub fn write( &self ) -> String {
		let label = self.label.as_ref().map( |label| ( "label" , label.as_str().into() ) );
		let changes = self.changes.iter().map( Change::to_json ).collect();
		let rest = [ ( "name" , self.name.as_str().into() ) , ( "changes" , Json::List( changes ) ) ];
		Json::object( rest.into_iter().chain( label ) ).to_string()
	}

	/// # Errors
	///
	/// If it is not one.
	pub fn read( text: &[ u8 ] ) -> Result<Self> {
		let Ok( Json::Object( mut note ) ) = Json::parse( text ) else { bail!( "a note is no object" ) };
		let label = match note.remove( "label" ) {
			Some( Json::Text( label ) ) => Some( label ) ,
			_ => None ,
		};
		let ( Some( Json::Text( name ) ) , Some( Json::List( changes ) ) ) =
			( note.remove( "name" ) , note.remove( "changes" ) )
		else {
			bail!( "a note has no changes" )
		};
		let changes = changes.into_iter().map( Change::read ).collect::<Result<_>>()?;
		Ok( Self { label , name , changes } )
	}
}

fn number( value: usize ) -> Json {
	( value as u64 ).into()
}

impl Change {
	fn to_json( &self ) -> Json {
		let kind = |kind: &str| ( "kind" , Json::from( kind ) );
		let sides = |before: &Option<Json> , after: &Option<Json>| {
			let before = before.clone().map( |value| ( "before" , value ) );
			before.into_iter().chain( after.clone().map( |value| ( "after" , value ) ) )
		};
		match self {
			Self::Made => Json::object( [ kind( "made" ) ] ) ,
			Self::Deleted => Json::object( [ kind( "deleted" ) ] ) ,
			Self::Restored => Json::object( [ kind( "restored" ) ] ) ,
			Self::Fields( fields ) => {
				let fields = fields.iter().map( |Field { path , before , after , made }| {
					let parts = [ ( "path" , path.to_string().into() ) , ( "made" , number( *made ) ) ];
					Json::object( parts.into_iter().chain( sides( before , after ) ) )
				} );
				Json::object( [ kind( "fields" ) , ( "fields" , Json::List( fields.collect() ) ) ] )
			}
			Self::Number { path , by , before , after , made } => {
				let parts = [
					kind( "number" ) ,
					( "path" , path.to_string().into() ) ,
					( "by" , Json::Number( by.clone() ) ) ,
					( "made" , number( *made ) ) ,
				];
				Json::object( parts.into_iter().chain( sides( before , after ) ) )
			}
			Self::Items { is_added , path , items , length , made , is_new } => {
				let items = items.iter().map( |( at , value )| {
					Json::object( [ ( "at" , number( *at ) ) , ( "value" , value.clone() ) ] )
				} );
				Json::object( [
					kind( if *is_added { "added" } else { "removed" } ) ,
					( "path" , path.to_string().into() ) ,
					( "items" , Json::List( items.collect() ) ) ,
					( "length" , number( *length ) ) ,
					( "made" , number( *made ) ) ,
					( "is_new" , ( *is_new ).into() ) ,
				] )
			}
		}
	}

	fn read( change: Json ) -> Result<Self> {
		let mut change = object( change )?;
		let Some( Json::Text( kind ) ) = change.remove( "kind" ) else { bail!( "a change has no kind" ) };
		Ok( match kind.as_str() {
			"made" => Self::Made ,
			"deleted" => Self::Deleted ,
			"restored" => Self::Restored ,
			"fields" => {
				let fields = take_list( &mut change , "fields" )?.into_iter().map( |field| {
					let mut field = object( field )?;
					let ( path , made ) =
						( take_path( &mut field )? , take_number( &mut field , "made" )? );
					Ok( Field {
						path ,
						before: field.remove( "before" ) ,
						after: field.remove( "after" ) ,
						made ,
					} )
				} );
				Self::Fields( fields.collect::<Result<_>>()? )
			}
			"number" => {
				let Some( Json::Number( by ) ) = change.remove( "by" ) else {
					bail!( "it has no number" )
				};
				Self::Number {
					path: take_path( &mut change )? ,
					by ,
					made: take_number( &mut change , "made" )? ,
					before: change.remove( "before" ) ,
					after: change.remove( "after" ) ,
				}
			}
			"added" | "removed" => {
				let items = take_list( &mut change , "items" )?.into_iter().map( |item| {
					let mut item = object( item )?;
					let at = take_number( &mut item , "at" )?;
					Ok( ( at , item.remove( "value" ).context( "an item has no value" )? ) )
				} );
				Self::Items {
					is_added: kind == "added" ,
					items: items.collect::<Result<_>>()? ,
					path: take_path( &mut change )? ,
					length: take_number( &mut change , "length" )? ,
					made: take_number( &mut change , "made" )? ,
					is_new: change.remove( "is_new" ) == Some( Json::Bool( true ) ) ,
				}
			}
			_ => bail!( "there is no such change" ) ,
		} )
	}
}

fn object( value: Json ) -> Result<Object> {
	match value {
		Json::Object( object ) => Ok( object ) ,
		_ => bail!( "a part of a note is no object" ) ,
	}
}

fn take_list( from: &mut Object , name: &str ) -> Result<Vec<Json>> {
	match from.remove( name ) {
		Some( Json::List( list ) ) => Ok( list ) ,
		_ => bail!( "a note has no {name}" ) ,
	}
}

fn take_number( from: &mut Object , name: &str ) -> Result<usize> {
	match from.remove( name ) {
		Some( Json::Number( digits ) ) => Ok( digits.parse()? ) ,
		_ => bail!( "a note has no {name}" ) ,
	}
}

fn take_path( from: &mut Object ) -> Result<Path> {
	match from.remove( "path" ) {
		Some( Json::Text( path ) ) => Path::parse( &path ).map_err( anyhow::Error::msg ) ,
		_ => bail!( "a note has no path" ) ,
	}
}
