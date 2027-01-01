//! Brings announcements to the open tabs, and sends those that are notifications too.

use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::mpsc::{ RecvTimeoutError , SyncSender , sync_channel };
use std::thread;
use std::time::{ Duration , Instant };

use anyhow::Result;
use jiff::Timestamp;

use crate::live::Live;
use crate::log;
use crate::log::caught;
use crate::notices::{ Notice , Way , leave };
use crate::people::People;

/// How often it looks.
const EVERY: Duration = Duration::from_secs( 2 );
/// How often it forgets old ones.
const CLEANS: Duration = Duration::from_secs( 60 * 60 );

pub struct Notes {
	pub people: Arc<People> ,
	pub live: Arc<Live> ,
}

impl Notes {
	/// Looks from now on, until what this gives is dropped.
	///
	/// # Errors
	///
	/// If there can be no thread.
	pub fn start( self , is_open: impl Fn() -> bool + Send + 'static ) -> Result<SyncSender<()>> {
		let ( going , gone ) = sync_channel( 0 );
		thread::Builder::new().name( "notes".to_owned() ).spawn( move || {
			let ( mut shown , mut cleaned ) = ( BTreeSet::new() , None::<Instant> );
			while gone.recv_timeout( EVERY ) == Err( RecvTimeoutError::Timeout ) {
				if !is_open() {
					continue;
				}
				let done = caught( || {
					self.look( &mut shown )?;
					if cleaned.is_none_or( |at| at.elapsed() >= CLEANS ) {
						cleaned = Some( Instant::now() );
						self.people.clean_notes()?;
					}
					Ok( () )
				});
				if let Err( error ) = done {
					log!( "[error] announcements: {error:#}" );
				}
			}
		})?;
		Ok( going )
	}

	/// Tells the tabs if something else is shown now, and sends what is due.
	pub( crate ) fn look( &self , shown: &mut BTreeSet<String> ) -> Result<()> {
		let now = self.people.shown_notes()?;
		if *shown != now {
			*shown = now;
			self.live.tell_notes();
		}
		for ( id , note ) in self.people.notes_to_tell()? {
			let mut told = BTreeSet::new();
			for instance in self.people.instances() {
				if instance.is_test || !note.is_for( instance.id ) {
					continue;
				}
				for ( account , _ ) in self.people.accounts_of_instance( instance.id )? {
					self.people.database().update( |tx| {
						let Some( person ) = self.people.who_hears( tx , account )? else {
							return Ok( () );
						};
						// Somebody in several instances hears it once.
						if told.insert( person ) {
							let names = [ ( "text" , note.text.as_str() ) ];
							let notice =
								Notice::of_host( "told.note" , &names , "/" , Timestamp::now() );
							leave(
								tx ,
								person ,
								&notice.tagged( id.to_string() ) ,
								Way::default() ,
							)?;
						}
						Ok( () )
					})?;
				}
			}
		}
		Ok( () )
	}
}
