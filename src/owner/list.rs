use std::collections::BTreeSet;

use jiff::Timestamp;
use serde::{ Deserialize , Serialize };

use super::{ Whose , read_sign_key };
use crate::encryption::{ BadSignature , SignPublicKey , Statement , Uuid , hash_text };
use crate::names;

/// What can open the secret of the owner, or of another person.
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

/// What a person's devices know the owner's key by: the hash of the text in `OWNER_RECOVERY`
/// with that number.
#[ derive( Clone , Debug , PartialEq , Eq , Deserialize ) ]
#[ serde( deny_unknown_fields ) ]
pub( super ) struct Known {
	pub number: u64 ,
	pub hash: String ,
}

/// One version of who holds a secret: the owner key, or the one of another person. A browser
/// of theirs writes it, and what is kept, sent and signed is always its exact text.
#[ derive( Clone , Debug , Deserialize ) ]
#[ serde( deny_unknown_fields ) ]
pub( super ) struct List {
	/// Whose it is. The owner's does not say it.
	#[ serde( default ) ]
	pub person: Option<Uuid> ,
	/// It is there exactly if `person` is.
	#[ serde( default ) ]
	pub owner: Option<Known> ,
	pub number: u64 ,
	/// The hash of the text of the version before. The first one has none.
	pub previous: Option<String> ,
	/// It goes up by one whenever there is a new secret.
	pub key_number: u64 ,
	/// Their public key, in base64url.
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
	pub fn read( text: &str , whose: Whose ) -> Result<Self , Wrong> {
		let list: Self = serde_json::from_str( text )
			.map_err( |_| Wrong::List( "This is no list of devices." ) )?;
		if list.person != whose.person() || list.owner.is_some() != list.person.is_some() {
			return Err( Wrong::List( "This is the list of somebody else." ) );
		}
		list.signer()?;
		let ids: BTreeSet<_> = list.holders.iter().map( |holder| holder.id ).collect();
		let boxes: BTreeSet<_> = list.holders.iter().map( |holder| &holder.seal ).collect();
		let signs: BTreeSet<_> = list.holders.iter().map( |holder| &holder.sign ).collect();
		// Nobody can so pass off a line of their own as the one of another device.
		if [ ids.len() , boxes.len() , signs.len() ] != [ list.holders.len(); 3 ] {
			return Err( Wrong::List( "Something is on the list twice." ) );
		}
		// The owner can help everybody else.
		let recovery =
			list.holders.iter().filter( |holder| holder.kind == HolderKind::Recovery ).count();
		if recovery > 1 || recovery == 0 && whose == Whose::Owner {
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

	/// The key of whoever it belongs to.
	pub fn signer( &self ) -> Result<SignPublicKey , Wrong> {
		read_sign_key( &self.sign ).ok_or( Wrong::List( "The key of the list is not good." ) )
	}

	/// Checks that this version comes right after the one before, or has the key with the number
	/// `first` if there is none. A new key counts only if the old one signed the list it is on.
	pub fn follows(
		&self ,
		before: Option<&Version> ,
		first: u64 ,
		text: &str ,
		signature: &[ u8 ] ,
	) -> Result<() , Wrong> {
		let whose = self.person.map_or( Whose::Owner , Whose::Person );
		let statement = match whose {
			Whose::Owner => Statement::owner_list( text ) ,
			Whose::Person( _ ) => Statement::person_list( text ) ,
		};
		let Some( before ) = before else {
			if ( self.number , self.key_number , &self.previous ) != ( 1 , first , &None ) {
				return Err( Wrong::List( "The first list is not number 1." ) );
			}
			return Ok( self.signer()?.check( &statement , signature )? );
		};
		let old = Self::read( &before.text , whose )?;
		if self.number <= old.number {
			return Err( Wrong::TooLate );
		}
		if self.number != old.number + 1
			|| self.previous.as_ref() != Some( &hash_text( &before.text ) )
		{
			return Err( Wrong::List( "The list does not follow the one before." ) );
		}
		old.signer()?.check( &statement , signature )?;
		// It can be more than one higher: when two people become one, their keys go on with a number that
		// neither of them had.
		let is_right = if self.sign == old.sign {
			self.key_number == old.key_number
		} else {
			self.key_number > old.key_number
		};
		if !is_right {
			return Err( Wrong::List( "The number of the key is not right." ) );
		}
		Ok( () )
	}

	pub fn holder( &self , id: Uuid ) -> Option<&Holder> {
		self.holders.iter().find( |holder| holder.id == id )
	}
}
