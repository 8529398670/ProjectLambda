//! Service accounts: accounts without a person, for scripts of an instance that go on when whoever
//! wrote them leaves. Nobody can sign in as one.

use anyhow::Result;
use jiff::Timestamp;

use super::joining::read_uuid;
use super::leaving::rank_of;
use super::roles::Role;
use super::sessions::still_signed_in;
use super::verbs::read_name;
use super::{ Account , People , Person , read_person };
use crate::encryption::Uuid;
use crate::json::Json;
use crate::store::{ ACCOUNTS , PEOPLE , Tx , WriteTx };
use crate::wire::{ Call , Failure , Input };

fn no_service() -> Failure {
	Failure::not_found( "There is no such service account." )
}

impl People {
	/// What the time is for everything here.
	pub( crate ) fn time( &self ) -> Timestamp {
		( self.now )()
	}

	/// Changes the host's database for somebody whose session has not ended meanwhile.
	pub( crate ) fn update_signed_in<T>(
		&self ,
		session: Uuid ,
		work: impl FnOnce( &WriteTx ) -> Result<T> ,
	) -> Result<T> {
		self.database.update( |tx| {
			still_signed_in( tx , session )?;
			work( tx )
		})
	}

	/// Fails if an account is not there any more.
	#[ expect( clippy::unused_self , reason = "it is asked like all else about people" ) ]
	pub( crate ) fn is_there( &self , tx: &Tx , account: Uuid ) -> Result<()> {
		let found: Option<Account> = tx.get( ACCOUNTS , account.as_bytes() )?;
		Ok( found.map( |_| () ).ok_or_else( Failure::key_ended )? )
	}

	/// Ends what still runs for an API key.
	pub( crate ) fn end_key( &self , key: Uuid ) -> Result<()> {
		self.end_those( &|_ , _ , _ , one| one == Some( key ) )
	}

	/// Makes a service account in an instance.
	pub( super ) fn make_service( &self , call: &Call , input: &Input ) -> Result<Json> {
		let signed_in = call.signed_in()?;
		let ( name , instance ) = ( read_name( input , "name" )? , read_uuid( input , "instance" )? );
		let word = input.text( "role" )?;
		let role = Role::read( word );
		if role.as_str() != word {
			return Err( Failure::bad_input( "role" , "There is no such role." ).into() );
		}
		let ( person , account ) = ( Uuid::random() , Uuid::random() );
		self.update_signed_in( signed_in.session , |tx| {
			let own = self.managing( tx , signed_in.person , instance )?;
			if own < Role::InstanceAdmin || !own.may_give( role ) {
				return Err( Failure::role_too_low().into() );
			}
			let service = Person { name: name.clone() , service: true , ..Person::default() };
			tx.put( PEOPLE , person.as_bytes() , &service )?;
			let role = role.as_str().to_owned();
			let made = Some( ( self.now )() );
			let own = Account::new( person , instance , name , role );
			tx.put( ACCOUNTS , account.as_bytes() , &Account { made , ..own } )
		})?;
		Ok( Json::object( [ ( "id" , account.into() ) ] ) )
	}

	/// The person record of a service account, if the caller may make keys for it.
	pub( crate ) fn service_to_manage( &self , from: Uuid , account: Uuid ) -> Result<Uuid> {
		self.database.view( |tx| {
			let found: Option<Account> = tx.get( ACCOUNTS , account.as_bytes() )?;
			let found = found.ok_or_else( no_service )?;
			if !read_person( tx , found.person )?.service {
				return Err( no_service().into() );
			}
			let own = self.managing( tx , from , found.instance )?;
			if own < Role::InstanceAdmin || rank_of( tx , &found )? > own {
				return Err( Failure::role_too_low().into() );
			}
			Ok( found.person )
		})
	}
}

/// Fails for a service account, which nobody can be.
pub( super ) fn check_can_sign_in( person: &Person ) -> Result<() , Failure> {
	if person.service {
		return Err( Failure::not_possible( "Nobody can sign in as a service account." ) );
	}
	Ok( () )
}
