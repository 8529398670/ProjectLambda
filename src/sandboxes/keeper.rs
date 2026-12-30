//! Keeps lambdas ready that will probably be called soon, ends what nobody needs any more, and
//! saves when they were called.

use std::mem::take;
use std::sync::mpsc::{ Receiver , RecvTimeoutError };
use std::sync::{ Arc , Weak };
use std::time::{ Duration , Instant };

use anyhow::Result;
use jiff::Timestamp;
use serde::{ Deserialize , Serialize };

use super::habit::{ Habit , Past };
use super::{ Alive , Given , Known , Room , Sandboxes , State , What , end };
use crate::encryption::Uuid;
use crate::log;
use crate::pieces::Ready;
use crate::store::{ Database , LAMBDA_TIMES };

/// How often it looks while there are sandboxes that wait, and while there are none.
const SOON: Duration = Duration::from_secs( 1 );
const LATER: Duration = Duration::from_secs( 60 );

/// How often the times are saved.
const SAVES: Duration = Duration::from_secs( 30 );

/// How long none is made ready after one that ended by itself, or did not start.
const AFTER_BROKEN: Duration = Duration::from_secs( 60 );

/// What a start is thought to take before there was one.
const USUAL_START: Duration = Duration::from_millis( 200 );

/// All calls of a lambda on one day.
#[ derive( Clone , Copy , Debug , Default , PartialEq , Eq , Serialize , Deserialize ) ]
pub( super ) struct Day {
	pub calls: u64 ,
	/// What they took together, and the longest of them, in milliseconds.
	pub took: u64 ,
	pub longest: u64 ,
	/// The most memory that one used, in bytes.
	pub memory: u64 ,
}

impl Day {
	fn and( self , other: Self ) -> Self {
		Self {
			calls: self.calls + other.calls ,
			took: self.took.saturating_add( other.took ) ,
			longest: self.longest.max( other.longest ) ,
			memory: self.memory.max( other.memory ) ,
		}
	}
}

/// Works until the sandboxes are gone or stopped.
pub( super ) fn keep( all: &Weak<Sandboxes> , woken: &Receiver<()> ) {
	loop {
		let Some( wait ) = all.upgrade().and_then( |all| all.tend() ) else { return };
		if woken.recv_timeout( wait ) == Err( RecvTimeoutError::Disconnected ) {
			return;
		}
	}
}

/// Where the times of one day of a lambda are.
fn place_of( lambda: Uuid , day: &str ) -> Vec<u8> {
	[ lambda.as_bytes() , day.as_bytes() ].concat()
}

impl Known {
	pub fn read( what: What , database: &Database ) -> Result<Self> {
		let habit: Option<Habit> =
			database.view( |tx| tx.get( LAMBDA_TIMES , what.id.as_bytes() ) )?;
		let habit = habit.unwrap_or_default();
		let ( latest , days ) = ( habit.latest() , Default::default() );
		let what = Arc::new( what );
		Ok( Self { what , habit , latest , soon: 0 , start: USUAL_START , paused: None , days } )
	}

	pub fn add( &mut self , past: Past ) {
		self.habit.add( past );
		let day = self.days.entry( past.at.strftime( "%Y-%m-%d" ).to_string() ).or_default();
		let more = Day { calls: 1 , took: past.took , longest: past.took , memory: past.memory };
		*day = day.and( more );
	}

	pub fn dismiss( &mut self , advice: &str ) {
		self.habit.dismiss( advice );
		// So that it is saved.
		let today = Timestamp::now().strftime( "%Y-%m-%d" ).to_string();
		self.days.entry( today ).or_default();
	}

	/// How many should be ready now.
	fn wanted( &self , now: Timestamp , settings: &super::Settings ) -> usize {
		let least = usize::from( self.what.ready == Ready::Always );
		let latest = match self.what.ready {
			Ready::Never => return 0 ,
			_ if self.paused.is_some_and( |until| until > Instant::now() ) => return 0 ,
			_ => self.latest ,
		};
		let least = least.max( self.soon );
		let Some( latest ) = latest else { return least };
		let wanted = self.habit.wanted( now , settings );
		let is_time = now.duration_since( latest ).unsigned_abs() <= wanted.lasts;
		if is_time { wanted.count.max( least ) } else { least }
	}

	/// What one that is ready saves, for each byte it takes.
	#[ allow( clippy::cast_precision_loss , reason = "it is only compared" ) ]
	fn worth( &self , now: Timestamp ) -> f64 {
		self.habit.rate( now ) * self.start.as_secs_f64() / self.what.memory as f64
	}
}

impl State {
	pub fn pause( &mut self , lambda: Uuid ) {
		if let Some( known ) = self.known.get_mut( &lambda ) {
			known.paused = Some( Instant::now() + AFTER_BROKEN );
		}
	}

	pub fn worth_of( &self , lambda: Uuid , now: Timestamp ) -> f64 {
		self.known.get( &lambda ).map_or( 0.0 , |known| known.worth( now ) )
	}

	fn ready_of( &self , lambda: Uuid ) -> usize {
		self.ready.iter().filter( |alive| alive.lambda == lambda ).count()
	}

	/// Takes out those that nobody needs any more, or that ended by themselves.
	fn clean( &mut self , now: Timestamp , settings: &super::Settings ) -> Vec<Alive> {
		let mut gone = Vec::new();
		let is_over =
			|used: &mut super::Used| used.until <= Instant::now() || !used.alive.is_good();
		gone.extend( self.used.extract_if( .. , is_over ).map( |used| used.alive ) );
		let broken: Vec<_> = self.ready.extract_if( .. , |alive| !alive.is_good() ).collect();
		for alive in &broken {
			if alive.born.elapsed() < super::OLD {
				self.pause( alive.lambda );
			}
		}
		gone.extend( broken );
		let mut left: Vec<_> =
			self.known.iter().map( |( id , known )| ( *id , known.wanted( now , settings ) ) ).collect();
		// Those that are paused stay as they are.
		left.retain( |( id , _ )| self.known[ id ].paused.is_none_or( |until| until <= Instant::now() ) );
		for ( id , wanted ) in left {
			let more = self.ready_of( id ).saturating_sub( wanted );
			for _ in 0..more {
				if let Some( place ) = self.ready.iter().position( |alive| alive.lambda == id ) {
					gone.push( self.ready.remove( place ) );
				}
			}
		}
		gone
	}
}

impl Sandboxes {
	/// Does what has to be done now, and gives how long nothing else has to. There is nothing
	/// after a stop.
	fn tend( &self ) -> Option<Duration> {
		let now = Timestamp::now();
		let ( gone , next ) = {
			let mut state = self.lock();
			if state.is_stopped {
				return None;
			}
			( state.clean( now , &self.settings ) , self.next_ready( &mut state , now ) )
		};
		end( gone );
		if let Some( ( what , room , old ) ) = next {
			drop( old );
			self.make_ready( &what , room );
			return Some( Duration::ZERO );
		}
		let ( is_idle , is_due ) = {
			let state = self.lock();
			let is_new = state.known.values().any( |known| !known.days.is_empty() );
			let is_due = is_new && state.saved.is_none_or( |at| at.elapsed() > SAVES );
			( state.used.is_empty() && state.ready.is_empty() && !is_new , is_due )
		};
		if is_due {
			self.save();
		}
		Some( if is_idle { LATER } else { SOON } )
	}

	/// The next lambda that should have one more, with room for it. Calls that wait go first.
	fn next_ready(
		&self ,
		state: &mut State ,
		now: Timestamp ,
	) -> Option<( Arc<What> , Room , Vec<Alive> )> {
		if !state.waiting.is_empty() {
			return None;
		}
		let missing = state
			.known
			.values()
			.filter( |known| known.wanted( now , &self.settings ) > state.ready_of( known.what.id ) );
		let mut missing: Vec<_> =
			missing.map( |known| ( known.worth( now ) , Arc::clone( &known.what ) ) ).collect();
		missing.sort_by( |one , other| other.0.total_cmp( &one.0 ) );
		for ( worth , what ) in missing {
			if let Some( Given::Room { room , old } ) = self.make_room( state , what.memory , worth ) {
				return Some( ( what , room , old ) );
			}
		}
		None
	}

	fn make_ready( &self , what: &What , room: Room ) {
		let made = self.start( what , room );
		let mut state = self.lock();
		match made {
			Ok( alive ) if state.is_stopped => {
				drop( state );
				drop( alive );
			}
			// A release can have come in between.
			Ok( alive )
				if state
					.known
					.get( &what.id )
					.is_none_or( |known| known.what.stamp != alive.stamp ) =>
			{
				drop( state );
				drop( alive );
			}
			Ok( alive ) => {
				state.ready.push( alive );
				self.give( state );
			}
			Err( error ) => {
				state.pause( what.id );
				drop( state );
				log!( "[error] {} is not kept ready: {error:#}" , what.name );
			}
		}
	}

	/// Saves the times that are new.
	pub( super ) fn save( &self ) {
		let new: Vec<_> = {
			let mut state = self.lock();
			state.saved = Some( Instant::now() );
			let new = state.known.values_mut().filter( |known| !known.days.is_empty() );
			new.map( |known| ( known.what.id , known.habit.clone() , take( &mut known.days ) ) )
				.collect()
		};
		if new.is_empty() {
			return;
		}
		let saved = self.people.database().update( |tx| {
			for ( lambda , habit , days ) in &new {
				tx.replace( LAMBDA_TIMES , lambda.as_bytes() , habit )?;
				for ( day , more ) in days {
					let place = place_of( *lambda , day );
					let before: Option<Day> = tx.get( LAMBDA_TIMES , &place )?;
					tx.put( LAMBDA_TIMES , &place , &before.unwrap_or_default().and( *more ) )?;
				}
			}
			Ok( () )
		});
		if let Err( error ) = saved {
			log!( "[error] the times of lambdas were not saved: {error:#}" );
		}
	}
}
