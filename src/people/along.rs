//! Who an export belongs to, so that a new host can have the same people.

use std::collections::BTreeMap;

use anyhow::Result;
use serde::{ Deserialize , Serialize };

use super::leaving::Gone;
use super::{ Account , Person , find_owner , read_person };
use crate::encryption::Uuid;
use crate::owner::Whose;
use crate::store::{
	ACCOUNT_KEYS , ACCOUNT_PUBLIC , ACCOUNTS , Bucket , GONE_ACCOUNTS , HOLDERS , KNOWN_PEOPLE ,
	OWNER_RECOVERY , PEOPLE , PERSON_HOLDERS , PERSON_KEYS , PERSON_LISTS , PERSON_PUBLIC ,
	PERSON_RECOVERY , Tx , VOUCHERS ,
};

/// The owner, and the accounts of one instance.
#[ derive( Clone , Debug , Serialize , Deserialize ) ]
pub struct Along {
	/// There is none before setup.
	person: Option<( Uuid , String )> ,
	pub( super ) accounts: Vec<( Uuid , Account )> ,
	/// The accounts that were removed there. Docs can still be of them.
	#[ serde( default ) ]
	pub( super ) gone: Vec<( Uuid , Gone )> ,
	/// Everybody else who has one of all these, with their names.
	#[ serde( default ) ]
	pub( super ) others: Vec<( Uuid , String )> ,
	/// The person whose docs alone are in it, if it is a file for one. Of everybody else it has only
	/// what their signatures are checked with.
	#[ serde( default ) ]
	only: Option<Uuid> ,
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
	let mut gone = tx.all::<Gone>( GONE_ACCOUNTS )?;
	gone.retain( |( _ , gone )| gone.account.instance == instance );
	for ( _ , gone ) in &gone {
		let person = gone.account.person;
		let found: Option<Person> = tx.get( PEOPLE , person.as_bytes() )?;
		if let Some( found ) = found.filter( |found| !found.owner ) {
			others.insert( person.0 , ( person , found.name ) );
		}
	}
	let gone = gone.into_iter().map( |( place , gone )| Ok( ( Uuid::from_slice( &place )? , gone ) ) );
	let others = others.into_values().collect();
	Ok( Along { person , accounts , gone: gone.collect::<Result<_>>()? , others , only: None } )
}

/// The UUIDs of the accounts of an instance, also of those that were removed.
pub( crate ) fn accounts_in( tx: &Tx , instance: Uuid ) -> Result<Vec<Uuid>> {
	Ok( along( tx , instance )?.accounts().collect() )
}

/// Only those that are there now.
pub( crate ) fn current_accounts_in( tx: &Tx , instance: Uuid ) -> Result<Vec<Uuid>> {
	Ok( along( tx , instance )?.accounts.iter().map( |( id , _ )| *id ).collect() )
}

impl Along {
	/// Whether a record about the people belongs to it. Those of accounts and of everybody but the
	/// owner start with these.
	pub( crate ) fn has( &self , bucket: Bucket , place: &[ u8 ] ) -> bool {
		if let Some( only ) = self.only {
			let is_owner = self.person.as_ref().is_some_and( |( id , _ )| *id == only );
			let is_own = match bucket {
				HOLDERS | OWNER_RECOVERY => is_owner ,
				ACCOUNT_KEYS => self
					.all()
					.any( |( id , one )| one.person == only && place.starts_with( id.as_bytes() ) ) ,
				PERSON_KEYS | PERSON_HOLDERS | PERSON_RECOVERY | KNOWN_PEOPLE | VOUCHERS => {
					place.starts_with( only.as_bytes() )
				}
				_ => true ,
			};
			if !is_own {
				return false;
			}
		}
		let of_account =
			|place: &[ u8 ]| self.accounts().any( |id| place.starts_with( id.as_bytes() ) );
		let of_other = || self.others.iter().any( |( id , _ )| place.starts_with( id.as_bytes() ) );
		match bucket {
			ACCOUNT_KEYS | ACCOUNT_PUBLIC => of_account( place ) ,
			PERSON_KEYS => of_other() && place.get( 16.. ).is_some_and( of_account ) ,
			PERSON_LISTS | PERSON_HOLDERS | PERSON_RECOVERY | PERSON_PUBLIC | KNOWN_PEOPLE
			| VOUCHERS => of_other() ,
			_ => true ,
		}
	}

	/// The same for a file with the docs of one person. It says nothing of the others.
	pub( crate ) fn only( mut self , person: Uuid ) -> Self {
		let is_other = |id: Uuid| id != person;
		for ( id , name ) in self.person.iter_mut().chain( &mut self.others ) {
			if is_other( *id ) {
				name.clear();
			}
		}
		let gone = self.gone.iter_mut().map( |( _ , gone )| &mut gone.account );
		for account in self.accounts.iter_mut().map( |( _ , account )| account ).chain( gone ) {
			if is_other( account.person ) {
				*account = Account::new(
					account.person ,
					account.instance ,
					String::new() ,
					String::new() ,
				);
			}
		}
		self.only = Some( person );
		self
	}

	/// Whose account it is, for `signers`.
	pub( crate ) fn person_of( &self , account: Uuid ) -> Whose {
		let person = self.all().find( |( id , _ )| *id == account ).map( |( _ , found )| found.person );
		let is_other = |person: &Uuid| self.others.iter().any( |( id , _ )| id == person );
		person.filter( is_other ).map_or( Whose::Owner , Whose::Person )
	}

	/// Every account, with the name of whoever has it.
	pub( crate ) fn names( &self ) -> Vec<( Uuid , &str )> {
		let owner = self.person.as_ref().map( |( _ , name )| name.as_str() );
		let name = |person: Uuid| {
			let other = self.others.iter().find( |( id , _ )| *id == person );
			other.map( |( _ , name )| name.as_str() ).or( owner ).unwrap_or_default()
		};
		self.all().map( |( id , account )| ( id , name( account.person ) ) ).collect()
	}

	pub( crate ) fn accounts( &self ) -> impl Iterator<Item = Uuid> {
		self.all().map( |( id , _ )| id )
	}

	fn all( &self ) -> impl Iterator<Item = ( Uuid , &Account )> {
		let gone = self.gone.iter().map( |( id , gone )| ( *id , &gone.account ) );
		self.accounts.iter().map( |( id , account )| ( *id , account ) ).chain( gone )
	}

	/// The owner, with their name.
	pub( super ) fn owner( &self ) -> Option<&( Uuid , String )> {
		self.person.as_ref()
	}

	pub( crate ) fn has_account( &self , id: Uuid ) -> bool {
		self.accounts().any( |own| own == id )
	}
}
