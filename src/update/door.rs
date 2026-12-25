//! Who gets in.

use std::sync::{ Condvar , Mutex , MutexGuard , PoisonError };
use std::time::{ Duration , Instant };

/// Stands between everyone outside and the host. Lambdas do not come through it, because those
/// that still run need the host until they have ended.
#[ derive( Debug , Default ) ]
pub struct Door {
	state: Mutex<State> ,
	left: Condvar ,
}

#[ derive( Debug , Default ) ]
struct State {
	is_closed: bool ,
	/// Until when there are no new private jobs.
	no_private: Option<Instant> ,
	/// How many requests are being answered.
	inside: usize ,
}

/// Someone who got in. It ends when this goes.
#[ derive( Debug ) ]
pub struct Inside<'a>( &'a Door );

impl Drop for Inside<'_> {
	fn drop( &mut self ) {
		self.0.lock().inside -= 1;
		self.0.left.notify_all();
	}
}

impl Door {
	fn lock( &self ) -> MutexGuard<'_ , State> {
		self.state.lock().unwrap_or_else( PoisonError::into_inner )
	}

	pub fn open( &self ) {
		let mut state = self.lock();
		( state.is_closed , state.no_private ) = ( false , None );
	}

	pub fn close( &self ) {
		self.lock().is_closed = true;
	}

	#[ must_use ]
	pub fn is_closed( &self ) -> bool {
		self.lock().is_closed
	}

	/// Lets a request in, unless it is closed.
	#[ must_use ]
	pub fn enter( &self ) -> Option<Inside<'_>> {
		let mut state = self.lock();
		if state.is_closed {
			return None;
		}
		state.inside += 1;
		Some( Inside( self ) )
	}

	pub fn no_private( &self , time: Duration ) {
		self.lock().no_private = Some( Instant::now() + time );
	}

	/// Whether a private job can begin.
	#[ must_use ]
	pub fn takes_private( &self ) -> bool {
		self.lock().no_private.is_none_or( |ends| ends <= Instant::now() )
	}

	/// Waits until nobody is inside, and says whether that is so.
	#[ must_use ]
	pub fn wait_until_empty( &self , time: Duration ) -> bool {
		let waited = self.left.wait_timeout_while( self.lock() , time , |state| state.inside > 0 );
		waited.unwrap_or_else( PoisonError::into_inner ).0.inside == 0
	}
}

#[ cfg( test ) ]
mod tests {
	use std::thread;

	use super::*;

	#[ test ]
	fn those_inside_can_end() {
		let door = Door::default();
		let inside = door.enter().unwrap();
		door.close();
		assert!( door.enter().is_none() );
		assert!( !door.wait_until_empty( Duration::from_millis( 10 ) ) );
		thread::scope( |scope| {
			scope.spawn( move || {
				thread::sleep( Duration::from_millis( 30 ) );
				drop( inside );
			} );
			assert!( door.wait_until_empty( Duration::from_secs( 10 ) ) );
		} );
		door.open();
		assert!( door.enter().is_some() );
	}

	#[ test ]
	fn private_jobs_come_again() {
		let door = Door::default();
		assert!( door.takes_private() );
		door.no_private( Duration::from_millis( 30 ) );
		assert!( !door.takes_private() );
		thread::sleep( Duration::from_millis( 40 ) );
		assert!( door.takes_private() );
		door.no_private( Duration::from_secs( 100 ) );
		door.open();
		assert!( door.takes_private() );
	}
}
