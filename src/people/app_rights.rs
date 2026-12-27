//! Who can open an app in an instance. Without anything set, everybody there can.

use std::collections::BTreeSet;

use anyhow::Result;
use serde::{ Deserialize , Serialize };

use super::roles::Role;
use super::sessions::still_signed_in;
use super::{ Account , Member , People };
use crate::encryption::Uuid;
use crate::json::Json;
use crate::lists;
use crate::store::{ ACCOUNTS , APP_RIGHTS , Tx , WriteTx };
use crate::wire::{ Call , Failure , Input };

#[ derive( Clone , Debug , Default , PartialEq , Eq , Serialize , Deserialize ) ]
#[ serde( default ) ]
pub( super ) struct Rights {
	/// Whether only those in `people` can open it, and whoever is in one of `groups`.
	is_limited: bool ,
	people: BTreeSet<Uuid> ,
	groups: BTreeSet<Uuid> ,
	/// Who cannot, whatever the rest says.
	off: BTreeSet<Uuid> ,
}

impl Rights {
	/// Admins always can, or nobody could look what is wrong.
	fn lets(
		&self ,
		account: Uuid ,
		role: Role ,
		is_in: impl FnOnce( &BTreeSet<Uuid> ) -> Result<bool> ,
	) -> Result<bool> {
		if role >= Role::Admin {
			return Ok( true );
		}
		if self.off.contains( &account ) {
			return Ok( false );
		}
		if !self.is_limited || self.people.contains( &account ) {
			return Ok( true );
		}
		if self.groups.is_empty() { Ok( false ) } else { is_in( &self.groups ) }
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
	/// Reads UUIDs of groups, which all have to be in the instance.
	pub( super ) fn read_groups( &self , input: &Input , instance: Uuid ) -> Result<BTreeSet<Uuid>> {
		let Some( texts ) = input.optional_texts( "groups" )? else { return Ok( BTreeSet::new() ) };
		let there: BTreeSet<_> =
			self.groups_in( instance )?.into_iter().map( |( id , _ )| id ).collect();
		let mut found = BTreeSet::new();
		for text in texts {
			let id = text.parse().ok().filter( |id| there.contains( id ) );
			let gone =
				|| Failure::bad_input( "groups" , "One of these groups is not here any more." );
			found.insert( id.ok_or_else( gone )? );
		}
		Ok( found )
	}

	/// The groups of an instance that somebody made, with their names.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub( crate ) fn groups_in( &self , instance: Uuid ) -> Result<Vec<( Uuid , String )>> {
		let found = self.instance( instance );
		found.map_or( Ok( Vec::new() ) , |one| one.database.view( lists::made_groups ) )
	}

	fn is_in( &self , instance: Uuid , account: Uuid , groups: &BTreeSet<Uuid> ) -> Result<bool> {
		let Some( instance ) = self.instance( instance ) else { return Ok( false ) };
		let names: Vec<_> = groups.iter().map( Uuid::to_string ).collect();
		instance.database.view( |tx| lists::is_in_any( &lists::Sight::new( tx , account ) , &names ) )
	}

	/// Whether an account may open an app that its instance has.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn may_open( &self , member: &Member , app: Uuid ) -> Result<bool> {
		let rights = self.database.view( |tx| rights_of( tx , app , member.instance ) )?;
		rights.lets( member.id , Role::read( &member.role ) , |groups| {
			self.is_in( member.instance , member.id , groups )
		} )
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
				( "groups" , Json::List( list( &rights.groups ) ) ) ,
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
		let groups = self.read_groups( input , instance )?;
		self.database.update( |tx| {
			still_signed_in( tx , from.session )?;
			self.managing( tx , from.person , instance )?;
			let rights = Rights {
				is_limited: input.flag( "is_limited" )? ,
				people: read_accounts( tx , input , "people" , instance )? ,
				groups: groups.clone() ,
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

	/// Limits an app in a new instance if it is limited in the one that was copied. Nobody is in the
	/// new one yet, so there it is for admins until they choose somebody.
	pub( crate ) fn limit_like( &self , app: Uuid , from: Uuid , to: Uuid ) -> Result<()> {
		self.database.update( |tx| {
			if rights_of( tx , app , from )?.is_limited {
				let rights = Rights { is_limited: true , ..Rights::default() };
				tx.put( APP_RIGHTS , &place_of( app , to ) , &rights )?;
			}
			Ok( () )
		} )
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
					let is_in = |groups: &_| self.is_in( instance , account , groups );
					!rights.lets( account , Role::read( &one.role ) , is_in ).unwrap_or( false )
				} )
		} )
	}
}
