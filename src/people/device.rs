use anyhow::{ Context as _ , Result };
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{ Deserialize , Serialize };

use crate::encryption::{ BoxPublicKey , SignPublicKey };
use crate::names;
use crate::wire::{ Failure , Input };

/// The public halves of the keys that a browser made when it signed in. The private
/// halves never leave it.
#[ derive( Clone , Debug , Serialize , Deserialize ) ]
pub( super ) struct Device {
	/// What to seal to for this device, in base64url.
	#[ serde( rename = "box" ) ]
	seal: String ,
	/// What its signatures are checked with, in base64url.
	sign: String ,
	/// Such as "Safari on iPhone".
	name: String ,
	/// Whether other people use the same browser.
	#[ serde( default ) ]
	shared: bool ,
}

impl Device {
	/// Reads what a browser says about itself when it signs in. Without any of it, the
	/// session can never open a sealed connection, and so it can do nothing.
	pub fn read( input: &Input ) -> Result<Option<Self> , Failure> {
		if input.value( "device" ).is_none() {
			return Ok( None );
		}
		let device = Input::from( input.object( "device" )?.clone() );
		let wrong = || Failure::bad_input( "device" , "The keys of this browser are not good." );
		let ( seal , sign ) = ( device.text( "box" )? , device.text( "sign" )? );
		let raw = |text: &str| URL_SAFE_NO_PAD.decode( text ).map_err( |_| wrong() );
		BoxPublicKey::read( &raw( seal )? ).map_err( |_| wrong() )?;
		SignPublicKey::read( &raw( sign )? ).map_err( |_| wrong() )?;
		let name = names::clean( device.text( "name" )? ).ok_or_else( || {
			Failure::bad_input( "device" , "The name of this browser is not good." )
		})?;
		let shared = device.flag( "shared" )?;
		Ok( Some( Self { seal: seal.to_owned() , sign: sign.to_owned() , name , shared } ) )
	}

	/// Whether these are its public keys.
	pub fn has( &self , seal: &str , sign: &str ) -> bool {
		( self.seal.as_str() , self.sign.as_str() ) == ( seal , sign )
	}

	/// Whether another one has the same keys.
	pub fn is( &self , other: &Self ) -> bool {
		self.has( &other.seal , &other.sign )
	}

	/// Whether this is its public key for signatures, in base64url.
	pub fn signs_with( &self , sign: &str ) -> bool {
		self.sign == sign
	}

	pub fn is_shared( &self ) -> bool {
		self.shared
	}

	/// The same one, which is also shared if `is_shared` says so.
	#[ must_use ]
	pub fn shared_too( self , is_shared: bool ) -> Self {
		Self { shared: self.shared || is_shared , ..self }
	}

	pub fn name( &self ) -> &str {
		&self.name
	}

	pub fn boxer( &self ) -> Result<BoxPublicKey> {
		BoxPublicKey::read( &URL_SAFE_NO_PAD.decode( &self.seal )? ).context( "the key of a device" )
	}

	pub fn signer( &self ) -> Result<SignPublicKey> {
		SignPublicKey::read( &URL_SAFE_NO_PAD.decode( &self.sign )? ).context( "the key of a device" )
	}
}
