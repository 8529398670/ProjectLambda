//! Which sandbox may go where. The runner says from which one a connection comes.

use std::collections::{ HashMap , HashSet };
use std::sync::{ Arc , Mutex , MutexGuard , PoisonError };

use tokio::sync::Semaphore;

use super::any::{ MOST_CONNECTIONS , MOST_LOADED };
use super::hosts::Hosts;
use super::meter::Meter;
use crate::encryption::Uuid;
use crate::log;

/// How many connections one sandbox can have, so that it does not take those of all others.
pub( super ) const MOST_OF_ONE: usize = 128;

/// How many different refusals of one call are told.
const MOST_TOLD: usize = 20;

/// Gets what a sandbox was refused, during a call.
pub type Tell = Arc<dyn Fn( &str ) + Send + Sync>;

/// Every sandbox that is there.
#[ derive( Default ) ]
pub struct Exits( Mutex<HashMap<Uuid , Inside>> );

struct Inside {
	way: Arc<Way> ,
	tell: Option<Tell> ,
	/// What was told already, since `tell` was set.
	told: HashSet<String> ,
}

/// What runs in a sandbox.
#[ derive( Debug ) ]
pub struct Whose {
	/// Such as `tools/lambdas/send-report`.
	pub name: String ,
	/// The setting that lists the sites, for the text of a refusal.
	pub list: String ,
	pub hosts: Hosts ,
	/// How many bytes each of its sandboxes can load and send, if there is a limit.
	pub most_loaded: Option<u64> ,
	/// How many connections each of them can have, if there is a limit of its own.
	pub most_open: Option<usize> ,
}

/// The way out of one sandbox, with what it has used of it.
#[ derive( Debug ) ]
pub struct Way {
	pub whose: Arc<Whose> ,
	pub meter: Option<Meter> ,
	pub( super ) open: Option<Arc<Semaphore>> ,
	/// All its connections, also those on which it has said nothing.
	pub( super ) all: Arc<Semaphore> ,
}

impl Way {
	fn new( whose: Arc<Whose> ) -> Self {
		let meter = whose.most_loaded.map( Meter::new );
		let open = whose.most_open.map( |most| Arc::new( Semaphore::new( most ) ) );
		Self { whose , meter , open , all: Arc::new( Semaphore::new( MOST_OF_ONE ) ) }
	}
}

impl Whose {
	/// A lambda with the sites that it lists itself.
	#[ must_use ]
	pub fn lambda( name: &str , hosts: Hosts ) -> Self {
		let list = format!( "allowed_hosts of {name}" );
		// One that can go everywhere can also be led everywhere.
		let is_any = hosts.are_any();
		Self {
			name: name.to_owned() ,
			list ,
			hosts ,
			most_loaded: is_any.then_some( MOST_LOADED ) ,
			most_open: is_any.then_some( MOST_CONNECTIONS ) ,
		}
	}
}

impl Exits {
	/// Lets a sandbox out until what this gives is dropped.
	#[ must_use ]
	pub fn add( self: &Arc<Self> , sandbox: Uuid , whose: Arc<Whose> ) -> Exit {
		let way = Arc::new( Way::new( whose ) );
		let inside = Inside { way: Arc::clone( &way ) , tell: None , told: HashSet::new() };
		self.lock().insert( sandbox , inside );
		Exit { sandbox , exits: Arc::clone( self ) , way }
	}

	/// During a call, `tell` gets each refusal once.
	#[ must_use ]
	pub fn tell( self: &Arc<Self> , sandbox: Uuid , tell: Tell ) -> Telling {
		self.set( sandbox , Some( tell ) );
		Telling { sandbox , exits: Arc::clone( self ) }
	}

	fn set( &self , sandbox: Uuid , tell: Option<Tell> ) {
		if let Some( inside ) = self.lock().get_mut( &sandbox ) {
			inside.tell = tell;
			inside.told.clear();
		}
	}

	pub( super ) fn find( &self , sandbox: Uuid ) -> Option<Arc<Way>> {
		self.lock().get( &sandbox ).map( |inside| Arc::clone( &inside.way ) )
	}

	/// Passes a refusal on to whoever wants to know. Without a call it can still say something
	/// about an earlier one, so the log does not have what it was.
	pub( super ) fn refused( &self , sandbox: Uuid , text: &str ) {
		let ( tell , way ) = {
			let mut all = self.lock();
			let Some( inside ) = all.get_mut( &sandbox ) else { return };
			let text = if inside.tell.is_some() { text } else { "" };
			if inside.told.len() >= MOST_TOLD || !inside.told.insert( text.to_owned() ) {
				return;
			}
			( inside.tell.clone() , Arc::clone( &inside.way ) )
		};
		match tell {
			Some( tell ) => tell( text ) ,
			None => log!( "[outside] {} was refused a site between two calls" , way.whose.name ) ,
		}
	}

	fn lock( &self ) -> MutexGuard<'_ , HashMap<Uuid , Inside>> {
		// A panic cannot leave the list half changed.
		self.0.lock().unwrap_or_else( PoisonError::into_inner )
	}
}

/// The way out of one sandbox.
pub struct Exit {
	sandbox: Uuid ,
	exits: Arc<Exits> ,
	way: Arc<Way> ,
}

impl Exit {
	/// Whether more went through it than is allowed.
	#[ must_use ]
	pub fn is_over( &self ) -> bool {
		self.way.meter.as_ref().is_some_and( Meter::is_over )
	}
}

impl Drop for Exit {
	fn drop( &mut self ) {
		self.exits.lock().remove( &self.sandbox );
	}
}

/// A call that is told what its sandbox was refused, until this is dropped.
pub struct Telling {
	sandbox: Uuid ,
	exits: Arc<Exits> ,
}

impl Drop for Telling {
	fn drop( &mut self ) {
		self.exits.set( self.sandbox , None );
	}
}
