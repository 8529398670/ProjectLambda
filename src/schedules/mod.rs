//! Schedules and triggers: lambdas that run at a time, or when a doc changes. Nobody is there then,
//! so each has only what somebody chose for it before, and of that only what they can do now.
//!
//! What is due is in a list that is sorted by time. The next time, or how far a trigger is, is saved
//! together with the job of the run, so a crash can neither lose one nor make it twice.

mod due;
mod own;
mod record;
mod times;
mod undo;
mod verbs;

use std::collections::HashMap;
use std::sync::mpsc::{ RecvTimeoutError , SyncSender , sync_channel };
use std::sync::{ Arc , Mutex , MutexGuard , OnceLock , PoisonError , Weak };
use std::thread;
use std::time::Duration;

use anyhow::Result;
use jiff::Timestamp;
use serde::{ Deserialize , Serialize };

use self::due::Known;
pub( crate ) use self::record::{
	Does , Schedule , after_restore , all , bring_back , count , count_moving , entries_seen ,
	forget_account , hand_on , move_all , rights_of , show_for , size_of ,
};
pub use self::times::Cron;
pub( crate ) use self::undo::{ Changed , take_back };
use crate::apps::Apps;
use crate::docs::Docs;
use crate::encryption::Uuid;
use crate::jobs::{ Jobs , Record as Job , State };
use crate::keeping::steady_now;
use crate::log;
use crate::log::caught;
use crate::notices::{ self , Notice , Way };
use crate::people::{ Instance , People };
use crate::sandboxes::Sandboxes;
use crate::wire::Registry;

/// How often it looks at the clock and at what changed. That is a comparison in memory, unless
/// there is something to do.
const EVERY: Duration = Duration::from_secs( 1 );

/// After how many failures in a row the person is told, and after how many it pauses.
const TOLD_AFTER: u32 = 3;
const PAUSED_AFTER: u32 = 10;

/// The screen of the host that has them all.
const SCREEN: &str = "/_host/jobs";

/// What a call comes from that nobody is there for.
#[ derive( Clone , Copy , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
pub struct Alone {
	/// The schedule or trigger, or the incoming webhook.
	pub id: Uuid ,
	/// How many triggers in a row led to it.
	pub depth: u32 ,
	/// Whether it is a webhook, which anybody outside can set off who knows its address.
	#[ serde( default , skip_serializing_if = "std::ops::Not::not" ) ]
	pub is_hook: bool ,
	/// What its person signed, so that it can add to end-to-end collections.
	#[ serde( default , skip_serializing_if = "Option::is_none" ) ]
	pub right: Option<Uuid> ,
	/// The API key that made the schedule. What runs ends with it.
	#[ serde( default , skip_serializing_if = "Option::is_none" ) ]
	pub by: Option<Uuid> ,
}

/// What this needs of the others.
pub struct Parts {
	pub people: Arc<People> ,
	pub apps: Arc<Apps> ,
	pub docs: Arc<Docs> ,
	pub jobs: Arc<Jobs> ,
	pub sandboxes: Arc<Sandboxes> ,
}

pub struct Schedules {
	parts: Parts ,
	/// By the instance.
	known: Mutex<HashMap<Uuid , Known>> ,
	still_calls: OnceLock<StillCalls> ,
	#[ cfg( test ) ]
	pub( crate ) is_disk_full: std::sync::atomic::AtomicBool ,
}

/// Says whether an API key can still call a lambda with an account in an app: the key, the account, the
/// app and the lambda.
type StillCalls = Box<dyn Fn( Uuid , Uuid , Uuid , &str ) -> Result<bool> + Send + Sync>;

impl Schedules {
	#[ must_use ]
	pub fn new( parts: Parts ) -> Arc<Self> {
		let schedules = Arc::new( Self {
			parts ,
			known: Mutex::default() ,
			still_calls: OnceLock::new() ,
			#[ cfg( test ) ]
			is_disk_full: std::sync::atomic::AtomicBool::default() ,
		});
		let weak = Arc::downgrade( &schedules );
		schedules.parts.jobs.when_closed( move |instance , job , _| {
			let Some( schedules ) = weak.upgrade() else { return };
			if let Err( error ) = schedules.note_end( instance , job ) {
				log!( "[error] how a run of a schedule ended is not saved: {error:#}" );
			}
		});
		schedules
	}

	/// Has the API keys say what the one that made a schedule can still do.
	pub fn ask_keys(
		&self ,
		work: impl Fn( Uuid , Uuid , Uuid , &str ) -> Result<bool> + Send + Sync + 'static ,
	) {
		let _ = self.still_calls.set( Box::new( work ) );
	}

	pub( crate ) fn parts( &self ) -> &Parts {
		&self.parts
	}

	/// Adds the verbs of this module.
	pub fn register( self: &Arc<Self> , registry: &mut Registry ) {
		self.register_for_apps( registry );
		self.register_own( registry );
	}

	/// Runs what is due from now on, until what this gives is dropped.
	///
	/// # Errors
	///
	/// If there can be no thread.
	pub fn start(
		self: &Arc<Self> ,
		is_open: impl Fn() -> bool + Send + 'static ,
	) -> Result<SyncSender<()>> {
		let ( going , gone ) = sync_channel( 0 );
		let weak: Weak<Self> = Arc::downgrade( self );
		thread::Builder::new().name( "schedules".to_owned() ).spawn( move || {
			while gone.recv_timeout( EVERY ) == Err( RecvTimeoutError::Timeout ) {
				let Some( schedules ) = weak.upgrade() else { return };
				if is_open()
					&& let Some( now ) = steady_now()
				{
					let done = caught( || {
						schedules.round( now );
						Ok( () )
					});
					if let Err( error ) = done {
						log!( "[error] schedules: {error:#}" );
					}
				}
			}
		})?;
		Ok( going )
	}

	fn lock( &self ) -> MutexGuard<'_ , HashMap<Uuid , Known>> {
		// What is in there can be found again.
		self.known.lock().unwrap_or_else( PoisonError::into_inner )
	}

	/// Counts how a run ended, and says so if it went wrong too often.
	fn note_end( &self , instance: &Arc<Instance> , job: &Job ) -> Result<()> {
		let Some( alone ) = job.alone.filter( |alone| !alone.is_hook ) else { return Ok( () ) };
		let failed = match job.state {
			State::Failed => true ,
			State::Finished => false ,
			_ => return Ok( () ) ,
		};
		// Most of them only have to be looked at.
		let is_same = |one: &Schedule| !failed && one.failed == 0;
		let found = instance.database.view( |tx| record::find( tx , job.account , alone.id ) )?;
		let Some( before ) = found else {
			// It was for one time, and is gone since it ran.
			return if failed {
				self.tell( job.account , "told.schedule_failed" , &job.from.name , alone.id )
			} else {
				Ok( () )
			};
		};
		if is_same( &before ) {
			return Ok( () );
		}
		let after = instance.database.update( |tx| {
			let Some( before ) = record::find( tx , job.account , alone.id )? else { return Ok( None ) };
			let mut after = before.clone();
			after.failed = if failed { before.failed.saturating_add( 1 ) } else { 0 };
			if after.failed >= PAUSED_AFTER && after.paused.is_none() {
				after.paused = Some( record::Paused::Failed );
			}
			record::put( tx , alone.id , Some( &before ) , Some( &after ) )?;
			Ok( Some( after ) )
		})?;
		let Some( after ) = after else { return Ok( () ) };
		let kind = match after.failed {
			TOLD_AFTER => "told.schedule_failing" ,
			PAUSED_AFTER => "told.schedule_paused" ,
			_ => return Ok( () ) ,
		};
		self.tell( job.account , kind , after.shown_name() , alone.id )
	}

	/// Tells the person of an account something about one of theirs.
	fn tell( &self , account: Uuid , kind: &str , name: &str , id: Uuid ) -> Result<()> {
		let people = &self.parts.people;
		people.database().update( |tx| {
			let Some( person ) = people.who_hears( tx , account )? else { return Ok( () ) };
			let notice = Notice::of_host( kind , &[ ( "name" , name ) ] , SCREEN , Timestamp::now() );
			let notice = Notice { account: Some( account ) , ..notice }.tagged( id.to_string() );
			notices::leave( tx , person , &notice , Way::default() ).map( drop )
		})
	}
}
