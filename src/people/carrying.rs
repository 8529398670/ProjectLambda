//! The part of a move that is about a person: who may begin it, and the one write with which their
//! new account counts and the old one does not.

use std::collections::BTreeMap;
use std::sync::Arc;

use anyhow::Result;
use jiff::Timestamp;
use serde::{ Deserialize , Serialize };

use super::invites::read_role;
use super::joining::read_uuid;
use super::leaving::{ Gone , any_account };
use super::roles::Role;
use super::sessions::still_signed_in;
use super::start_over::accounts_of;
use super::{ Account , Instance , People , SignedText , read_person };
use crate::carry;
use crate::carry::went::{ Kind , Ways };
use crate::encryption::{ SignPublicKey , Uuid };
use crate::json::Json;
use crate::owner::{ self , AccountKeys };
use crate::store::{ ACCOUNT_PUBLIC , ACCOUNTS , GONE_ACCOUNTS , PEOPLE , Tx , WriteTx };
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

/// What becomes of a member of a group that goes.
#[ derive( Clone , Copy , Debug , Default , PartialEq , Eq ) ]
pub( crate ) enum Place {
	/// They are in both places afterwards.
	#[ default ]
	Both ,
	/// They move too, which is a move of its own after this one.
	Move ,
	/// They are not in the group any more.
	Leave ,
}

impl Place {
	pub fn as_str( self ) -> &'static str {
		match self {
			Self::Both => "both" ,
			Self::Move => "move" ,
			Self::Leave => "leave" ,
		}
	}
}

/// A member of a group that goes.
pub( crate ) struct Placed {
	pub account: Uuid ,
	pub name: String ,
	pub place: Place ,
	/// The account that they have there already.
	pub there: Option<Uuid> ,
	person: Uuid ,
	role: String ,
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
	/// Reads who is to go where. Only the owner moves somebody. An account of their own always gets a
	/// new one there, because they can have several in one instance.
	pub( crate ) fn read_mover( &self , tx: &Tx , call: &Call , input: &Input ) -> Result<Mover> {
		let from = call.signed_in()?;
		still_signed_in( tx , from.session )?;
		if !read_person( tx , from.person )?.owner {
			return Err( super::holders::not_the_owner().into() );
		}
		let found = self.member_to_see( tx , from.person , input )?;
		let is_own = found.account.person == from.person;
		let found = if is_own { found } else { self.member_to_change( tx , from.person , input )? };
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
		let there = Self::homes_of( tx , found.account.person )?;
		// The owner can have several in one place, and says if this one joins the one that is there.
		let joins = !is_own || input.flag( "joins" )?;
		let there = there.into_iter().find( |( _ , one )| joins && one.instance == to );
		let wanted = input.optional_text( "role" )?;
		// Only the owner's own accounts can have the owner's role.
		let is_owners = is_own && wanted == Some( Role::Owner.as_str() );
		let role = if is_owners { Role::Owner } else { read_role( wanted )? }.to_string();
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

	/// The account that somebody has in an instance, by one that they have or had anywhere.
	pub( crate ) fn there_of( tx: &Tx , account: Uuid , instance: Uuid ) -> Result<Option<Uuid>> {
		let Some( known ) = any_account( tx , account )? else { return Ok( None ) };
		if let Some( newest ) = crate::carry::newest_of( tx , account )?
			&& tx.get::<Account>( ACCOUNTS , newest.as_bytes() )?
				.is_some_and( |one| one.instance == instance )
		{
			return Ok( Some( newest ) );
		}
		let there = Self::homes_of( tx , known.person )?;
		Ok( there.into_iter().find( |( _ , one )| one.instance == instance ).map( |( id , _ )| id ) )
	}

	/// Two instances between which something can go.
	pub( crate ) fn two_places(
		&self ,
		from: Uuid ,
		to: Uuid ,
	) -> Result<( Arc<Instance> , Arc<Instance> )> {
		let find = |id| {
			let found = self.instance( id ).filter( |one| !one.is_test && one.removed().is_none() );
			found.ok_or_else( || Failure::not_found( "There is no such instance." ) )
		};
		if from == to {
			return Err( Failure::not_possible( "It is there already." ).into() );
		}
		Ok( ( find( from )? , find( to )? ) )
	}

	/// The members of a group with what becomes of each. Whoever cannot be there leaves it.
	pub( crate ) fn places_for(
		&self ,
		call: &Call ,
		to: &Instance ,
		picked: Vec<( Uuid , Place )> ,
	) -> Result<Vec<Placed>> {
		let from = call.signed_in()?;
		self.database.view( |tx| {
			still_signed_in( tx , from.session )?;
			if !read_person( tx , from.person )?.owner {
				return Err( super::holders::not_the_owner().into() );
			}
			let mut members = Vec::new();
			for ( id , place ) in picked {
				let Some( account ) = tx.get::<Account>( ACCOUNTS , id.as_bytes() )? else {
					continue;
				};
				let person = read_person( tx , account.person )?;
				let there = Self::homes_of( tx , account.person )?;
				let there =
					there.into_iter().find( |( _ , one )| one.instance == to.id ).map( |( id , _ )| id );
				let can_be_there = !account.is_guest()
					&& ( there.is_some() || !person.owner && !person.service );
				let place = match place {
					_ if !can_be_there => Place::Leave ,
					Place::Move if person.owner || person.service => Place::Both ,
					_ => place ,
				};
				members.push( Placed {
					account: id ,
					name: account.name ,
					place ,
					there ,
					person: account.person ,
					role: account.role ,
				});
			}
			Ok( members )
		})
	}

	/// Gives everybody who is to be there an account, and says which one each has there. Nobody gets a
	/// higher role by that than a user has.
	pub( crate ) fn put_in_place(
		&self ,
		tx: &WriteTx ,
		call: &Call ,
		to: &Instance ,
		members: &[ Placed ] ,
	) -> Result<BTreeMap<Uuid , Uuid>> {
		let by = call.signed_in()?;
		still_signed_in( tx , by.session )?;
		let mut all = BTreeMap::new();
		for one in members.iter().filter( |one| one.place != Place::Leave ) {
			let there = if let Some( there ) = one.there {
				there
			} else {
				let id = Uuid::random();
				let role = if one.role == "viewer" { "viewer" } else { "user" };
				self.place( tx , id , one.person , ( to.id , role ) , by.person )?;
				id
			};
			all.insert( one.account , there );
		}
		Ok( all )
	}

	/// Has apps that were limited to a group be limited to the new one, if they are there.
	pub( crate ) fn limit_to_group(
		tx: &WriteTx ,
		old: ( Uuid , Uuid ) ,
		new: ( Uuid , Uuid ) ,
		apps: &[ Uuid ] ,
	) -> Result<()> {
		apps.iter().try_for_each( |app| super::app_rights::limit_to( tx , *app , old , new ) )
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

	/// The same as a browser checks it, with what whoever had the account signed.
	pub( crate ) fn public_of( tx: &Tx , account: Uuid , number: u64 ) -> Result<Json> {
		let public: Option<SignedText> =
			tx.get( ACCOUNT_PUBLIC , &owner::place_of( account , number ) )?;
		Ok( public.map( show_public ).into() )
	}

	/// The newest one of an account.
	pub( crate ) fn newest_public_of( tx: &Tx , account: Uuid ) -> Result<Json> {
		let found =
			tx.list_back::<SignedText>( ACCOUNT_PUBLIC , account.as_bytes() , None , 1 )?.pop();
		Ok( found.map( |( _ , public )| show_public( public ) ).into() )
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

	/// The accounts that led to one of a person, each with its instance: where it was before a move, or
	/// what was merged into it. Old docs need their keys, so those without any are left out.
	pub( crate ) fn before( &self , person: Uuid , account: Uuid ) -> Result<Vec<( Uuid , Uuid )>> {
		self.database.view( |tx| {
			let whose = read_person( tx , person )?.whose( person );
			let mut found = Vec::new();
			for id in Ways::read( tx )?.same( Kind::Account , account ) {
				let Some( one ) = any_account( tx , id )? else { continue };
				if id != account && one.person == person && owner::has_keys( tx , whose , id )? {
					found.push( ( id , one.instance ) );
				}
			}
			found.sort_unstable();
			Ok( found )
		})
	}

	/// Whether somebody has one of these accounts.
	pub( crate ) fn has_account( &self , person: Uuid , accounts: &[ Uuid ] ) -> Result<bool> {
		let own = self.database.view( |tx| accounts_of( tx , person ) )?;
		Ok( own.iter().any( |( id , _ )| accounts.contains( id ) ) )
	}

	/// Whether somebody can have copies and mirrors between instances. The owner always can.
	pub( crate ) fn may_mirror( &self , person: Uuid ) -> Result<bool> {
		let person = self.database.view( |tx| read_person( tx , person ) )?;
		Ok( person.owner || person.mirrors && !person.service )
	}

	/// The owner switches that on or off for the person of an account. It gives their name.
	pub( crate ) fn set_mirrors( &self , account: Uuid , is_on: bool ) -> Result<String> {
		self.database.update( |tx| {
			let found: Option<Account> = tx.get( ACCOUNTS , account.as_bytes() )?;
			let missing = || Failure::not_found( "There is no such account." );
			let person = found.ok_or_else( missing )?.person;
			let mut read = read_person( tx , person )?;
			if read.service {
				return Err( Failure::not_allowed(
					"A service account has no copies of its own." ,
				)
				.into() );
			}
			read.mirrors = is_on;
			tx.put( PEOPLE , person.as_bytes() , &read )?;
			Ok( read.name )
		})
	}

	/// The person of an account that is there. A service account has none.
	pub( crate ) fn person_of_account( &self , account: Uuid ) -> Result<Option<Uuid>> {
		self.database.view( |tx| {
			let Some( found ) = tx.get::<Account>( ACCOUNTS , account.as_bytes() )? else {
				return Ok( None );
			};
			Ok( ( !read_person( tx , found.person )?.service ).then_some( found.person ) )
		})
	}

	/// Ends the pages, calls and jobs of an account that is somewhere else now.
	pub( crate ) fn end_account( &self , old: Uuid ) -> Result<()> {
		self.end_those( &|_ , account , _ , _| account == old )
	}
}

fn show_public( public: SignedText ) -> Json {
	Json::object( [ ( "text" , public.text.into() ) , ( "signature" , public.signature.into() ) ] )
}
