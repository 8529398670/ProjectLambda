//! Always-on lambdas: those with `run: always`, which an instance admin switches on for an instance.
//! One thread looks after all of them. It starts each, sees that it stays alive, and starts it again
//! from its last note when it has stopped for any reason.
//!
//! Two copies of one never run together: the next one starts only when the runner has said that
//! nothing of the one before is left.

mod record;
mod running;
mod verbs;

use std::collections::{ HashMap , HashSet };
use std::sync::mpsc::{ RecvTimeoutError , SyncSender , sync_channel };
use std::sync::{ Arc , Condvar , Mutex , MutexGuard , PoisonError , Weak };
use std::thread;
use std::time::{ Duration , Instant };

use anyhow::Result;
use jiff::{ SignedDuration , Timestamp };

use self::record::Record;
pub( crate ) use self::record::show_for;
pub( crate ) use self::running::{ Running , Why };
pub( crate ) use self::verbs::only_always;
use crate::apps::Apps;
use crate::encryption::Uuid;
use crate::lambdas::{ AlwaysRun , Lambdas };
use crate::log;
use crate::log::caught;
use crate::people::{ Instance , People };
use crate::pieces::{ Piece , PieceKind };
use crate::sandboxes::Sandboxes;
use crate::wire::Failure;

/// How often the thread looks.
const EVERY: Duration = Duration::from_secs( 1 );

/// How long one has to save its note when it has to stop.
pub const STOP_WAIT: Duration = Duration::from_secs( 30 );

/// How long a stop of the host waits after that for what is left.
const LAST_WAIT: Duration = Duration::from_secs( 10 );

/// How often its key is renewed, and how long each lasts.
const RENEWED: Duration = Duration::from_secs( 10 * 60 );
pub( crate ) const KEY_LASTS: SignedDuration = SignedDuration::from_mins( 20 );

/// How long one runs without a failure until all is well.
const GOOD_AFTER: Duration = Duration::from_secs( 10 * 60 );

/// The longest wait before one starts again.
const LONGEST_PAUSE: Duration = Duration::from_secs( 300 );

/// After how many failures in a row the owner is told.
const TOLD_AFTER: u32 = 5;

/// What the settings say about them.
#[ derive( Clone , Copy , Debug , PartialEq , Eq ) ]
pub struct Settings {
	/// How many can run.
	pub most: usize ,
	/// What they get together, in bytes.
	pub memory: u64 ,
	/// How long one may say nothing.
	pub quiet: Duration ,
}

/// What this needs of the others.
pub struct Parts {
	pub people: Arc<People> ,
	pub apps: Arc<Apps> ,
	pub lambdas: Arc<Lambdas> ,
	pub sandboxes: Arc<Sandboxes> ,
}

/// The instance and the lambda.
type Place = ( Uuid , Uuid );

pub struct Always {
	parts: Parts ,
	settings: Settings ,
	inner: Mutex<Inner> ,
	/// Is told when one has ended.
	ended: Condvar ,
	/// Has the thread look at once.
	wake: Mutex<Option<SyncSender<()>>> ,
}

#[ derive( Default ) ]
struct Inner {
	entries: HashMap<Place , Entry> ,
	/// Until when they have to be over, once the host stops.
	ends: Option<Instant> ,
}

/// What is known of one that is on, or was a moment ago.
struct Entry {
	/// That of its settings and its version when it was started.
	stamp: ( Uuid , ( Uuid , Option<Uuid> ) ) ,
	running: Option<Arc<Running>> ,
	/// How often it failed in a row.
	failed: u32 ,
	/// Why the last time.
	reason: String ,
	/// When it can start again.
	next: Option<( Instant , Timestamp )> ,
	/// Why it does not run although it is on.
	held: Option<Held> ,
	/// Whether the host still has to hear that it works. It can have failed before a start.
	is_unsure: bool ,
	/// What it holds while it runs, in bytes.
	memory: u64 ,
}

/// Why one that is on does not run.
#[ derive( Clone , Copy , Debug , PartialEq , Eq ) ]
enum Held {
	/// Its person has no place there now.
	Person ,
	/// One of its collections is not there any more.
	Collection ,
	/// More are on than fit.
	Room ,
}

/// How one is, for the screen.
enum State {
	Off ,
	Starts ,
	Runs ,
	Stops ,
	Waits { failed: u32 , reason: String , next: Timestamp } ,
	Held( Held ) ,
}

impl State {
	fn name( &self ) -> &'static str {
		match self {
			Self::Off => "off" ,
			Self::Starts => "starts" ,
			Self::Runs => "runs" ,
			Self::Stops => "stops" ,
			Self::Waits { .. } => "waits" ,
			Self::Held( Held::Person ) => "no_person" ,
			Self::Held( Held::Collection ) => "no_collection" ,
			Self::Held( Held::Room ) => "no_room" ,
		}
	}
}

impl Default for Entry {
	fn default() -> Self {
		let nothing = Uuid( [ 0; 16 ] );
		Self {
			stamp: ( nothing , ( nothing , None ) ) ,
			running: None ,
			failed: 0 ,
			reason: String::new() ,
			next: None ,
			held: None ,
			is_unsure: true ,
			memory: 0 ,
		}
	}
}

/// One that should run.
struct Wanted {
	instance: Arc<Instance> ,
	lambda: Arc<Piece> ,
	record: Record ,
}

/// How long one rests that has failed, by how often it has in a row.
fn pause_after( failed: u32 ) -> Duration {
	Duration::from_secs( 1 << failed.saturating_sub( 1 ).min( 9 ) ).min( LONGEST_PAUSE )
}

impl Always {
	#[ must_use ]
	pub fn new( parts: Parts , settings: Settings ) -> Arc<Self> {
		let ( inner , ended , wake ) = ( Mutex::default() , Condvar::new() , Mutex::default() );
		Arc::new( Self { parts , settings , inner , ended , wake } )
	}

	/// Keeps those running that are on, until what this gives is dropped.
	///
	/// # Errors
	///
	/// If there can be no thread.
	pub fn start(
		self: &Arc<Self> ,
		is_open: impl Fn() -> bool + Send + 'static ,
	) -> Result<SyncSender<()>> {
		let ( going , gone ) = sync_channel( 1 );
		*self.wake.lock().unwrap_or_else( PoisonError::into_inner ) = Some( going.clone() );
		let weak: Weak<Self> = Arc::downgrade( self );
		thread::Builder::new().name( "always".to_owned() ).spawn( move || {
			while gone.recv_timeout( EVERY ) != Err( RecvTimeoutError::Disconnected ) {
				let Some( all ) = weak.upgrade() else { return };
				if !is_open() {
					continue;
				}
				if let Err( error ) = caught( || {
					all.round();
					Ok( () )
				}) {
					log!( "[error] always-on lambdas: {error:#}" );
				}
			}
		})?;
		Ok( going )
	}

	/// Has the thread look now.
	fn look( &self ) {
		if let Some( wake ) = &*self.wake.lock().unwrap_or_else( PoisonError::into_inner ) {
			// If it is told already, once is enough.
			let _ = wake.try_send( () );
		}
	}

	/// Tells every one that the host stops. It does not wait, and none starts after.
	pub fn stop( &self ) {
		self.stop_within( STOP_WAIT );
	}

	/// The same with another time that they have.
	pub fn stop_within( &self , time: Duration ) {
		let mut inner = self.lock();
		if inner.ends.is_some() {
			return;
		}
		inner.ends = Some( Instant::now() + time + LAST_WAIT );
		for running in inner.entries.values().filter_map( |one| one.running.as_ref() ) {
			running.ask_to_stop( Why::HostStops , time );
		}
	}

	/// Waits until none runs any more, after `stop`.
	pub fn wait( &self ) {
		let mut inner = self.lock();
		let ends = inner.ends.unwrap_or_else( Instant::now );
		while inner.entries.values().any( |one| one.running.is_some() ) {
			let left = ends.saturating_duration_since( Instant::now() );
			if left.is_zero() {
				log!( "[stop] some always-on lambdas still ran" );
				return;
			}
			let waited = self.ended.wait_timeout( inner , left );
			inner = waited.unwrap_or_else( PoisonError::into_inner ).0;
		}
	}

	/// The live lambdas with `run: always`.
	fn lambdas( &self ) -> Vec<Arc<Piece>> {
		let all = self.parts.apps.pieces().all().into_iter();
		all.filter( |one| one.kind == PieceKind::Lambda && one.needs.is_always ).collect()
	}

	fn lock( &self ) -> MutexGuard<'_ , Inner> {
		self.inner.lock().unwrap_or_else( PoisonError::into_inner )
	}

	fn state_of( &self , instance: Uuid , lambda: Uuid ) -> State {
		let inner = self.lock();
		let Some( entry ) = inner.entries.get( &( instance , lambda ) ) else { return State::Off };
		if let Some( running ) = &entry.running {
			return match running.why() {
				Some( _ ) => State::Stops ,
				None if running.began().is_some() => State::Runs ,
				None => State::Starts ,
			};
		}
		if let Some( held ) = entry.held {
			return State::Held( held );
		}
		match entry.next {
			Some( ( _ , next ) ) => {
				State::Waits { failed: entry.failed , reason: entry.reason.clone() , next }
			}
			None => State::Starts ,
		}
	}

	/// Forgets what went wrong with one that somebody has saved.
	fn begin_anew( &self , instance: Uuid , lambda: Uuid ) {
		if let Some( entry ) = self.lock().entries.get_mut( &( instance , lambda ) ) {
			( entry.failed , entry.next , entry.held ) = ( 0 , None , None );
		}
	}

	/// Fails if one more does not fit, besides those that are on. One that is on already does not
	/// count against itself.
	fn check_room( &self , lambda: &Piece , own: Place ) -> Result<()> {
		let ( mut count , mut bytes ) = ( 1 , self.parts.sandboxes.memory_of( lambda ) );
		for one in self.all_wanted().0 {
			if ( one.instance.id , one.lambda.id ) != own {
				count += 1;
				bytes += self.parts.sandboxes.memory_of( &one.lambda );
			}
		}
		if count > self.settings.most {
			let message = format!(
				"At most {} always-on lambdas can be on at once. Switch another one off first." ,
				self.settings.most
			);
			return Err( Failure::not_allowed( &message ).into() );
		}
		if !self.fits( bytes ) {
			let message =
				"There is not enough memory for it besides the other always-on lambdas.";
			return Err( Failure::not_allowed( message ).into() );
		}
		Ok( () )
	}

	fn fits( &self , bytes: u64 ) -> bool {
		let all = self.parts.apps.pieces().all().into_iter();
		let called = all.filter( |one| one.kind == PieceKind::Lambda && !one.needs.is_always );
		let largest = called.map( |one| self.parts.sandboxes.memory_of( &one ) ).max();
		bytes <= self.settings.memory
			&& self.parts.sandboxes.can_hold( bytes , largest.unwrap_or( 0 ) )
	}

	/// Those that are on in every instance, the oldest first, and the instances that could not be
	/// read.
	fn all_wanted( &self ) -> ( Vec<Wanted> , HashSet<Uuid> ) {
		let lambdas: HashMap<_ , _> =
			self.lambdas().into_iter().map( |lambda| ( lambda.id , lambda ) ).collect();
		let ( mut wanted , mut unread ) = ( Vec::new() , HashSet::new() );
		for instance in self.parts.people.instances() {
			if instance.is_test || instance.removed().is_some() {
				continue;
			}
			match instance.database.view( record::all ) {
				Ok( all ) => {
					for ( id , record ) in all {
						if let Some( lambda ) = lambdas.get( &id ).filter( |_| record.is_on ) {
							let ( instance , lambda ) =
								( Arc::clone( &instance ) , Arc::clone( lambda ) );
							wanted.push( Wanted { instance , lambda , record } );
						}
					}
				}
				Err( error ) => {
					log!( "[error] the always-on lambdas of {}: {error:#}" , instance.id );
					unread.insert( instance.id );
				}
			}
		}
		wanted.sort_by_key( |one| one.record.since );
		( wanted , unread )
	}

	/// Why one cannot run now, besides the room for it. What it needs can come back.
	fn held( &self , one: &Wanted ) -> Option<Held> {
		if let Err( failure ) = self.parts.people.check_place( one.record.account )
			&& failure != Failure::host_failed()
		{
			return Some( Held::Person );
		}
		let is_gone = |id: &Uuid| one.instance.collections.by_id( *id ).is_none();
		one.record.known.iter().any( is_gone ).then_some( Held::Collection )
	}

	/// Compares what should run with what does.
	pub( crate ) fn round( self: &Arc<Self> ) {
		if self.lock().ends.is_some() {
			return;
		}
		let is_resting = self.parts.people.maintenance_now().is_some();
		let ( wanted , unread ) = self.all_wanted();
		let ( mut count , mut bytes ) = ( 0 , 0 );
		let mut there = HashSet::new();
		let mut good = Vec::new();
		let mut starts = Vec::new();
		// What one holds that still stops is free only after it.
		let mut all = 0;
		let held: Vec<_> = wanted.iter().map( |one| self.held( one ) ).collect();
		let admitted: Vec<_> = wanted
			.iter()
			.zip( held )
			.map( |( one , held )| {
				held.or_else( || {
					let more = bytes + self.parts.sandboxes.memory_of( &one.lambda );
					if count >= self.settings.most || !self.fits( more ) {
						return Some( Held::Room );
					}
					( count , bytes ) = ( count + 1 , more );
					None
				})
			})
			.collect();
		let mut inner = self.lock();
		if inner.ends.is_some() {
			return;
		}
		for ( one , held ) in wanted.into_iter().zip( admitted ) {
			let place = ( one.instance.id , one.lambda.id );
			there.insert( place );
			let entry = inner.entries.entry( place ).or_default();
			entry.held = held;
			let memory =
				if held.is_none() { self.parts.sandboxes.memory_of( &one.lambda ) } else { 0 };
			all += if entry.running.is_some() { memory.max( entry.memory ) } else { memory };
			let stamp = ( one.record.stamp , one.lambda.stamp() );
			if let Some( running ) = &entry.running {
				if held.is_some() {
					running.ask_to_stop_once( Why::Off );
				} else if is_resting {
					running.ask_to_stop_once( Why::HostStops );
				} else if entry.stamp.0 != stamp.0 {
					running.ask_to_stop_once( Why::Changed );
				} else if entry.stamp.1 != stamp.1 {
					running.ask_to_stop_once( Why::NewVersion );
				} else if running.is_quiet( self.settings.quiet ) && running.why().is_none() {
					running.ask_to_stop( Why::Quiet , Duration::ZERO );
				}
				if let Some( key ) = running.key_to_renew( RENEWED ) {
					self.parts.people.renew_call_key( key , Timestamp::now() + KEY_LASTS );
				}
				let is_good =
					running.began().is_some_and( |began| began.elapsed() >= GOOD_AFTER );
				if is_good && ( entry.failed > 0 || entry.is_unsure ) {
					( entry.failed , entry.is_unsure ) = ( 0 , false );
					good.push( Arc::clone( &one.lambda ) );
				}
				continue;
			}
			let is_time = entry.next.is_none_or( |( next , _ )| next <= Instant::now() );
			if held.is_none() && !is_resting && is_time {
				let running = Running::new( &one.instance , one.lambda.id , false );
				( entry.running , entry.stamp , entry.memory ) =
					( Some( Arc::clone( &running ) ) , stamp , memory );
				starts.push( ( place , one , running ) );
			}
		}
		inner.entries.retain( |place , entry| {
			if there.contains( place ) || unread.contains( &place.0 ) {
				return true;
			}
			if let Some( running ) = &entry.running {
				running.ask_to_stop_once( Why::Off );
				all += entry.memory;
			}
			entry.running.is_some()
		});
		drop( inner );
		self.parts.sandboxes.hold( all );
		for lambda in good {
			self.tell( &lambda , false );
		}
		for ( place , one , running ) in starts {
			let all = Arc::clone( self );
			let work = move || all.run( place , &one , &running );
			if let Err( error ) = thread::Builder::new().name( "always-on".to_owned() ).spawn( work ) {
				log!( "[error] no thread for an always-on lambda: {error}" );
				self.note_end( place , None , None , "it had no thread" );
			}
		}
	}

	/// Runs one until it stops, and until nothing of it is left.
	fn run( &self , place: Place , one: &Wanted , running: &Arc<Running> ) {
		let reason = caught( || {
			let note = one.instance.database.view( |tx| record::note( tx , one.lambda.id ) )?;
			Ok( self.parts.lambdas.run_always( &AlwaysRun {
				lambda: &one.lambda ,
				instance: &one.instance ,
				account: one.record.account ,
				collections: verbs::reached( &one.record.collections ) ,
				running ,
				note ,
				trial: None ,
				quiet: self.settings.quiet ,
			}))
		});
		let reason = reason.unwrap_or_else( |error| {
			log!( "[error] an always-on lambda: {error:#}" );
			"the host failed".to_owned()
		});
		self.note_end( place , Some( &one.lambda ) , Some( running ) , &reason );
	}

	/// Notes that one has ended, and says when it can start again.
	fn note_end(
		&self ,
		place: Place ,
		lambda: Option<&Piece> ,
		running: Option<&Running> ,
		reason: &str ,
	) {
		let why = running.and_then( Running::why );
		// Whatever it did after somebody had it stop is no failure.
		let has_failed = why.is_none_or( |why| why == Why::Quiet );
		let was_good =
			running.and_then( Running::began ).is_some_and( |began| began.elapsed() >= GOOD_AFTER );
		let mut is_told = false;
		let mut inner = self.lock();
		if let Some( entry ) = inner.entries.get_mut( &place ) {
			entry.running = None;
			entry.next = None;
			if has_failed {
				entry.failed = if was_good { 1 } else { entry.failed.saturating_add( 1 ) };
				entry.reason = reason.to_owned();
				let pause = pause_after( entry.failed );
				let at = Timestamp::now() + SignedDuration::try_from( pause ).unwrap_or_default();
				entry.next = Some( ( Instant::now() + pause , at ) );
				entry.is_unsure = true;
				is_told = entry.failed == TOLD_AFTER;
			}
		}
		drop( inner );
		self.ended.notify_all();
		if let Some( lambda ) = lambda {
			log!( "[always] {} in {} has stopped: {reason}" , lambda.name , place.0 );
			if is_told {
				self.tell( lambda , true );
			}
		}
		self.look();
	}

	/// Lets the owner know that one fails again and again, or that it works.
	fn tell( &self , lambda: &Piece , is_failing: bool ) {
		if let Err( error ) = self.parts.lambdas.note_failing( lambda , is_failing ) {
			log!( "[error] noting how {} runs: {error:#}" , lambda.name );
		}
	}
}

impl Running {
	/// Has it stop with the time that it needs to save its note, unless it has to already.
	fn ask_to_stop_once( &self , why: Why ) {
		if self.why().is_none() {
			self.ask_to_stop( why , STOP_WAIT );
		}
	}
}

#[ cfg( test ) ]
mod tests {
	use super::*;

	#[ test ]
	fn each_wait_is_twice_as_long() {
		let waits: Vec<_> = ( 1..12 ).map( |failed| pause_after( failed ).as_secs() ).collect();
		assert_eq!( waits , [ 1 , 2 , 4 , 8 , 16 , 32 , 64 , 128 , 256 , 300 , 300 ] );
	}
}
