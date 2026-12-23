//! What `docs.query` finds, and in which order. `shell/js/query.js` has the same rules for
//! docs that the host cannot open, and `tests/alike/query.json` checks both.
//!
//! Nothing here knows where docs are kept or how they are opened.

mod dates;
mod filter;
mod order;
#[ cfg( test ) ]
mod tests;
mod text;
mod totals;

use std::borrow::Cow;
use std::cmp::Ordering;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

use self::filter::{ Condition , Search };
use self::order::Ranked;
pub( crate ) use self::text::words;
use self::totals::{ Tally , Totals };
use crate::docs::paths::Path;
use crate::encryption::{ Uuid , hash_text };
use crate::json::{ Json , Object };
use crate::wire::{ Failure , Input };

const MOST: usize = 500;
const USUAL: usize = 100;
const MOST_SORTS: usize = 10;

/// The fields of one doc, wherever they come from.
pub trait Row {
	/// Gives a field, if it is there.
	fn value( &self , field: &Path ) -> Option<&Json>;

	/// Gives the words of a field. There are none in anything but a text.
	fn words( &self , field: &Path ) -> Cow<'_ , [ String ]> {
		match self.value( field ) {
			Some( Json::Text( text ) ) => words( text ).into() ,
			_ => Vec::new().into() ,
		}
	}
}

impl Row for Object {
	fn value( &self , field: &Path ) -> Option<&Json> {
		field.get( self ).ok().flatten()
	}
}

/// What was asked for, checked.
#[ derive( Clone , Debug ) ]
pub struct Query {
	condition: Option<Condition> ,
	search: Option<Search> ,
	sort: Vec<Sort> ,
	limit: usize ,
	after: Option<Place> ,
	count: bool ,
	totals: Option<Totals> ,
	/// Stands for everything that decides which docs come in which order.
	hash: String ,
}

#[ derive( Clone , Debug ) ]
struct Sort {
	field: Path ,
	descending: bool ,
	if_missing: Option<Json> ,
}

/// Where a doc is in the order.
#[ derive( Clone , Debug ) ]
pub struct Place {
	/// One for each field to sort by, if the doc has it.
	values: Vec<Option<Ranked>> ,
	pub doc: Uuid ,
}

/// A query on its way through the docs.
pub struct Run<'a> {
	query: &'a Query ,
	found: Vec<Place> ,
	count: u64 ,
	tally: Option<Tally> ,
}

/// What a query found.
pub struct Found {
	/// One page of the docs, in order.
	pub places: Vec<Place> ,
	/// Whether there are more after it.
	pub more: bool ,
	/// `count` and `totals`, if they were asked for.
	pub extras: Vec<( &'static str , Json )> ,
}

impl Query {
	/// Reads the input of `docs.query`. `usual` are the fields to search if it names none.
	///
	/// # Errors
	///
	/// `bad_input` with the key that is wrong.
	pub fn read( input: &Input , usual: &[ Path ] ) -> Result<Self , Failure> {
		let object = |name: &str| input.value( name ).map( |_| input.object( name ) ).transpose();
		let condition = input.value( "where" ).map( Condition::read ).transpose()?;
		let search = object( "search" )?.map( |search| Search::read( search , usual ) ).transpose()?;
		let sort = read_sort( input )?;
		let totals = object( "totals" )?.map( Totals::read ).transpose()?;
		let limit = match input.optional_number( "limit" )?.map( usize::try_from ) {
			None => USUAL ,
			Some( Ok( limit @ 1..=MOST ) ) => limit ,
			Some( _ ) => return Err( wrong( "limit" , &format!( "limit can be 1 to {MOST}." ) ) ) ,
		};
		let decides = [ "collection" , "where" , "search" , "sort" ]
			.map( |name| ( name , input.value( name ).cloned().unwrap_or( Json::Null ) ) );
		let hash = hash_text( &Json::object( decides ).plain() );
		let after = match input.optional_text( "cursor" )? {
			None | Some( "" ) => None ,
			Some( cursor ) => {
				let place = read_cursor( cursor , &hash , sort.len() );
				Some( place
					.ok_or_else( || wrong( "cursor" , "That cursor is not one of this query." ) )? )
			}
		};
		let count = input.flag( "count" )?;
		Ok( Self { condition , search , sort , limit , after , count , totals , hash } )
	}

	/// Every field that it looks at. If one is in no index, the docs have to be opened.
	#[ must_use ]
	pub fn fields( &self ) -> Vec<&Path> {
		let mut fields = Vec::new();
		if let Some( condition ) = &self.condition {
			condition.fields( &mut fields );
		}
		fields.extend( self.search.iter().flat_map( |search| &search.fields ) );
		fields.extend( self.sort.iter().map( |sort| &sort.field ) );
		if let Some( totals ) = &self.totals {
			fields.extend( totals.group_by.iter().map( |by| &by.field ) );
			fields.extend( totals.values.iter().map( |value| &value.field ) );
		}
		fields
	}

	/// Starts with no docs.
	#[ must_use ]
	pub fn start( &self ) -> Run<'_> {
		let tally = self.totals.as_ref().map( Totals::start );
		Run { query: self , found: Vec::new() , count: 0 , tally }
	}

	/// Makes the cursor that goes on after a doc.
	#[ must_use ]
	pub fn cursor( &self , last: &Place ) -> String {
		let value = |value: &Option<Ranked>| {
			Json::List( value.iter().map( |value| value.value.clone() ).collect() )
		};
		let values = last.values.iter().map( value ).collect();
		let parts = vec![ self.hash.as_str().into() , last.doc.into() , Json::List( values ) ];
		URL_SAFE_NO_PAD.encode( Json::List( parts ).to_string() )
	}

	fn place( &self , doc: Uuid , row: &impl Row ) -> Place {
		let value =
			|sort: &Sort| row.value( &sort.field ).or( sort.if_missing.as_ref() ).map( Ranked::new );
		Place { values: self.sort.iter().map( value ).collect() , doc }
	}

	/// What is missing comes last, also in a descending sort. The UUID settles the rest.
	fn compare( &self , one: &Place , other: &Place ) -> Ordering {
		let values = one.values.iter().zip( &other.values ).zip( &self.sort );
		let mut orders = values.map( |( pair , sort )| match pair {
			( Some( one ) , Some( other ) ) if sort.descending => other.compare( one ) ,
			( Some( one ) , Some( other ) ) => one.compare( other ) ,
			( one , other ) => one.is_none().cmp( &other.is_none() ) ,
		} );
		orders.find( |order| order.is_ne() ).unwrap_or_else( || one.doc.cmp( &other.doc ) )
	}
}

impl Run<'_> {
	/// Looks at one doc. They have to come in the order of their UUIDs.
	///
	/// # Errors
	///
	/// `too_big` if there are too many groups.
	pub fn take( &mut self , doc: Uuid , row: &impl Row ) -> Result<() , Failure> {
		let query = self.query;
		let fits = query.condition.as_ref().is_none_or( |condition| condition.takes( row ) )
			&& query.search.as_ref().is_none_or( |search| search.takes( row ) );
		if !fits {
			return Ok( () );
		}
		self.count += 1;
		if let ( Some( totals ) , Some( tally ) ) = ( &query.totals , &mut self.tally ) {
			totals.add( tally , row )?;
		}
		let place = query.place( doc , row );
		if query.after.as_ref().is_some_and( |after| query.compare( &place , after ).is_le() ) {
			return Ok( () );
		}
		self.found.push( place );
		// Only one page is ever shown, and one more doc says whether there is another.
		if self.found.len() >= 2 * ( MOST + 1 ) {
			self.cut();
		}
		Ok( () )
	}

	fn cut( &mut self ) {
		self.found.sort_by( |one , other| self.query.compare( one , other ) );
		self.found.truncate( self.query.limit + 1 );
	}

	#[ must_use ]
	pub fn finish( mut self ) -> Found {
		self.cut();
		let more = self.found.len() > self.query.limit;
		self.found.truncate( self.query.limit );
		let mut extras = Vec::new();
		if self.query.count {
			extras.push( ( "count" , self.count.into() ) );
		}
		if let ( Some( totals ) , Some( tally ) ) = ( &self.query.totals , self.tally ) {
			extras.push( ( "totals" , totals.finish( tally ) ) );
		}
		Found { places: self.found , more , extras }
	}
}

fn read_sort( input: &Input ) -> Result<Vec<Sort> , Failure> {
	const FROM: &str = "sort";
	if input.value( FROM ).is_none() {
		return Ok( Vec::new() );
	}
	let list = input.list( FROM )?;
	if list.len() > MOST_SORTS {
		return Err( wrong( FROM , &format!( "sort can have {MOST_SORTS} fields at most." ) ) );
	}
	let read = |one: &Json| {
		let Json::Object( one ) = one else {
			return Err( wrong( FROM , "sort must be a list of objects." ) );
		};
		let descending = match one.get( "descending" ) {
			None | Some( Json::Null ) => false ,
			Some( Json::Bool( descending ) ) => *descending ,
			Some( _ ) => return Err( wrong( FROM , "descending must be true or false." ) ) ,
		};
		Ok( Sort {
			field: path( one , FROM )?.0 ,
			descending ,
			if_missing: one.get( "if_missing" ).cloned() ,
		} )
	};
	list.iter().map( read ).collect()
}

/// Reads a cursor, if it was made for a query with this hash.
fn read_cursor( cursor: &str , hash: &str , count: usize ) -> Option<Place> {
	let Json::List( parts ) = Json::parse( &URL_SAFE_NO_PAD.decode( cursor ).ok()? ).ok()? else {
		return None;
	};
	let [ Json::Text( made_for ) , Json::Text( doc ) , Json::List( values ) ] = parts.as_slice() else {
		return None;
	};
	let value = |value: &Json| match value {
		Json::List( value ) if value.len() <= 1 => Some( value.first().map( Ranked::new ) ) ,
		_ => None ,
	};
	let values: Vec<_> = values.iter().map( value ).collect::<Option<_>>()?;
	let doc = doc.parse().ok()?;
	( made_for == hash && values.len() == count ).then_some( Place { values , doc } )
}

// What the parts of a query have in common. `from` is the key of the input they are in,
// which an error names.

fn wrong( from: &str , message: &str ) -> Failure {
	Failure::bad_input( from , message )
}

/// Gives something that has to be there, which can be null.
fn need<'a>( object: &'a Object , name: &str , from: &str ) -> Result<&'a Json , Failure> {
	object.get( name ).ok_or_else( || wrong( from , &format!( "{name} is missing." ) ) )
}

/// Reads `field`, and gives it as it was written too.
fn path<'a>( object: &'a Object , from: &str ) -> Result<( Path , &'a str ) , Failure> {
	let Json::Text( text ) = need( object , "field" , from )? else {
		return Err( wrong( from , "field must be a text." ) );
	};
	Path::parse( text ).map( |path| ( path , text.as_str() ) ).map_err( |message| wrong( from , &message ) )
}

/// Reads a list of objects, which can be missing.
fn entries<'a>(
	object: &'a Object ,
	name: &str ,
	from: &str ,
	most: usize ,
) -> Result<Vec<&'a Object> , Failure> {
	let list = match object.get( name ) {
		None | Some( Json::Null ) => return Ok( Vec::new() ) ,
		Some( Json::List( list ) ) => list ,
		Some( _ ) => return Err( wrong( from , &format!( "{name} must be a list." ) ) ) ,
	};
	if list.len() > most {
		return Err( wrong( from , &format!( "{name} can have {most} at most." ) ) );
	}
	let read = |one: &'a Json| match one {
		Json::Object( one ) => Ok( one ) ,
		_ => Err( wrong( from , &format!( "{name} must be a list of objects." ) ) ) ,
	};
	list.iter().map( read ).collect()
}
