//! What a request brings that has an API key: the secret of the key, and with it what opens and
//! signs end-to-end docs. It is there as long as the request, and wiped with it.

use std::fmt;
use std::sync::OnceLock;

use crate::encryption::{ ApiSecret , BoxKey , SignKey , Uuid };

pub struct Opener {
	/// The API key.
	pub key: Uuid ,
	/// Whether the owner picked that keys can open everything, also what comes later.
	pub is_all: bool ,
	secret: ApiSecret ,
	/// Made when it is needed, as that takes a moment.
	seal: OnceLock<Box<BoxKey>> ,
	sign: OnceLock<Box<SignKey>> ,
}

impl Opener {
	#[ must_use ]
	pub fn new( key: Uuid , secret: ApiSecret , is_all: bool ) -> Self {
		Self { key , is_all , secret , seal: OnceLock::new() , sign: OnceLock::new() }
	}

	/// What browsers seal the keys of collections to.
	pub fn box_key( &self ) -> &BoxKey {
		self.seal.get_or_init( || Box::new( self.secret.box_key() ) )
	}

	/// What its changes are signed with.
	pub fn sign_key( &self ) -> &SignKey {
		self.sign.get_or_init( || Box::new( self.secret.sign_key() ) )
	}
}

/// It never shows what it has, whatever holds it.
impl fmt::Debug for Opener {
	fn fmt( &self , out: &mut fmt::Formatter<'_> ) -> fmt::Result {
		out.write_str( "[opener]" )
	}
}

impl PartialEq for Opener {
	fn eq( &self , other: &Self ) -> bool {
		self.key == other.key
	}
}

impl Eq for Opener {}
