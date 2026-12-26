use std::sync::PoisonError;
use std::sync::atomic::Ordering;

use anyhow::{ Context as _ , Result };

use super::holders::save_list;
use super::instances::Record;
use super::{ Account , Along , People , Person , ROLE_OWNER , read_person };
use crate::backup::keys;
use crate::encryption::Uuid;
use crate::owner::Change;
use crate::store::{ ACCOUNTS , GONE_ACCOUNTS , INSTANCES , LINKS , PEOPLE , SESSIONS , Tx };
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
			let record = Record::new( instance.short_name() );
			tx.put( INSTANCES , instance.id.as_bytes() , &record )?;
			let account =
				Account::new( owner , instance.id , name.to_owned() , ROLE_OWNER.to_owned() );
			tx.put( ACCOUNTS , account_id.as_bytes() , &account )?;
			keys::ask( tx )?;
			change.map_or( Ok( () ) , |change| save_list( tx , owner , None , change , None ) )
		} );
		if let Err( error ) = saved {
			let id = instance.id;
			drop( instance );
			self.remove_instance( id );
			return Err( error );
		}
		self.add_instance( instance );
		self.set_up.store( true , Ordering::Release );
		self.after_setup.get().map_or( Ok( () ) , |work| work() )
	}

	/// Finishes setup with the owner and the instance of an export. `from` has the owner's list
	/// and keys. The instance keeps its UUID, which every signature depends on.
	pub( crate ) fn take_over(
		&self ,
		from: &Tx ,
		along: &Along ,
		( id , name ): ( Uuid , &str ) ,
	) -> Result<()> {
		let ( owner , own_name ) = along.owner().context( "the export has no owner" )?;
		let _one_at_a_time = self.setup.lock().unwrap_or_else( PoisonError::into_inner );
		if self.is_set_up() {
			return Err( Failure::not_allowed( "Setup is already finished." ).into() );
		}
		let instance = self.make_instance_as( id , name )?;
		let saved = from.write_anew(
			&self.database ,
			|_ , _| true ,
			|tx| {
				for bucket in [ PEOPLE , SESSIONS , LINKS ] {
					tx.delete_all( bucket , &[] )?;
				}
				let person = Person {
					name: own_name.clone() ,
					owner: true ,
					setup_done: true ,
					..Person::default()
				};
				tx.put( PEOPLE , owner.as_bytes() , &person )?;
				let record = Record::new( instance.short_name() );
				tx.put( INSTANCES , instance.id.as_bytes() , &record )?;
				for ( id , account ) in &along.accounts {
					tx.put( ACCOUNTS , id.as_bytes() , account )?;
				}
				for ( id , gone ) in &along.gone {
					tx.put( GONE_ACCOUNTS , id.as_bytes() , gone )?;
				}
				for ( id , name ) in &along.others {
					let person =
						Person { name: name.clone() , setup_done: true , ..Person::default() };
					tx.put( PEOPLE , id.as_bytes() , &person )?;
				}
				keys::ask( tx )
			} ,
		);
		if let Err( error ) = saved {
			drop( instance );
			self.remove_instance( id );
			return Err( error );
		}
		self.add_instance( instance );
		self.set_up.store( true , Ordering::Release );
		Ok( () )
	}
}
