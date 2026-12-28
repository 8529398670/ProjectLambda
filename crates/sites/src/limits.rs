//! How much one visitor and all of them together get.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{ Duration , Instant };

const MINUTE: Duration = Duration::from_secs( 60 );
/// How many visitors are counted at once. With more, all new ones count as one.
const MOST: usize = 50_000;

/// Counts the requests of each visitor in a minute.
pub struct Visitors {
	most: u32 ,
	counts: Mutex<( Instant , HashMap<String , u32> )> ,
}

impl Visitors {
	pub fn new( most: u32 ) -> Self {
		Self { most , counts: Mutex::new( ( Instant::now() , HashMap::new() ) ) }
	}

	/// Counts one more, or says how long this visitor has to wait.
	pub fn take( &self , visitor: &str , now: Instant ) -> Result<() , Duration> {
		let mut counts = self.counts.lock().unwrap();
		if now.duration_since( counts.0 ) >= MINUTE {
			*counts = ( now , HashMap::new() );
		}
		let ends = counts.0 + MINUTE;
		let is_known = counts.1.contains_key( visitor );
		let name = if is_known || counts.1.len() < MOST { visitor } else { "" };
		let count = counts.1.entry( name.to_owned() ).or_default();
		*count += 1;
		if *count > self.most { Err( ends - now ) } else { Ok( () ) }
	}
}

/// Lets all answers together have so many bytes a second.
pub struct Pace {
	speed: u64 ,
	/// When the bytes that were given out so far have gone.
	free: Mutex<Instant> ,
}

/// What may go at once after a quiet time.
const BURST: Duration = Duration::from_millis( 250 );

impl Pace {
	pub fn new( speed: u64 ) -> Self {
		Self { speed , free: Mutex::new( Instant::now() ) }
	}

	/// How long this many bytes have to wait.
	pub fn take( &self , bytes: usize , now: Instant ) -> Duration {
		let mut free = self.free.lock().unwrap();
		let start = ( *free ).max( now.checked_sub( BURST ).unwrap_or( now ) );
		#[ allow( clippy::cast_precision_loss ) ]
		let lasts = Duration::from_secs_f64( bytes as f64 / self.speed as f64 );
		*free = start + lasts;
		start.saturating_duration_since( now )
	}
}

#[ cfg( test ) ]
mod tests {
	use super::*;

	#[ test ]
	fn a_minute_of_one_visitor() {
		let visitors = Visitors::new( 300 );
		let start = Instant::now();
		let taken = ( 0..400 ).filter( |_| visitors.take( "a" , start ).is_ok() ).count();
		assert_eq!( taken , 300 );
		assert!( visitors.take( "b" , start ).is_ok() );
		let wait = visitors.take( "a" , start + Duration::from_secs( 20 ) ).unwrap_err();
		assert!( wait <= Duration::from_secs( 40 ) );
		assert!( visitors.take( "a" , start + Duration::from_secs( 61 ) ).is_ok() );
	}

	#[ test ]
	fn all_of_them_together() {
		let pace = Pace::new( 1_000_000 );
		let start = Instant::now() + Duration::from_secs( 10 );
		let waits: Vec<_> = ( 0..20 ).map( |_| pace.take( 100_000 , start ) ).collect();
		assert_eq!( waits[ 2 ] , Duration::ZERO );
		assert!( waits[ 19 ] >= Duration::from_millis( 1600 ) , "{waits:?}" );
	}
}
