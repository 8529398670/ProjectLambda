use std::sync::PoisonError;
use std::sync::atomic::Ordering;

use anyhow::Result;

use super::holders::save_owner;
use super::instances::Record;
use super::{ Account , People , ROLE_OWNER , read_person };
use crate::backup::keys;
use crate::encryption::Uuid;
use crate::owner::Change;
use crate::store::{ ACCOUNTS , INSTANCES , PEOPLE };
use crate::wire::{ Callers as _ , Failure };

impl People {
	/// Saves the owner's name and makes the first instance, with the owner's account
	/// in it, and the first owner list if the browser made one. It works once.
	pub( super ) fn finish_setup(
		&self ,
		owner: Uuid ,
		name: &str ,
		instance: &str ,
		change: Option<Change> ,
	) -> Result<()> {
		// The browser has sealed and signed the account's keys for this ID.
		let account_id = match &change {
			Some( change ) => change.first_account()? ,
			None => Uuid::random() ,
		};
		// Nothing is kept inside the lock, so a panic leaves nothing broken in it.
		let _one_at_a_time = self.setup.lock().unwrap_or_else( PoisonError::into_inner );
		if self.is_set_up() {
			return Err( Failure::not_allowed( "Setup is already finished." ).into() );
		}
		// The files come first. If the host stops before host.db knows them, a
		// folder without use is left, and setup can be done again.
		let instance = self.make_instance( instance )?;
		let saved = self.database.update( |tx| {
			let mut person = read_person( tx , owner )?;
			name.clone_into( &mut person.name );
			person.setup_done = true;
			tx.put( PEOPLE , owner.as_bytes() , &person )?;
			let record = Record { short_name: instance.short_name.clone() , is_test: false };
			tx.put( INSTANCES , instance.id.as_bytes() , &record )?;
			let account = Account {
				person: owner ,
				instance: instance.id ,
				name: name.to_owned() ,
				role: ROLE_OWNER.to_owned() ,
				public: None ,
			};
			tx.put( ACCOUNTS , account_id.as_bytes() , &account )?;
			keys::ask( tx )?;
			change.map_or( Ok( () ) , |change| save_owner( tx , owner , None , change , None ) )
		} );
		if let Err( error ) = saved {
			let id = instance.id;
			drop( instance );
			self.remove_instance( id );
			return Err( error );
		}
		self.add_instance( instance );
		self.set_up.store( true , Ordering::Release );
		Ok( () )
	}
}
