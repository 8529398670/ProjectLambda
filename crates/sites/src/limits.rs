//! How much one visitor and all of them together get.

use std::collections::HashMap;
use std::net::{ IpAddr , Ipv6Addr };
use std::sync::{ Arc , Mutex };
use std::time::{ Duration , Instant };

const MINUTE: Duration = Duration::from_secs( 60 );
/// How many visitors are counted at once. With more, all new ones count as one.
const MOST: usize = 50_000;

/// Counts the requests of each visitor in a minute.
pub struct Visitors {
	most: u32 ,
	counts: Mutex<( Instant , HashMap<String , u32> )> ,
	/// How many answers each of them gets right now.
	open: Mutex<HashMap<String , usize>> ,
}

/// One answer that goes to a visitor.
pub struct Open {
	visitors: Arc<Visitors> ,
	visitor: String ,
}

impl Drop for Open {
	fn drop( &mut self ) {
		let mut open = self.visitors.open.lock().unwrap();
		if let Some( count ) = open.get_mut( &self.visitor ) {
			*count -= 1;
			if *count == 0 {
				open.remove( &self.visitor );
			}
		}
	}
}

/// Who a request is counted for: an IPv4 address, or the /64 of an IPv6 one, because a home gets all of
/// that. The host does the same.
pub fn visitor_of( address: &str ) -> String {
	match address.parse::<IpAddr>().map( |address| address.to_canonical() ) {
		Ok( IpAddr::V6( address ) ) => {
			format!( "{}/64" , Ipv6Addr::from( u128::from( address ) >> 64 << 64 ) )
		}
		Ok( address ) => address.to_string() ,
		Err( _ ) => address.to_owned() ,
	}
}

impl Visitors {
	pub fn new( most: u32 ) -> Self {
		Self {
			most ,
			counts: Mutex::new( ( Instant::now() , HashMap::new() ) ) ,
			open: Mutex::default() ,
		}
	}

	/// Lets a visitor have one more answer, which counts until what this gives is gone. One who has many
	/// gets no more once half of the places are taken, so that somebody slow is not in the way of others.
	pub fn open( self: &Arc<Self> , visitor: &str , places: usize ) -> Option<Open> {
		let mut open = self.open.lock().unwrap();
		let all: usize = open.values().sum();
		let own = open.get( visitor ).copied().unwrap_or_default();
		if own >= places / 6 && all >= places / 2 {
			return None;
		}
		open.insert( visitor.to_owned() , own + 1 );
		Some( Open { visitors: Arc::clone( self ) , visitor: visitor.to_owned() } )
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
	fn a_network_counts_as_one() {
		let visitors = Visitors::new( 300 );
		let now = Instant::now();
		let taken = ( 0..1000 )
			.filter( |at| {
				visitors.take( &visitor_of( &format!( "2001:db9:1:2::{at:x}" ) ) , now ).is_ok()
			})
			.count();
		assert_eq!( taken , 300 );
		assert_eq!( visitor_of( "::ffff:10.0.0.1" ) , "10.0.0.1" );
		assert_ne!( visitor_of( "2001:db9:1:2::1" ) , visitor_of( "2001:db9:1:3::1" ) );
	}

	#[ test ]
	fn the_places_of_one_visitor() {
		let visitors = Arc::new( Visitors::new( 300 ) );
		let mut slow: Vec<_> = ( 0..100 ).map_while( |_| visitors.open( "a" , 60 ) ).collect();
		assert_eq!( slow.len() , 30 );
		let others: Vec<_> = ( 0..100 ).map_while( |_| visitors.open( "b" , 60 ) ).collect();
		assert_eq!( others.len() , 10 );
		slow.truncate( 5 );
		assert!( visitors.open( "a" , 60 ).is_some() );
		drop( ( slow , others ) );
		assert!( visitors.open.lock().unwrap().is_empty() );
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
