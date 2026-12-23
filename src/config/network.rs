use std::net::IpAddr;
use std::str::FromStr;

/// An IP address, or a range of them such as 172.31.27.0/24.
#[ derive( Clone , Copy , Debug , PartialEq , Eq ) ]
pub struct Network {
     start: IpAddr ,
     /// How many bits at the end can be anything.
     free: u32 ,
}

/// The answer for a text that is neither.
#[ derive( Debug , PartialEq , Eq ) ]
pub struct NotNetwork;

impl FromStr for Network {
     type Err = NotNetwork;

     fn from_str( text: &str ) -> Result<Self , NotNetwork> {
          let ( address , fixed ) = match text.split_once( '/' ) {
               Some( ( address , fixed ) ) => ( address , Some( fixed ) ) ,
               None => ( text , None ) ,
          };
          let start: IpAddr = address.parse().map_err( |_| NotNetwork )?;
          let size = if start.is_ipv4() { 32 } else { 128 };
          let free = match fixed {
               None => 0 ,
               Some( fixed ) if fixed.starts_with( '+' ) => return Err( NotNetwork ) ,
               Some( fixed ) => {
                    let fixed: u32 = fixed.parse().map_err( |_| NotNetwork )?;
                    size - if fixed <= size { fixed } else { return Err( NotNetwork ) }
               }
          };
          Ok( Self { start , free } )
     }
}

impl Network {
     #[ must_use ]
     pub fn contains( &self , address: IpAddr ) -> bool {
          let same = |shift: u32| {
               bits( address ).checked_shr( shift ).unwrap_or( 0 )
                    == bits( self.start ).checked_shr( shift ).unwrap_or( 0 )
          };
          address.is_ipv4() == self.start.is_ipv4() && same( self.free )
     }

     /// Whether it is written with its first address, as ranges should be.
     #[ must_use ]
     pub fn is_start( &self ) -> bool {
          bits( self.start ).trailing_zeros() >= self.free
     }
}

fn bits( address: IpAddr ) -> u128 {
     match address {
          IpAddr::V4( address ) => u32::from( address ).into() ,
          IpAddr::V6( address ) => address.into() ,
     }
}

#[ cfg( test ) ]
mod tests {
     use super::*;

     #[ test ]
     fn ranges() {
          for ( range , inside , outside ) in [
               ( "127.0.0.1" , "127.0.0.1" , "127.0.0.2" ) ,
               ( "172.31.27.0/24" , "172.31.27.255" , "172.31.28.0" ) ,
               ( "0.0.0.0/0" , "255.1.2.3" , "::1" ) ,
               ( "2001:db8::/32" , "2001:db8:1::1" , "2001:db9::1" ) ,
               ( "::/0" , "ffff::1" , "1.2.3.4" ) ,
          ] {
               let range: Network = range.parse().unwrap();
               assert!( range.contains( inside.parse().unwrap() ) && range.is_start() );
               assert!( !range.contains( outside.parse().unwrap() ) );
          }
          assert!( !"172.31.27.1/24".parse::<Network>().unwrap().is_start() );
          for bad in
               [ "" , "all" , "1.2.3" , "1.2.3.4/33" , "1.2.3.4/" , "1.2.3.4/+8" , "::/129" , "1.2.3.4/-1" ]
          {
               assert_eq!( bad.parse::<Network>() , Err( NotNetwork ) , "{bad}" );
          }
     }
}
