//! Who an export belongs to, so that a new host can have the same owner.

use anyhow::Result;
use serde::{ Deserialize , Serialize };

use super::{ Account , find_owner };
use crate::encryption::Uuid;
use crate::store::{ ACCOUNT_KEYS , ACCOUNT_PUBLIC , ACCOUNTS , Bucket , Tx };

/// The owner, and the accounts of one instance.
#[ derive( Clone , Debug , Serialize , Deserialize ) ]
pub struct Along {
	/// There is none before setup.
	person: Option<( Uuid , String )> ,
	pub( super ) accounts: Vec<( Uuid , Account )> ,
}

/// Reads them.
pub( crate ) fn along( tx: &Tx , instance: Uuid ) -> Result<Along> {
	let person = find_owner( tx )?.map( |( id , person )| ( id , person.name ) );
	let mut accounts = Vec::new();
	for ( place , account ) in tx.all::<Account>( ACCOUNTS )? {
		if account.instance == instance {
			accounts.push( ( Uuid::from_slice( &place )? , account ) );
		}
	}
	Ok( Along { person , accounts } )
}

/// The UUIDs of the accounts of an instance.
pub( crate ) fn accounts_in( tx: &Tx , instance: Uuid ) -> Result<Vec<Uuid>> {
	Ok( along( tx , instance )?.accounts().collect() )
}

impl Along {
	/// Whether a record about the owner belongs to it. Those of accounts start with these.
	pub( crate ) fn has( &self , bucket: Bucket , place: &[ u8 ] ) -> bool {
		![ ACCOUNT_KEYS , ACCOUNT_PUBLIC ].contains( &bucket )
			|| self.accounts.iter().any( |( id , _ )| place.starts_with( id.as_bytes() ) )
	}

	pub( crate ) fn accounts( &self ) -> impl Iterator<Item = Uuid> {
		self.accounts.iter().map( |( id , _ )| *id )
	}

	/// The owner, with their name.
	pub( super ) fn owner( &self ) -> Option<&( Uuid , String )> {
		self.person.as_ref()
	}

	pub( crate ) fn has_account( &self , id: Uuid ) -> bool {
		self.accounts.iter().any( |( own , _ )| *own == id )
	}
}
