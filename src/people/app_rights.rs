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

/// Why somebody cannot open an app that their instance has.
#[ derive( Clone , Copy , Debug , PartialEq , Eq ) ]
pub( crate ) enum Shut {
	/// They are switched off for it.
	Off ,
	/// It is only for some, and they are not among those.
	Limited ,
	/// They are a guest, and the link between the instances does not open apps.
	Linked ,
}

impl Rights {
	/// The first rule that keeps somebody out, if any does. Admins always can open it, or nobody
	/// could look what is wrong.
	fn shuts(
		&self ,
		account: Uuid ,
		role: Role ,
		is_in: impl FnOnce( &BTreeSet<Uuid> ) -> Result<bool> ,
	) -> Result<Option<Shut>> {
		if role >= Role::Admin {
			return Ok( None );
		}
		if self.off.contains( &account ) {
			return Ok( Some( Shut::Off ) );
		}
		if !self.is_limited || self.people.contains( &account ) {
			return Ok( None );
		}
		let is_in = !self.groups.is_empty() && is_in( &self.groups )?;
		Ok( ( !is_in ).then_some( Shut::Limited ) )
	}

	/// Takes an account out, and says whether it was in it.
	pub fn forget( &mut self , account: Uuid ) -> bool {
		let was_off = self.off.remove( &account );
		self.people.remove( &account ) || was_off
	}
}

/// What the rights of an app say of one account by itself.
#[ derive( Clone , Copy , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
pub( super ) struct Allowed {
	is_limited: bool ,
	is_chosen: bool ,
	is_off: bool ,
}

impl Allowed {
	pub fn read( tx: &Tx , app: Uuid , instance: Uuid , account: Uuid ) -> Result<Self> {
		let rights = rights_of( tx , app , instance )?;
		Ok( Self {
			is_limited: rights.is_limited ,
			is_chosen: rights.people.contains( &account ) ,
			is_off: rights.off.contains( &account ) ,
		})
	}

	/// The same once the app is opened or closed to them.
	pub fn changed( self , open: bool ) -> Self {
		if open {
			Self { is_chosen: self.is_chosen || self.is_limited , is_off: false , ..self }
		} else {
			Self { is_off: true , ..self }
		}
	}

	/// Saves it for this account, and leaves everybody else as they are.
	pub fn save( self , tx: &WriteTx , app: Uuid , instance: Uuid , account: Uuid ) -> Result<()> {
		let mut rights = rights_of( tx , app , instance )?;
		rights.forget( account );
		if self.is_chosen {
			rights.people.insert( account );
		}
		if self.is_off {
			rights.off.insert( account );
		}
		let place = place_of( app , instance );
		if rights == Rights::default() {
			tx.delete( APP_RIGHTS , &place )
		} else {
			tx.put( APP_RIGHTS , &place , &rights )
		}
	}
}

fn place_of( app: Uuid , instance: Uuid ) -> Vec<u8> {
	[ app.as_bytes() , instance.as_bytes() ].concat()
}

/// The apps that say something of an instance.
pub( super ) fn apps_with( tx: &Tx , instance: Uuid ) -> Result<Vec<Uuid>> {
	let all = tx.places( APP_RIGHTS , &[] , None , usize::MAX )?;
	let here = all.iter().filter( |place| place[ 16.. ] == instance.as_bytes()[ .. ] );
	here.map( |place| Ok( Uuid::from_slice( &place[ ..16 ] )? ) ).collect()
}

fn rights_of( tx: &Tx , app: Uuid , instance: Uuid ) -> Result<Rights> {
	Ok( tx.get( APP_RIGHTS , &place_of( app , instance ) )?.unwrap_or_default() )
}

/// Whether an app is limited to some, with a group among them.
pub( super ) fn is_limited_to( tx: &Tx , app: Uuid , ( instance , group ): ( Uuid , Uuid ) ) -> Result<bool> {
	let rights = rights_of( tx , app , instance )?;
	Ok( rights.is_limited && rights.groups.contains( &group ) )
}

/// Limits an app to a group in its new place, if it was limited to that group.
pub( super ) fn limit_to(
	tx: &WriteTx ,
	app: Uuid ,
	old: ( Uuid , Uuid ) ,
	( instance , group ): ( Uuid , Uuid ) ,
) -> Result<()> {
	if !is_limited_to( tx , app , old )? {
		return Ok( () );
	}
	let mut rights = rights_of( tx , app , instance )?;
	rights.is_limited = true;
	rights.groups.insert( group );
	tx.replace( APP_RIGHTS , &place_of( app , instance ) , &rights )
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

	pub( super ) fn is_in(
		&self ,
		instance: Uuid ,
		account: Uuid ,
		groups: &BTreeSet<Uuid> ,
	) -> Result<bool> {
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
		Ok( self.what_shuts( member , app )?.is_none() )
	}

	/// The same, with the rule that says no.
	pub( crate ) fn what_shuts( &self , member: &Member , app: Uuid ) -> Result<Option<Shut>> {
		let ( rights , lets_open ) = self.database.view( |tx| {
			let lets_open = member.stands_for.is_none() || self.lets_open( tx , member.id )?;
			Ok( ( rights_of( tx , app , member.instance )? , lets_open ) )
		})?;
		if !lets_open {
			return Ok( Some( Shut::Linked ) );
		}
		rights.shuts( member.id , Role::read( &member.role ) , |groups| {
			self.is_in( member.instance , member.id , groups )
		})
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
			]))
		})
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
				tx.replace( APP_RIGHTS , &place , &rights )
			}
		})?;
		self.end_lost( instance )
	}

	/// Opens an app to an account, or to a group that the account is in, and changes nothing else.
	pub( crate ) fn open_app_to(
		&self ,
		call: &Call ,
		app: Uuid ,
		member: &Member ,
		group: Option<Uuid> ,
	) -> Result<()> {
		let from = call.signed_in()?;
		if let Some( group ) = group
			&& !self.groups_with( member )?.iter().any( |( id , _ )| *id == group )
		{
			return Err( Failure::bad_input( "group" , "They are not in this group." ).into() );
		}
		self.database.update( |tx| {
			still_signed_in( tx , from.session )?;
			self.managing( tx , from.person , member.instance )?;
			let Some( group ) = group else {
				let now = Allowed::read( tx , app , member.instance , member.id )?;
				return now.changed( true ).save( tx , app , member.instance , member.id );
			};
			let mut rights = rights_of( tx , app , member.instance )?;
			// Somebody who is switched off stays out through any group.
			rights.off.remove( &member.id );
			if rights.is_limited {
				rights.groups.insert( group );
			}
			let place = place_of( app , member.instance );
			if rights == Rights::default() {
				tx.delete( APP_RIGHTS , &place )
			} else {
				tx.put( APP_RIGHTS , &place , &rights )
			}
		})
	}

	/// The groups that somebody is in, with their names.
	pub( crate ) fn groups_with( &self , member: &Member ) -> Result<Vec<( Uuid , String )>> {
		let mut found = self.groups_in( member.instance )?;
		let mut is_in = Vec::new();
		for ( id , _ ) in &found {
			is_in.push( self.is_in( member.instance , member.id , &BTreeSet::from( [ *id ] ) )? );
		}
		let mut is_in = is_in.into_iter();
		found.retain( |_| is_in.next().unwrap_or_default() );
		Ok( found )
	}

	/// Limits an app in a new instance if it is limited in the one that was copied. Nobody is in the
	/// new one yet, so there it is for admins until they choose somebody.
	pub( crate ) fn limit_like( &self , app: Uuid , from: Uuid , to: Uuid ) -> Result<()> {
		self.database.update( |tx| {
			if rights_of( tx , app , from )?.is_limited {
				let rights = Rights { is_limited: true , ..Rights::default() };
				tx.replace( APP_RIGHTS , &place_of( app , to ) , &rights )?;
			}
			Ok( () )
		})
	}

	/// Whether an app is limited to a group of an instance.
	pub( crate ) fn is_limited_to( &self , app: Uuid , group: ( Uuid , Uuid ) ) -> Result<bool> {
		self.database.view( |tx| is_limited_to( tx , app , group ) )
	}

	/// Ends what is open in the apps of an instance for those who may not open them any more. A link can
	/// cover a group, so the guests of the instance can be others too.
	pub( crate ) fn end_lost( &self , instance: Uuid ) -> Result<()> {
		self.settle_links()?;
		let ( accounts , rights ) = self
			.database
			.view( |tx| Ok( ( tx.all::<Account>( ACCOUNTS )? , tx.all::<Rights>( APP_RIGHTS )? ) ) )?;
		self.end_those( &|own , account , app , _| {
			let role = accounts.iter().find( |( place , _ )| place == account.as_bytes() );
			let place = place_of( app , instance );
			let rights = rights.iter().find( |( one , _ )| *one == place );
			own == instance
				&& role.zip( rights ).is_some_and( |( ( _ , one ) , ( _ , rights ) )| {
					let is_in = |groups: &_| self.is_in( instance , account , groups );
					let shut = rights.shuts( account , Role::read( &one.role ) , is_in );
					!matches!( shut , Ok( None ) )
				})
		})
	}
}
