//! Checks who sent a webhook.

use sha2::Sha256;
use sha2::digest::Digest as _;
use subtle::ConstantTimeEq as _;
use zeroize::Zeroizing;

const BLOCK: usize = 64;

/// The signature of one body, which can come in parts: HMAC with SHA-256.
pub struct HookCheck {
	inner: Sha256 ,
	outer: Zeroizing<[ u8; BLOCK ]> ,
}

impl HookCheck {
	#[ must_use ]
	pub fn new( secret: &str ) -> Self {
		let mut key = Zeroizing::new( [ 0; BLOCK ] );
		if secret.len() > BLOCK {
			key[ ..32 ].copy_from_slice( &Sha256::digest( secret.as_bytes() ) );
		} else {
			key[ ..secret.len() ].copy_from_slice( secret.as_bytes() );
		}
		let with = |pad: u8| Zeroizing::new( key.map( |byte| byte ^ pad ) );
		let mut inner = Sha256::new();
		inner.update( &with( 0x36 )[ .. ] );
		Self { inner , outer: with( 0x5c ) }
	}

	pub fn add( &mut self , part: &[ u8 ] ) {
		self.inner.update( part );
	}

	/// Whether the header that came along, such as `sha256=0a1b`, is the signature.
	#[ must_use ]
	pub fn matches( self , header: &str ) -> bool {
		let mut outer = Sha256::new();
		outer.update( &self.outer[ .. ] );
		outer.update( self.inner.finalize() );
		let made: String = outer.finalize().iter().map( |byte| format!( "{byte:02x}" ) ).collect();
		let given = header.strip_prefix( "sha256=" ).unwrap_or_default();
		made.as_bytes().ct_eq( given.as_bytes() ).into()
	}
}

#[ cfg( test ) ]
mod tests {
	use super::*;

	/// The example in GitHub's own documentation, and one of RFC 4231.
	#[ test ]
	fn known_signatures() {
		for ( secret , body , signature ) in [
			(
				"It's a Secret to Everybody" ,
				"Hello, World!" ,
				"757107ea0eb2509fc211221cce984b8a37570b6d7586c22c46f4379c8b043e17" ,
			) ,
			(
				"Jefe" ,
				"what do ya want for nothing?" ,
				"5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843" ,
			) ,
		] {
			let check = |header: &str| {
				let mut check = HookCheck::new( secret );
				body.as_bytes().chunks( 5 ).for_each( |part| check.add( part ) );
				check.matches( header )
			};
			assert!( check( &format!( "sha256={signature}" ) ) );
			assert!( !check( signature ) );
			assert!( !check( "" ) );
			assert!( !check( &format!( "sha256={}" , signature.replace( '5' , "6" ) ) ) );
		}
		assert!( !HookCheck::new( &"k".repeat( 100 ) ).matches( "sha256=" ) );
	}
}
