//! What each verb does to the fields of a doc. `shell/js/fields.js` has the same rules
//! for docs that the host cannot open, and `tests/alike/fields.json` checks both.

use std::collections::HashSet;

use super::DEEPEST;
use super::paths::{ Path , check_apart };
use crate::actions::How;
use crate::json::{ Json , Object , add , is_held };
use crate::lists::text::Can;
use crate::wire::{ Failure , Input };

/// The verbs that change one doc.
pub( super ) const CHANGES: [ &str; 9 ] = [
	"docs.create" ,
	"docs.set" ,
	"docs.replace" ,
	"docs.remove" ,
	"docs.delete" ,
	"docs.add_to_number" ,
	"docs.add_to_list" ,
	"docs.remove_from_list" ,
	"docs.share" ,
];

/// How many fields a caller can choose.
const MOST_CHOSEN: usize = 500;

/// What a change does to a doc.
pub( super ) enum What {
	Create( Object ) ,
	Set( Vec<( Path , Json )> ) ,
	Replace( Object ) ,
	Remove( Vec<Path> ) ,
	Delete ,
	AddToNumber {
		field: Path ,
		by: String ,
	} ,
	AddToList {
		field: Path ,
		items: Vec<Json> ,
		skip_present: bool ,
	} ,
	RemoveFromList {
		field: Path ,
		items: Vec<Json> ,
	} ,
	/// What is in it stays as it is.
	Share ,
}

/// A doc after a change.
pub( super ) struct Changed {
	pub data: Object ,
	/// What the verb answers besides the usual.
	pub more: Option<( &'static str , Json )> ,
}

impl What {
	/// What somebody has to be allowed for it.
	pub fn needs( &self ) -> Can {
		if matches!( self , Self::Create( _ ) | Self::AddToList { .. } ) {
			Can::Add
		} else {
			Can::Change
		}
	}

	/// Reads what one of `CHANGES` is to do.
	pub fn read( verb: &str , input: &Input ) -> Result<Self , Failure> {
		Ok( match verb {
			"docs.create" => Self::Create( input.object( "data" )?.clone() ) ,
			"docs.replace" => Self::Replace( input.object( "data" )?.clone() ) ,
			"docs.set" => {
				let mut fields = Vec::new();
				for ( path , value ) in input.object( "fields" )? {
					fields.push( ( Path::parse( path ).map_err( wrong( "fields" ) )? , value.clone() ) );
				}
				check_apart( fields.iter().map( |( path , _ )| path ) ).map_err( wrong( "fields" ) )?;
				Self::Set( fields )
			}
			"docs.remove" => Self::Remove( read_paths( input.list( "fields" )? )? ) ,
			"docs.delete" => Self::Delete ,
			"docs.share" => Self::Share ,
			"docs.add_to_number" => {
				let field = read_field( input )?;
				let by = match input.value( "by" ) {
					Some( Json::Number( by ) ) if is_held( by ) => by.clone() ,
					Some( Json::Number( _ ) ) => return Err( wrong( "by" )( NOT_HELD.to_owned() ) ) ,
					_ => return Err( wrong( "by" )( "by must be a number.".to_owned() ) ) ,
				};
				Self::AddToNumber { field , by }
			}
			"docs.add_to_list" => {
				let ( field , items ) = ( read_field( input )? , read_items( input )? );
				Self::AddToList { field , items , skip_present: input.flag( "skip_present" )? }
			}
			"docs.remove_from_list" => {
				Self::RemoveFromList { field: read_field( input )? , items: read_items( input )? }
			}
			other => unreachable!( "{other} does not change one doc" ) ,
		})
	}

	/// What the note about it has to know.
	pub fn how( &self ) -> How {
		match self {
			Self::Create( _ ) => How::Made ,
			Self::Set( fields ) => {
				How::Fields( fields.iter().map( |( path , _ )| path.clone() ).collect() )
			}
			Self::Replace( _ ) => How::Whole ,
			Self::Remove( paths ) => How::Fields( paths.clone() ) ,
			Self::Delete => How::Deleted ,
			Self::Share => How::Fields( Vec::new() ) ,
			Self::AddToNumber { field , by } => {
				How::Number { path: field.clone() , by: by.clone() }
			}
			Self::AddToList { field , .. } => How::Added( field.clone() ) ,
			Self::RemoveFromList { field , .. } => How::Removed( field.clone() ) ,
		}
	}

	/// Makes the new `data` of a doc from the old.
	pub fn apply( self , mut data: Object ) -> Result<Changed , Failure> {
		// The key of the input that can make a doc too deep.
		let mut deep = "fields";
		let mut more = None;
		match self {
			Self::Create( new ) | Self::Replace( new ) => ( data , deep ) = ( new , "data" ) ,
			Self::Set( fields ) => {
				for ( path , value ) in fields {
					path.set( &mut data , value ).map_err( wrong( "fields" ) )?;
				}
			}
			Self::Remove( paths ) => {
				for path in paths {
					path.remove( &mut data ).map_err( wrong( "fields" ) )?;
				}
			}
			// What it had is kept as an old copy.
			Self::Delete => data = Object::new() ,
			Self::Share => {}
			Self::AddToNumber { field , by } => {
				let old = match field.get( &data ).map_err( wrong( "field" ) )? {
					None => "0" ,
					Some( Json::Number( old ) ) if is_held( old ) => old ,
					Some( Json::Number( _ ) ) => return Err( wrong( "field" )( NOT_HELD.to_owned() ) ) ,
					Some( _ ) => {
						return Err( wrong( "field" )( format!(
							"The field {field} is not a number."
						)));
					}
				};
				let sum = add( old , &by )
					.ok_or_else( || wrong( "by" )( "The sum would be too large.".to_owned() ) )?;
				let sum = Json::Number( sum );
				field.set( &mut data , sum.clone() ).map_err( wrong( "field" ) )?;
				more = Some( ( "value" , sum ) );
			}
			Self::AddToList { field , items , skip_present } => {
				let mut list = read_list( &field , &data )?.unwrap_or_default().to_vec();
				if skip_present {
					let mut present: HashSet<_> = list.iter().map( Json::plain ).collect();
					list.extend( items.into_iter().filter( |item| present.insert( item.plain() ) ) );
				} else {
					list.extend( items );
				}
				field.set( &mut data , Json::List( list ) ).map_err( wrong( "field" ) )?;
				deep = "items";
			}
			Self::RemoveFromList { field , items } => {
				let mut removed = 0;
				if let Some( list ) = read_list( &field , &data )? {
					let gone: HashSet<_> = items.iter().map( Json::plain ).collect();
					let left: Vec<_> = list
						.iter()
						.filter( |item| !gone.contains( &item.plain() ) )
						.cloned()
						.collect();
					removed = ( list.len() - left.len() ) as u64;
					field.set( &mut data , Json::List( left ) ).map_err( wrong( "field" ) )?;
				}
				more = Some( ( "removed" , removed.into() ) );
			}
		}
		let data = Json::Object( data );
		check_depth( &data , deep )?;
		let Json::Object( data ) = data else { unreachable!( "it is an object" ) };
		Ok( Changed { data , more } )
	}
}

const NOT_HELD: &str = "This number has more digits than can be added to.";

/// Makes the error about one key of the input.
fn wrong( field: &str ) -> impl Fn( String ) -> Failure {
	move |message| Failure::bad_input( field , &message )
}

fn read_field( input: &Input ) -> Result<Path , Failure> {
	Path::parse( input.text( "field" )? ).map_err( wrong( "field" ) )
}

fn read_items( input: &Input ) -> Result<Vec<Json> , Failure> {
	let items = Json::List( input.list( "items" )?.to_vec() );
	check_depth( &items , "items" )?;
	let Json::List( items ) = items else { unreachable!( "it is a list" ) };
	Ok( items )
}

/// Reads the names of fields, of which none can be inside another.
fn read_paths( list: &[ Json ] ) -> Result<Vec<Path> , Failure> {
	let mut paths = Vec::new();
	for path in list {
		let Json::Text( path ) = path else {
			return Err( wrong( "fields" )( "fields must be a list of texts.".to_owned() ) );
		};
		paths.push( Path::parse( path ).map_err( wrong( "fields" ) )? );
	}
	check_apart( paths.iter() ).map_err( wrong( "fields" ) )?;
	Ok( paths )
}

/// Finds the list in a field, if the field is there.
fn read_list<'a>( field: &Path , data: &'a Object ) -> Result<Option<&'a [ Json ]> , Failure> {
	match field.get( data ).map_err( wrong( "field" ) )? {
		None => Ok( None ) ,
		Some( Json::List( list ) ) => Ok( Some( list ) ) ,
		Some( _ ) => Err( wrong( "field" )( format!( "The field {field} is not a list." ) ) ) ,
	}
}

/// Reads which fields a caller wants of each doc. Without any, it is the whole doc.
pub( super ) fn read_chosen( input: &Input ) -> Result<Option<Vec<Path>> , Failure> {
	let Some( list ) = input.optional_list( "fields" )? else { return Ok( None ) };
	if list.len() > MOST_CHOSEN {
		return Err( wrong( "fields" )( format!( "fields can have {MOST_CHOSEN} at most." ) ) );
	}
	read_paths( list ).map( Some )
}

/// Gives only the chosen fields, in their places. One that is not there is left out.
pub( super ) fn pick( data: &Object , chosen: &[ Path ] ) -> Object {
	let mut picked = Object::new();
	for path in chosen {
		if let Ok( Some( value ) ) = path.get( data ) {
			path.set( &mut picked , value.clone() ).expect( "no path is inside another" );
		}
	}
	picked
}

fn check_depth( value: &Json , field: &str ) -> Result<() , Failure> {
	if is_deeper( value , DEEPEST ) {
		return Err( wrong( field )( format!( "A doc can be nested {DEEPEST} deep at most." ) ) );
	}
	Ok( () )
}

/// Whether objects and lists are inside each other more than `most` times.
fn is_deeper( value: &Json , most: usize ) -> bool {
	let inside = |value: &Json| is_deeper( value , most - 1 );
	match value {
		Json::Object( object ) => most == 0 || object.values().any( inside ) ,
		Json::List( list ) => most == 0 || list.iter().any( inside ) ,
		_ => false ,
	}
}

/// Does what a verb does to a doc that is there, for tests of what takes it back.
#[ cfg( test ) ]
pub( crate ) fn try_change( verb: &str , input: &Object , data: Object ) -> ( Object , How ) {
	let what = What::read( verb , &Input::from( input.clone() ) ).unwrap();
	let how = what.how();
	( what.apply( data ).unwrap().data , how )
}
