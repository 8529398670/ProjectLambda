//! Puts somebody who has a sign-in into one more instance, without an invite. Their account has no
//! keys until a browser of theirs makes them. What is shared with it before waits for those.

use anyhow::Result;

use super::invites::read_role;
use super::joining::read_uuid;
use super::sessions::still_signed_in;
use super::start_over::accounts_of;
use super::{ Account , People , SignedText , read_person };
use crate::encryption::Uuid;
use crate::json::Json;
use crate::owner;
use crate::store::{ ACCOUNT_PUBLIC , ACCOUNTS , Tx };
use crate::wire::{ Call , Failure , Input };

impl People {
	/// Adds the person of an account to another instance. Only the owner does it.
	pub( crate ) fn add_to_instance( &self , call: &Call , input: &Input ) -> Result<Json> {
		let from = call.signed_in()?;
		let role = read_role( input.optional_text( "role" )? )?;
		let instance = self.instance( read_uuid( input , "instance" )? ).filter( |one| !one.is_test );
		let instance =
			instance.ok_or_else( || Failure::not_found( "There is no such instance." ) )?;
		let id = Uuid::random();
		let name = self.database.update( |tx| {
			still_signed_in( tx , from.session )?;
			let known = self.member_to_see( tx , from.person , input )?.account;
			let person = read_person( tx , known.person )?;
			if person.owner || person.service {
				let problem =
					"Only somebody with an account of their own can be added like this.";
				return Err( Failure::not_possible( problem ).into() );
			}
			if accounts_of( tx , known.person )?.iter().any( |( _ , one )| one.instance == instance.id )
			{
				return Err( Failure::not_possible( "This person is there already." ).into() );
			}
			let by = accounts_of( tx , from.person )?.into_iter().next().map( |( id , _ )| id );
			let new = Account {
				made: Some( ( self.now )() ) ,
				invited_by: by ,
				..Account::new( known.person , instance.id , person.name.clone() , role.to_string() )
			};
			tx.put( ACCOUNTS , id.as_bytes() , &new )?;
			self.tell_help( tx , known.person , from.person , "placed" )?;
			Ok( person.name )
		})?;
		self.follow_pick()?;
		Ok( Json::object( [ ( "id" , id.into() ) , ( "name" , name.into() ) ] ) )
	}

	/// Saves the first keys of an account of the caller that was made without any.
	pub( super ) fn save_account_key( &self , call: &Call , input: &Input ) -> Result<Json> {
		let from = call.signed_in()?;
		let id = owner::read_id( input )?;
		self.database.update( |tx| {
			still_signed_in( tx , from.session )?;
			let own: Option<Account> = tx.get( ACCOUNTS , id.as_bytes() )?;
			let own = own.filter( |one| one.person == from.person );
			let mut own = own.ok_or_else( || Failure::not_found( "You have no such account." ) )?;
			// Another browser was faster, and its keys count.
			if own.public.is_some() {
				return Ok( Json::Null );
			}
			let whose = read_person( tx , from.person )?.whose( from.person );
			let made = owner::add_account( tx , whose , input )?;
			let ( number , text , signature ) = made.ok_or_else( Failure::list_changed )?;
			let public = SignedText { text , signature };
			tx.put( ACCOUNT_PUBLIC , &owner::place_of( id , number ) , &public )?;
			own.public = Some( public );
			tx.put( ACCOUNTS , id.as_bytes() , &own )?;
			Ok( Json::Null )
		})
	}
}

/// The accounts of a person that no browser has made keys for yet, for a browser that can.
pub( super ) fn without_keys( tx: &Tx , person: Uuid ) -> Result<Json> {
	let mut found = Vec::new();
	for ( id , account ) in accounts_of( tx , person )? {
		if account.public.is_none() {
			found.push( id.into() );
		}
	}
	Ok( Json::List( found ) )
}
