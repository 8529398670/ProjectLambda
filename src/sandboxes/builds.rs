//! Memory for a build of an image. It is a part of what all sandboxes get, and the calls of
//! lambdas come first.

use std::sync::Arc;
use std::thread::sleep;
use std::time::{ Duration , Instant };

use super::{ Given , Load , Room , Sandboxes , has_room };

/// How often a build that has no room yet looks again.
const LOOKS: Duration = Duration::from_millis( 500 );

/// How long a call waits for the memory of a build before that has to end.
const HELD_UP: Duration = Duration::from_secs( 5 );

/// The memory of one build, until this is dropped.
pub struct BuildRoom {
	_room: Room ,
	home: Arc<Sandboxes> ,
}

impl Sandboxes {
	/// Waits until no call does, and until there is this much memory. There is none if that
	/// takes too long, or if there never is so much.
	#[ must_use ]
	pub fn room_for_build( &self , bytes: u64 , ends: Instant ) -> Option<BuildRoom> {
		let home = self.own.upgrade()?;
		while Instant::now() < ends {
			let mut state = self.lock();
			if state.is_stopped || bytes > self.usual_memory() {
				return None;
			}
			if state.waiting.is_empty()
				// One that is ready only makes a call faster, so it can go.
				&& let Some( Given::Room { room , old } ) = self.make_room( &mut state , bytes , f64::INFINITY )
			{
				drop( state );
				drop( old );
				return Some( BuildRoom { _room: room , home } );
			}
			drop( state );
			sleep( LOOKS );
		}
		None
	}
}

impl BuildRoom {
	/// Whether a call has waited for a while, and could run without the build.
	#[ must_use ]
	pub fn is_needed( &self ) -> bool {
		let state = self.home.lock();
		state.waiting.values().any( |waiting| {
			let load = Load { running: 1 , memory: waiting.memory , cpu: waiting.cpu };
			let ask = &waiting.ask;
			waiting.since.elapsed() > HELD_UP
				&& ( ask.is_owner || has_room( &state , ask.who.account , &waiting.limits , load ) )
		} )
	}
}
