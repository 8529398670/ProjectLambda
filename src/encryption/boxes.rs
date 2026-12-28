use std::fmt;

use x_wing::{
	Ciphertext , DecapsulationKeyRejectNonContrib , Decapsulator as _ , EncapsulationKey ,
	KeyExport as _ , TryDecapsulate as _ ,
};
use zeroize::Zeroizing;

use super::hashes::fingerprint;
use super::sealing::{
	CannotOpen , HYBRID , LABEL_ACCOUNT_DOC_KEY , LABEL_ESCROW , LABEL_JOB_RESULT , LABEL_KEY_SUBKEYS ,
	NONCE_SIZE , TAG_SIZE , account_doc_key_fields , decrypt , encrypt ,
};
use super::subkeys::{ DocKey , Key , keyed_hash };
use super::{ Uuid , random };

/// The size of a public key to seal to, in bytes.
pub const BOX_PUBLIC_SIZE: usize = 1216;
/// The size of what carries a shared secret to the holder of a private key.
pub const CARRIER_SIZE: usize = 1120;
pub( super ) const CARRIER_RANDOMNESS: usize = 64;
/// How much longer something is once it is sealed to a public key.
pub const BOX_GROWS: usize = 1 + CARRIER_SIZE + NONCE_SIZE + TAG_SIZE;

/// The private half of an X-Wing pair, which is X25519 and ML-KEM-768 together.
/// It refuses the X25519 points that give everyone the same secret, as libsodium
/// does in the browser.
#[ derive( Clone ) ]
pub struct BoxKey( DecapsulationKeyRejectNonContrib );

/// The public half. Anyone can seal to it.
#[ derive( Clone , PartialEq , Eq ) ]
pub struct BoxPublicKey {
	key: EncapsulationKey ,
	raw: [ u8; BOX_PUBLIC_SIZE ] ,
}

/// The answer for bytes that are not a public key.
#[ derive( Debug , PartialEq , Eq ) ]
pub struct NotPublicKey;

impl fmt::Display for NotPublicKey {
	fn fmt( &self , out: &mut fmt::Formatter<'_> ) -> fmt::Result {
		out.write_str( "not a public key" )
	}
}

impl std::error::Error for NotPublicKey {}

impl fmt::Debug for BoxKey {
	fn fmt( &self , out: &mut fmt::Formatter<'_> ) -> fmt::Result {
		out.write_str( "[key]" )
	}
}

impl fmt::Debug for BoxPublicKey {
	fn fmt( &self , out: &mut fmt::Formatter<'_> ) -> fmt::Result {
		out.write_str( &self.fingerprint() )
	}
}

impl BoxKey {
	/// Every pair follows from 32 secret bytes.
	pub( super ) fn from_seed( seed: &Key ) -> Self {
		Self( seed.0.into() )
	}

	/// A pair for one connection, which nothing else is ever sealed to.
	#[ must_use ]
	pub fn random() -> Self {
		Self::from_seed( &Key::random() )
	}

	/// The one that follows from a key which only the owner has.
	#[ must_use ]
	pub fn saved( key: &Key ) -> Self {
		Self::from_seed( key )
	}

	/// # Panics
	///
	/// Never: a key made from a seed has a public half.
	#[ must_use ]
	pub fn public( &self ) -> BoxPublicKey {
		let raw = self.0.encapsulation_key().to_bytes().0;
		BoxPublicKey::read( &raw ).expect( "it was just made" )
	}

	/// Gets the shared secret out of what carries it. Bytes that were changed can
	/// give another secret instead of an error, and then nothing opens with it.
	///
	/// # Errors
	///
	/// If the size is wrong, or the secret would be one that anyone knows.
	pub fn receive( &self , carrier: &[ u8 ] ) -> Result<Key , CannotOpen> {
		let carrier = Ciphertext::try_from( carrier ).map_err( |_| CannotOpen )?;
		self.0.try_decapsulate( &carrier ).map( |secret| Key( secret.0 ) ).map_err( |_| CannotOpen )
	}
}

impl BoxPublicKey {
	/// # Errors
	///
	/// If the size is wrong or the ML-KEM half is not one.
	pub fn read( raw: &[ u8 ] ) -> Result<Self , NotPublicKey> {
		Ok( Self {
			key: EncapsulationKey::try_from( raw ).map_err( |_| NotPublicKey )? ,
			raw: raw.try_into().map_err( |_| NotPublicKey )? ,
		})
	}

	#[ must_use ]
	pub fn as_bytes( &self ) -> &[ u8 ] {
		&self.raw
	}

	#[ must_use ]
	pub fn fingerprint( &self ) -> String {
		fingerprint( &self.raw )
	}

	/// Makes a secret to share with the holder of the private half, and what
	/// carries it there.
	#[ must_use ]
	pub fn share( &self ) -> ( [ u8; CARRIER_SIZE ] , Key ) {
		self.share_from( &Zeroizing::new( random() ) )
	}

	/// Takes the randomness only so that the known answers can be tested.
	pub( super ) fn share_from(
		&self ,
		randomness: &[ u8; CARRIER_RANDOMNESS ] ,
	) -> ( [ u8; CARRIER_SIZE ] , Key ) {
		let randomness = Zeroizing::new( ( *randomness ).into() );
		let ( carrier , secret ) = self.key.encapsulate_deterministic( &randomness );
		( carrier.0 , Key( secret.0 ) )
	}
}

/// Seals the key of a doc that a lambda made, so that the account's devices can open
/// that doc.
#[ must_use ]
pub fn seal_doc_key_for_account(
	account: &BoxPublicKey ,
	collection: Uuid ,
	doc: Uuid ,
	key_number: u64 ,
	doc_key: &DocKey ,
) -> Vec<u8> {
	let fields = account_doc_key_fields( collection , doc , key_number );
	seal_box(
		account ,
		&Zeroizing::new( random() ) ,
		random() ,
		LABEL_ACCOUNT_DOC_KEY ,
		&fields ,
		&doc_key.0.0 ,
	)
}

/// Seals what came out of a job for the account that it is of.
#[ must_use ]
pub fn seal_job_result(
	to: &BoxPublicKey ,
	job: Uuid ,
	account: Uuid ,
	key_number: u64 ,
	result: &[ u8 ] ,
) -> Vec<u8> {
	let fields = account_doc_key_fields( job , account , key_number );
	seal_box( to , &Zeroizing::new( random() ) , random() , LABEL_JOB_RESULT , &fields , result )
}

/// Seals the keys of collections for the host again, once `secret.key` is another one.
#[ must_use ]
pub fn seal_escrow(
	to: &BoxPublicKey ,
	instance: Uuid ,
	whose: Uuid ,
	key_number: u64 ,
	keys: &[ u8 ] ,
) -> Vec<u8> {
	let fields = account_doc_key_fields( instance , whose , key_number );
	seal_box( to , &Zeroizing::new( random() ) , random() , LABEL_ESCROW , &fields , keys )
}

/// Opens the keys of collections that a browser sealed for the host. `whose` is the account or
/// the list that they are of.
///
/// # Errors
///
/// If they were not sealed for this key and this.
pub fn open_escrow(
	key: &BoxKey ,
	instance: Uuid ,
	whose: Uuid ,
	key_number: u64 ,
	sealed: &[ u8 ] ,
) -> Result<Zeroizing<Vec<u8>> , CannotOpen> {
	let fields = account_doc_key_fields( instance , whose , key_number );
	open_box( key , LABEL_ESCROW , &fields , sealed ).map( Zeroizing::new )
}

/// What one sealed subkey of an API key is of.
#[ derive( Clone , Copy , Debug , PartialEq , Eq , PartialOrd , Ord , Hash ) ]
pub struct SubkeyOf {
	/// The API key.
	pub key: Uuid ,
	/// The account or the list.
	pub whose: Uuid ,
	/// Of the key of the account, or the secret of the list.
	pub number: u64 ,
	/// The collection, or a doc whose key was sealed by itself.
	pub item: Uuid ,
}

impl SubkeyOf {
	/// Where it is kept, and what it is sealed with.
	#[ must_use ]
	pub fn place( self ) -> Vec<u8> {
		[
			self.key.as_bytes() ,
			self.whose.as_bytes() ,
			&self.number.to_be_bytes()[ .. ] ,
			self.item.as_bytes() ,
		]
		.concat()
	}

	/// Reads such a place.
	#[ must_use ]
	pub fn read( place: &[ u8 ] ) -> Option<Self> {
		let ( key , rest ) = place.split_at_checked( 16 )?;
		let ( whose , rest ) = rest.split_at_checked( 16 )?;
		let ( number , item ) = rest.split_at_checked( 8 )?;
		Some( Self {
			key: Uuid::from_slice( key ).ok()? ,
			whose: Uuid::from_slice( whose ).ok()? ,
			number: u64::from_be_bytes( number.try_into().ok()? ) ,
			item: Uuid::from_slice( item ).ok()? ,
		})
	}
}

/// Opens a subkey that a browser sealed for an API key.
///
/// # Errors
///
/// If it was not sealed for this key and this.
pub fn open_subkey(
	key: &BoxKey ,
	of: SubkeyOf ,
	sealed: &[ u8 ] ,
) -> Result<Zeroizing<Vec<u8>> , CannotOpen> {
	open_box( key , LABEL_KEY_SUBKEYS , &of.place() , sealed ).map( Zeroizing::new )
}

/// Seals one as a browser does it.
#[ cfg( test ) ]
pub fn seal_subkey( to: &BoxPublicKey , of: SubkeyOf , subkey: &[ u8 ] ) -> Vec<u8> {
	seal_box( to , &random() , random() , LABEL_KEY_SUBKEYS , &of.place() , subkey )
}

/// The hybrid sealed box: the algorithm, the carrier, the nonce, and what is sealed
/// with a key that follows from the shared secret.
pub( super ) fn seal_box(
	to: &BoxPublicKey ,
	randomness: &[ u8; CARRIER_RANDOMNESS ] ,
	nonce: [ u8; NONCE_SIZE ] ,
	label: &str ,
	fields: &[ u8 ] ,
	value: &[ u8 ] ,
) -> Vec<u8> {
	let ( carrier , secret ) = to.share_from( randomness );
	let key = box_key( &secret , &carrier , to );
	let sealed = encrypt( &key , nonce , HYBRID , label , fields , value );
	[ &[ HYBRID ] , carrier.as_slice() , &nonce , &sealed ].concat()
}

/// The browser opens the boxes of docs. The host opens only files, and only with a key that it is
/// given for that.
pub( super ) fn open_box(
	key: &BoxKey ,
	label: &str ,
	fields: &[ u8 ] ,
	sealed: &[ u8 ] ,
) -> Result<Vec<u8> , CannotOpen> {
	let rest = match sealed {
		[ HYBRID , rest @ .. ] if rest.len() >= CARRIER_SIZE + NONCE_SIZE + TAG_SIZE => rest ,
		_ => return Err( CannotOpen ) ,
	};
	let ( carrier , rest ) = rest.split_at( CARRIER_SIZE );
	let ( nonce , sealed ) = rest.split_first_chunk().ok_or( CannotOpen )?;
	decrypt(
		&box_key( &key.receive( carrier )? , carrier , &key.public() ) ,
		*nonce ,
		HYBRID ,
		label ,
		fields ,
		sealed ,
	)
}

fn box_key( secret: &Key , carrier: &[ u8 ] , to: &BoxPublicKey ) -> Key {
	Key( keyed_hash( secret , &[ b"box" , &[ 0 ] , carrier , &to.raw ] ) )
}
