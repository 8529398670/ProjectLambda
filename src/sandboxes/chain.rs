//! Calls that lambdas make. The one that waits for another keeps its memory, so on a full
//! machine they could all wait for each other. Two rules prevent that: a call that only waits
//! does not count toward the limits of its person, and a part of the memory is a reserve that
//! one chain of calls at a time can use. No chain is larger than the reserve, so that one
//! always ends.

use std::sync::{ Arc , MutexGuard };
use std::time::{ Duration , Instant };

use jiff::Timestamp;

use super::{ Ask , Given , Load , NoSandbox , Room , Sandboxes , State , What , has_room };
use crate::encryption::Uuid;
use crate::room::Place;

/// A running call, for those that its lambda makes.
#[ derive( Debug ) ]
pub struct Step {
	/// The places of the calls that lead to this one, and its own at the end.
	path: Vec<u64> ,
	/// The memory of all of them but the first, in bytes.
	nested: u64 ,
	/// When the first one began.
	since: Instant ,
}

/// It says nothing about what a key reaches.
impl PartialEq for Step {
	fn eq( &self , _: &Self ) -> bool {
		true
	}
}

impl Eq for Step {}

impl Step {
	/// That of a call that nothing waits for.
	#[ cfg( test ) ]
	pub( crate ) fn alone() -> Self {
		Self::new( 0 , 0 , None )
	}

	/// The same one, which begins now. Its calls wait behind those that are older.
	pub( crate ) fn anew( &self ) -> Self {
		Self { path: self.path.clone() , nested: self.nested , since: Instant::now() }
	}

	/// Makes the one of a call that has begun.
	pub( super ) fn new( place: u64 , memory: u64 , above: Option<&Self> ) -> Self {
		match above {
			None => Self { path: vec![ place ] , nested: 0 , since: Instant::now() } ,
			Some( above ) => Self {
				path: above.path.iter().copied().chain( [ place ] ).collect() ,
				nested: above.nested + memory ,
				since: above.since ,
			} ,
		}
	}
}

/// A call that has begun, as far as the limits of its person go.
pub( super ) struct Running {
	pub account: Uuid ,
	pub load: Load ,
	/// How many of its own calls it waits for.
	pub waits: usize ,
	/// Since when it waits for any, and how long it did before that.
	pub paused: Option<Instant> ,
	pub nested: Duration ,
	/// What runs, and since when.
	pub what: Arc<What> ,
	pub since: Timestamp ,
}

/// Leaves the call above out of the limits until this goes.
pub( super ) struct Pause {
	above: u64 ,
	home: Arc<Sandboxes> ,
}

impl Drop for Pause {
	fn drop( &mut self ) {
		self.home.lock().resume( self.above );
	}
}

impl Sandboxes {
	/// Checks that a chain of calls can have one more, which needs this much memory.
	pub( super ) fn check_chain( &self , ask: &Ask , memory: u64 ) -> Result<() , NoSandbox> {
		let Some( above ) = &ask.above else { return Ok( () ) };
		if above.path.len() >= self.settings.depth {
			return Err( NoSandbox::TooDeep );
		}
		if above.nested + memory > self.settings.nested_memory {
			return Err( NoSandbox::ChainTooLarge );
		}
		Ok( () )
	}

	/// Leaves the call that this one is for out of the limits, if there is one.
	pub( super ) fn pause( &self , state: &mut State , ask: &Ask ) -> Option<Pause> {
		let above = *ask.above.as_ref()?.path.last()?;
		let home = self.own.upgrade()?;
		// Only if it runs: one that goes at once would wait for the lock that is held here.
		state.pause_call( above ).then( || Pause { above , home } )
	}

	/// Whether a call is the only one that the lambda above waits for. Such a one never finds
	/// the queue full, because there cannot be more of them than calls that run.
	pub( super ) fn is_only_one( state: &State , ask: &Ask ) -> bool {
		let above = ask.above.as_ref().and_then( |above| above.path.last() );
		above.and_then( |own| state.running.get( own ) ).is_some_and( |above| above.waits == 0 )
	}

	/// Gives the reserve to the oldest chain that waits, or to the next call of the chain that
	/// has it.
	pub( super ) fn open_reserve(
		&self ,
		state: &mut MutexGuard<'_ , State> ,
	) -> Option<( Place<Uuid> , Given )> {
		let mut first: Option<( _ , Place<Uuid> , u64 )> = None;
		for place in state.line.in_order() {
			let Some( waiting ) = state.waiting.get( &place.own ) else { continue };
			let Some( above ) = &waiting.ask.above else { continue };
			let load = Load { running: 1 , memory: waiting.memory , cpu: waiting.cpu };
			// Everything in the reserve then waits for this one, directly or not.
			let is_free = state.reserve.iter().all( |( own , _ )| above.path.contains( own ) );
			let may =
				waiting.ask.is_owner || has_room( state , place.asker , &waiting.limits , load );
			let order = ( above.since , place.own );
			if is_free && may && first.as_ref().is_none_or( |( other , .. )| order < *other ) {
				first = Some( ( order , place , waiting.memory ) );
			}
		}
		let ( _ , place , bytes ) = first?;
		state.reserve.push( ( place.own , bytes ) );
		let room =
			Room { bytes , reserved_by: Some( place.own ) , is_held: false , home: self.own.clone() };
		Some( ( place , Given::Room { room , old: Vec::new() } ) )
	}
}

impl State {
	fn pause_call( &mut self , own: u64 ) -> bool {
		let Some( call ) = self.running.get_mut( &own ) else { return false };
		call.waits += 1;
		let ( account , load , waits ) = ( call.account , call.load , call.waits );
		if waits == 1 {
			call.paused = Some( Instant::now() );
			self.unload( account , load );
		}
		true
	}

	/// Counts a call again. It can be over the limits for a moment then.
	fn resume( &mut self , own: u64 ) {
		// It can have ended in between.
		let Some( call ) = self.running.get_mut( &own ) else { return };
		call.waits -= 1;
		let ( account , load , waits ) = ( call.account , call.load , call.waits );
		if waits == 0 {
			call.nested += call.paused.take().map_or( Duration::ZERO , |since| since.elapsed() );
			self.load( account , load );
		}
	}

	pub( super ) fn load( &mut self , account: Uuid , more: Load ) {
		let load = self.loads.entry( account ).or_default();
		load.running += more.running;
		load.memory += more.memory;
		load.cpu += more.cpu;
	}

	pub( super ) fn unload( &mut self , account: Uuid , less: Load ) {
		let Some( load ) = self.loads.get_mut( &account ) else { return };
		load.running -= less.running;
		load.memory -= less.memory;
		load.cpu -= less.cpu;
		if load.running == 0 {
			self.loads.remove( &account );
		}
	}
}
