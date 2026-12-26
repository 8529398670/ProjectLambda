//! Checks what a passkey says, as the WebAuthn standard has it. The host does so only for those
//! that cannot open docs. The others sign with a key that follows from what they open.

use std::fmt;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ed25519_dalek::VerifyingKey as EdKey;
use p256::ecdsa::signature::Verifier as _;
use p256::ecdsa::{ Signature as EsSignature , VerifyingKey as EsKey };
use serde::{ Deserialize , Serialize };
use sha2::{ Digest as _ , Sha256 };

use super::is_equal;

/// The one answer for whatever is not right.
#[ derive( Debug , PartialEq , Eq ) ]
pub struct BadPasskey;

impl fmt::Display for BadPasskey {
	fn fmt( &self , out: &mut fmt::Formatter<'_> ) -> fmt::Result {
		out.write_str( "the passkey is not good" )
	}
}

impl std::error::Error for BadPasskey {}

/// The public key of a passkey, by its algorithm.
#[ derive( Clone , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
#[ serde( tag = "algorithm" , content = "key" , rename_all = "lowercase" ) ]
pub enum PasskeyKey {
	/// ECDSA with P-256 and SHA-256. The key is x and y, in base64url.
	Es256( String ) ,
	Ed25519( String ) ,
}

/// What a browser gives of a passkey, each time as the passkey or the browser wrote it.
#[ derive( Clone , Copy , Debug ) ]
pub struct Said<'a> {
	pub client: &'a [ u8 ] ,
	pub data: &'a [ u8 ] ,
	/// What the host wants to be asked: the address of its pages, and the challenge.
	pub address: &'a str ,
	pub challenge: &'a [ u8 ] ,
}

/// A passkey that was just made.
#[ derive( Debug ) ]
pub struct NewPasskey {
	/// It can have up to 1023 bytes.
	pub id: Vec<u8> ,
	pub key: PasskeyKey ,
	pub counter: u32 ,
}

/// The part of `clientDataJSON` that counts.
#[ derive( Deserialize ) ]
struct Client {
	#[ serde( rename = "type" ) ]
	kind: String ,
	challenge: String ,
	origin: String ,
	#[ serde( rename = "crossOrigin" , default ) ]
	is_inside_other: bool ,
}

const LONGEST_ID: usize = 1023;

// What the authenticator says of itself: somebody was there, it knows who, and it gives a key or
// more after it.
const PRESENT: u8 = 0x01;
const VERIFIED: u8 = 0x04;
const HAS_KEY: u8 = 0x40;
const HAS_MORE: u8 = 0x80;

/// How the keys are written. The order is fixed for every authenticator.
const ES256_START: &[ u8 ] = &[ 0xa5 , 1 , 2 , 3 , 0x26 , 0x20 , 1 , 0x21 , 0x58 , 32 ];
const ES256_MIDDLE: &[ u8 ] = &[ 0x22 , 0x58 , 32 ];
const ED25519_START: &[ u8 ] = &[ 0xa4 , 1 , 1 , 3 , 0x27 , 0x20 , 6 , 0x21 , 0x58 , 32 ];

/// Takes this many bytes off the front.
fn take<'a>( from: &mut &'a [ u8 ] , size: usize ) -> Result<&'a [ u8 ] , BadPasskey> {
	let ( first , rest ) = from.split_at_checked( size ).ok_or( BadPasskey )?;
	*from = rest;
	Ok( first )
}

fn expect( from: &mut &[ u8 ] , what: &[ u8 ] ) -> Result<() , BadPasskey> {
	if take( from , what.len() )? == what { Ok( () ) } else { Err( BadPasskey ) }
}

impl<'a> Said<'a> {
	/// Checks everything but the signature. It gives the flags, the counter and what follows.
	fn check( &self , kind: &str ) -> Result<( u8 , u32 , &'a [ u8 ] ) , BadPasskey> {
		let client: Client = serde_json::from_slice( self.client ).map_err( |_| BadPasskey )?;
		let is_right = client.kind == kind
			&& client.origin == self.address
			&& !client.is_inside_other
			&& client.challenge == URL_SAFE_NO_PAD.encode( self.challenge );
		let mut rest = self.data;
		let host = take( &mut rest , 32 )?;
		let flags = take( &mut rest , 1 )?[ 0 ];
		let counter = take( &mut rest , 4 )?.try_into().map_err( |_| BadPasskey )?;
		let is_asked = flags & PRESENT != 0 && flags & VERIFIED != 0;
		if !is_right || !is_asked || !is_equal( host , &Sha256::digest( host_of( self.address ) ) ) {
			return Err( BadPasskey );
		}
		Ok( ( flags , u32::from_be_bytes( counter ) , rest ) )
	}

	/// Reads a passkey that was made for this challenge.
	///
	/// # Errors
	///
	/// If anything about it is not right, or its key is of another kind.
	pub fn read_new( &self ) -> Result<NewPasskey , BadPasskey> {
		let ( flags , counter , mut rest ) = self.check( "webauthn.create" )?;
		if flags & HAS_KEY == 0 {
			return Err( BadPasskey );
		}
		// Which make it is.
		take( &mut rest , 16 )?;
		let size = take( &mut rest , 2 )?.try_into().map_err( |_| BadPasskey )?;
		let size = usize::from( u16::from_be_bytes( size ) );
		if !( 1..=LONGEST_ID ).contains( &size ) {
			return Err( BadPasskey );
		}
		let id = take( &mut rest , size )?.to_vec();
		let key = if rest.starts_with( ES256_START ) {
			expect( &mut rest , ES256_START )?;
			let x = take( &mut rest , 32 )?;
			expect( &mut rest , ES256_MIDDLE )?;
			let y = take( &mut rest , 32 )?;
			PasskeyKey::Es256( URL_SAFE_NO_PAD.encode( [ x , y ].concat() ) )
		} else {
			expect( &mut rest , ED25519_START )?;
			PasskeyKey::Ed25519( URL_SAFE_NO_PAD.encode( take( &mut rest , 32 )? ) )
		};
		if rest.is_empty() == ( flags & HAS_MORE != 0 ) {
			return Err( BadPasskey );
		}
		key.is_good()?;
		Ok( NewPasskey { id , key , counter } )
	}

	/// Checks that a passkey with this key signed the challenge, and gives its counter.
	///
	/// # Errors
	///
	/// If anything about it is not right.
	pub fn check_signed( &self , key: &PasskeyKey , signature: &[ u8 ] ) -> Result<u32 , BadPasskey> {
		let ( _ , counter , _ ) = self.check( "webauthn.get" )?;
		let signed = [ self.data , &Sha256::digest( self.client ) ].concat();
		key.check( &signed , signature )?;
		Ok( counter )
	}
}

impl PasskeyKey {
	fn check( &self , signed: &[ u8 ] , signature: &[ u8 ] ) -> Result<() , BadPasskey> {
		let checked = match self {
			Self::Es256( key ) => {
				let signature = EsSignature::from_der( signature ).map_err( |_| BadPasskey )?;
				read_es256( key )?.verify( signed , &signature )
			}
			Self::Ed25519( key ) => {
				let signature = signature.try_into().map_err( |_| BadPasskey )?;
				read_ed25519( key )?.verify_strict( signed , &signature )
			}
		};
		checked.map_err( |_| BadPasskey )
	}

	fn is_good( &self ) -> Result<() , BadPasskey> {
		match self {
			Self::Es256( key ) => read_es256( key ).map( drop ) ,
			Self::Ed25519( key ) => read_ed25519( key ).map( drop ) ,
		}
	}
}

fn read_es256( key: &str ) -> Result<EsKey , BadPasskey> {
	let raw = URL_SAFE_NO_PAD.decode( key ).map_err( |_| BadPasskey )?;
	EsKey::from_sec1_bytes( &[ &[ 4 ] , &raw[ .. ] ].concat() ).map_err( |_| BadPasskey )
}

fn read_ed25519( key: &str ) -> Result<EdKey , BadPasskey> {
	let raw = URL_SAFE_NO_PAD.decode( key ).map_err( |_| BadPasskey )?;
	let key = EdKey::from_bytes( &raw.try_into().map_err( |_| BadPasskey )? );
	key.ok().filter( |key| !key.is_weak() ).ok_or( BadPasskey )
}

/// The name of the host in an address such as `https://example.org:8443`.
fn host_of( address: &str ) -> &str {
	let rest = address.split_once( "://" ).map_or( address , |( _ , rest )| rest );
	rest.split( [ ':' , '/' ] ).next().unwrap_or_default()
}

#[ cfg( test ) ]
pub( crate ) mod tests {
	use ed25519_dalek::Signer as _;

	use super::*;

	struct Told {
		challenge: &'static str ,
		client: &'static str ,
		data: &'static str ,
	}

	struct Example {
		made: Told ,
		id: &'static str ,
		used: Told ,
		signature: &'static str ,
	}

	fn hex( text: &str ) -> Vec<u8> {
		let digits = text.as_bytes().chunks( 2 );
		digits.map( |two| u8::from_str_radix( str::from_utf8( two ).unwrap() , 16 ).unwrap() ).collect()
	}

	// The examples "ES256 Credential with No Attestation" and "Packed Attestation with Ed25519
	// Credential" of the WebAuthn standard, level 3. Neither has the note in its data that
	// the person was verified.
	const ES256: Example = Example {
		made: Told {
			challenge: "00c30fb78531c464d2b6771dab8d7b603c01162f2fa486bea70f283ae556e130" ,
			client: r#"{"type":"webauthn.create","challenge":"AMMPt4UxxGTStncdq417YDwBFi8vpIa-pw8oOuVW4TA","origin":"https://example.org","crossOrigin":false,"extraData":"clientDataJSON may be extended with additional fields in the future, such as this: BkQeDjdcTBrXBiAwJTLE5Q"}"# ,
			data: "bfabc37432958b063360d3ad6461c9c4735ae7f8edd46592a5e0f01452b2e4b559000000008446ccb9ab\
				1db374750b2367ff6f3a1f0020f91f391db4c9b2fde0ea70189cba3fb63f579ba6122b33ad94ff3ec330\
				084be4a5010203262001215820afefa16f97ca9b2d23eb86ccb64098d20db90856062eb249c33a9b672f\
				26df61225820930a56b87a2fca66334b03458abf879717c12cc68ed73290af2e2664796b9220" ,
		} ,
		id: "f91f391db4c9b2fde0ea70189cba3fb63f579ba6122b33ad94ff3ec330084be4" ,
		used: Told {
			challenge: "39c0e7521417ba54d43e8dc95174f423dee9bf3cd804ff6d65c857c9abf4d408" ,
			client: r#"{"type":"webauthn.get","challenge":"OcDnUhQXulTUPo3JUXT0I97pvzzYBP9tZchXyav01Ag","origin":"https://example.org","crossOrigin":false}"# ,
			data: "bfabc37432958b063360d3ad6461c9c4735ae7f8edd46592a5e0f01452b2e4b51900000000" ,
		} ,
		signature: "3046022100f50a4e2e4409249c4a853ba361282f09841df4dd4547a13a87780218deffcd380221008480\
				ac0f0b93538174f575bf11a1dd5d78c6e486013f937295ea13653e331e87" ,
	};

	const ED25519: Example = Example {
		made: Told {
			challenge: "a8abf9dabdc6b0df63466b39bda9e8a34a34e185337a59f1c579990676d3b3bd" ,
			client: r#"{"type":"webauthn.create","challenge":"qKv52r3GsN9jRms5vanoo0o04YUzelnxxXmZBnbTs70","origin":"https://example.org","crossOrigin":false,"extraData":"clientDataJSON may be extended with additional fields in the future, such as this: B_DT5g7ZD_-9OTLYX5IvEQ"}"# ,
			data: "bfabc37432958b063360d3ad6461c9c4735ae7f8edd46592a5e0f01452b2e4b54100000000d5aa33581e\
				8ca478e20fe713f5d32ff20020ce9f840ed96599580cd140fbc7bb3230633f50f61041aff73308ae71ca\
				a8a2bda401010327200621582044e06ddd331c36a8dc667bab52bcae63486c916aa5e339e6acebaa8493\
				4bf832" ,
		} ,
		id: "ce9f840ed96599580cd140fbc7bb3230633f50f61041aff73308ae71caa8a2bd" ,
		used: Told {
			challenge: "895957e01c633a698348a2d8a31a54b7db27e8c1c43b2080d79ae2190267bfd2" ,
			client: r#"{"type":"webauthn.get","challenge":"iVlX4BxjOmmDSKLYoxpUt9sn6MHEOyCA15riGQJnv9I","origin":"https://example.org","crossOrigin":false}"# ,
			data: "bfabc37432958b063360d3ad6461c9c4735ae7f8edd46592a5e0f01452b2e4b50100000000" ,
		} ,
		signature: "f5c59c7e46c34f6f8cc197101ddf9934fa2595f68eb1913a637e8419eb9ba4cfdfc48f85393bc0d40b01\
				1f0d6fecb097d6607525713223a0dc0d453993dae00b" ,
	};

	/// A passkey as a browser has it, for the tests of the host.
	pub( crate ) struct TestPasskey {
		key: ed25519_dalek::SigningKey ,
		pub id: Vec<u8> ,
		pub address: String ,
	}

	/// The client data, the authenticator data and the signature, if there is one.
	pub( crate ) type Answer = [ Vec<u8>; 3 ];

	impl TestPasskey {
		pub fn new( address: &str ) -> Self {
			let ( key , id ) = ( super::super::random() , super::super::random::<16>().to_vec() );
			let key = ed25519_dalek::SigningKey::from_bytes( &key );
			Self { key , id , address: address.to_owned() }
		}

		pub fn client( &self , kind: &str , challenge: &[ u8 ] ) -> Vec<u8> {
			let challenge = URL_SAFE_NO_PAD.encode( challenge );
			serde_json::json!( { "type": kind , "challenge": challenge , "origin": self.address } )
				.to_string()
				.into_bytes()
		}

		pub fn data( &self , flags: u8 , more: &[ u8 ] ) -> Vec<u8> {
			let host = Sha256::digest( host_of( &self.address ) );
			[ &host[ .. ] , &[ flags ] , &7_u32.to_be_bytes() , more ].concat()
		}

		pub fn make( &self , challenge: &[ u8 ] ) -> Answer {
			let size = u16::try_from( self.id.len() ).unwrap().to_be_bytes();
			let key = self.key.verifying_key().to_bytes();
			let more = [ &[ 0; 16 ] , &size[ .. ] , &self.id , ED25519_START , &key ].concat();
			[ self.client( "webauthn.create" , challenge ) , self.data( 0x45 , &more ) , Vec::new() ]
		}

		pub fn sign( &self , client: Vec<u8> , data: Vec<u8> ) -> Answer {
			let signed = [ &data[ .. ] , &Sha256::digest( &client ) ].concat();
			let signature = self.key.sign( &signed ).to_bytes().to_vec();
			[ client , data , signature ]
		}

		pub fn answer( &self , challenge: &[ u8 ] ) -> Answer {
			self.sign( self.client( "webauthn.get" , challenge ) , self.data( 0x05 , &[] ) )
		}
	}

	#[ test ]
	fn the_examples_of_the_standard() {
		for example in [ &ES256 , &ED25519 ] {
			let ( data , challenge ) = ( hex( example.made.data ) , hex( example.made.challenge ) );
			let made = Said {
				client: example.made.client.as_bytes() ,
				data: &data ,
				address: "https://example.org" ,
				challenge: &challenge ,
			};
			// Without that note the host refuses it, so the rest is looked at with the note added.
			assert!( made.read_new().is_err() );
			let mut noted = data.clone();
			noted[ 32 ] |= VERIFIED;
			let new = Said { data: &noted , ..made }.read_new().unwrap();
			assert_eq!( ( new.id , new.counter ) , ( hex( example.id ) , 0 ) );

			let ( data , challenge ) = ( hex( example.used.data ) , hex( example.used.challenge ) );
			let used = Said {
				client: example.used.client.as_bytes() ,
				data: &data ,
				challenge: &challenge ,
				..made
			};
			let signature = hex( example.signature );
			assert_eq!( used.check_signed( &new.key , &signature ) , Err( BadPasskey ) );
			let signed = [ &data[ .. ] , &Sha256::digest( used.client ) ].concat();
			assert_eq!( new.key.check( &signed , &signature ) , Ok( () ) );
			for at in [ 0 , 10 , signature.len() - 1 ] {
				let mut wrong = signature.clone();
				wrong[ at ] ^= 1;
				assert_eq!( new.key.check( &signed , &wrong ) , Err( BadPasskey ) );
			}
		}
	}

	#[ test ]
	fn whatever_is_not_right() {
		let ( home , challenge ) = ( "https://lambda.example.com" , [ 7; 32 ] );
		let passkey = TestPasskey::new( home );
		let [ client , data , _ ] = passkey.make( &challenge );
		fn said<'a>( client: &'a [ u8 ] , data: &'a [ u8 ] ) -> Said<'a> {
			Said { client , data , address: "https://lambda.example.com" , challenge: &[ 7; 32 ] }
		}
		let new = said( &client , &data ).read_new().unwrap();
		assert_eq!( new.id , passkey.id );
		let good = passkey.answer( &challenge );
		let check =
			|answer: &Answer| said( &answer[ 0 ] , &answer[ 1 ] ).check_signed( &new.key , &answer[ 2 ] );
		assert_eq!( check( &good ) , Ok( 7 ) );

		// Every byte of each part counts.
		for part in 0..3 {
			for at in 0..good[ part ].len() {
				let mut wrong = good.clone();
				wrong[ part ][ at ] ^= 1;
				assert_eq!( check( &wrong ) , Err( BadPasskey ) , "{part} at {at}" );
			}
		}
		// Those are signed well, and are for something else.
		let get = "webauthn.get";
		let ( client , data ) = ( passkey.client( get , &challenge ) , passkey.data( 5 , &[] ) );
		let sign = |client: &[ u8 ] , data: &[ u8 ]| passkey.sign( client.to_vec() , data.to_vec() );
		assert!( check( &sign( &client , &data ) ).is_ok() );
		assert!( check( &sign( &client , &passkey.data( 1 , &[] ) ) ).is_err() , "nobody was asked" );
		assert!( check( &sign( &client , &passkey.data( 4 , &[] ) ) ).is_err() , "nobody was there" );
		assert!( check( &sign( &passkey.client( get , &[ 8; 32 ] ) , &data ) ).is_err() );
		assert!( check( &sign( &passkey.client( "webauthn.create" , &challenge ) , &data ) ).is_err() );
		let inside = String::from_utf8( client.clone() ).unwrap().replacen(
			'{' ,
			"{\"crossOrigin\":true," ,
			1 ,
		);
		assert!( check( &sign( inside.as_bytes() , &data ) ).is_err() );
		for other in
			[ "https://example.com" , "http://lambda.example.com" , "https://a.lambda.example.com" ]
		{
			let other = TestPasskey {
				key: passkey.key.clone() ,
				id: passkey.id.clone() ,
				address: other.to_owned() ,
			};
			let other_client = other.client( get , &challenge );
			assert!( check( &sign( &other_client , &data ) ).is_err() );
			if host_of( &other.address ) != host_of( home ) {
				assert!( check( &sign( &client , &other.data( 5 , &[] ) ) ).is_err() );
			}
		}
		let other = TestPasskey::new( home );
		assert!( check( &other.answer( &challenge ) ).is_err() );
	}

	#[ test ]
	fn what_a_new_one_can_have() {
		let ( home , challenge ) = ( "http://localhost:7363" , [ 7; 32 ] );
		let passkey = TestPasskey::new( home );
		let [ client , data , _ ] = passkey.make( &challenge );
		let read = |data: &[ u8 ]| {
			Said { client: &client , data , address: home , challenge: &challenge }
				.read_new()
				.is_ok()
		};
		assert!( read( &data ) );
		for size in 0..data.len() {
			assert!( !read( &data[ ..size ] ) , "{size}" );
		}
		// More is only there if it says so.
		let longer = [ &data[ .. ] , &[ 0xa0 ] ].concat();
		assert!( !read( &longer ) );
		let mut noted = longer.clone();
		noted[ 32 ] |= HAS_MORE;
		assert!( read( &noted ) );
		// Another algorithm, and a key that is none.
		let mut other = data.clone();
		let at = data.len() - 32;
		other[ at - 6 ] = 0x26;
		assert!( !read( &other ) );
		let mut weak = data.clone();
		weak[ at.. ].fill( 0 );
		assert!( !read( &weak ) );
		let mut none = hex( ES256.made.data );
		none[ ..32 ].copy_from_slice( &data[ ..32 ] );
		none[ 32 ] |= VERIFIED;
		assert!( read( &none ) );
		*none.last_mut().unwrap() ^= 1;
		assert!( !read( &none ) , "a point that is not on the curve" );
	}
}
