use std::fmt::{ self , Write as _ };
use std::str::FromStr;

use serde::{ Deserialize , Deserializer , Serialize , Serializer , de };

use super::random;

/// Names one thing for good. It is random and never used again.
#[ derive( Clone , Copy , PartialEq , Eq , PartialOrd , Ord , Hash ) ]
pub struct Uuid( pub [ u8; 16 ] );

/// The answer for a text that is not a UUID.
#[ derive( Debug , PartialEq , Eq ) ]
pub struct NotUuid;

impl fmt::Display for NotUuid {
     fn fmt( &self , out: &mut fmt::Formatter<'_> ) -> fmt::Result {
          out.write_str( "not a UUID" )
     }
}

impl std::error::Error for NotUuid {}

impl Uuid {
     /// Draws a random UUID (version 4).
     #[ must_use ]
     pub fn random() -> Self {
          let mut bytes: [ u8; 16 ] = random();
          bytes[ 6 ] = bytes[ 6 ] & 0x0f | 0x40;
          bytes[ 8 ] = bytes[ 8 ] & 0x3f | 0x80;
          Self( bytes )
     }

     #[ must_use ]
     pub fn as_bytes( &self ) -> &[ u8 ] {
          &self.0
     }

     /// Reads the 16 raw bytes, such as from the place of a record.
     ///
     /// # Errors
     ///
     /// If there are not 16 of them.
     pub fn from_slice( bytes: &[ u8 ] ) -> Result<Self , NotUuid> {
          bytes.try_into().map( Self ).map_err( |_| NotUuid )
     }
}

impl fmt::Display for Uuid {
     fn fmt( &self , out: &mut fmt::Formatter<'_> ) -> fmt::Result {
          for ( index , byte ) in self.0.iter().enumerate() {
               if matches!( index , 4 | 6 | 8 | 10 ) {
                    out.write_char( '-' )?;
               }
               write!( out , "{byte:02x}" )?;
          }
          Ok( () )
     }
}

impl fmt::Debug for Uuid {
     fn fmt( &self , out: &mut fmt::Formatter<'_> ) -> fmt::Result {
          fmt::Display::fmt( self , out )
     }
}

impl FromStr for Uuid {
     type Err = NotUuid;

     /// Reads the one way the host writes a UUID: lowercase, with its four
     /// dashes. Taking only that means two different texts are never the same
     /// thing.
     fn from_str( text: &str ) -> Result<Self , NotUuid> {
          if text.len() != 36 {
               return Err( NotUuid );
          }
          let mut digits =
               text.bytes().filter( |letter| *letter != b'-' ).map( |letter| match letter {
                    b'0'..=b'9' => Ok( letter - b'0' ) ,
                    b'a'..=b'f' => Ok( letter - b'a' + 10 ) ,
                    _ => Err( NotUuid ) ,
               } );
          let mut bytes = [ 0; 16 ];
          for byte in &mut bytes {
               let high = digits.next().ok_or( NotUuid )??;
               let low = digits.next().ok_or( NotUuid )??;
               *byte = high << 4 | low;
          }
          let id = Self( bytes );
          // The dashes have to be where they belong.
          if id.to_string() == text { Ok( id ) } else { Err( NotUuid ) }
     }
}

impl Serialize for Uuid {
     fn serialize<S: Serializer>( &self , out: S ) -> Result<S::Ok , S::Error> {
          out.collect_str( self )
     }
}

impl<'de> Deserialize<'de> for Uuid {
     fn deserialize<D: Deserializer<'de>>( from: D ) -> Result<Self , D::Error> {
          String::deserialize( from )?.parse().map_err( de::Error::custom )
     }
}
