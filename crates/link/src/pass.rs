//! What the host and the runner show each other on every connection.

use std::fmt::{ self , Debug , Formatter };
use std::fs::File;
use std::io::{ self , Read as _ };

use serde::{ Deserialize , Serialize };

/// A secret that the host makes each time it starts. Both sockets are in a folder that a process
/// could reach if it broke out of its virtual machine. It does not know this, so nothing that it
/// says there counts.
#[ derive( Clone , Serialize , Deserialize ) ]
pub struct Pass( String );

impl Pass {
	/// # Errors
	///
	/// The system has no random bytes.
	pub fn random() -> io::Result<Self> {
		let mut bytes = [ 0; 32 ];
		File::open( "/dev/urandom" )?.read_exact( &mut bytes )?;
		Ok( Self( bytes.iter().map( |byte| format!( "{byte:02x}" ) ).collect() ) )
	}
}

impl PartialEq for Pass {
	/// Takes as long for one that is almost right as for any other.
	fn eq( &self , other: &Self ) -> bool {
		let ( own , other ) = ( self.0.as_bytes() , other.0.as_bytes() );
		let differ = own.iter().zip( other ).fold( 0 , |differ , ( a , b )| differ | ( a ^ b ) );
		own.len() == other.len() && std::hint::black_box( differ ) == 0
	}
}

impl Eq for Pass {}

impl Debug for Pass {
	/// Without the secret, because this can go to a log.
	fn fmt( &self , to: &mut Formatter<'_> ) -> fmt::Result {
		to.write_str( "Pass" )
	}
}

#[ cfg( test ) ]
mod tests {
	use super::*;

	#[ test ]
	fn only_the_same_one_is_right() {
		let pass = Pass::random().unwrap();
		assert_eq!( pass.0.len() , 64 );
		assert_eq!( pass , pass.clone() );
		assert_ne!( pass , Pass::random().unwrap() );
		assert_ne!( pass , Pass( pass.0[ ..63 ].to_owned() ) );
		assert_ne!( pass , Pass( String::new() ) );
		assert_eq!( format!( "{pass:?}" ) , "Pass" );
	}
}
