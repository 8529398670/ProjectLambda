//! What the owner picked: how private or how convenient everything is, for the host, for an
//! instance and for a person. `shell/js/pick.js` has the same rules, and `tests/alike/picks.json`
//! checks both.

use std::collections::BTreeSet;

use serde::{ Deserialize , Serialize };

use crate::encryption::{ Uuid , hash_text };

/// How many instances and people can have a pick of their own.
pub const MOST_OWN: usize = 1000;

/// The largest number that a browser can count with.
const MOST: u64 = ( 1 << 53 ) - 1;

/// The pick for everything at once.
#[ derive( Clone , Copy , Debug , Default , PartialEq , Eq , Serialize , Deserialize ) ]
#[ serde( rename_all = "lowercase" ) ]
pub enum Level {
	Private ,
	#[ default ]
	Balanced ,
	Convenient ,
}

/// What the host, or a key, can open.
#[ derive( Clone , Copy , Debug , PartialEq , Eq , PartialOrd , Ord , Serialize , Deserialize ) ]
#[ serde( rename_all = "lowercase" ) ]
pub enum Reaches {
	None ,
	/// Only what somebody chose for it.
	Chosen ,
	All ,
}

impl Reaches {
	#[ must_use ]
	pub const fn as_str( self ) -> &'static str {
		match self {
			Self::None => "none" ,
			Self::Chosen => "chosen" ,
			Self::All => "all" ,
		}
	}
}

/// Whether the owner can get people back into their docs.
#[ derive( Clone , Copy , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
#[ serde( rename_all = "lowercase" ) ]
pub enum Recovery {
	Off ,
	On ,
}

/// Whether people are told who else can open their docs.
#[ derive( Clone , Copy , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
#[ serde( rename_all = "lowercase" ) ]
pub enum Told {
	Shown ,
	Hidden ,
}

/// What is picked in one place. What it leaves out follows the place above it.
#[ derive( Clone , Copy , Debug , Default , PartialEq , Eq , Serialize , Deserialize ) ]
pub struct Picked {
	#[ serde( default , skip_serializing_if = "Option::is_none" ) ]
	pub level: Option<Level> ,
	#[ serde( default , skip_serializing_if = "Option::is_none" ) ]
	pub host_access: Option<Reaches> ,
	#[ serde( default , skip_serializing_if = "Option::is_none" ) ]
	pub key_access: Option<Reaches> ,
	#[ serde( default , skip_serializing_if = "Option::is_none" ) ]
	pub owner_recovery: Option<Recovery> ,
	#[ serde( default , skip_serializing_if = "Option::is_none" ) ]
	pub show_recovery: Option<Told> ,
}

/// The same for one instance or one person.
#[ derive( Clone , Copy , Debug , PartialEq , Eq , Deserialize ) ]
#[ serde( deny_unknown_fields ) ]
struct Own {
	/// The instance or the person. One of the owner's own accounts counts as a person.
	id: Uuid ,
	#[ serde( default ) ]
	level: Option<Level> ,
	#[ serde( default ) ]
	host_access: Option<Reaches> ,
	#[ serde( default ) ]
	key_access: Option<Reaches> ,
	#[ serde( default ) ]
	owner_recovery: Option<Recovery> ,
	#[ serde( default ) ]
	show_recovery: Option<Told> ,
}

/// The same for the host, which always has a level.
#[ derive( Clone , Copy , Debug , PartialEq , Eq , Deserialize ) ]
#[ serde( deny_unknown_fields ) ]
struct OfHost {
	level: Level ,
	#[ serde( default ) ]
	host_access: Option<Reaches> ,
	#[ serde( default ) ]
	key_access: Option<Reaches> ,
	#[ serde( default ) ]
	owner_recovery: Option<Recovery> ,
	#[ serde( default ) ]
	show_recovery: Option<Told> ,
}

/// What counts for one person in one instance.
#[ derive( Clone , Copy , Debug , PartialEq , Eq ) ]
pub struct Counts {
	pub host_access: Reaches ,
	pub key_access: Reaches ,
	pub owner_recovery: Recovery ,
	pub show_recovery: Told ,
}

/// One version of the pick. The owner's browser writes it, and what is kept, sent and signed is
/// always its exact text.
#[ derive( Clone , Debug , PartialEq , Eq , Deserialize ) ]
#[ serde( deny_unknown_fields ) ]
pub struct Pick {
	pub number: u64 ,
	/// The hash of the text of the version before. The first one has none.
	pub previous: Option<String> ,
	/// The number of the owner key that signs it. A new owner key signs a new version, so that an
	/// old one is good for nothing.
	pub key_number: u64 ,
	host: OfHost ,
	instances: Vec<Own> ,
	people: Vec<Own> ,
}

/// Why a pick is refused.
#[ derive( Clone , Copy , Debug , PartialEq , Eq ) ]
pub enum Wrong {
	/// It is no pick, or says something that there is not.
	Text ,
	Number ,
	/// An instance or a person is there twice.
	Twice ,
	/// An instance or a person is there with nothing of its own.
	Empty ,
	TooMany ,
	/// It does not come right after the one before.
	Order ,
}

impl Recovery {
	#[ must_use ]
	pub const fn as_str( self ) -> &'static str {
		match self {
			Self::Off => "off" ,
			Self::On => "on" ,
		}
	}
}

impl Told {
	#[ must_use ]
	pub const fn as_str( self ) -> &'static str {
		match self {
			Self::Shown => "shown" ,
			Self::Hidden => "hidden" ,
		}
	}
}

impl Level {
	#[ must_use ]
	pub const fn as_str( self ) -> &'static str {
		match self {
			Self::Private => "private" ,
			Self::Balanced => "balanced" ,
			Self::Convenient => "convenient" ,
		}
	}

	/// The one with this name.
	#[ must_use ]
	pub fn read( name: &str ) -> Option<Self> {
		[ Self::Private , Self::Balanced , Self::Convenient ]
			.into_iter()
			.find( |level| level.as_str() == name )
	}

	const fn counts( self ) -> Counts {
		let ( access , owner_recovery ) = match self {
			Self::Private => ( Reaches::None , Recovery::Off ) ,
			Self::Balanced => ( Reaches::Chosen , Recovery::On ) ,
			Self::Convenient => ( Reaches::All , Recovery::On ) ,
		};
		Counts {
			host_access: access ,
			key_access: access ,
			owner_recovery ,
			show_recovery: Told::Shown ,
		}
	}
}

impl From<OfHost> for Picked {
	fn from( host: OfHost ) -> Self {
		let OfHost { level , host_access , key_access , owner_recovery , show_recovery } = host;
		Self { level: Some( level ) , host_access , key_access , owner_recovery , show_recovery }
	}
}

impl From<Own> for Picked {
	fn from( own: Own ) -> Self {
		let Own { level , host_access , key_access , owner_recovery , show_recovery , .. } = own;
		Self { level , host_access , key_access , owner_recovery , show_recovery }
	}
}

impl Wrong {
	#[ must_use ]
	pub const fn as_str( self ) -> &'static str {
		match self {
			Self::Text => "text" ,
			Self::Number => "number" ,
			Self::Twice => "twice" ,
			Self::Empty => "empty" ,
			Self::TooMany => "too_many" ,
			Self::Order => "order" ,
		}
	}
}

impl Default for Counts {
	/// What counts as long as the owner picked nothing.
	fn default() -> Self {
		Level::default().counts()
	}
}

impl Pick {
	/// Reads a pick and checks everything that it says about itself.
	///
	/// # Errors
	///
	/// What is wrong with it.
	pub fn read( text: &str ) -> Result<Self , Wrong> {
		let pick: Self = serde_json::from_str( text ).map_err( |_| Wrong::Text )?;
		let is_number = |number: u64| ( 1..=MOST ).contains( &number );
		if !is_number( pick.number ) || !is_number( pick.key_number ) {
			return Err( Wrong::Number );
		}
		if pick.previous.is_some() != ( pick.number > 1 ) {
			return Err( Wrong::Order );
		}
		if pick.instances.len() + pick.people.len() > MOST_OWN {
			return Err( Wrong::TooMany );
		}
		for all in [ &pick.instances , &pick.people ] {
			if all.iter().map( |own| own.id ).collect::<BTreeSet<_>>().len() != all.len() {
				return Err( Wrong::Twice );
			}
			if all.iter().any( |own| Picked::from( *own ) == Picked::default() ) {
				return Err( Wrong::Empty );
			}
		}
		Ok( pick )
	}

	/// Checks that it comes right after the one before.
	///
	/// # Errors
	///
	/// `Wrong::Order` if it does not.
	pub fn follows( &self , before: Option<( &Self , &str )> ) -> Result<() , Wrong> {
		let is_next = match before {
			None => self.number == 1 ,
			Some( ( before , text ) ) => {
				self.number == before.number + 1
					&& self.previous.as_deref() == Some( &hash_text( text ) )
					&& self.key_number >= before.key_number
			}
		};
		if is_next { Ok( () ) } else { Err( Wrong::Order ) }
	}

	/// What is picked for the host.
	#[ must_use ]
	pub fn host( &self ) -> Picked {
		self.host.into()
	}

	/// What an instance has of its own.
	#[ must_use ]
	pub fn instance( &self , id: Uuid ) -> Option<Picked> {
		self.instances.iter().find( |own| own.id == id ).map( |own| ( *own ).into() )
	}

	/// What counts for somebody in an instance. `person` is their account if it is the owner's.
	/// For each detail, the person comes first, then the instance, then the host. The first of
	/// them that says anything about it decides. Where the host can open everything, there is nothing
	/// left to keep from the owner, so the owner can bring everybody back there.
	#[ must_use ]
	pub fn counts( &self , instance: Uuid , person: Option<Uuid> ) -> Counts {
		let person = self.people.iter().find( |own| Some( own.id ) == person );
		let places =
			[ person.map( |own| ( *own ).into() ) , self.instance( instance ) , Some( self.host() ) ];
		let places: Vec<Picked> = places.into_iter().flatten().collect();
		let usual = |picked: &Picked| picked.level.map( Level::counts );
		let host_access =
			first( &places , |one| one.host_access.or( usual( one ).map( |all| all.host_access ) ) );
		let owner_recovery = first( &places , |one| {
			one.owner_recovery.or( usual( one ).map( |all| all.owner_recovery ) )
		});
		Counts {
			host_access ,
			key_access: first( &places , |one| {
				one.key_access.or( usual( one ).map( |all| all.key_access ) )
			}) ,
			owner_recovery: match host_access {
				Reaches::All => Recovery::On ,
				_ => owner_recovery ,
			} ,
			show_recovery: first( &places , |one| {
				one.show_recovery.or( usual( one ).map( |all| all.show_recovery ) )
			}) ,
		}
	}
}

/// What the first place says that says anything.
fn first<T>( places: &[ Picked ] , said: impl Fn( &Picked ) -> Option<T> ) -> T {
	places.iter().find_map( said ).expect( "the host has a level" )
}

#[ cfg( test ) ]
mod tests {
	use serde_json::{ Value , json };

	use super::*;

	/// The text of a pick of which a case says only what differs from the usual one.
	fn write( case: &Value , before: Option<&str> ) -> String {
		let mut pick = json!( {
			"number": 1 ,
			"previous": null ,
			"key_number": 1 ,
			"host": { "level": "balanced" } ,
			"instances": [] ,
			"people": [] ,
		});
		for ( name , value ) in case.as_object().unwrap() {
			pick[ name ] = value.clone();
		}
		let is_later = pick[ "number" ].as_u64().is_some_and( |number| number > 1 );
		if let Some( before ) = before.filter( |_| is_later && case.get( "previous" ).is_none() ) {
			pick[ "previous" ] = hash_text( before ).into();
		}
		pick.to_string()
	}

	#[ test ]
	fn picks_are_as_the_cases_say() {
		let file: Value =
			serde_json::from_str( include_str!( "../../tests/alike/picks.json" ) ).unwrap();
		let all = |name: &str| file[ name ].as_array().unwrap().clone();
		let id = |value: &Value| value.as_str().map( |text| text.parse::<Uuid>().unwrap() );
		for case in all( "read" ) {
			let got = Pick::read( &write( &case[ "pick" ] , Some( "before" ) ) );
			let got = got.map_or_else( Wrong::as_str , |_| "good" );
			assert_eq!( got , case[ "want" ] , "{}" , case[ "about" ] );
		}
		for case in all( "follows" ) {
			let before = case.get( "before" ).map( |row| write( row , Some( "before" ) ) );
			let old = before.as_deref().map( |text| ( Pick::read( text ).unwrap() , text ) );
			let pick = Pick::read( &write( &case[ "pick" ] , before.as_deref() ) ).unwrap();
			let got = pick.follows( old.as_ref().map( |( pick , text )| ( pick , *text ) ) );
			let got = got.map_or_else( Wrong::as_str , |()| "good" );
			assert_eq!( got , case[ "want" ] , "{}" , case[ "about" ] );
		}
		let word = |value: Value| value.as_str().unwrap().to_owned();
		let mut count = 0;
		for case in all( "counts" ) {
			let pick = Pick::read( &write( &case[ "pick" ] , None ) ).unwrap();
			let got = pick.counts( id( &case[ "instance" ] ).unwrap() , id( &case[ "person" ] ) );
			let got = [
				word( json!( got.host_access ) ) ,
				word( json!( got.key_access ) ) ,
				word( json!( got.owner_recovery ) ) ,
				word( json!( got.show_recovery ) ) ,
			];
			assert_eq!( got.join( " " ) , case[ "want" ] , "{}" , case[ "about" ] );
			count += 1;
		}
		// Every level or none for each of the three places, and each detail in each of them.
		assert!( count >= 48 , "{count} cases" );
	}

	#[ test ]
	fn nothing_picked_is_balanced() {
		let pick = Pick::read( &write( &json!( {} ) , None ) ).unwrap();
		assert_eq!( pick.counts( Uuid::random() , Some( Uuid::random() ) ) , Counts::default() );
	}
}
