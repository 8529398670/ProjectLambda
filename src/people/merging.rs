//! The part of a merge that is about people: who may begin one, and the writes with which an account
//! ends because another one stands for it, or comes back.

use std::sync::Arc;

use anyhow::Result;
use serde::{ Deserialize , Serialize };

use super::app_rights::{ Allowed , apps_with };
use super::holders::not_the_owner;
use super::joining::read_uuid;
use super::leaving::Gone;
use super::links::end_links_for;
use super::passwords::forget_all_ways;
use super::restoring::end_all_of;
use super::roles::Role;
use super::sessions::{ Way , still_signed_in };
use super::{ Account , Instance , People , Person , read_person };
use crate::encryption::Uuid;
use crate::owner::{ self , Whose };
use crate::store::{ ACCOUNTS , GONE_ACCOUNTS , PEOPLE , Tx , WriteTx };
use crate::wire::{ Call , Failure , Input };
use crate::{ api_keys , asking , notices , reports , services };

/// One of the two accounts of a merge.
pub( crate ) struct Side {
	pub id: Uuid ,
	pub person: Uuid ,
	pub name: String ,
	pub role: String ,
}

/// One of two people who are to become one.
pub( crate ) struct Human {
	pub id: Uuid ,
	pub name: String ,
	/// The hash of the first text about their key.
	pub first: String ,
	pub key_number: u64 ,
	/// Whether a browser of the owner can open what is theirs.
	pub recovers: bool ,
	/// Their accounts, each with its instance.
	pub places: Vec<( Uuid , Uuid )> ,
	/// The same with those for which another one of them stands.
	pub all: Vec<Uuid> ,
}

/// The one that goes, the one that stays, and where both are.
pub( crate ) struct Two {
	pub from: Side ,
	pub into: Side ,
	pub instance: Arc<Instance> ,
}

/// What an account had, and what the one that stays had, for when they are taken apart.
#[ derive( Clone , Debug , Serialize , Deserialize ) ]
pub( crate ) struct Kept {
	/// What the apps of the instance said of the account that went.
	rights: Vec<( Uuid , Allowed )> ,
	/// The role of the one that stays, before the merge and by it.
	role: String ,
	picked: String ,
}

impl Two {
	/// The lower one of the two roles, which is what counts if nothing else is picked.
	pub fn lower_role( &self ) -> &str {
		let ( from , into ) = ( Role::read( &self.from.role ) , Role::read( &self.into.role ) );
		if from < into { &self.from.role } else { &self.into.role }
	}
}

impl People {
	/// Reads which accounts are to become one. Only the owner begins that, and only with accounts that
	/// are there.
	pub( crate ) fn read_two( &self , tx: &Tx , call: &Call , input: &Input ) -> Result<Two> {
		let by = call.signed_in()?;
		still_signed_in( tx , by.session )?;
		if !read_person( tx , by.person )?.owner {
			return Err( not_the_owner().into() );
		}
		let two = self.two_of( tx , read_uuid( input , "from" )? , read_uuid( input , "into" )? )?;
		if two.from.person != two.into.person {
			return Err( Failure::not_possible( "They belong to two people." ).into() );
		}
		if read_person( tx , two.from.person )?.service {
			return Err( Failure::not_possible( "A service account cannot be merged." ).into() );
		}
		Ok( two )
	}

	/// Two accounts of one instance, whoever has them.
	pub( crate ) fn two_of( &self , tx: &Tx , from: Uuid , into: Uuid ) -> Result<Two> {
		let ( from , from_in ) = read_side( tx , from )?;
		let ( into , into_in ) = read_side( tx , into )?;
		let refuse = |problem: &str| Err( Failure::not_possible( problem ).into() );
		if from.id == into.id {
			return refuse( "This is the same account twice." );
		}
		if from_in != into_in {
			return refuse( "They are in two instances." );
		}
		let instance =
			self.instance( from_in ).filter( |one| !one.is_test && one.removed().is_none() );
		let instance =
			instance.ok_or_else( || Failure::not_possible( "Nothing can be merged there." ) )?;
		Ok( Two { from , into , instance } )
	}

	/// Ends the account that goes, and gives the one that stays the role that was picked.
	pub( crate ) fn stand_for( &self , tx: &WriteTx , two: &Two , role: &str ) -> Result<Kept> {
		let find = |id: Uuid| {
			let found: Option<Account> = tx.get( ACCOUNTS , id.as_bytes() )?;
			anyhow::Ok( found.ok_or_else( Failure::other_outcome )? )
		};
		let ( from , mut into ) = ( find( two.from.id )? , find( two.into.id )? );
		let mut rights = Vec::new();
		for app in apps_with( tx , two.instance.id )? {
			rights.push( ( app , Allowed::read( tx , app , two.instance.id , two.from.id )? ) );
		}
		let kept = Kept { rights , role: into.role.clone() , picked: role.to_owned() };
		role.clone_into( &mut into.role );
		tx.put( ACCOUNTS , two.into.id.as_bytes() , &into )?;
		self.take_away( tx , two.from.id , from )?;
		Ok( kept )
	}

	/// Brings an account back as it was. The one that stood for it has its earlier role again, if
	/// nobody gave it another one since.
	pub( crate ) fn stand_apart( tx: &WriteTx , from: Uuid , into: Uuid , kept: &Kept ) -> Result<()> {
		// This is done again if the host stopped in between.
		if let Some( gone ) = tx.get::<Gone>( GONE_ACCOUNTS , from.as_bytes() )? {
			tx.replace( ACCOUNTS , from.as_bytes() , &gone.account )?;
			tx.delete( GONE_ACCOUNTS , from.as_bytes() )?;
			for ( app , allowed ) in &kept.rights {
				allowed.save( tx , *app , gone.account.instance , from )?;
			}
		}
		if let Some( mut account ) = tx.get::<Account>( ACCOUNTS , into.as_bytes() )?
			&& account.role == kept.picked
		{
			account.role.clone_from( &kept.role );
			tx.put( ACCOUNTS , into.as_bytes() , &account )?;
		}
		Ok( () )
	}

	/// Reads which two people are to become one, each by one of their accounts. Only the owner begins
	/// that, and not with themselves: nobody else gets what is theirs, and they get nothing of others.
	pub( crate ) fn read_union( &self , tx: &Tx , call: &Call , input: &Input ) -> Result<[ Human; 2 ]> {
		let by = call.signed_in()?;
		still_signed_in( tx , by.session )?;
		if !read_person( tx , by.person )?.owner {
			return Err( not_the_owner().into() );
		}
		let read = |name| {
			let person = read_side( tx , read_uuid( input , name )? )?.0.person;
			self.human( tx , person )
		};
		let two: [ Human; 2 ] = [ read( "from" )? , read( "into" )? ];
		if two[ 0 ].id == two[ 1 ].id {
			return Err( Failure::not_possible( "This is the same person twice." ).into() );
		}
		Ok( two )
	}

	/// What a merge has to know of somebody.
	pub( crate ) fn human( &self , tx: &Tx , id: Uuid ) -> Result<Human> {
		let refuse = |problem: &str| Err( Failure::not_possible( problem ).into() );
		let person = read_person( tx , id )?;
		if person.owner {
			return refuse( "The owner cannot be merged with anybody else." );
		}
		if person.service {
			return refuse( "A service account cannot be merged." );
		}
		let accounts = Self::homes_of( tx , id )?;
		// Without keys there is nothing that says whose an account is.
		let Some( first ) = owner::first_text_hash( tx , id )? else {
			return refuse( "Somebody has not opened the host in a browser yet." );
		};
		if accounts.iter().any( |( _ , one )| one.public.is_none() ) {
			return refuse(
				"Somebody has not opened the host in a browser since they got a new place." ,
			);
		}
		for ( _ , account ) in &accounts {
			let place = self.instance( account.instance );
			if place.is_none_or( |one| one.is_test || one.removed().is_some() ) {
				return refuse( "Somebody has a place where nothing can be merged." );
			}
		}
		let mut all: Vec<_> = accounts.iter().map( |( id , _ )| *id ).collect();
		// Those that were merged into these are theirs as well.
		for ( place , gone ) in tx.all::<Gone>( GONE_ACCOUNTS )? {
			let account = Uuid::from_slice( &place )?;
			if gone.account.person == id && owner::has_keys( tx , Whose::Person( id ) , account )? {
				all.push( account );
			}
		}
		Ok( Human {
			id ,
			name: person.name ,
			first ,
			key_number: owner::key_number( tx , Whose::Person( id ) )? ,
			recovers: self.may_recover( tx , id )? && owner::wrap_of( tx , id )?.is_some() ,
			places: accounts.into_iter().map( |( id , one )| ( id , one.instance ) ).collect() ,
			all ,
		})
	}

	/// Gives accounts to another person, also those that are gone. Nothing else of them changes.
	pub( crate ) fn hand_over( tx: &WriteTx , accounts: &[ Uuid ] , from: Uuid , to: Uuid ) -> Result<()> {
		for id in accounts {
			if let Some( mut account ) = tx.get::<Account>( ACCOUNTS , id.as_bytes() )?
				&& account.person == from
			{
				account.person = to;
				tx.put( ACCOUNTS , id.as_bytes() , &account )?;
				services::forget_account( tx , *id )?;
				notices::forget_account( tx , from , *id )?;
				api_keys::forget_account( tx , *id )?;
			}
			if let Some( mut gone ) = tx.get::<Gone>( GONE_ACCOUNTS , id.as_bytes() )?
				&& gone.account.person == from
			{
				gone.account.person = to;
				tx.put( GONE_ACCOUNTS , id.as_bytes() , &gone )?;
			}
		}
		Ok( () )
	}

	/// Ends every way in of somebody who has no place of their own any more.
	pub( crate ) fn end_sign_in( tx: &WriteTx , person: Uuid ) -> Result<()> {
		end_all_of( tx , person , Way::Removed )?;
		end_links_for( tx , person )?;
		forget_all_ways( tx , person )?;
		notices::forget_person( tx , person )?;
		asking::forget_person( tx , person )?;
		reports::forget_person( tx , person )
	}

	/// Has the next browser of somebody make new keys.
	pub( crate ) fn needs_new_key( tx: &WriteTx , id: Uuid ) -> Result<()> {
		let person = read_person( tx , id )?;
		let put_out = owner::key_number( tx , person.whose( id ) )?;
		tx.put( PEOPLE , id.as_bytes() , &Person { put_out , ..person } )
	}

	/// Whether an account is there, and was not removed.
	pub( crate ) fn has_place_here( tx: &Tx , account: Uuid ) -> Result<bool> {
		Ok( tx.get::<Account>( ACCOUNTS , account.as_bytes() )?.is_some() )
	}
}

/// An account with its instance.
fn read_side( tx: &Tx , id: Uuid ) -> Result<( Side , Uuid )> {
	let account: Option<Account> = tx.get( ACCOUNTS , id.as_bytes() )?;
	let account = account.ok_or_else( || Failure::not_found( "There is no such account." ) )?;
	if account.is_guest() {
		return Err( Failure::not_possible( "The place of a guest cannot be merged." ).into() );
	}
	let side = Side { id , person: account.person , name: account.name , role: account.role };
	Ok( ( side , account.instance ) )
}
