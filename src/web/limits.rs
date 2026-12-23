use std::collections::HashMap;
use std::net::{ IpAddr , Ipv6Addr };
use std::sync::{ Mutex , PoisonError };
use std::time::{ Duration , Instant };

const WINDOW: Duration = Duration::from_secs( 60 );

/// Counts requests per visitor address, in memory. One process answers everything,
/// so nothing has to be shared.
#[ derive( Debug , Default ) ]
pub struct Limits( Mutex<Counts> );

#[ derive( Debug , Default ) ]
struct Counts {
     /// By budget and visitor.
     counts: HashMap<( &'static str , String ) , Count> ,
     cleaned: Option<Instant> ,
}

#[ derive( Debug ) ]
struct Count {
     started: Instant ,
     used: u32 ,
}

impl Limits {
     /// Uses up one request of a visitor's budget. When there is none left, it gives
     /// how long until there is.
     pub fn take(
          &self ,
          budget: &'static str ,
          visitor: &str ,
          most: u32 ,
          now: Instant ,
     ) -> Option<Duration> {
          let mut counts = self.0.lock().unwrap_or_else( PoisonError::into_inner );
          counts.clean( now );
          let count = counts
               .counts
               .entry( ( budget , visitor.to_owned() ) )
               .or_insert( Count { started: now , used: 0 } );
          let age = now.saturating_duration_since( count.started );
          if age >= WINDOW {
               *count = Count { started: now , used: 0 };
          } else if count.used >= most {
               return Some( WINDOW - age );
          }
          count.used += 1;
          None
     }
}

impl Counts {
     /// Forgets visitors whose minute is over, once a minute.
     fn clean( &mut self , now: Instant ) {
          let over = |since: Instant| now.saturating_duration_since( since ) >= WINDOW;
          if self.cleaned.is_none_or( over ) {
               self.cleaned = Some( now );
               self.counts.retain( |_ , count| !over( count.started ) );
          }
     }
}

/// Who a request is counted for: an IPv4 address, or the /64 of an IPv6 one. A home
/// gets a whole /64, so counting single addresses would give it as many budgets as
/// it likes.
pub fn visitor_of( address: IpAddr ) -> String {
     match address.to_canonical() {
          IpAddr::V4( address ) => address.to_string() ,
          IpAddr::V6( address ) => {
               let network = Ipv6Addr::from( u128::from( address ) >> 64 << 64 );
               format!( "{network}/64" )
          }
     }
}

#[ cfg( test ) ]
mod tests {
     use super::*;

     #[ test ]
     fn budgets() {
          let limits = Limits::default();
          let start = Instant::now();
          let take = |budget , visitor , seconds| {
               limits.take( budget , visitor , 3 , start + Duration::from_secs( seconds ) )
          };
          for _ in 0..3 {
               assert_eq!( take( "a" , "one" , 0 ) , None );
          }
          assert_eq!( take( "a" , "one" , 20 ) , Some( Duration::from_secs( 40 ) ) );
          assert_eq!( ( take( "a" , "two" , 20 ) , take( "b" , "one" , 20 ) ) , ( None , None ) );
          assert_eq!( take( "a" , "one" , 60 ) , None );
          assert_eq!( take( "a" , "three" , 400 ) , None );
          assert_eq!( limits.0.lock().unwrap().counts.len() , 1 );
     }

     #[ test ]
     fn visitors() {
          for ( address , want ) in [
               ( "203.0.113.9" , "203.0.113.9" ) ,
               ( "::ffff:203.0.113.9" , "203.0.113.9" ) ,
               ( "2001:db8:1:2:3:4:5:6" , "2001:db8:1:2::/64" ) ,
               ( "2001:db8:1:2::9" , "2001:db8:1:2::/64" ) ,
          ] {
               assert_eq!( visitor_of( address.parse().unwrap() ) , want );
          }
     }
}
