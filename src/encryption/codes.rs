//! What people type to sign in: the codes of an app (TOTP, RFC 6238), emergency codes, passwords
//! and PINs.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{ Deserialize , Serialize };
use sha1::Sha1;
use sha1::digest::Digest as _;
use subtle::ConstantTimeEq as _;
use zeroize::Zeroizing;

#[ cfg( not( test ) ) ]
use super::files::PHRASE_COST;
use super::files::phrase_key;
use super::random;

/// How long a code counts, in seconds.
const STEP: u64 = 30;
/// How many steps before and after now count too, because clocks differ.
const SLACK: u64 = 1;
const DIGITS: usize = 6;
const SECRET_SIZE: usize = 20;
const BLOCK: usize = 64;

/// The signs of base32, in the order of RFC 4648.
const SIGNS: &[ u8; 32 ] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

/// The tests make many of these at once.
#[ cfg( test ) ]
const PHRASE_COST: [ u32; 3 ] = [ 1024 , 1 , 1 ];

/// What an app that shows codes makes them from.
#[ derive( Clone , Serialize , Deserialize ) ]
#[ serde( try_from = "String" , into = "String" ) ]
pub struct CodeSecret( Zeroizing<[ u8; SECRET_SIZE ]> );

impl TryFrom<String> for CodeSecret {
	type Error = &'static str;

	fn try_from( text: String ) -> Result<Self , Self::Error> {
		let raw = URL_SAFE_NO_PAD.decode( text ).map_err( |_| "not base64url" )?;
		let raw = raw.try_into().map_err( |_| "a secret for codes has another size" )?;
		Ok( Self( Zeroizing::new( raw ) ) )
	}
}

impl From<CodeSecret> for String {
	fn from( secret: CodeSecret ) -> Self {
		URL_SAFE_NO_PAD.encode( &secret.0[ .. ] )
	}
}

impl std::fmt::Debug for CodeSecret {
	fn fmt( &self , out: &mut std::fmt::Formatter<'_> ) -> std::fmt::Result {
		out.write_str( "[secret]" )
	}
}

impl CodeSecret {
	#[ must_use ]
	pub fn random() -> Self {
		Self( Zeroizing::new( random() ) )
	}

	/// As the apps take it.
	#[ must_use ]
	pub fn to_base32( &self ) -> String {
		base32( &self.0[ .. ] )
	}

	/// Gives the step that a code belongs to, if it counts now. One that is not after `last` was
	/// used, or is older than one that was.
	#[ must_use ]
	pub fn find( &self , code: &str , now: u64 , last: Option<u64> ) -> Option<u64> {
		let step = now / STEP;
		let mut found = None;
		for step in step.saturating_sub( SLACK )..=step + SLACK {
			let made = format!( "{:0DIGITS$}" , self.number( step ) % 10_u32.pow( DIGITS as u32 ) );
			let is_it: bool = made.as_bytes().ct_eq( code.as_bytes() ).into();
			if is_it && last.is_none_or( |last| step > last ) {
				found = Some( step );
			}
		}
		found
	}

	/// The code of a moment, for the tests of other modules.
	#[ cfg( test ) ]
	pub fn code_at( &self , now: u64 ) -> String {
		format!( "{:06}" , self.number( now / STEP ) % 1_000_000 )
	}

	/// The number that the digits of a step are cut from (RFC 4226).
	fn number( &self , step: u64 ) -> u32 {
		let mut key = Zeroizing::new( [ 0; BLOCK ] );
		key[ ..SECRET_SIZE ].copy_from_slice( &self.0[ .. ] );
		let with = |pad: u8| Zeroizing::new( key.map( |byte| byte ^ pad ) );
		let hash = |pad: u8 , rest: &[ u8 ]| {
			Sha1::new().chain_update( &with( pad )[ .. ] ).chain_update( rest ).finalize()
		};
		let made = hash( 0x5c , &hash( 0x36 , &step.to_be_bytes() ) );
		let at = usize::from( made[ 19 ] & 0x0f );
		u32::from_be_bytes( [ made[ at ] & 0x7f , made[ at + 1 ] , made[ at + 2 ] , made[ at + 3 ] ] )
	}
}

/// Makes a code that works once and cannot be guessed, in four groups of four.
#[ must_use ]
pub fn new_emergency_code() -> String {
	let signs = base32( &random::<10>() ).to_lowercase();
	[ &signs[ ..4 ] , &signs[ 4..8 ] , &signs[ 8..12 ] , &signs[ 12.. ] ].join( "-" )
}

fn base32( bytes: &[ u8 ] ) -> String {
	let mut out = String::new();
	for five in bytes.chunks( 5 ) {
		let mut whole = [ 0; 8 ];
		whole[ 3..3 + five.len() ].copy_from_slice( five );
		let number = u64::from_be_bytes( whole );
		for at in 0..( five.len() * 8 ).div_ceil( 5 ) {
			out.push( char::from( SIGNS[ ( number >> ( 35 - 5 * at ) ) as usize & 31 ] ) );
		}
	}
	out
}

/// What the host keeps of a password or a PIN. Making and checking one takes much memory and most
/// of a second, so that each guess does too.
#[ derive( Clone , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
pub struct PasswordHash {
	/// In base64url, as the hash.
	salt: String ,
	cost: [ u32; 3 ] ,
	hash: String ,
}

impl PasswordHash {
	#[ must_use ]
	pub fn of( password: &str ) -> Self {
		let salt = random::<16>();
		let hash = phrase_key( password , &salt , PHRASE_COST );
		Self {
			salt: URL_SAFE_NO_PAD.encode( salt ) ,
			cost: PHRASE_COST ,
			hash: URL_SAFE_NO_PAD.encode( hash.0 ) ,
		}
	}

	/// Whether this is the password. Without a hash it takes as long, and is not.
	#[ must_use ]
	pub fn matches( hash: Option<&Self> , password: &str ) -> bool {
		let salt = hash.and_then( |hash| URL_SAFE_NO_PAD.decode( &hash.salt ).ok() );
		let salt = salt.filter( |salt| salt.len() == 16 ).unwrap_or_else( || vec![ 0; 16 ] );
		// The numbers are the host's own, and a record cannot ask for more.
		let made = phrase_key( password , &salt , PHRASE_COST );
		let made = URL_SAFE_NO_PAD.encode( made.0 );
		let kept = hash.filter( |hash| hash.cost == PHRASE_COST ).map_or( "" , |hash| &hash.hash );
		made.as_bytes().ct_eq( kept.as_bytes() ).into()
	}
}

#[ cfg( test ) ]
mod tests {
	use super::*;

	/// The examples of RFC 6238 for SHA-1, which have eight digits.
	#[ test ]
	fn known_codes() {
		let secret = CodeSecret( Zeroizing::new( *b"12345678901234567890" ) );
		assert_eq!( secret.to_base32() , "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ" );
		for ( now , code ) in [
			( 59 , "94287082" ) ,
			( 1_111_111_109 , "07081804" ) ,
			( 1_111_111_111 , "14050471" ) ,
			( 1_234_567_890 , "89005924" ) ,
			( 2_000_000_000 , "69279037" ) ,
			( 20_000_000_000 , "65353130" ) ,
		] {
			assert_eq!( format!( "{:08}" , secret.number( now / STEP ) % 100_000_000 ) , code );
			assert_eq!( secret.find( &code[ 2.. ] , now , None ) , Some( now / STEP ) );
			assert_eq!( secret.find( code , now , None ) , None );
		}
	}

	#[ test ]
	fn a_code_counts_for_a_while_and_once() {
		let secret = CodeSecret::random();
		let ( now , step ) = ( 1_800_000_015 , 60_000_000 );
		let code = secret.code_at( now );
		for ( later , counts ) in [ ( 0 , true ) , ( 30 , true ) , ( 44 , true ) , ( 45 , false ) ] {
			assert_eq!( secret.find( &code , now + later , None ).is_some() , counts , "{later}" );
		}
		assert!( secret.find( &code , now - 30 , None ).is_some() );
		assert!( secret.find( &code , now - 60 , None ).is_none() );
		assert_eq!( secret.find( &code , now , Some( step - 1 ) ) , Some( step ) );
		assert_eq!( secret.find( &code , now , Some( step ) ) , None );
		for wrong in [ "" , "12345" , "١٢٣٤٥٦" , &format!( " {code}" ) ] {
			assert_eq!( secret.find( wrong , now , None ) , None );
		}
		let text = serde_json::to_string( &secret ).unwrap();
		let again: CodeSecret = serde_json::from_str( &text ).unwrap();
		assert_eq!( again.code_at( now ) , code );
		assert!( serde_json::from_str::<CodeSecret>( "\"AAAA\"" ).is_err() );
	}

	#[ test ]
	fn base32_of_the_rfc() {
		for ( text , made ) in [ ( "f" , "MY" ) , ( "fo" , "MZXQ" ) , ( "foobar" , "MZXW6YTBOI" ) ] {
			assert_eq!( base32( text.as_bytes() ) , made );
		}
		let code = new_emergency_code();
		assert_eq!( ( code.len() , code.matches( '-' ).count() ) , ( 19 , 3 ) );
		assert_ne!( code , new_emergency_code() );
	}

	#[ test ]
	fn passwords() {
		let hash = PasswordHash::of( "correct café horse" );
		assert!( PasswordHash::matches( Some( &hash ) , "correct cafe\u{301} horse" ) );
		assert!( !PasswordHash::matches( Some( &hash ) , "correct cafe horse" ) );
		assert!( !PasswordHash::matches( None , "correct café horse" ) );
		let weaker = PasswordHash { cost: [ 8 , 1 , 1 ] , ..hash };
		assert!( !PasswordHash::matches( Some( &weaker ) , "correct café horse" ) );
	}
}
