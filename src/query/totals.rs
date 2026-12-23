//! Counts, sums and the like, for all matches or for each group of them.

use std::cmp::Ordering;
use std::collections::{ HashMap , hash_map };

use jiff::tz::TimeZone;

use super::dates::Span;
use super::order::Ranked;
use super::{ Row , entries , need , path , wrong };
use crate::docs::paths::Path;
use crate::json::{ Json , Object , compare_numbers , to_float , write_number };
use crate::room::{ Held , Share };
use crate::wire::Failure;

/// How many groups an answer can have.
const MOST_GROUPS: usize = 1000;
const MOST_GROUP_FIELDS: usize = 5;
const MOST_VALUES: usize = 20;

/// About what one value of a group takes in the answer, in bytes.
const SHOWN: usize = 1000;

#[ derive( Clone , Debug ) ]
pub( super ) struct Totals {
	pub group_by: Vec<GroupBy> ,
	pub values: Vec<Value> ,
}

#[ derive( Clone , Debug ) ]
pub( super ) struct GroupBy {
	pub field: Path ,
	by: Option<( Span , TimeZone )> ,
}

#[ derive( Clone , Debug ) ]
pub( super ) struct Value {
	pub field: Path ,
	/// The path as it was written.
	name: String ,
	give: Vec<Give> ,
}

#[ derive( Clone , Copy , Debug , PartialEq , Eq ) ]
enum Give {
	Sum ,
	Average ,
	Smallest ,
	Largest ,
}

const GIVES: [ ( &str , Give ); 4 ] = [
	( "sum" , Give::Sum ) ,
	( "average" , Give::Average ) ,
	( "smallest" , Give::Smallest ) ,
	( "largest" , Give::Largest ) ,
];

/// What was counted so far.
pub( super ) struct Tally {
	groups: HashMap<Vec<String> , Group> ,
	/// The memory that they take.
	held: Held ,
}

struct Group {
	key: Vec<Ranked> ,
	count: u64 ,
	numbers: Vec<Numbers> ,
}

#[ derive( Clone , Default ) ]
struct Numbers {
	count: u64 ,
	sum: f64 ,
	/// As they were written in the docs.
	smallest: Option<String> ,
	largest: Option<String> ,
}

impl Totals {
	pub fn read( totals: &Object ) -> Result<Self , Failure> {
		const FROM: &str = "totals";
		let group_by = entries( totals , "group_by" , FROM , MOST_GROUP_FIELDS )?;
		let values = entries( totals , "values" , FROM , MOST_VALUES )?;
		let group_by = group_by.into_iter().map( |one| {
			let by = match one.get( "by" ) {
				None | Some( Json::Null ) => None ,
				Some( Json::Text( by ) ) => {
					let span = Span::read( by )
						.ok_or_else( || wrong( FROM , "by must be day, week, month or year." ) )?;
					Some( ( span , read_zone( one )? ) )
				}
				Some( _ ) => return Err( wrong( FROM , "by must be a text." ) ) ,
			};
			Ok( GroupBy { field: path( one , FROM )?.0 , by } )
		} );
		let values = values.into_iter().map( |one| {
			let ( field , name ) = path( one , FROM )?;
			let Json::List( asked ) = need( one , "give" , FROM )? else {
				return Err( wrong( FROM , "give must be a list." ) );
			};
			let mut give = Vec::new();
			for one in asked {
				let found = GIVES.iter().find( |( name , _ )| *one == Json::from( *name ) );
				let ( _ , found ) = found.ok_or_else( || {
					wrong( FROM , "give can have sum, average, smallest and largest." )
				} )?;
				give.push( *found );
			}
			Ok( Value { field , name: name.to_owned() , give } )
		} );
		Ok( Self {
			group_by: group_by.collect::<Result<_ , _>>()? ,
			values: values.collect::<Result<_ , _>>()? ,
		} )
	}

	pub fn start( &self ) -> Tally {
		let mut groups = HashMap::new();
		if self.group_by.is_empty() {
			groups.insert( Vec::new() , self.group( Vec::new() ) );
		}
		Tally { groups , held: Held::of( Share::Answers ) }
	}

	fn group( &self , key: Vec<Ranked> ) -> Group {
		Group { key , count: 0 , numbers: vec![ Numbers::default(); self.values.len() ] }
	}

	/// Counts one doc. They have to come in the order of their UUIDs, because a sum can
	/// depend on the order.
	pub fn add( &self , tally: &mut Tally , row: &impl Row ) -> Result<() , Failure> {
		// The room is there before the values are copied: once for the place in the map, twice
		// for the value, and folded.
		let most = |by: &GroupBy| {
			let value = row.value( &by.field );
			value.map_or( 0 , |value| {
				value.takes() * 2 + value.texts() * 4 + Ranked::new_takes( value )
			} )
		};
		let most = self.group_by.iter().map( most ).sum();
		if !tally.held.grow( most ) {
			return Err( Failure::no_room() );
		}
		let key: Vec<_> = self.group_by.iter().map( |by| by.of( row ) ).collect();
		let place: Vec<_> = key.iter().map( Json::plain ).collect();
		if !tally.groups.contains_key( &place ) && tally.groups.len() == MOST_GROUPS {
			return Err( Failure::too_big( MOST_GROUPS as u64 , MOST_GROUPS as u64 + 1 ) );
		}
		let mut size = 0;
		let group = match tally.groups.entry( place ) {
			hash_map::Entry::Occupied( there ) => there.into_mut() ,
			hash_map::Entry::Vacant( free ) => {
				let group = self.group( key.iter().map( Ranked::whole ).collect() );
				size += free.key().iter().map( String::len ).sum::<usize>();
				size += group.key.iter().map( Ranked::whole_size ).sum::<usize>();
				// What the answer says of the group, with the name of each value.
				size += self.values.iter().map( |value| value.name.len() + SHOWN ).sum::<usize>();
				free.insert( group )
			}
		};
		group.count += 1;
		for ( value , numbers ) in self.values.iter().zip( &mut group.numbers ) {
			if let Some( Json::Number( digits ) ) = row.value( &value.field ) {
				size += numbers.add( digits );
			}
		}
		tally.held.shrink( most );
		if tally.held.grow( size ) { Ok( () ) } else { Err( Failure::no_room() ) }
	}

	pub fn finish( &self , tally: Tally ) -> Json {
		let mut groups: Vec<_> = tally.groups.into_iter().collect();
		groups.sort_by( |( place , one ) , ( other_place , other )| {
			let pairs = one.key.iter().zip( &other.key );
			let order = pairs.map( |( one , other )| one.compare( other ) );
			order.fold( Ordering::Equal , Ordering::then ).then_with( || place.cmp( other_place ) )
		} );
		let groups = groups.into_iter().map( |( _ , group )| {
			let key = group.key.into_iter().map( |one| one.value ).collect();
			let values = self
				.values
				.iter()
				.zip( &group.numbers )
				.map( |( value , numbers )| value.show( numbers , group.count ) )
				.collect();
			Json::object( [
				( "group" , Json::List( key ) ) ,
				( "count" , group.count.into() ) ,
				( "values" , Json::List( values ) ) ,
			] )
		} );
		Json::List( groups.collect() )
	}
}

/// Finds the time zone that moments are put in.
fn read_zone( one: &Object ) -> Result<TimeZone , Failure> {
	let wrong = || wrong( "totals" , "time_zone must be a name such as Europe/Berlin." );
	match one.get( "time_zone" ) {
		None | Some( Json::Null ) => Ok( TimeZone::UTC ) ,
		// A browser takes offsets too.
		Some( Json::Text( name ) )
			if name.starts_with( |letter: char| letter.is_ascii_alphabetic() ) =>
		{
			TimeZone::get( name ).map_err( |_| wrong() )
		}
		Some( _ ) => Err( wrong() ) ,
	}
}

impl GroupBy {
	fn of( &self , row: &impl Row ) -> Json {
		let value = row.value( &self.field );
		let Some( ( span , zone ) ) = &self.by else {
			return value.cloned().unwrap_or( Json::Null );
		};
		match value {
			Some( Json::Text( text ) ) => span.of( text , zone ).into() ,
			_ => Json::Null ,
		}
	}
}

impl Numbers {
	/// Gives how many bytes it kept of the number.
	fn add( &mut self , digits: &str ) -> usize {
		let Some( number ) = to_float( digits ) else { return 0 };
		let mut kept = 0;
		self.count += 1;
		self.sum += number;
		let is = |old: &Option<String> , want| {
			old.as_ref().is_none_or( |old| compare_numbers( digits , old ) == want )
		};
		if is( &self.smallest , Ordering::Less ) {
			self.smallest = Some( digits.to_owned() );
			kept += digits.len();
		}
		if is( &self.largest , Ordering::Greater ) {
			self.largest = Some( digits.to_owned() );
			kept += digits.len();
		}
		kept
	}
}

impl Value {
	fn show( &self , numbers: &Numbers , all: u64 ) -> Json {
		let finite = |number: f64| {
			if number.is_finite() { Json::Number( write_number( number ) ) } else { Json::Null }
		};
		let written = |digits: &Option<String>| digits.clone().map_or( Json::Null , Json::Number );
		let mut shown = Object::from( [
			( "field".to_owned() , self.name.as_str().into() ) ,
			( "count".to_owned() , numbers.count.into() ) ,
			( "left_out".to_owned() , ( all - numbers.count ).into() ) ,
		] );
		for ( name , give ) in GIVES {
			if self.give.contains( &give ) {
				let value = match give {
					Give::Sum => finite( numbers.sum ) ,
					// Without a number it is 0 / 0.
					Give::Average => finite( numbers.sum / numbers.count as f64 ) ,
					Give::Smallest => written( &numbers.smallest ) ,
					Give::Largest => written( &numbers.largest ) ,
				};
				shown.insert( name.to_owned() , value );
			}
		}
		Json::Object( shown )
	}
}
