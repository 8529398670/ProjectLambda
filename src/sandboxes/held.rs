//! The sandboxes of always-on lambdas. Their memory comes out of what calls share, for as long as
//! they are on, and is never taken away when the host is busy. The part for lambdas that others call
//! stays as it is.

use std::sync::Arc;
use std::sync::atomic::{ AtomicU64 , Ordering };
use std::time::Duration;

use zeroize::Zeroizing;

use super::{ Alive , NoSandbox , Room , Sandboxes , State , Step , What , end };
use crate::encryption::Uuid;
use crate::log;
use crate::runner::{ Limits , Outcome , Stop };

/// How long one may run. The runner ends it then, and it starts again.
pub( crate ) const FOR_EVER: Duration = Duration::from_secs( 400 * 24 * 60 * 60 );

/// How often it looks whether calls have left the room that is held.
const LOOKS: Duration = Duration::from_millis( 100 );

/// Their places begin where those in the line never get.
static PLACES: AtomicU64 = AtomicU64::new( 1 << 63 );

/// A sandbox with one lambda that does not end by itself.
pub( crate ) struct Lasting {
	alive: Alive ,
	step: Arc<Step> ,
}

impl Sandboxes {
	/// Holds this much back from calls, from now on. Those that run go on.
	pub( crate ) fn hold( &self , bytes: u64 ) {
		if self.held.swap( bytes , Ordering::Relaxed ) > bytes {
			self.give( self.lock() );
		}
	}

	/// What is held back, in bytes.
	pub( crate ) fn held( &self ) -> u64 {
		self.held.load( Ordering::Relaxed )
	}

	/// Whether a call that needs `largest` still fits, if this much is held back.
	pub( crate ) fn can_hold( &self , bytes: u64 , largest: u64 ) -> bool {
		let all = self.settings.memory.saturating_sub( self.settings.nested_memory );
		// One that never fitted is no reason.
		let largest = if largest > all { 0 } else { largest };
		bytes.saturating_add( largest.max( self.settings.one_memory ) ) <= all
	}

	/// Starts one in the room that is held for it, once calls have left that.
	pub( crate ) fn start_lasting( &self , what: &What , stop: &Stop ) -> Result<Lasting , NoSandbox> {
		loop {
			let mut state = self.lock();
			if state.is_stopped {
				return Err( NoSandbox::Stopped );
			}
			let gone = state.leave_held( self.usual_memory() );
			let is_free = state.memory <= self.usual_memory() && gone.is_empty();
			drop( state );
			end( gone );
			if is_free {
				break;
			}
			if !stop.rest( LOOKS ) {
				return Err( NoSandbox::Stopped );
			}
		}
		let room = Room {
			bytes: what.memory ,
			reserved_by: None ,
			is_held: true ,
			home: self.own.clone() ,
		};
		let alive = self.start_for( what , room , FOR_EVER ).map_err( |error| {
			log!( "[error] no sandbox for {}: {error:#}" , what.name );
			NoSandbox::Failed
		})?;
		let place = PLACES.fetch_add( 1 , Ordering::Relaxed );
		Ok( Lasting { alive , step: Arc::new( Step::new( place , what.memory , None ) ) } )
	}
}

impl State {
	/// Takes those that only wait for a call, until what calls have fits into this.
	fn leave_held( &mut self , most: u64 ) -> Vec<Alive> {
		let mut over = self.memory.saturating_sub( most );
		let mut gone = Vec::new();
		while over > 0 {
			let next = if self.ready.is_empty() {
				self.used.pop().map( |used| used.alive )
			} else {
				self.ready.pop()
			};
			let Some( next ) = next else { break };
			over = over.saturating_sub( next.room.bytes );
			gone.push( next );
		}
		gone
	}
}

impl Lasting {
	pub fn id( &self ) -> Uuid {
		self.alive.id
	}

	pub fn step( &self ) -> Arc<Step> {
		Arc::clone( &self.step )
	}

	/// Runs it until it stops. Nothing of it is left after that.
	pub fn run(
		mut self ,
		input: Zeroizing<Vec<u8>> ,
		limits: &Limits<'_> ,
		stderr: &mut dyn FnMut( &[ u8 ] ) ,
	) -> Outcome {
		let Some( sandbox ) = self.alive.sandbox.as_mut() else { return Outcome::gone() };
		// The end of `self` waits for that of the sandbox.
		sandbox.call( input , limits , stderr )
	}
}
