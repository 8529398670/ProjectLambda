//! One always-on lambda as long as it runs, for the verbs that it uses.

use std::fmt;
use std::sync::{ Arc , Mutex , MutexGuard , PoisonError };
use std::time::{ Duration , Instant };

use anyhow::Result;

use super::record;
use crate::encryption::Uuid;
use crate::people::Instance;
use crate::runner::Stop;

/// Why one has to stop.
#[ derive( Clone , Copy , Debug , PartialEq , Eq ) ]
pub enum Why {
	/// Somebody switched it off, or what it needs is not there any more.
	Off ,
	/// Somebody saved other settings.
	Changed ,
	NewVersion ,
	HostStops ,
	/// It did not say in time that it is alive. That alone is its own fault.
	Quiet ,
	/// It was only tried.
	Tried ,
}

impl Why {
	pub fn name( self ) -> &'static str {
		match self {
			Self::Off => "switched_off" ,
			Self::Changed => "changed" ,
			Self::NewVersion => "new_version" ,
			Self::HostStops => "host_stops" ,
			Self::Quiet => "quiet" ,
			Self::Tried => "tried" ,
		}
	}
}

pub struct Running {
	pub lambda: Uuid ,
	instance: Arc<Instance> ,
	/// A new version that is only tried saves nothing.
	is_tried: bool ,
	pub stop: Stop ,
	inner: Mutex<Inner> ,
}

struct Inner {
	why: Option<Why> ,
	/// When it began to run, once it does.
	began: Option<Instant> ,
	/// When it last said that it is alive.
	alive: Option<Instant> ,
	key: Option<Uuid> ,
	renewed: Instant ,
}

impl fmt::Debug for Running {
	fn fmt( &self , out: &mut fmt::Formatter<'_> ) -> fmt::Result {
		write!( out , "[always-on {}]" , self.lambda )
	}
}

impl PartialEq for Running {
	fn eq( &self , other: &Self ) -> bool {
		std::ptr::eq( self , other )
	}
}

impl Eq for Running {}

impl Running {
	pub fn new( instance: &Arc<Instance> , lambda: Uuid , is_tried: bool ) -> Arc<Self> {
		let inner =
			Inner { why: None , began: None , alive: None , key: None , renewed: Instant::now() };
		let ( instance , stop , inner ) = ( Arc::clone( instance ) , Stop::default() , Mutex::new( inner ) );
		Arc::new( Self { lambda , instance , is_tried , stop , inner } )
	}

	/// Notes that it has its input, and the ID of its key.
	pub fn begin( &self , key: Uuid ) {
		let now = Instant::now();
		let mut inner = self.lock();
		( inner.began , inner.key , inner.renewed ) = ( Some( now ) , Some( key ) , now );
	}

	pub fn began( &self ) -> Option<Instant> {
		self.lock().began
	}

	/// It is alive now. This says why it has to stop, if it does.
	pub fn say_alive( &self ) -> Option<Why> {
		let mut inner = self.lock();
		inner.alive = Some( Instant::now() );
		inner.why
	}

	pub fn has_said_alive( &self ) -> bool {
		self.lock().alive.is_some()
	}

	/// Whether it said nothing for this long.
	pub fn is_quiet( &self , most: Duration ) -> bool {
		let inner = self.lock();
		inner.alive.or( inner.began ).is_some_and( |last| last.elapsed() > most )
	}

	/// The key, if it was not renewed for this long. It counts as renewed from then on.
	pub fn key_to_renew( &self , after: Duration ) -> Option<Uuid> {
		let mut inner = self.lock();
		let key = inner.key.filter( |_| inner.renewed.elapsed() >= after )?;
		inner.renewed = Instant::now();
		Some( key )
	}

	/// Has it stop within this time. The first reason counts.
	pub fn ask_to_stop( &self , why: Why , within: Duration ) {
		self.lock().why.get_or_insert( why );
		self.stop.within( within );
	}

	pub fn why( &self ) -> Option<Why> {
		self.lock().why
	}

	/// Saves what it starts from the next time.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn save_note( &self , text: &str ) -> Result<()> {
		if self.is_tried {
			return Ok( () );
		}
		self.instance.database.update( |tx| record::save_note( tx , self.lambda , text ) )
	}

	fn lock( &self ) -> MutexGuard<'_ , Inner> {
		self.inner.lock().unwrap_or_else( PoisonError::into_inner )
	}
}
