//! What the host itself has to tell people. Some of it comes the moment that it happens. The rest
//! is looked for from time to time, and each is told once, until it was gone in between.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::mpsc::{ RecvTimeoutError , SyncSender , sync_channel };
use std::thread;
use std::time::Duration;

use anyhow::Result;
use jiff::Timestamp;

use super::{ Notice , Way , leave , place_of_mark };
use crate::api_keys;
use crate::docs::{ Docs , Shared };
use crate::encryption::Uuid;
use crate::log;
use crate::log::caught;
use crate::manage::Manage;
use crate::people::People;
use crate::store::NOTICES_TOLD;

/// How often it looks.
const EVERY: Duration = Duration::from_secs( 10 * 60 );
/// The first look after a start.
const FIRST: Duration = Duration::from_secs( 60 );

/// One thing that somebody should know, as long as it lasts.
#[ derive( Clone , Debug ) ]
pub( crate ) struct Thing {
	pub person: Uuid ,
	/// What it is about. A thing with another one is told again.
	pub about: String ,
	pub notice: Notice ,
}

/// Tells people whom something was shared with. `accounts` are those that had nothing of it before.
///
/// # Errors
///
/// Those of the disk.
pub( crate ) fn tell_shared(
	people: &People ,
	by: Uuid ,
	accounts: &BTreeSet<Uuid> ,
	what: Shared ,
) -> Result<()> {
	if accounts.is_empty() {
		return Ok( () );
	}
	let ( name , now ) = ( people.member_in( by )?.name , Timestamp::now() );
	let ( kind , id ) = match what {
		Shared::Group( group ) => ( "told.group" , group ) ,
		Shared::Doc { doc , .. } => ( "told.shared" , doc ) ,
	};
	people.database().update( |tx| {
		for account in accounts {
			let Some( person ) = people.who_hears( tx , *account )? else { continue };
			let notice = Notice::of_host( kind , &[ ( "name" , &name ) ] , "/" , now );
			let notice = Notice { account: Some( *account ) , ..notice }.tagged( id.to_string() );
			leave( tx , person , &notice , Way::default() )?;
		}
		Ok( () )
	})
}

/// Looks for what lasts.
pub struct Told {
	pub people: Arc<People> ,
	pub docs: Arc<Docs> ,
	pub manage: Arc<Manage> ,
}

impl Told {
	/// Looks from now on, until what this gives is dropped.
	///
	/// # Errors
	///
	/// If there can be no thread.
	pub fn start( self , is_open: impl Fn() -> bool + Send + 'static ) -> Result<SyncSender<()>> {
		let ( going , gone ) = sync_channel( 0 );
		thread::Builder::new().name( "told".to_owned() ).spawn( move || {
			let mut wait = FIRST;
			while gone.recv_timeout( wait ) == Err( RecvTimeoutError::Timeout ) {
				if !is_open() {
					wait = FIRST;
					continue;
				}
				wait = EVERY;
				if let Err( error ) = caught( || self.look( Timestamp::now() ) ) {
					log!( "[error] looking for what to tell people: {error:#}" );
				}
			}
		})?;
		Ok( going )
	}

	/// Tells what is new.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn look( &self , now: Timestamp ) -> Result<()> {
		let mut all = self.people.ends_to_tell( now )?;
		all.extend( api_keys::ends_to_tell( &self.people , now )? );
		all.extend( self.docs.lists_to_tell( now )? );
		all.extend( self.manage.to_tell( now )? );
		self.people.database().update( |tx| {
			let mut there = BTreeSet::new();
			for Thing { person , about , notice } in all {
				let place = place_of_mark( person , &about );
				if !there.insert( place.clone() )
					|| tx.get::<Timestamp>( NOTICES_TOLD , &place )?.is_some()
				{
					continue;
				}
				leave( tx , person , &notice , Way::default() )?;
				tx.put( NOTICES_TOLD , &place , &now )?;
			}
			for place in tx.places( NOTICES_TOLD , &[] , None , usize::MAX )? {
				if !there.contains( &place ) {
					tx.delete( NOTICES_TOLD , &place )?;
				}
			}
			Ok( () )
		})
	}
}
