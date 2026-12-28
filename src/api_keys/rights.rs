//! What an account signs for its API keys: one text for each key, with the collections that it can
//! open and change, and one with the hashes of all that count now. Every device checks a change by
//! a key against both. `shell/js/right.js` has the same rules, and `tests/alike/rights.json`
//! checks both.

use std::collections::{ BTreeMap , BTreeSet };

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{ Deserialize , Serialize };

use crate::encryption::{ BoxPublicKey , SignPublicKey , Uuid , hash_text };

/// How many rights an account can have, and how many collections one of them can name.
pub const MOST: usize = 1000;

/// The largest number that a browser can count with.
const LARGEST: u64 = ( 1 << 53 ) - 1;

/// What a right is for.
#[ derive( Clone , Copy , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
#[ serde( rename_all = "lowercase" ) ]
pub enum RightKind {
	Key ,
}

/// What a key can do in one collection.
#[ derive( Clone , Copy , Debug , PartialEq , Eq , PartialOrd , Ord , Serialize , Deserialize ) ]
#[ serde( rename_all = "lowercase" ) ]
pub enum May {
	Read ,
	Change ,
}

#[ derive( Clone , Copy , Debug , PartialEq , Eq , Deserialize ) ]
#[ serde( rename_all = "lowercase" ) ]
pub enum Every {
	All ,
}

/// The collections of a right.
#[ derive( Clone , Debug , PartialEq , Eq , Deserialize ) ]
#[ serde( untagged ) ]
pub enum Named {
	/// All of them, to read and change, also those to come.
	Every( Every ) ,
	These( BTreeMap<Uuid , May> ) ,
}

/// One right, as its exact text says.
#[ derive( Clone , Debug , PartialEq , Eq , Deserialize ) ]
#[ serde( deny_unknown_fields ) ]
pub struct Right {
	/// That of the API key.
	pub id: Uuid ,
	pub kind: RightKind ,
	pub account: Uuid ,
	/// What the changes are signed with: the public half, in Base64url.
	pub sign: String ,
	/// What browsers seal the keys of collections to.
	#[ serde( rename = "box" ) ]
	pub seal: String ,
	collections: Named ,
}

/// The rights of an account that count now, as the exact text says.
#[ derive( Clone , Debug , PartialEq , Eq , Deserialize ) ]
#[ serde( deny_unknown_fields ) ]
pub struct RightsList {
	pub account: Uuid ,
	pub number: u64 ,
	/// The hash of the text of the version before. The first one has none.
	#[ serde( deserialize_with = "Option::deserialize" ) ]
	pub previous: Option<String> ,
	/// The hash of the text of each, by its ID.
	pub rights: BTreeMap<Uuid , String> ,
}

/// The answer for a text that is not right.
#[ derive( Clone , Copy , Debug , PartialEq , Eq ) ]
pub enum Wrong {
	Text ,
	Keys ,
	Number ,
	TooMany ,
	/// It does not come right after the one before.
	Order ,
}

#[ cfg( test ) ]
impl Wrong {
	const fn as_str( self ) -> &'static str {
		match self {
			Self::Text => "text" ,
			Self::Keys => "keys" ,
			Self::Number => "number" ,
			Self::TooMany => "too_many" ,
			Self::Order => "order" ,
		}
	}
}

impl Right {
	/// # Errors
	///
	/// What is wrong with it.
	pub fn read( text: &str ) -> Result<Self , Wrong> {
		let right: Self = serde_json::from_str( text ).map_err( |_| Wrong::Text )?;
		if matches!( &right.collections , Named::These( all ) if all.len() > MOST ) {
			return Err( Wrong::TooMany );
		}
		if right.signer().is_none() || right.box_key().is_none() {
			return Err( Wrong::Keys );
		}
		Ok( right )
	}

	/// What the changes of the key are signed with.
	#[ must_use ]
	pub fn signer( &self ) -> Option<SignPublicKey> {
		SignPublicKey::read( &URL_SAFE_NO_PAD.decode( &self.sign ).ok()? ).ok()
	}

	/// What the keys of collections are sealed to.
	#[ must_use ]
	pub fn box_key( &self ) -> Option<BoxPublicKey> {
		BoxPublicKey::read( &URL_SAFE_NO_PAD.decode( &self.seal ).ok()? ).ok()
	}

	/// What the key may do in a collection, if it may do anything there.
	#[ must_use ]
	pub fn may( &self , collection: Uuid ) -> Option<May> {
		match &self.collections {
			Named::Every( _ ) => Some( May::Change ) ,
			Named::These( all ) => all.get( &collection ).copied() ,
		}
	}

	/// The collections that it names, unless it is for all of them.
	#[ must_use ]
	pub fn named( &self ) -> Option<BTreeSet<Uuid>> {
		match &self.collections {
			Named::Every( _ ) => None ,
			Named::These( all ) => Some( all.keys().copied().collect() ) ,
		}
	}
}

impl RightsList {
	/// # Errors
	///
	/// What is wrong with it.
	pub fn read( text: &str ) -> Result<Self , Wrong> {
		let list: Self = serde_json::from_str( text ).map_err( |_| Wrong::Text )?;
		if !( 1..=LARGEST ).contains( &list.number ) {
			return Err( Wrong::Number );
		}
		if list.previous.is_some() != ( list.number > 1 ) {
			return Err( Wrong::Order );
		}
		if list.rights.len() > MOST {
			return Err( Wrong::TooMany );
		}
		Ok( list )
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
				self.account == before.account
					&& self.number == before.number + 1
					&& self.previous.as_deref() == Some( &hash_text( text ) )
			}
		};
		if is_next { Ok( () ) } else { Err( Wrong::Order ) }
	}

	/// Whether a right with this text counts.
	#[ must_use ]
	pub fn has( &self , id: Uuid , text: &str ) -> bool {
		self.rights.get( &id ).is_some_and( |hash| *hash == hash_text( text ) )
	}
}

#[ cfg( test ) ]
mod tests {
	use serde_json::{ Value , json };

	use super::*;
	use crate::encryption::{ BoxKey , SignKey };

	const ACCOUNT: &str = "aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa";
	const KEY: &str = "11111111-1111-4111-8111-111111111111";

	/// The same text with what a case says, and with made-up entries in one field.
	fn write( mut usual: Value , case: &Value , ( field , many , one ): ( &str , &Value , &str ) ) -> String {
		for ( name , value ) in case.as_object().unwrap() {
			usual[ name ] = value.clone();
		}
		for at in 0..many.as_u64().unwrap_or( 0 ) {
			usual[ field ][ format!( "{at:08x}-0000-4000-8000-000000000000" ) ] = one.into();
		}
		usual.to_string()
	}

	fn list_of( case: &Value , many: &Value , before: Option<&str> ) -> String {
		let mut usual =
			json!( { "account": ACCOUNT , "number": 1 , "previous": null , "rights": {} } );
		let is_later = case[ "number" ].as_f64().is_some_and( |number| number > 1.0 );
		if let Some( before ) = before.filter( |_| is_later ) {
			usual[ "previous" ] = hash_text( before ).into();
		}
		write( usual , case , ( "rights" , many , "AAAA" ) )
	}

	#[ test ]
	fn rights_are_as_the_cases_say() {
		let file: Value =
			serde_json::from_str( include_str!( "../../tests/alike/rights.json" ) ).unwrap();
		let all = |name: &str| file[ name ].as_array().unwrap().clone();
		let sign = URL_SAFE_NO_PAD.encode( SignKey::random().public().as_bytes() );
		let seal = URL_SAFE_NO_PAD.encode( BoxKey::random().public().as_bytes() );
		let right_of = |case: &Value , many: &Value| {
			let usual = json!( {
				"id": KEY , "kind": "key" , "account": ACCOUNT , "sign": sign , "box": seal , "collections": {} ,
			});
			write( usual , case , ( "collections" , many , "read" ) )
		};
		for case in all( "read" ) {
			let got = Right::read( &right_of( &case[ "right" ] , &case[ "many" ] ) );
			let got = got.map_or_else( Wrong::as_str , |_| "good" );
			assert_eq!( got , case[ "want" ] , "{}" , case[ "about" ] );
		}
		for case in all( "lists" ) {
			let got = RightsList::read( &list_of( &case[ "right" ] , &case[ "many" ] , Some( "before" ) ) );
			let got = got.map_or_else( Wrong::as_str , |_| "good" );
			assert_eq!( got , case[ "want" ] , "{}" , case[ "about" ] );
		}
		for case in all( "follows" ) {
			let before =
				case.get( "before" ).map( |row| list_of( row , &Value::Null , Some( "before" ) ) );
			let old = before.as_deref().map( |text| ( RightsList::read( text ).unwrap() , text ) );
			let text =
				list_of( &case[ "list" ] , &Value::Null , before.as_deref().or( Some( "before" ) ) );
			let got = RightsList::read( &text ).unwrap();
			let got = got.follows( old.as_ref().map( |( list , text )| ( list , *text ) ) );
			let got = got.map_or_else( Wrong::as_str , |()| "good" );
			assert_eq!( got , case[ "want" ] , "{}" , case[ "about" ] );
		}
		for case in all( "may" ) {
			let text =
				right_of( &json!( { "collections": case[ "collections" ] } ) , &Value::Null );
			let right = Right::read( &text ).unwrap();
			let got = right.may( case[ "collection" ].as_str().unwrap().parse().unwrap() );
			let got = match got {
				Some( May::Read ) => "read" ,
				Some( May::Change ) => "change" ,
				None => "nothing" ,
			};
			assert_eq!( got , case[ "want" ] , "{}" , case[ "about" ] );
		}
	}
}
