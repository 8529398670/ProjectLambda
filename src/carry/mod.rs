//! Carries docs from one place to another, and keeps where everything went.

pub( crate ) mod groups;
pub( crate ) mod journal;
mod merge;
mod merging;
pub( crate ) mod mirrors;
pub( crate ) mod offers;
mod turns;
mod union;
mod verbs;
pub( crate ) mod went;

pub use journal::Carrying;
#[ cfg( test ) ]
pub( crate ) use journal::State;
pub( crate ) use journal::{ newest_of , renew_keys , whose_new };
pub( crate ) use mirrors::{ forget_account as forget_mirrors , pause_all as pause_mirrors };
pub( crate ) use offers::{ forget_account as forget_offers , offer_all };
pub( crate ) use union::{ has_taken , returned_to };
#[ cfg( test ) ]
pub( crate ) use verbs::NOTED;

use serde::{ Deserialize , Serialize };

use crate::encryption::Uuid;
use crate::json::Json;

/// Where a state of a doc, or a note about it, was signed, if the doc was carried since. Its bytes
/// are those from there, so its signature and its key only fit that place. The list that it was
/// under says so by itself.
#[ derive( Clone , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
pub struct SignedIn {
	pub instance: Uuid ,
	pub collection: Uuid ,
	/// Whose key signed it there.
	pub account: Uuid ,
	/// The ID that the doc had, if that was taken in the new place.
	#[ serde( default , skip_serializing_if = "Option::is_none" ) ]
	pub id: Option<String> ,
}

impl SignedIn {
	pub fn to_json( &self ) -> Json {
		let id = self.id.as_ref().map( |id| ( "id" , id.as_str().into() ) );
		let parts = [
			( "instance" , self.instance.into() ) ,
			( "collection" , self.collection.into() ) ,
			( "account" , self.account.into() ) ,
		];
		Json::object( parts.into_iter().chain( id ) )
	}
}
