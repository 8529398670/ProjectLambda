//! Who can open an app in an instance. Without anything set, everybody there can.

use std::collections::BTreeSet;

use anyhow::Result;
use serde::{ Deserialize , Serialize };

use super::roles::Role;
use super::sessions::still_signed_in;
use super::{ Account , Member , People };
use crate::encryption::Uuid;
use crate::json::Json;
use crate::store::{ ACCOUNTS , APP_RIGHTS , Tx , WriteTx };
use crate::wire::{ Call , Failure , Input };

#[ derive( Clone , Debug , Default , PartialEq , Eq , Serialize , Deserialize ) ]
#[ serde( default ) ]
pub( super ) struct Rights {
	/// Whether only those in `people` can open it.
	is_limited: bool ,
	people: BTreeSet<Uuid> ,
	/// Who cannot, whatever the rest says.
	off: BTreeSet<Uuid> ,
}

impl Rights {
	/// Admins always can, or nobody could look what is wrong.
	fn lets( &self , account: Uuid , role: Role ) -> bool {
		role >= Role::Admin
			|| ( !self.off.contains( &account )
				&& ( !self.is_limited || self.people.contains( &account ) ) )
	}

	/// Takes an account out, and says whether it was in it.
	pub fn forget( &mut self , account: Uuid ) -> bool {
		let was_off = self.off.remove( &account );
		self.people.remove( &account ) || was_off
	}
}

fn place_of( app: Uuid , instance: Uuid ) -> Vec<u8> {
	[ app.as_bytes() , instance.as_bytes() ].concat()
}

fn rights_of( tx: &Tx , app: Uuid , instance: Uuid ) -> Result<Rights> {
	Ok( tx.get( APP_RIGHTS , &place_of( app , instance ) )?.unwrap_or_default() )
}

/// Forgets who can open the apps of an instance.
pub( super ) fn purge_rights( tx: &WriteTx , instance: Uuid ) -> Result<()> {
	for ( place , _ ) in tx.all::<Rights>( APP_RIGHTS )? {
		if place.ends_with( instance.as_bytes() ) {
			tx.delete( APP_RIGHTS , &place )?;
		}
	}
	Ok( () )
}

/// Reads a list of accounts, which all have to be in the instance.
fn read_accounts( tx: &Tx , input: &Input , name: &str , instance: Uuid ) -> Result<BTreeSet<Uuid>> {
	let mut found = BTreeSet::new();
	for text in input.optional_texts( name )?.unwrap_or_default() {
		let wrong = || Failure::bad_input( name , "One of these people is not here any more." );
		let id: Uuid = text.parse().map_err( |_| wrong() )?;
		let account: Option<Account> = tx.get( ACCOUNTS , id.as_bytes() )?;
		if account.is_none_or( |account| account.instance != instance ) {
			return Err( wrong().into() );
		}
		found.insert( id );
	}
	Ok( found )
}

impl People {
	/// Whether an account may open an app that its instance has.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn may_open( &self , member: &Member , app: Uuid ) -> Result<bool> {
		let rights = self.database.view( |tx| rights_of( tx , app , member.instance ) )?;
		Ok( rights.lets( member.id , Role::read( &member.role ) ) )
	}

	/// Shows who can open an app in an instance.
	pub( crate ) fn show_rights( &self , call: &Call , app: Uuid , instance: Uuid ) -> Result<Json> {
		let from = call.signed_in()?.person;
		self.database.view( |tx| {
			self.managing( tx , from , instance )?;
			let rights = rights_of( tx , app , instance )?;
			let list = |ids: &BTreeSet<Uuid>| ids.iter().map( |id| Json::from( *id ) ).collect();
			Ok( Json::object( [
				( "is_limited" , rights.is_limited.into() ) ,
				( "people" , Json::List( list( &rights.people ) ) ) ,
				( "off" , Json::List( list( &rights.off ) ) ) ,
			] ) )
		} )
	}

	/// Saves that. Whoever cannot open it any more is out at once.
	pub( crate ) fn save_rights(
		&self ,
		call: &Call ,
		app: Uuid ,
		instance: Uuid ,
		input: &Input ,
	) -> Result<()> {
		let from = call.signed_in()?;
		self.database.update( |tx| {
			still_signed_in( tx , from.session )?;
			self.managing( tx , from.person , instance )?;
			let rights = Rights {
				is_limited: input.flag( "is_limited" )? ,
				people: read_accounts( tx , input , "people" , instance )? ,
				off: read_accounts( tx , input , "off" , instance )? ,
			};
			let place = place_of( app , instance );
			if rights == Rights::default() {
				tx.delete( APP_RIGHTS , &place )
			} else {
				tx.put( APP_RIGHTS , &place , &rights )
			}
		} )?;
		self.end_lost( instance )
	}

	/// Ends what is open in the apps of an instance for those who may not open them any more.
	pub( crate ) fn end_lost( &self , instance: Uuid ) -> Result<()> {
		let ( accounts , rights ) = self
			.database
			.view( |tx| Ok( ( tx.all::<Account>( ACCOUNTS )? , tx.all::<Rights>( APP_RIGHTS )? ) ) )?;
		self.end_those( &|own , account , app| {
			let role = accounts.iter().find( |( place , _ )| place == account.as_bytes() );
			let place = place_of( app , instance );
			let rights = rights.iter().find( |( one , _ )| *one == place );
			own == instance
				&& role.zip( rights ).is_some_and( |( ( _ , one ) , ( _ , rights ) )| {
					!rights.lets( account , Role::read( &one.role ) )
				} )
		} )
	}
}
