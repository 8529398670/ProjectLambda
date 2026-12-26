//! Who an export belongs to, so that a new host can have the same people.

use std::collections::BTreeMap;

use anyhow::Result;
use serde::{ Deserialize , Serialize };

use super::{ Account , find_owner , read_person };
use crate::encryption::Uuid;
use crate::owner::Whose;
use crate::store::{
	ACCOUNT_KEYS , ACCOUNT_PUBLIC , ACCOUNTS , Bucket , PERSON_HOLDERS , PERSON_KEYS , PERSON_LISTS ,
	PERSON_RECOVERY , Tx , VOUCHERS ,
};

/// The owner, and the accounts of one instance.
#[ derive( Clone , Debug , Serialize , Deserialize ) ]
pub struct Along {
	/// There is none before setup.
	person: Option<( Uuid , String )> ,
	pub( super ) accounts: Vec<( Uuid , Account )> ,
	/// Everybody else who has one of these, with their names.
	#[ serde( default ) ]
	pub( super ) others: Vec<( Uuid , String )> ,
}

/// Reads them.
pub( crate ) fn along( tx: &Tx , instance: Uuid ) -> Result<Along> {
	let person = find_owner( tx )?.map( |( id , person )| ( id , person.name ) );
	let ( mut accounts , mut others ) = ( Vec::new() , BTreeMap::new() );
	for ( place , account ) in tx.all::<Account>( ACCOUNTS )? {
		if account.instance == instance {
			let found = read_person( tx , account.person )?;
			if !found.owner {
				others.insert( account.person.0 , ( account.person , found.name ) );
			}
			accounts.push( ( Uuid::from_slice( &place )? , account ) );
		}
	}
	Ok( Along { person , accounts , others: others.into_values().collect() } )
}

/// The UUIDs of the accounts of an instance.
pub( crate ) fn accounts_in( tx: &Tx , instance: Uuid ) -> Result<Vec<Uuid>> {
	Ok( along( tx , instance )?.accounts().collect() )
}

impl Along {
	/// Whether a record about the people belongs to it. Those of accounts and of everybody but the
	/// owner start with these.
	pub( crate ) fn has( &self , bucket: Bucket , place: &[ u8 ] ) -> bool {
		let of_account =
			|place: &[ u8 ]| self.accounts.iter().any( |( id , _ )| place.starts_with( id.as_bytes() ) );
		let of_other = || self.others.iter().any( |( id , _ )| place.starts_with( id.as_bytes() ) );
		match bucket {
			ACCOUNT_KEYS | ACCOUNT_PUBLIC => of_account( place ) ,
			PERSON_KEYS => of_other() && place.get( 16.. ).is_some_and( of_account ) ,
			PERSON_LISTS | PERSON_HOLDERS | PERSON_RECOVERY | VOUCHERS => of_other() ,
			_ => true ,
		}
	}

	/// Whose account it is, for `signers`.
	pub( crate ) fn person_of( &self , account: Uuid ) -> Whose {
		let found = self.accounts.iter().find( |( id , _ )| *id == account );
		let person = found.map( |( _ , account )| account.person );
		let is_other = |person: &Uuid| self.others.iter().any( |( id , _ )| id == person );
		person.filter( is_other ).map_or( Whose::Owner , Whose::Person )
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
