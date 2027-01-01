//! The part of a move that is about a person: who may begin it, and the one write with which their
//! new account counts and the old one does not.

use anyhow::Result;
use jiff::Timestamp;
use serde::{ Deserialize , Serialize };

use super::invites::read_role;
use super::joining::read_uuid;
use super::leaving::{ Gone , any_account };
use super::sessions::still_signed_in;
use super::start_over::accounts_of;
use super::{ Account , People , SignedText , read_person };
use crate::carry;
use crate::encryption::{ SignPublicKey , Uuid };
use crate::owner::{ self , AccountKeys };
use crate::store::{ ACCOUNT_PUBLIC , ACCOUNTS , GONE_ACCOUNTS , Tx , WriteTx };
use crate::wire::{ Call , Failure , Input };

/// The account that somebody gets in the new place.
#[ derive( Clone , Debug , Serialize , Deserialize ) ]
pub( crate ) struct NewAccount {
	pub id: Uuid ,
	pub role: String ,
	pub person: Uuid ,
	pub name: String ,
	/// The public halves of its keys, if a browser made those already, and their number.
	keys: Option<( u64 , SignedText )> ,
}

/// Who goes, from where to where.
pub( crate ) struct Mover {
	pub account: Uuid ,
	pub from: Uuid ,
	pub to: Uuid ,
	pub name: String ,
	pub person: Uuid ,
	pub role: String ,
	/// The account that they have there already.
	pub there: Option<Uuid> ,
}

impl NewAccount {
	pub fn of( mover: &Mover , id: Uuid ) -> Self {
		Self {
			id ,
			role: mover.role.clone() ,
			person: mover.person ,
			name: mover.name.clone() ,
			keys: None ,
		}
	}

	pub fn has_keys( &self ) -> bool {
		self.keys.is_some()
	}

	pub fn renew( &mut self , number: u64 , public: SignedText ) {
		self.keys = Some( ( number , public ) );
	}
}

impl People {
	/// Reads who is to go where. Only the owner moves somebody, and never themselves.
	pub( crate ) fn read_mover( &self , tx: &Tx , call: &Call , input: &Input ) -> Result<Mover> {
		let from = call.signed_in()?;
		still_signed_in( tx , from.session )?;
		if !read_person( tx , from.person )?.owner {
			return Err( super::holders::not_the_owner().into() );
		}
		let found = self.member_to_change( tx , from.person , input )?;
		let person = read_person( tx , found.account.person )?;
		if person.service {
			let problem = "A service account stays where it is.";
			return Err( Failure::not_possible( problem ).into() );
		}
		let to = self.instance( read_uuid( input , "to" )? );
		let to = to.filter( |one| !one.is_test && one.removed().is_none() );
		let to = to.ok_or_else( || Failure::not_found( "There is no such instance." ) )?.id;
		if to == found.account.instance {
			return Err( Failure::not_possible( "This person is there already." ).into() );
		}
		let there = accounts_of( tx , found.account.person )?;
		let there = there.into_iter().find( |( _ , one )| one.instance == to );
		let role = read_role( input.optional_text( "role" )? )?.to_string();
		Ok( Mover {
			account: found.id ,
			from: found.account.instance ,
			to ,
			name: found.account.name ,
			person: found.account.person ,
			role: there.as_ref().map_or( role , |( _ , one )| one.role.clone() ) ,
			there: there.map( |( id , _ )| id ) ,
		})
	}

	/// Keeps the keys that a browser made for an account that does not count yet.
	pub( crate ) fn take_keys( tx: &WriteTx , new: &mut NewAccount , input: &Input ) -> Result<()> {
		let whose = read_person( tx , new.person )?.whose( new.person );
		if owner::read_id( input )? != new.id {
			return Err( Failure::bad_input( "id" , "These are keys for another account." ).into() );
		}
		let made = owner::add_account( tx , whose , input )?;
		let ( number , text , signature ) = made.ok_or_else( Failure::list_changed )?;
		let public = SignedText { text , signature };
		tx.put( ACCOUNT_PUBLIC , &owner::place_of( new.id , number ) , &public )?;
		new.keys = Some( ( number , public ) );
		Ok( () )
	}

	/// Forgets the keys of an account that never counted.
	pub( crate ) fn drop_keys( tx: &WriteTx , new: &NewAccount ) -> Result<()> {
		let whose = read_person( tx , new.person )?.whose( new.person );
		owner::forget_account( tx , whose , new.id )
	}

	/// The public key with a number of an account that is there.
	pub( crate ) fn signer_of( tx: &Tx , account: Uuid , number: u64 ) -> Result<Option<SignPublicKey>> {
		let public: Option<SignedText> =
			tx.get( ACCOUNT_PUBLIC , &owner::place_of( account , number ) )?;
		public.map( |public| Ok( AccountKeys::read( &public.text )?.sign ) ).transpose()
	}

	/// Takes the old account away and makes the new one, as a part of one write.
	pub( crate ) fn switch_account(
		&self ,
		tx: &WriteTx ,
		old: Uuid ,
		new: Option<&NewAccount> ,
		( to , by , now ): ( Uuid , Uuid , Timestamp ) ,
	) -> Result<()> {
		let account: Option<Account> = tx.get( ACCOUNTS , old.as_bytes() )?;
		if let Some( new ) = new {
			let by_account = accounts_of( tx , by )?.into_iter().next().map( |( id , _ )| id );
			let made = Account {
				made: Some( now ) ,
				invited_by: by_account ,
				public: new.keys.as_ref().map( |( _ , public )| public.clone() ) ,
				limits: account.as_ref().map( |one| one.limits.clone() ).unwrap_or_default() ,
				..Account::new( new.person , to , new.name.clone() , new.role.clone() )
			};
			tx.put( ACCOUNTS , new.id.as_bytes() , &made )?;
			self.tell_help( tx , new.person , by , "placed" )?;
		}
		account.map_or( Ok( () ) , |account| self.take_away( tx , old , account ) )
	}

	/// The instance of an account, also of one that is gone.
	pub( crate ) fn instance_of( tx: &Tx , account: Uuid ) -> Result<Option<Uuid>> {
		Ok( any_account( tx , account )?.map( |found| found.instance ) )
	}

	/// What an account leads to now, for an address or a browser that still names an old one.
	pub( crate ) fn now_at( &self , account: Uuid ) -> Result<Uuid> {
		Ok( self.database.view( |tx| carry::newest_of( tx , account ) )?.unwrap_or( account ) )
	}

	/// Where somebody went who was in an instance, so that its addresses go on working for them.
	pub( crate ) fn went_from( &self , person: Uuid , instance: Uuid ) -> Result<Vec<Uuid>> {
		self.database.view( |tx| {
			let mut found = Vec::new();
			for ( place , gone ) in tx.all::<Gone>( GONE_ACCOUNTS )? {
				if ( gone.account.person , gone.account.instance ) == ( person , instance ) {
					found.extend( carry::newest_of( tx , Uuid::from_slice( &place )? )? );
				}
			}
			Ok( found )
		})
	}

	/// Whether somebody has one of these accounts.
	pub( crate ) fn has_account( &self , person: Uuid , accounts: &[ Uuid ] ) -> Result<bool> {
		let own = self.database.view( |tx| accounts_of( tx , person ) )?;
		Ok( own.iter().any( |( id , _ )| accounts.contains( id ) ) )
	}

	/// Ends the pages, calls and jobs of an account that is somewhere else now.
	pub( crate ) fn end_account( &self , old: Uuid ) -> Result<()> {
		self.end_those( &|_ , account , _ , _| account == old )
	}
}
