//! Seals a notification for one browser, as RFC 8291 says, and signs what the push service gets,
//! as RFC 8292 does. Apple, Google, Mozilla and Microsoft carry it and cannot read it.

use std::fmt;

use aes_gcm::aead::{ Aead as _ , KeyInit as _ };
use aes_gcm::{ Aes128Gcm , Nonce };
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use hkdf::Hkdf;
use jiff::Timestamp;
use p256::ecdsa::signature::Signer as _;
use p256::ecdsa::{ Signature , SigningKey };
use p256::elliptic_curve::sec1::ToSec1Point as _;
use p256::{ PublicKey , SecretKey , ecdh };
use sha2::Sha256;
use zeroize::Zeroizing;

use super::{ Key , random };
use crate::json::Json;

/// The most that fits into one: the 4,096 bytes that every push service takes, without the 86 of
/// the header, the end of the record and the 16 of the tag.
pub const PUSH_SIZE: usize = 3993;

const RECORD: u32 = 4096;
const SALT: usize = 16;
const POINT: usize = 65;

/// What a browser gave cannot be used.
#[ derive( Clone , Copy , Debug , PartialEq , Eq ) ]
pub struct BadPushKeys;

impl fmt::Display for BadPushKeys {
	fn fmt( &self , out: &mut fmt::Formatter<'_> ) -> fmt::Result {
		out.write_str( "the keys of a browser for notifications are not good" )
	}
}

impl std::error::Error for BadPushKeys {}

/// The keys that a browser gave out for its notifications.
#[ derive( Clone , Debug ) ]
pub struct PushTo {
	public: PublicKey ,
	auth: [ u8; 16 ] ,
}

impl PushTo {
	/// Reads them as browsers write them.
	///
	/// # Errors
	///
	/// If they are no such keys.
	pub fn read( public: &str , auth: &str ) -> Result<Self , BadPushKeys> {
		let decode = |text: &str| URL_SAFE_NO_PAD.decode( text ).map_err( |_| BadPushKeys );
		let ( public , auth ) = ( decode( public )? , decode( auth )? );
		if public.len() != POINT {
			return Err( BadPushKeys );
		}
		Ok( Self {
			public: PublicKey::from_sec1_bytes( &public ).map_err( |_| BadPushKeys )? ,
			auth: auth.try_into().map_err( |_| BadPushKeys )? ,
		})
	}

	/// Seals a text of at most [`PUSH_SIZE`] bytes.
	///
	/// # Panics
	///
	/// If it is longer.
	#[ must_use ]
	pub fn seal( &self , text: &[ u8 ] ) -> Vec<u8> {
		self.seal_with( text , &new_secret() , random() )
	}

	fn seal_with( &self , text: &[ u8 ] , own: &SecretKey , salt: [ u8; SALT ] ) -> Vec<u8> {
		assert!( text.len() <= PUSH_SIZE , "a notification is too long" );
		let own_public = own.public_key().to_sec1_point( false );
		let ( key , nonce ) = keys_of( self , own , own_public.as_bytes() , &self.public , salt );
		let mut padded = Zeroizing::new( text.to_vec() );
		// It is the last record, and has no padding.
		padded.push( 2 );
		let sealed =
			Aes128Gcm::new( ( &*key ).into() ).encrypt( &Nonce::from( nonce ) , padded.as_slice() );
		let mut out = salt.to_vec();
		out.extend( RECORD.to_be_bytes() );
		out.push( u8::try_from( POINT ).unwrap_or_default() );
		out.extend( own_public.as_bytes() );
		out.extend( sealed.expect( "AES-GCM seals anything of this size" ) );
		out
	}
}

/// The key and the nonce of one message.
fn keys_of(
	to: &PushTo ,
	own: &SecretKey ,
	own_public: &[ u8 ] ,
	other: &PublicKey ,
	salt: [ u8; SALT ] ,
) -> ( Zeroizing<[ u8; 16 ]> , [ u8; 12 ] ) {
	let shared = ecdh::diffie_hellman( own.to_nonzero_scalar() , other.as_affine() );
	let browser = to.public.to_sec1_point( false );
	let info = [ b"WebPush: info\0" , browser.as_bytes() , own_public ].concat();
	let ( mut first , mut key , mut nonce ) =
		( Zeroizing::new( [ 0; 32 ] ) , Zeroizing::new( [ 0; 16 ] ) , [ 0; 12 ] );
	let expand = |from: &Hkdf<Sha256> , info: &[ u8 ] , out: &mut [ u8 ]| {
		from.expand( info , out ).expect( "HKDF gives this many bytes" );
	};
	expand( &Hkdf::new( Some( &to.auth ) , shared.raw_secret_bytes() ) , &info , &mut *first );
	let second = Hkdf::<Sha256>::new( Some( &salt ) , &*first );
	expand( &second , b"Content-Encoding: aes128gcm\0" , &mut *key );
	expand( &second , b"Content-Encoding: nonce\0" , &mut nonce );
	( key , nonce )
}

fn new_secret() -> SecretKey {
	loop {
		// Almost every number is good.
		if let Ok( secret ) = SecretKey::from_slice( &Zeroizing::new( random::<32>() )[ .. ] ) {
			return secret;
		}
	}
}

/// What the host signs with when it sends to a push service.
#[ derive( Clone ) ]
pub struct PushKey( SigningKey );

impl fmt::Debug for PushKey {
	fn fmt( &self , out: &mut fmt::Formatter<'_> ) -> fmt::Result {
		out.write_str( "[push key]" )
	}
}

impl PushKey {
	/// # Panics
	///
	/// If the seed is no number that the curve has. One in 2^32 is not.
	#[ must_use ]
	pub( super ) fn from_seed( seed: &Key ) -> Self {
		Self( SigningKey::from_slice( &seed.0[ .. ] ).expect( "a seed for the push key" ) )
	}

	/// As browsers want it.
	#[ must_use ]
	pub fn public( &self ) -> String {
		URL_SAFE_NO_PAD.encode( self.0.verifying_key().to_sec1_point( false ).as_bytes() )
	}

	/// The `Authorization` header for one request to a push service at `origin`. `contact` is an
	/// address where whoever runs that service finds the host.
	#[ must_use ]
	pub fn authorization( &self , origin: &str , contact: &str , ends: Timestamp ) -> String {
		let encode = |json: &Json| URL_SAFE_NO_PAD.encode( json.to_string() );
		let head = encode( &Json::object( [ ( "typ" , "JWT".into() ) , ( "alg" , "ES256".into() ) ] ) );
		let ends = u64::try_from( ends.as_second() ).unwrap_or_default();
		let claims = encode( &Json::object( [
			( "aud" , origin.into() ) ,
			( "exp" , ends.into() ) ,
			( "sub" , contact.into() ) ,
		]));
		let signed = format!( "{head}.{claims}" );
		let signature: Signature = self.0.sign( signed.as_bytes() );
		let signature = URL_SAFE_NO_PAD.encode( signature.to_bytes() );
		format!( "vapid t={signed}.{signature}, k={}" , self.public() )
	}
}

#[ cfg( test ) ]
pub( crate ) mod tests {
	use p256::ecdsa::VerifyingKey;
	use p256::ecdsa::signature::Verifier as _;

	use super::*;

	/// A browser that notifications are sealed for.
	pub( crate ) struct TestBrowser {
		secret: SecretKey ,
		auth: [ u8; 16 ] ,
	}

	impl TestBrowser {
		pub fn new() -> Self {
			Self { secret: new_secret() , auth: random() }
		}

		/// What it gives out: its public key, and what proves who may seal for it.
		pub fn keys( &self ) -> [ String; 2 ] {
			let public = self.secret.public_key().to_sec1_point( false );
			[ URL_SAFE_NO_PAD.encode( public.as_bytes() ) , URL_SAFE_NO_PAD.encode( self.auth ) ]
		}

		pub fn open( &self , body: &[ u8 ] ) -> String {
			let to = PushTo { public: self.secret.public_key() , auth: self.auth };
			let salt = body[ ..SALT ].try_into().unwrap();
			let other = &body[ 21..21 + POINT ];
			let public = PublicKey::from_sec1_bytes( other ).unwrap();
			let ( key , nonce ) = keys_of( &to , &self.secret , other , &public , salt );
			let sealed = &body[ 21 + POINT.. ];
			let mut text =
				Aes128Gcm::new( ( &*key ).into() ).decrypt( &Nonce::from( nonce ) , sealed ).unwrap();
			assert_eq!( text.pop() , Some( 2 ) );
			String::from_utf8( text ).unwrap()
		}
	}

	/// The example in appendix A of RFC 8291.
	#[ test ]
	fn as_in_the_rfc() {
		let public = "BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4";
		let to = PushTo::read( public , "BTBZMqHH6r4Tts7J_aSIgg" ).unwrap();
		let decode = |text| URL_SAFE_NO_PAD.decode( text ).unwrap();
		let own = SecretKey::from_slice( &decode( "yfWPiYE-n46HLnH0KqZOF1fJJU3MYrct3AELtAQ-oRw" ) );
		let salt = decode( "DGv6ra1nlYgDCS1FRnbzlw" ).try_into().unwrap();
		let sealed =
			to.seal_with( b"When I grow up, I want to be a watermelon" , &own.unwrap() , salt );
		let want = "DGv6ra1nlYgDCS1FRnbzlwAAEABBBP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A_yl95bQpu6cVPTpK4Mqgkf1CXztLVBSt2Ks3oZwbuwXPXLWyouBWLVWGNWQexSgSxsj_Qulcy4a-fN";
		assert_eq!( URL_SAFE_NO_PAD.encode( sealed ) , want );
	}

	#[ test ]
	fn the_longest_opens_and_wrong_keys_do_not_seal() {
		let browser = TestBrowser::new();
		let [ public , auth ] = browser.keys();
		let text = "x".repeat( PUSH_SIZE );
		let sealed = PushTo::read( &public , &auth ).unwrap().seal( text.as_bytes() );
		assert_eq!( sealed.len() , 4096 );
		assert_eq!( browser.open( &sealed ) , text );
		let off_curve = URL_SAFE_NO_PAD.encode( [ &[ 4 ][ .. ] , &[ 1; 64 ] ].concat() );
		for ( public , auth ) in
			[ ( "" , auth.as_str() ) , ( &off_curve , &auth ) , ( &public , "AAAA" ) , ( &public , "~" ) ]
		{
			assert!( PushTo::read( public , auth ).is_err() , "{public} {auth}" );
		}
	}

	#[ test ]
	fn what_a_push_service_gets() {
		let key = PushKey( SigningKey::from( new_secret() ) );
		let ends = Timestamp::from_second( 1_800_000_000 ).unwrap();
		let header =
			key.authorization( "https://web.push.apple.com" , "https://host.example.com" , ends );
		let ( token , public ) =
			header.strip_prefix( "vapid t=" ).unwrap().split_once( ", k=" ).unwrap();
		let ( signed , signature ) = token.rsplit_once( '.' ).unwrap();
		let ( head , claims ) = signed.split_once( '.' ).unwrap();
		let decode = |text| URL_SAFE_NO_PAD.decode( text ).unwrap();
		let text = |part| String::from_utf8( decode( part ) ).unwrap();
		assert_eq!( text( head ) , r#"{"alg":"ES256","typ":"JWT"}"# );
		assert_eq!(
			text( claims ) ,
			r#"{"aud":"https://web.push.apple.com","exp":1800000000,"sub":"https://host.example.com"}"#
		);
		let public = VerifyingKey::from_sec1_bytes( &decode( public ) ).unwrap();
		public
			.verify( signed.as_bytes() , &Signature::from_slice( &decode( signature ) ).unwrap() )
			.unwrap();
	}
}
