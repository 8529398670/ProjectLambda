use super::boxes::BoxPublicKey;
use super::hashes::hash;
use super::sealing::Way;
use super::subkeys::{ Key , MessageKey , keyed_hash };

/// What both ends of a sealed connection know once it is open, and nobody else.
#[ derive( Clone , Debug ) ]
pub struct ConnectionKeys {
	pub to_host: MessageKey ,
	pub to_shell: MessageKey ,
	/// Stands for everything that was sent to open it. The device signs this, so its
	/// signature is worth nothing on any other connection.
	pub hash: [ u8; 32 ] ,
}

impl ConnectionKeys {
	/// `sent` is what the shell sent to open the connection and `answered` is what the
	/// host sent back. The first secret was carried to the host's key, so only the host
	/// has it. The second one was carried to a key that is wiped, so a recording of the
	/// traffic stays closed even if the host's key is stolen later.
	#[ must_use ]
	pub fn new(
		host: &BoxPublicKey ,
		sent: &[ u8 ] ,
		answered: &[ u8 ] ,
		first: &Key ,
		second: &Key ,
	) -> Self {
		let hash = hash( &[ b"connection\0" , host.as_bytes() , sent , answered ].concat() );
		let key = |way: Way| {
			let parts = [ way.label().as_bytes() , &[ 0 ] , &second.0 , &hash ];
			MessageKey( Key( keyed_hash( first , &parts ) ) )
		};
		Self { to_host: key( Way::ToHost ) , to_shell: key( Way::ToShell ) , hash }
	}
}
