use std::collections::HashMap;
use std::sync::{ Arc , Mutex , MutexGuard , PoisonError };
use std::time::{ Duration , Instant };

use super::numbers::Numbers;
use crate::encryption::{ ConnectionKeys , Uuid };
use crate::wire::SignedIn;

/// How long a connection is kept without a message.
const LASTS: Duration = Duration::from_secs( 60 * 60 );

/// How many there can be.
const MOST: usize = 10_000;

/// Who said that a connection is theirs, when it was opened.
#[ derive( Clone , Copy , Debug , PartialEq , Eq ) ]
pub( super ) enum Whose {
	Nobody ,
	/// The device of this session signed.
	Session( Uuid ) ,
	/// Somebody showed a good API key. Each of their requests shows one again.
	Script( SignedIn ) ,
}

/// How far a connection has come.
#[ derive( Clone , Copy , Debug , PartialEq , Eq ) ]
pub( super ) enum State {
	/// Only `connection.open` is good.
	New ,
	/// Its first message is being answered, or was refused.
	Opening ,
	Open( Whose ) ,
	/// The shell went on with another one. It is kept only to say again which of its
	/// messages the host took.
	Closed ,
}

struct Connection {
	keys: Arc<ConnectionKeys> ,
	state: State ,
	numbers: Numbers ,
	used: Instant ,
}

impl Connection {
	fn is_signed_in( &self ) -> bool {
		matches!( self.state , State::Open( Whose::Session( _ ) | Whose::Script( _ ) ) )
	}
}

/// Every connection there is. A restart ends all of them.
pub( super ) struct Memory( Mutex<Kept> );

struct Kept {
	connections: HashMap<Uuid , Connection> ,
	/// The last moment at which a message can have been taken that nothing is known
	/// about any more.
	forgot: Instant ,
}

impl Memory {
	pub fn new( now: Instant ) -> Self {
		Self( Mutex::new( Kept { connections: HashMap::new() , forgot: now } ) )
	}

	pub fn add( &self , id: Uuid , keys: ConnectionKeys , now: Instant ) {
		let mut kept = self.lock();
		kept.make_room( now );
		let ( keys , numbers ) = ( Arc::new( keys ) , Numbers::default() );
		kept.connections.insert( id , Connection { keys , state: State::New , numbers , used: now } );
	}

	/// Gives what is needed to open a message, if the connection can still get one.
	pub fn find( &self , id: Uuid , now: Instant ) -> Option<( Arc<ConnectionKeys> , State )> {
		let kept = self.lock();
		let found = kept.connections.get( &id ).filter( |found| !is_over( found , now ) )?;
		Some( ( Arc::clone( &found.keys ) , found.state ) )
	}

	/// Uses up a message number, if the connection is still as it was found. One that
	/// was new is then opening. Of two equal messages only one gets a true.
	pub fn take( &self , id: Uuid , number: u64 , was: State , now: Instant ) -> bool {
		let mut kept = self.lock();
		let Some( found ) = kept.connections.get_mut( &id ) else { return false };
		let can = matches!( was , State::New | State::Open( _ ) ) && found.state == was;
		if !can || is_over( found , now ) || !found.numbers.take( number ) {
			return false;
		}
		if was == State::New {
			found.state = State::Opening;
		}
		found.used = now;
		true
	}

	pub fn open( &self , id: Uuid , whose: Whose ) {
		if let Some( found ) = self.lock().connections.get_mut( &id )
			&& found.state == State::Opening
		{
			found.state = State::Open( whose );
		}
	}

	/// Ends a connection and says which of the numbers it took. Both happen at once,
	/// so none of the others can still be taken after that, however late it arrives.
	/// There is no answer if nothing is known about the connection.
	pub fn close( &self , id: Uuid , numbers: &[ u64 ] ) -> Option<Vec<u64>> {
		let mut kept = self.lock();
		let found = kept.connections.get_mut( &id )?;
		found.state = State::Closed;
		Some( numbers.iter().copied().filter( |number| found.numbers.is_used( *number ) ).collect() )
	}

	/// For how long back every message that was taken is still known.
	pub fn remembers( &self , now: Instant ) -> Duration {
		now.saturating_duration_since( self.lock().forgot )
	}

	fn lock( &self ) -> MutexGuard<'_ , Kept> {
		// A panic cannot leave a connection half changed.
		self.0.lock().unwrap_or_else( PoisonError::into_inner )
	}
}

impl Kept {
	/// Forgets what has not been used for too long, and then the oldest one if there
	/// are still too many. Those of signed-in people go last, so nobody can push them
	/// out by opening many.
	fn make_room( &mut self , now: Instant ) {
		if self.connections.len() < MOST {
			return;
		}
		let over = self.connections.iter().filter( |( _ , found )| is_over( found , now ) );
		let mut going: Vec<Uuid> = over.map( |( id , _ )| *id ).collect();
		if going.is_empty() {
			let oldest = self
				.connections
				.iter()
				.min_by_key( |( _ , found )| ( found.is_signed_in() , found.used ) );
			going.extend( oldest.map( |( id , _ )| *id ) );
		}
		for id in going {
			if let Some( gone ) = self.connections.remove( &id )
				&& !gone.numbers.is_empty()
			{
				self.forgot = self.forgot.max( gone.used );
			}
		}
	}
}

fn is_over( connection: &Connection , now: Instant ) -> bool {
	now.saturating_duration_since( connection.used ) >= LASTS
}
