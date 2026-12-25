use std::collections::BTreeSet;

use jiff::Timestamp;
use serde::{ Deserialize , Serialize };

use super::read_sign_key;
use crate::encryption::{ BadSignature , SignPublicKey , Statement , Uuid , hash_text };
use crate::names;

/// What can open the owner secret.
#[ derive( Clone , Copy , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
#[ serde( rename_all = "lowercase" ) ]
pub( super ) enum HolderKind {
	/// One signed-in browser. Its ID is the one of its session.
	Device ,
	Passkey ,
	Recovery ,
}

/// One line of the list.
#[ derive( Clone , Debug , Deserialize ) ]
#[ serde( deny_unknown_fields ) ]
pub( super ) struct Holder {
	pub id: Uuid ,
	pub kind: HolderKind ,
	pub name: String ,
	/// The fingerprint of the key to seal to.
	#[ serde( rename = "box" ) ]
	pub seal: String ,
	/// The whole public key, in base64url.
	pub sign: String ,
	/// Only read to see that it is a time.
	#[ serde( rename = "added" ) ]
	pub _added: Timestamp ,
}

/// One version of who holds the owner key. The owner's browser writes it, and what is
/// kept, sent and signed is always its exact text.
#[ derive( Clone , Debug , Deserialize ) ]
#[ serde( deny_unknown_fields ) ]
pub( super ) struct List {
	pub number: u64 ,
	/// The hash of the text of the version before. The first one has none.
	pub previous: Option<String> ,
	/// It goes up by one whenever there is a new owner secret.
	pub key_number: u64 ,
	/// The owner's public key, in base64url.
	pub sign: String ,
	pub holders: Vec<Holder> ,
}

/// A version as it is kept.
#[ derive( Clone , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
pub( super ) struct Version {
	pub text: String ,
	/// In base64url.
	pub signature: String ,
}

/// Why a list is refused.
#[ derive( Clone , Copy , Debug , PartialEq , Eq ) ]
pub( super ) enum Wrong {
	/// Another device was first, so this one has to start over from what is there now.
	TooLate ,
	Signature ,
	/// With what is wrong, for a person.
	List( &'static str ) ,
}

impl From<BadSignature> for Wrong {
	fn from( _: BadSignature ) -> Self {
		Self::Signature
	}
}

impl List {
	/// Reads a list and checks everything that it says about itself.
	pub fn read( text: &str ) -> Result<Self , Wrong> {
		let list: Self = serde_json::from_str( text )
			.map_err( |_| Wrong::List( "This is no list of devices." ) )?;
		list.signer()?;
		let ids: BTreeSet<_> = list.holders.iter().map( |holder| holder.id ).collect();
		let boxes: BTreeSet<_> = list.holders.iter().map( |holder| &holder.seal ).collect();
		let signs: BTreeSet<_> = list.holders.iter().map( |holder| &holder.sign ).collect();
		// Nobody can so pass off a line of their own as the one of another device.
		if [ ids.len() , boxes.len() , signs.len() ] != [ list.holders.len(); 3 ] {
			return Err( Wrong::List( "Something is on the list twice." ) );
		}
		if list.holders.iter().filter( |holder| holder.kind == HolderKind::Recovery ).count() != 1 {
			return Err( Wrong::List( "There has to be one recovery key." ) );
		}
		if list
			.holders
			.iter()
			.any( |holder| names::clean( &holder.name ).as_ref() != Some( &holder.name ) )
		{
			return Err( Wrong::List( "A name on the list is not good." ) );
		}
		Ok( list )
	}

	/// The owner's key.
	pub fn signer( &self ) -> Result<SignPublicKey , Wrong> {
		read_sign_key( &self.sign ).ok_or( Wrong::List( "The owner's key is not good." ) )
	}

	/// Checks that this version comes right after the one before, or has the key with the number
	/// `first` if there is none. A new owner key
	/// counts only if the old one signed the list it is on.
	pub fn follows(
		&self ,
		before: Option<&Version> ,
		first: u64 ,
		text: &str ,
		signature: &[ u8 ] ,
	) -> Result<() , Wrong> {
		let statement = Statement::owner_list( text );
		let Some( before ) = before else {
			if ( self.number , self.key_number , &self.previous ) != ( 1 , first , &None ) {
				return Err( Wrong::List( "The first list is not number 1." ) );
			}
			return Ok( self.signer()?.check( &statement , signature )? );
		};
		let old = Self::read( &before.text )?;
		if self.number <= old.number {
			return Err( Wrong::TooLate );
		}
		if self.number != old.number + 1
			|| self.previous.as_ref() != Some( &hash_text( &before.text ) )
		{
			return Err( Wrong::List( "The list does not follow the one before." ) );
		}
		old.signer()?.check( &statement , signature )?;
		if self.key_number != old.key_number + u64::from( self.sign != old.sign ) {
			return Err( Wrong::List( "The number of the owner key is not right." ) );
		}
		Ok( () )
	}

	pub fn holder( &self , id: Uuid ) -> Option<&Holder> {
		self.holders.iter().find( |holder| holder.id == id )
	}
}
