//! What is not there any more but can still come back, and what tidies up after it: each hour
//! what is past its time, and each night the old copies and the empty room in the databases.

use std::sync::mpsc::{ Receiver , RecvTimeoutError , SyncSender , sync_channel };
use std::sync::{ Arc , Mutex , PoisonError , Weak };
use std::thread;
use std::time::{ Duration , Instant };

use anyhow::{ Context as _ , Result };
use jiff::Timestamp;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use serde::{ Deserialize , Serialize };

use crate::actions;
use crate::collections::Collections;
use crate::config::edit::New;
use crate::encryption::Uuid;
use crate::links;
use crate::lists;
use crate::log;
use crate::people::Instance;
use crate::pieces::Trial;
use crate::releases::Engine;
use crate::schedules;
use crate::store::{ CLOCK , REMOVED , Tx , WriteTx };
use crate::wire::Failure;

const HOUR: Duration = Duration::from_secs( 60 * 60 );
const DAY: Duration = Duration::from_secs( 24 * 60 * 60 );

/// How much a clock can be set in an hour without anyone having to wonder.
const SLACK: Duration = Duration::from_secs( 10 * 60 );

/// From when on it is night, in hours of the day.
const NIGHT: i8 = 3;

/// A database that is smaller is never copied, in bytes.
const SMALL: u64 = 10_000_000;

/// An app or a repo that was removed. An instance has it in its own record, and a collection in
/// that of its instance.
#[ derive( Clone , Debug , Serialize , Deserialize ) ]
pub struct Removed {
	pub name: String ,
	pub at: Timestamp ,
	pub what: What ,
}

/// With what brings it back.
#[ derive( Clone , Debug , Serialize , Deserialize ) ]
pub enum What {
	/// Its folder is still there.
	App { slug: String } ,
	/// What the settings had of it: each key, its value, and whether that is a text.
	Repo( Vec<( String , String , bool )> ) ,
}

impl Removed {
	/// # Errors
	///
	/// Those of the disk.
	pub fn put( &self , tx: &WriteTx , id: Uuid ) -> Result<()> {
		tx.put( REMOVED , id.as_bytes() , self )
	}

	fn all( tx: &Tx ) -> Result<Vec<( Uuid , Self )>> {
		let all = tx.all( REMOVED )?.into_iter();
		all.map( |( place , removed )| Ok( ( Uuid::from_slice( &place )? , removed ) ) ).collect()
	}
}

/// Something that can come back, as the owner sees it.
pub struct Shown {
	pub kind: &'static str ,
	pub id: Uuid ,
	/// Where it was, if it is a collection. If it is an instance, it is this one.
	pub instance: Option<Arc<Instance>> ,
	pub name: String ,
	pub at: Timestamp ,
	pub until: Timestamp ,
}

/// What time it is, as far as that can be trusted. A clock that is set wrong for a while must
/// not delete what it makes look old.
#[ derive( Clone , Copy , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
struct Clock {
	/// What it said when it was looked at last.
	said: Timestamp ,
	/// Up to when things are deleted.
	trusted: Timestamp ,
	/// How much longer it has to go on like this before it is believed again, in seconds.
	doubt: u64 ,
	/// The last night in which everything was tidied up.
	night: Option<Date> ,
}

impl Clock {
	/// Looks at the clock again. `passed` is how long it has been since the last look, or nothing
	/// if the host was off.
	fn look( old: Option<Self> , said: Timestamp , passed: Option<Duration> ) -> Self {
		let Some( old ) = old else { return Self { said , trusted: said , doubt: 0 , night: None } };
		if said < old.said {
			let trusted = said.min( old.trusted + passed.unwrap_or_default() );
			return Self { said , trusted , doubt: 0 , night: old.night };
		}
		let is_jump = said > old.said + passed.unwrap_or( DAY ) + SLACK;
		let passed = passed.unwrap_or_default();
		let doubt =
			if is_jump { DAY.as_secs() } else { old.doubt.saturating_sub( passed.as_secs() ) };
		let trusted = if doubt == 0 { said } else { said.min( old.trusted + passed ) };
		Self { said , trusted , doubt , night: old.night }
	}
}

/// What time it was at the last look, as far as that could be trusted.
static TRUSTED: Mutex<Option<( Instant , Timestamp )>> = Mutex::new( None );

/// What time it is for docs that delete themselves. A clock that jumps ahead does not end them.
#[ must_use ]
pub fn trusted_now() -> Timestamp {
	let now = Timestamp::now();
	let last = *TRUSTED.lock().unwrap_or_else( PoisonError::into_inner );
	last.map_or( now , |( looked , trusted )| now.min( trusted + looked.elapsed() + SLACK ) )
}

/// Tidies up, and knows what the owner removed.
pub struct Keeping {
	engine: Arc<Engine> ,
	/// How long something removed can come back.
	removed: Duration ,
	looked: Mutex<Option<Instant>> ,
	/// Its thread ends when this goes.
	_going: SyncSender<()> ,
}

impl Keeping {
	/// # Errors
	///
	/// If there can be no thread.
	pub fn new( engine: Arc<Engine> , removed: Duration ) -> Result<Arc<Self>> {
		let ( going , gone ) = sync_channel( 0 );
		let keeping = Arc::new( Self { engine , removed , looked: Mutex::default() , _going: going } );
		let weak = Arc::downgrade( &keeping );
		thread::Builder::new()
			.name( "keeping".to_owned() )
			.spawn( move || tidy_often( &weak , &gone ) )?;
		Ok( keeping )
	}

	/// Everything removed that can come back, the last removed first.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn all( &self ) -> Result<Vec<Shown>> {
		let people = &self.engine.host().people;
		let mut all = Vec::new();
		for ( id , removed ) in people.database().view( Removed::all )? {
			let kind = match removed.what {
				What::App { .. } => "app" ,
				What::Repo( _ ) => "repo" ,
			};
			let until = removed.at + self.removed;
			let ( name , at ) = ( removed.name , removed.at );
			all.push( Shown { kind , id , instance: None , name , at , until } );
		}
		for instance in people.instances() {
			// What is in one that was removed comes back with it, or goes with it.
			if let Some( at ) = instance.removed() {
				all.push( Shown {
					kind: "instance" ,
					id: instance.id ,
					name: instance.name() ,
					instance: Some( instance ) ,
					at ,
					until: at + self.removed ,
				});
				continue;
			}
			for one in Collections::removed( &instance.database )? {
				all.push( Shown {
					kind: "collection" ,
					id: one.id ,
					instance: Some( Arc::clone( &instance ) ) ,
					name: one.name ,
					at: one.at ,
					until: one.at + self.removed ,
				});
			}
		}
		all.sort_by_key( |one| std::cmp::Reverse( one.at ) );
		Ok( all )
	}

	/// Every instance but those that were removed. What is in these stays as it is, so that they
	/// come back whole.
	fn instances( &self ) -> impl Iterator<Item = Arc<Instance>> {
		let all = self.engine.host().people.instances().into_iter();
		all.filter( |instance| instance.removed().is_none() )
	}

	fn find( &self , id: Uuid ) -> Result<Shown> {
		let found = self.all()?.into_iter().find( |one| one.id == id );
		found.ok_or_else( || Failure::not_found( "This is not in the trash." ).into() )
	}

	/// Notes what the settings had of a repo that is about to go, and gives how to forget it.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn note_repo( &self , name: &str , settings: Vec<( String , String , bool )> ) -> Result<Uuid> {
		let id = Uuid::random();
		let removed =
			Removed { name: name.to_owned() , at: Timestamp::now() , what: What::Repo( settings ) };
		self.engine.host().people.database().update( |tx| removed.put( tx , id ) )?;
		Ok( id )
	}

	/// Forgets a repo that was noted.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn forget( &self , id: Uuid ) -> Result<()> {
		self.engine.host().people.database().update( |tx| tx.delete( REMOVED , id.as_bytes() ) )
	}

	/// Brings something back. The inner error says why it cannot.
	///
	/// # Errors
	///
	/// Those of the disk, and `not_found`.
	pub fn restore( &self , id: Uuid ) -> Result<Result<() , String>> {
		let found = self.find( id )?;
		if let Some( instance ) = found.instance {
			if found.kind == "instance" {
				self.engine.host().people.bring_back( &instance )?;
				// Something its apps need can be newer than what it has.
				return self.engine.host().apps.prepare( &Trial::default() ).map( Ok );
			}
			let back = instance.collections.bring_back( id , &instance.database )?;
			return Ok( back.map( |_| () ) );
		}
		let host = self.engine.host();
		let removed: Option<Removed> =
			host.people.database().view( |tx| tx.get( REMOVED , id.as_bytes() ) )?;
		let removed = removed.context( "it was just there" )?;
		match removed.what {
			What::App { slug } => host.apps.bring_back( id , &slug ) ,
			What::Repo( settings ) => {
				if self.engine.problems().contains_key( &removed.name ) {
					return Ok( Err( format!( "There is already a repo {}." , removed.name ) ) );
				}
				let new = settings.into_iter().map( |( key , value , is_text )| {
					( key , if is_text { New::Text( value ) } else { New::Plain( value ) } )
				});
				let new = New::Map( new.collect() );
				let done =
					self.engine.change_repos( &[ ( &[ "repos" , &removed.name ] , Some( &new ) ) ] )?;
				if done.is_ok() {
					self.forget( id )?;
				}
				Ok( done )
			}
		}
	}

	/// Deletes something for good.
	///
	/// # Errors
	///
	/// Those of the disk, and `not_found`.
	pub fn purge( &self , id: Uuid ) -> Result<()> {
		self.purge_one( &self.find( id )? )
	}

	fn purge_one( &self , one: &Shown ) -> Result<()> {
		let host = self.engine.host();
		match &one.instance {
			Some( instance ) if one.kind == "instance" => {
				for ( id , name , is_elsewhere ) in host.apps.in_instance( instance.id ) {
					if !is_elsewhere {
						// Nobody could open it any more. It can come back for another one.
						host.apps.remove( id , Timestamp::now() )?;
						continue;
					}
					if let Err( problem ) = host.apps.change_instances( id , instance , false )? {
						log!( "[apps] {name} still names an instance that is gone: {problem}" );
					}
				}
				host.people.purge_instance( instance )
			}
			Some( instance ) => host.docs.purge_collection( instance , one.id , one.until ) ,
			None if one.kind == "app" => host.apps.purge( one.id ) ,
			None => self.forget( one.id ) ,
		}
	}

	/// Leaves no old copies, or nothing in the trash, from before `end`.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn shorten( &self , copies: bool , trash: bool , end: Timestamp ) -> Result<()> {
		let host = self.engine.host();
		for instance in self.instances() {
			for collection in instance.collections.all() {
				host.docs.shorten( &instance , &collection , ( copies , trash ) , end )?;
				if trash {
					host.attached.empty_trash( &instance , &collection , end )?;
				}
			}
		}
		if trash {
			for one in self.all()?.into_iter().filter( |one| one.at <= end ) {
				self.purge_one( &one )?;
			}
		}
		Ok( () )
	}

	/// Does what is due now.
	fn tidy( &self ) -> Result<()> {
		let database = self.engine.host().people.database();
		let mut looked = self.looked.lock().unwrap_or_else( PoisonError::into_inner );
		let passed = looked.replace( Instant::now() ).map( |last| last.elapsed() );
		let old = database.view( |tx| tx.get( CLOCK , &[] ) )?;
		let mut clock = Clock::look( old , Timestamp::now() , passed );
		if clock.doubt > 0 && old.is_none_or( |old| old.doubt == 0 ) {
			log!(
				"[keeping] the clock jumped. Nothing is deleted for its new time until a day has passed"
			);
		}
		let here = clock.said.to_zoned_datetime( TimeZone::system() );
		let is_night = here.hour() >= NIGHT && clock.night != Some( here.date() );
		if is_night {
			clock.night = Some( here.date() );
		}
		database.update( |tx| tx.put( CLOCK , &[] , &clock ) )?;
		*TRUSTED.lock().unwrap_or_else( PoisonError::into_inner ) =
			Some( ( Instant::now() , clock.trusted ) );
		drop( looked );
		self.sweep( clock.trusted );
		if is_night {
			self.thin( clock.trusted );
			self.engine.host().people.count_anew();
			self.shrink( SMALL );
		}
		Ok( () )
	}

	/// Deletes what is past its time. What goes wrong with one instance leaves the others.
	pub( crate ) fn sweep( &self , now: Timestamp ) {
		let host = self.engine.host();
		for instance in self.instances() {
			say( "what is past its time" , host.docs.sweep( &instance , now ) );
			let all = instance.collections.all();
			let ends = all.iter().map( |one| ( one.id , now - one.keep.undo ) ).collect();
			let swept = instance.database.update( |tx| actions::sweep( tx , &ends ) );
			say( "what cannot be undone any more" , swept );
			say( "lists" , self.sweep_lists( &instance , now ) );
			for collection in all {
				let end = now - collection.keep.in_trash();
				say( "deleted files" , host.attached.empty_trash( &instance , &collection , end ) );
			}
		}
		let removed = self.all().and_then( |all| {
			all.iter().filter( |one| one.until <= now ).try_for_each( |one| self.purge_one( one ) )
		});
		say( "what was removed" , removed );
		say( "an old owner list" , host.people.forget_other_list( now ) );
	}

	/// Takes the lists away from accounts that were removed, if the host stopped before it could.
	fn sweep_lists( &self , instance: &Instance , now: Timestamp ) -> Result<()> {
		let gone = self.engine.host().people.gone_from( instance.id )?;
		self.engine.host().people.close_keys( instance )?;
		instance.database.update( |tx| {
			for ( account , .. ) in gone {
				lists::forget_account( tx , account , now )?;
				links::forget_account( tx , account , now )?;
				schedules::forget_account( tx , account )?;
			}
			links::end_over( tx , now )?;
			lists::thin_lost( tx , now )
		})
	}

	/// Ends the rights on lists whose time is over by now.
	fn end_rights( &self , now: Timestamp ) -> Result<()> {
		for instance in self.instances() {
			if instance.database.view( |tx| links::has_over( tx , now ) )? {
				instance.database.update( |tx| links::end_over( tx , now ) )?;
			}
			if instance.database.view( |tx| lists::has_over( tx , now ) )? {
				instance.database.update( |tx| lists::end_over( tx , now ) )?;
				// An app can be for a group only.
				self.engine.host().people.end_lost( instance.id )?;
			}
		}
		Ok( () )
	}

	fn thin( &self , now: Timestamp ) {
		for instance in self.instances() {
			say( "old copies" , self.engine.host().docs.thin( &instance , now ) );
		}
	}

	/// Makes the databases smaller that are mostly empty.
	fn shrink( &self , least: u64 ) {
		let host = self.engine.host();
		let mut freed = 0;
		let mut note = |done: Result<u64>| match done {
			Ok( bytes ) => freed += bytes ,
			failed => say( "a database that is mostly empty" , failed.map( |_| () ) ) ,
		};
		note( host.people.database().shrink( least ) );
		note( host.logs.shrink( least ) );
		for instance in host.people.instances() {
			note( instance.database.shrink( least ) );
		}
		if freed > 0 {
			log!( "[keeping] the databases are {} MB smaller" , freed / 1_000_000 );
		}
	}
}

fn say( about: &str , done: Result<()> ) {
	if let Err( error ) = done {
		log!( "[error] {about}: {error:#}" );
	}
}

/// Runs until the module is gone.
fn tidy_often( keeping: &Weak<Keeping> , gone: &Receiver<()> ) {
	loop {
		if let Some( keeping ) = keeping.upgrade() {
			say( "tidying up" , keeping.tidy() );
		}
		// End dates come at midnight, wherever a person is, and nobody waits an hour for that.
		for _ in 0..60 {
			if let Some( keeping ) = keeping.upgrade() {
				let people = &keeping.engine.host().people;
				say( "whose end date has come" , people.pause_those_over() );
				say( "rights that are over" , keeping.end_rights( trusted_now() ) );
			}
			if !matches!( gone.recv_timeout( HOUR / 60 ) , Err( RecvTimeoutError::Timeout ) ) {
				return;
			}
		}
	}
}

#[ cfg( test ) ]
mod tests {
	use super::*;

	#[ test ]
	fn a_clock_that_jumps_deletes_nothing_early() {
		let start: Timestamp = "2026-12-24T12:00:00Z".parse().unwrap();
		let look = |old: Clock , said , passed| Clock::look( Some( old ) , said , passed );
		let first = Clock::look( None , start , None );
		assert_eq!( ( first.trusted , first.doubt ) , ( start , 0 ) );

		// Every hour, and after a short stop.
		let mut now = look( first , start + HOUR , Some( HOUR ) );
		assert_eq!( now.trusted , start + HOUR );
		now = look( now , start + 5 * HOUR , None );
		assert_eq!( now.trusted , start + 5 * HOUR );

		// It is set a year ahead, and back again.
		let good = now;
		let year = 365 * DAY;
		now = look( now , start + year + 6 * HOUR , Some( HOUR ) );
		assert_eq!( now.trusted , start + 6 * HOUR );
		now = look( now , start + year + 7 * HOUR , Some( HOUR ) );
		assert_eq!( now.trusted , start + 7 * HOUR );
		now = look( now , start + 8 * HOUR , Some( HOUR ) );
		assert_eq!( ( now.trusted , now.doubt ) , ( start + 8 * HOUR , 0 ) );

		// The host was off for long, so the new time is right after all.
		now = look( good , start + year , None );
		for hour in 1..24 {
			now = look( now , start + year + hour * HOUR , Some( HOUR ) );
			assert!( now.trusted < start + 2 * DAY , "{hour}" );
		}
		// A restart does not make it believe that sooner.
		now = look( now , start + year + 23 * HOUR , None );
		assert!( now.doubt > 0 );
		now = look( now , start + year + 24 * HOUR , Some( HOUR ) );
		assert_eq!( now.trusted , start + year + 24 * HOUR );
	}
}
