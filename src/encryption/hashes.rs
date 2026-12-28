use base64::Engine as _;
use base64::engine::general_purpose::{ STANDARD , URL_SAFE_NO_PAD };
use blake2::Blake2b;
use blake2::digest::Digest;
use blake2::digest::consts::U32;
use hmac::{ Hmac , KeyInit as _ , Mac as _ };
use serde::{ Deserialize , Deserializer , Serialize , Serializer , de };
use sha2::Sha256;
use subtle::ConstantTimeEq as _;

use super::subkeys::{ CsrfKey , DocIdKey , PageFileKey , RequestKey , keyed_hash };
use super::{ KEY_SIZE , Uuid };

/// What the host keeps of a secret it gave out. The secrets are 32 random bytes,
/// so there is nothing to guess and a slow hash would add nothing.
#[ derive( Clone , Debug ) ]
pub struct SecretHash( [ u8; 32 ] );

impl SecretHash {
	#[ must_use ]
	pub fn of( secret: &[ u8; KEY_SIZE ] ) -> Self {
		Self( hash( secret ) )
	}

	/// One that a browser made of its own secret, by the same rule.
	#[ must_use ]
	pub const fn saved( hash: [ u8; KEY_SIZE ] ) -> Self {
		Self( hash )
	}

	/// Compares in constant time, so an answer's timing says nothing about how
	/// much of a secret was right.
	#[ must_use ]
	pub fn matches( &self , secret: &[ u8; KEY_SIZE ] ) -> bool {
		hash( secret ).ct_eq( &self.0 ).into()
	}
}

impl Serialize for SecretHash {
	fn serialize<S: Serializer>( &self , out: S ) -> Result<S::Ok , S::Error> {
		out.serialize_str( &URL_SAFE_NO_PAD.encode( self.0 ) )
	}
}

impl<'de> Deserialize<'de> for SecretHash {
	fn deserialize<D: Deserializer<'de>>( from: D ) -> Result<Self , D::Error> {
		let raw =
			URL_SAFE_NO_PAD.decode( String::deserialize( from )? ).map_err( de::Error::custom )?;
		raw.try_into().map( Self ).map_err( |_| de::Error::custom( "not a hash" ) )
	}
}

/// What the shell has to show to change something in a session. It follows from
/// the session's ID, so it does not have to be kept.
#[ must_use ]
pub fn csrf_token( key: &CsrfKey , session: Uuid ) -> String {
	URL_SAFE_NO_PAD.encode( keyed_hash( &key.0 , &[ session.as_bytes() ] ) )
}

/// Compares in constant time.
#[ must_use ]
pub fn good_csrf_token( key: &CsrfKey , session: Uuid , token: &str ) -> bool {
	csrf_token( key , session ).as_bytes().ct_eq( token.as_bytes() ).into()
}

/// The part of an address that opens the files of one version of a page in one session. It
/// follows from the three, so it does not have to be kept, and a browser can use its files
/// again.
#[ must_use ]
pub fn page_file_secret( key: &PageFileKey , session: Uuid , page: Uuid , version: Uuid ) -> String {
	let ids = [ session.0 , page.0 , version.0 ].concat();
	let proof = keyed_hash( &key.0 , &[ &ids ] );
	URL_SAFE_NO_PAD.encode( [ &ids[ .. ] , &proof ].concat() )
}

/// Gives the session, the page and the version that a secret is for, if the host made it. Whether
/// the session is still there is for the caller to check.
#[ must_use ]
pub fn read_page_file_secret( key: &PageFileKey , secret: &str ) -> Option<[ Uuid; 3 ]> {
	let raw: [ u8; 80 ] = URL_SAFE_NO_PAD.decode( secret ).ok()?.try_into().ok()?;
	let ( ids , proof ) = raw.split_at( 48 );
	if !bool::from( keyed_hash( &key.0 , &[ ids ] ).ct_eq( proof ) ) {
		return None;
	}
	let id = |at: usize| Uuid::from_slice( &ids[ at..at + 16 ] ).ok();
	Some( [ id( 0 )? , id( 16 )? , id( 32 )? ] )
}

/// The hash of some bytes.
#[ must_use ]
pub fn sha256( bytes: &[ u8 ] ) -> [ u8; 32 ] {
	Sha256::digest( bytes ).into()
}

/// What a webhook is signed with.
#[ must_use ]
pub fn hmac_sha256( key: &[ u8 ] , message: &[ u8 ] ) -> [ u8; 32 ] {
	let mut mac = Hmac::<Sha256>::new_from_slice( key ).expect( "a key can have any length" );
	mac.update( message );
	mac.finalize().into_bytes().into()
}

/// Stands for exactly this text, in base64url.
#[ must_use ]
pub fn hash_text( text: &str ) -> String {
	URL_SAFE_NO_PAD.encode( hash( text.as_bytes() ) )
}

/// Stands for exactly these bytes, in base64url.
#[ must_use ]
pub fn hash_piece( piece: &[ u8 ] ) -> String {
	URL_SAFE_NO_PAD.encode( hash( piece ) )
}

/// The same for what comes bit by bit.
#[ derive( Default ) ]
pub( super ) struct Hasher( Blake2b<U32> );

impl Hasher {
	pub fn add( &mut self , bytes: &[ u8 ] ) {
		self.0.update( bytes );
	}

	pub fn end( self ) -> String {
		URL_SAFE_NO_PAD.encode( self.0.finalize() )
	}
}

/// Stands for exactly this text, in fewer bytes.
#[ must_use ]
pub fn short_hash( text: &str ) -> Uuid {
	first_half( &hash( text.as_bytes() ) )
}

/// The version of a lambda, from its packed folder.
#[ must_use ]
pub fn code_hash( packed: &[ u8 ] ) -> Uuid {
	first_half( &hash( packed ) )
}

/// The UUID of a doc that a lambda makes. It follows from the action, so a device sees
/// that the doc was made there, and that it is not one from before.
#[ must_use ]
pub fn made_doc_id( action: Uuid , collection: Uuid , id: &str ) -> Uuid {
	let whole =
		[ b"doc.made" , [ 0 ].as_slice() , action.as_bytes() , collection.as_bytes() , id.as_bytes() ];
	first_half( &hash( &whole.concat() ) )
}

/// The UUID of a list that follows from what it is for. So there is one of a kind, and whoever
/// needs it knows where it is.
#[ must_use ]
pub fn list_id_for( what: &str , parts: &[ &[ u8 ] ] ) -> Uuid {
	let mut all = vec![ what.as_bytes() , &[ 0 ] ];
	all.extend( parts );
	first_half( &hash( &all.concat() ) )
}

fn first_half( hash: &[ u8; 32 ] ) -> Uuid {
	Uuid( std::array::from_fn( |at| hash[ at ] ) )
}

/// Hides a doc's ID in the index, where it can still be looked up.
#[ must_use ]
pub fn hash_doc_id( key: &DocIdKey , id: &str ) -> [ u8; 32 ] {
	keyed_hash( &key.0 , &[ id.as_bytes() ] )
}

/// Stands for a request or its retry key, whose parts must not be mixed up. `what` says which
/// of the two it is.
#[ must_use ]
pub fn hash_request( key: &RequestKey , what: &str , parts: &[ &[ u8 ] ] ) -> [ u8; 32 ] {
	let mut all = vec![ what.as_bytes() , &[ 0 ] ];
	all.extend( parts );
	keyed_hash( &key.0 , &all )
}

/// Changes whenever a file does. A browser sends it back to ask whether its copy
/// is still good.
#[ must_use ]
pub fn file_tag( file: &[ u8 ] ) -> String {
	URL_SAFE_NO_PAD.encode( &hash( file )[ ..16 ] )
}

/// What the policy of a page names a script by that is in its HTML.
#[ must_use ]
pub fn script_hash( script: &str ) -> String {
	format!( "sha256-{}" , STANDARD.encode( Sha256::digest( script.as_bytes() ) ) )
}

/// A short name for a public key, which a link or a paper can carry.
#[ must_use ]
pub( super ) fn fingerprint( public: &[ u8 ] ) -> String {
	let whole = [ b"fingerprint" , [ 0 ].as_slice() , public ].concat();
	URL_SAFE_NO_PAD.encode( &hash( &whole )[ ..16 ] )
}

pub( super ) fn hash( value: &[ u8 ] ) -> [ u8; 32 ] {
	Blake2b::<U32>::digest( value ).into()
}

/// Compares two secrets and takes as long whatever is in them.
#[ must_use ]
pub fn is_equal( one: &[ u8 ] , other: &[ u8 ] ) -> bool {
	one.ct_eq( other ).into()
}
