//! What one version of a list says, and what follows from it. `shell/js/lists.js` has the same
//! rules, and `tests/alike/lists.json` checks both.

use std::collections::BTreeSet;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use jiff::Timestamp;
use serde::{ Deserialize , Deserializer , Serialize };

use crate::encryption::{ BOX_PUBLIC_SIZE , KEY_SIZE , Uuid , hash_text };

/// How many people and groups can be on one list.
pub const MOST_MEMBERS: usize = 1000;

/// The largest number that a browser can count with.
const MOST: u64 = ( 1 << 53 ) - 1;

/// What a member may do with the docs. Each can do everything that the ones before it can.
#[ derive( Clone , Copy , Debug , PartialEq , Eq , PartialOrd , Ord , Serialize , Deserialize ) ]
#[ serde( rename_all = "lowercase" ) ]
pub enum Can {
	Read ,
	/// Only put something at the end of the lists in a doc, and make docs.
	Add ,
	/// Deleting too.
	Change ,
}

impl Can {
	#[ must_use ]
	pub const fn as_str( self ) -> &'static str {
		match self {
			Self::Read => "read" ,
			Self::Add => "add" ,
			Self::Change => "change" ,
		}
	}

	#[ must_use ]
	pub fn read( word: &str ) -> Option<Self> {
		[ Self::Read , Self::Add , Self::Change ].into_iter().find( |can| can.as_str() == word )
	}
}

#[ derive( Clone , Copy , Debug , PartialEq , Eq , Deserialize ) ]
#[ serde( rename_all = "lowercase" ) ]
pub enum Kind {
	/// That of one doc.
	List ,
	/// One with a name, for any number of docs.
	Group ,
}

/// What a member is.
#[ derive( Clone , Copy , Debug , PartialEq , Eq , PartialOrd , Ord , Hash ) ]
pub enum Who {
	Account( Uuid ) ,
	Group( Uuid ) ,
}

#[ derive( Clone , Debug , PartialEq , Eq , Deserialize ) ]
#[ serde( deny_unknown_fields ) ]
pub struct Member {
	#[ serde( default ) ]
	account: Option<Uuid> ,
	#[ serde( default ) ]
	group: Option<Uuid> ,
	pub can: Can ,
	/// Whether they may change the list.
	#[ serde( default ) ]
	pub manages: bool ,
	/// When their right ends.
	#[ serde( default , deserialize_with = "read_time" ) ]
	pub until: Option<Timestamp> ,
}

/// What the text says of the list's secret, so that nobody can pass off another one.
#[ derive( Clone , Debug , PartialEq , Eq , Deserialize ) ]
#[ serde( deny_unknown_fields ) ]
pub struct Secret {
	pub number: u64 ,
	/// A subkey of it, in Base64url.
	pub check: String ,
	/// The public key that belongs to it, in Base64url.
	#[ serde( rename = "box" ) ]
	pub seal: String ,
}

/// One version of a list. What is kept, sent and signed is always its exact text.
#[ derive( Clone , Debug , PartialEq , Eq , Deserialize ) ]
#[ serde( deny_unknown_fields ) ]
pub struct List {
	pub id: Uuid ,
	pub kind: Kind ,
	pub number: u64 ,
	/// The hash of the text of the version before. The first one has none.
	#[ serde( default ) ]
	pub previous: Option<String> ,
	pub secret: Secret ,
	pub members: Vec<Member> ,
}

/// What someone may do with the docs of a list.
#[ derive( Clone , Copy , Debug , PartialEq , Eq ) ]
pub struct Rights {
	pub can: Can ,
	pub manages: bool ,
}

/// Why a version is refused.
#[ derive( Clone , Copy , Debug , PartialEq , Eq ) ]
pub enum Wrong {
	/// Someone else was first, so this one has to start over from what is there now.
	TooLate ,
	/// Whoever signed it may not do that.
	NotAllowed ,
	/// Nobody could change the list any more.
	NoManager ,
	/// With what is wrong, for a person.
	Text( &'static str ) ,
}

/// A time is always written the same way, to the second.
pub( crate ) fn read_time<'de , D: Deserializer<'de>>( from: D ) -> Result<Option<Timestamp> , D::Error> {
	use serde::de::Error as _;
	let time = parse_time( &String::deserialize( from )? );
	time.map( Some ).ok_or_else( || D::Error::custom( "a time is written in another way" ) )
}

pub( crate ) fn parse_time( text: &str ) -> Option<Timestamp> {
	let time: Timestamp = text.parse().ok()?;
	( time.to_string() == text && text.len() == "2027-01-31T23:00:00Z".len() ).then_some( time )
}

fn is_bytes( text: &str , size: usize ) -> bool {
	URL_SAFE_NO_PAD.decode( text ).is_ok_and( |raw| raw.len() == size )
}

impl Member {
	/// What everything under a group comes to, as if a list had the group on it.
	#[ must_use ]
	pub const fn group( id: Uuid , can: Can ) -> Self {
		Self { account: None , group: Some( id ) , can , manages: false , until: None }
	}

	/// Who it is. `List::read` saw that it is one of the two.
	#[ must_use ]
	pub fn who( &self ) -> Option<Who> {
		match ( self.account , self.group ) {
			( Some( id ) , None ) => Some( Who::Account( id ) ) ,
			( None , Some( id ) ) => Some( Who::Group( id ) ) ,
			_ => None ,
		}
	}

	#[ must_use ]
	pub fn is_over( &self , now: Timestamp ) -> bool {
		self.until.is_some_and( |until| until <= now )
	}
}

impl List {
	/// Reads a version and checks everything that it says about itself.
	///
	/// # Errors
	///
	/// If anything in it is not right.
	pub fn read( text: &str ) -> Result<Self , Wrong> {
		let list: Self =
			serde_json::from_str( text ).map_err( |_| Wrong::Text( "This is no list." ) )?;
		if ![ list.number , list.secret.number ].iter().all( |one| ( 1..=MOST ).contains( one ) )
			|| list.secret.number > list.number
			|| list.previous.is_some() != ( list.number > 1 )
		{
			return Err( Wrong::Text( "The numbers of the list are not right." ) );
		}
		if !is_bytes( &list.secret.check , KEY_SIZE )
			|| !is_bytes( &list.secret.seal , BOX_PUBLIC_SIZE )
		{
			return Err( Wrong::Text( "The keys of the list are not good." ) );
		}
		if list.members.len() > MOST_MEMBERS {
			return Err( Wrong::Text( "Too many are on the list." ) );
		}
		let mut seen = BTreeSet::new();
		for member in &list.members {
			let who = member.who().ok_or( Wrong::Text( "A member is a person or a group." ) )?;
			if !seen.insert( who ) {
				return Err( Wrong::Text( "Someone is on the list twice." ) );
			}
			let is_group = matches!( who , Who::Group( _ ) );
			if is_group && list.kind == Kind::Group {
				return Err( Wrong::Text( "A group cannot have a group in it." ) );
			}
			// What a manager signed holds for as long as the list is there.
			if member.manages
				&& ( is_group || member.until.is_some() || member.can != Can::Change )
			{
				return Err( Wrong::Text(
					"Only a person who can change everything manages a list." ,
				) );
			}
		}
		if !list.members.iter().any( |member| member.manages ) {
			return Err( Wrong::NoManager );
		}
		Ok( list )
	}

	#[ must_use ]
	pub fn is_on( &self , who: Who ) -> bool {
		self.member( who ).is_some()
	}

	/// Whether an account is on it by itself.
	#[ must_use ]
	pub fn has( &self , account: Uuid ) -> bool {
		self.is_on( Who::Account( account ) )
	}

	/// The accounts on it, without those in its groups.
	pub fn accounts( &self ) -> impl Iterator<Item = Uuid> {
		self.members.iter().filter_map( |member| member.account )
	}

	pub fn groups( &self ) -> impl Iterator<Item = Uuid> {
		self.members.iter().filter_map( |member| member.group )
	}

	/// When the next right ends that is not over yet.
	#[ must_use ]
	pub fn next_end( &self , now: Timestamp ) -> Option<Timestamp> {
		self.members.iter().filter_map( |member| member.until ).filter( |until| *until > now ).min()
	}

	fn member( &self , who: Who ) -> Option<&Member> {
		self.members.iter().find( |member| member.who() == Some( who ) )
	}

	/// What a member may do, unless that is over.
	#[ must_use ]
	pub fn what_can( &self , who: Who , now: Timestamp ) -> Option<Can> {
		self.member( who ).filter( |member| !member.is_over( now ) ).map( |member| member.can )
	}

	#[ must_use ]
	pub fn is_managed_by( &self , account: Uuid ) -> bool {
		self.member( Who::Account( account ) ).is_some_and( |member| member.manages )
	}

	/// Whether an account takes itself off with this version, and changes nothing else.
	#[ must_use ]
	pub fn is_leaving( &self , before: &Self , account: Uuid ) -> bool {
		let own = Some( Who::Account( account ) );
		let rest = before.members.iter().filter( |member| member.who() != own );
		self.secret == before.secret
			&& before.members.len() == self.members.len() + 1
			&& self.members.iter().eq( rest )
	}

	/// Whether nothing is new but that one of its people manages it.
	fn is_handed_on( &self , before: &Self ) -> bool {
		let mut pairs = self.members.iter().zip( &before.members ).filter( |( new , old )| new != old );
		let ( first , more ) = ( pairs.next() , pairs.next() );
		self.secret == before.secret
			&& self.members.len() == before.members.len()
			&& more.is_none()
			&& first.is_some_and( |( new , old )| new.who() == old.who() && new.manages )
	}

	/// Checks that this version can come right after the one before, if `signer` signed it. The
	/// signature itself is checked elsewhere. An account of the owner can give a list to one of its
	/// people, for when nobody is left who manages it. Only the host knows whether that is so.
	///
	/// # Errors
	///
	/// If it cannot.
	pub fn follows(
		&self ,
		before: Option<( &Self , &str )> ,
		signer: Uuid ,
		is_owner: bool ,
	) -> Result<() , Wrong> {
		let Some( ( before , text ) ) = before else {
			return match self.number {
				1 if self.is_managed_by( signer ) => Ok( () ) ,
				1 => Err( Wrong::NotAllowed ) ,
				_ => Err( Wrong::Text( "The first version is not number 1." ) ) ,
			};
		};
		if self.number <= before.number {
			return Err( Wrong::TooLate );
		}
		if self.number != before.number + 1
			|| self.previous.as_ref() != Some( &hash_text( text ) )
			|| ( self.id , self.kind ) != ( before.id , before.kind )
		{
			return Err( Wrong::Text( "The list does not follow the one before." ) );
		}
		let ( new , old ) = ( &self.secret , &before.secret );
		let is_new =
			new.number == old.number + 1 && new.check != old.check && new.seal != old.seal;
		if new != old && !is_new {
			return Err( Wrong::Text( "The secret does not follow the one before." ) );
		}
		let may = before.is_managed_by( signer )
			|| self.is_leaving( before , signer )
			|| is_owner && self.is_handed_on( before );
		if may { Ok( () ) } else { Err( Wrong::NotAllowed ) }
	}

	/// Whether someone who had the secret of the version before is not on this one, and could still
	/// open what is written.
	#[ must_use ]
	pub fn needs_new_secret( &self , before: &Self ) -> bool {
		let is_gone =
			|member: &Member| member.who().is_some_and( |who| self.member( who ).is_none() );
		self.secret == before.secret && before.members.iter().any( is_gone )
	}

	/// What an account may do now. `group` gives a group that is on the list. Whoever is on it in
	/// two ways has the greater right, and nobody has more through a group than they have in it.
	pub fn rights<'a>(
		&self ,
		account: Uuid ,
		now: Timestamp ,
		mut group: impl FnMut( Uuid ) -> Option<&'a Self> ,
	) -> Option<Rights> {
		let mut found: Option<Rights> = None;
		for member in self.members.iter().filter( |member| !member.is_over( now ) ) {
			let can = match member.who() {
				Some( Who::Account( id ) ) if id == account => Some( member.can ) ,
				Some( Who::Group( id ) ) => group( id )
					.and_then( |group| group.member( Who::Account( account ) ) )
					.filter( |own| !own.is_over( now ) )
					.map( |own| own.can.min( member.can ) ) ,
				_ => None ,
			};
			let Some( can ) = can else { continue };
			let before = found.unwrap_or( Rights { can , manages: false } );
			found = Some( Rights {
				can: before.can.max( can ) ,
				manages: before.manages || member.manages ,
			} );
		}
		found
	}
}

#[ cfg( test ) ]
mod tests {
	use std::collections::HashMap;

	use serde_json::Value;

	use super::*;

	fn show( wrong: Wrong ) -> &'static str {
		match wrong {
			Wrong::TooLate => "too_late" ,
			Wrong::NotAllowed => "not_allowed" ,
			Wrong::NoManager => "no_manager" ,
			Wrong::Text( _ ) => "bad" ,
		}
	}

	/// Writes a short row of the cases as the text of a list. The browser test does the same.
	fn write( row: &Value , before: Option<&str> ) -> String {
		let mut list = serde_json::json!( {
			"id": "80818283-8485-8687-8889-8a8b8c8d8e8f" , "kind": "list" , "number": 1 ,
			"secret": { "number": 1 } , "members": [] ,
		} );
		for ( name , value ) in row.as_object().unwrap() {
			list[ name ] = value.clone();
		}
		let number = list[ "secret" ][ "number" ].as_u64().unwrap_or( 0 );
		let byte = u8::try_from( number % 256 ).unwrap();
		for ( name , size ) in [ ( "check" , KEY_SIZE ) , ( "box" , BOX_PUBLIC_SIZE ) ] {
			if list[ "secret" ].get( name ).is_none() {
				list[ "secret" ][ name ] = URL_SAFE_NO_PAD.encode( vec![ byte; size ] ).into();
			}
		}
		let is_later = list[ "number" ].as_u64().is_some_and( |number| number > 1 );
		if let Some( before ) = before.filter( |_| is_later && list.get( "previous" ).is_none() ) {
			list[ "previous" ] = hash_text( before ).into();
		}
		list.to_string()
	}

	#[ test ]
	fn lists_are_as_the_cases_say() {
		let file: Value =
			serde_json::from_str( include_str!( "../../tests/alike/lists.json" ) ).unwrap();
		let all = |name: &str| file[ name ].as_array().unwrap().clone();
		let id = |value: &Value| value.as_str().unwrap().parse::<Uuid>().unwrap();
		for case in all( "read" ) {
			let text = write( &case[ "list" ] , Some( "before" ) );
			let got = List::read( &text ).map_or_else( show , |_| "good" );
			assert_eq!( got , case[ "want" ] , "{}" , case[ "about" ] );
		}
		for case in all( "follows" ) {
			let before = case.get( "before" ).map( |row| write( row , None ) );
			let text = write( &case[ "list" ] , before.as_deref() );
			let old = before.as_deref().map( |text| ( List::read( text ).unwrap() , text ) );
			let list = List::read( &text ).unwrap();
			let old = old.as_ref().map( |( list , text )| ( list , *text ) );
			let is_owner = case.get( "owner" ).is_some();
			let got = list.follows( old , id( &case[ "signer" ] ) , is_owner );
			let got = got.map_or_else( show , |()| "good" );
			assert_eq!( got , case[ "want" ] , "{}" , case[ "about" ] );
			if let ( Some( ( old , _ ) ) , Some( due ) ) = ( old , case.get( "due" ) ) {
				assert_eq!( list.needs_new_secret( old ) , *due , "{}" , case[ "about" ] );
			}
		}
		for case in all( "rights" ) {
			let list = List::read( &write( &case[ "list" ] , None ) ).unwrap();
			let mut groups = HashMap::new();
			for row in case[ "groups" ].as_array().into_iter().flatten() {
				let group = List::read( &write( row , None ) ).unwrap();
				groups.insert( group.id , group );
			}
			let now = case[ "now" ].as_str().unwrap().parse().unwrap();
			for ( account , want ) in case[ "want" ].as_object().unwrap() {
				let account = account.parse().unwrap();
				let got = list.rights( account , now , |id| groups.get( &id ) );
				let got = got.map( |got| {
					let manages = if got.manages { " manages" } else { "" };
					Value::from( format!( "{}{manages}" , got.can.as_str() ) )
				} );
				assert_eq!( got.unwrap_or_default() , *want , "{} {account}" , case[ "about" ] );
			}
		}
	}
}
