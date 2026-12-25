//! Files that leave the host, such as those of a backup. Each has a random key of its own, sealed
//! to a public key or with a passphrase, and then its content in sealed pieces. A piece is bound to
//! its file, its number and whether it is the last, so none can be moved, left out or added.

use argon2::{ Algorithm , Argon2 , Block , Params };
use md5::Md5;
use sha2::Digest as _;
use unicode_normalization::UnicodeNormalization as _;
use zeroize::Zeroizing;

use super::boxes::{ BoxKey , BoxPublicKey , open_box , seal_box };
use super::hashes::Hasher;
use super::sealing::{ BODY_GROWS , CannotOpen , NONCE_SIZE , TAG_SIZE , open , seal };
use super::subkeys::Key;
use super::{ CARRIER_SIZE , KEY_SIZE , Uuid , random };

pub( super ) const LABEL_FILE_BOX: &str = "file.box";
pub( super ) const LABEL_FILE_PHRASE: &str = "file.phrase";
pub( super ) const LABEL_FILE_PART: &str = "file.part";

/// How much of the content is in one piece. Only the last can have less.
pub const PART_SIZE: usize = 1_000_000;

/// How much longer each piece gets.
pub const PART_GROWS: usize = BODY_GROWS;

/// The first byte says how the key is sealed.
const TO_PUBLIC_KEY: u8 = 1;
const WITH_PASSPHRASE: u8 = 2;

/// What Argon2id takes, so that each guess is slow: KiB of memory, rounds and lanes.
pub( super ) const PHRASE_COST: [ u32; 3 ] = [ 256 * 1024 , 3 , 1 ];
const SALT_SIZE: usize = 16;

const BOX_SIZE: usize = 1 + CARRIER_SIZE + NONCE_SIZE + KEY_SIZE + TAG_SIZE;

/// The size of what comes before the pieces: that byte, the kind, the UUID and the sealed key.
pub const START_SIZE: usize = 2 + 16 + BOX_SIZE;

/// The same with a passphrase: that byte, the kind, the UUID, the salt, the numbers and the key.
pub const PHRASE_START_SIZE: usize = 2 + 16 + SALT_SIZE + 12 + BODY_GROWS + KEY_SIZE;

/// What a file is, so that none can be taken for one of another kind.
#[ derive( Clone , Copy , Debug , PartialEq , Eq ) ]
#[ repr( u8 ) ]
pub enum SealedKind {
	Nightly = 1 ,
	Version = 2 ,
	Repo = 3 ,
	Access = 4 ,
	Export = 5 ,
}

/// How large a file with this much content is once it is sealed.
#[ must_use ]
pub fn sealed_size( content: u64 ) -> u64 {
	let parts = content.div_ceil( PART_SIZE as u64 ).max( 1 );
	START_SIZE as u64 + content + parts * PART_GROWS as u64
}

/// Seals the pieces of one file, in their order.
#[ derive( Debug ) ]
pub struct FileSealer {
	key: Key ,
	file: Uuid ,
	number: u64 ,
}

impl FileSealer {
	/// Gives what the file starts with too.
	#[ must_use ]
	pub fn new( to: &BoxPublicKey , file: Uuid , kind: SealedKind ) -> ( Self , Vec<u8> ) {
		let key = Key::random();
		let ( randomness , fields ) = ( zeroize::Zeroizing::new( random() ) , box_fields( file , kind ) );
		let sealed = seal_box( to , &randomness , random() , LABEL_FILE_BOX , &fields , &key.0 );
		let start = [ &[ TO_PUBLIC_KEY , kind as u8 ] , file.as_bytes() , &sealed ].concat();
		( Self { key , file , number: 0 } , start )
	}

	/// The same for whoever knows a passphrase. This takes about a second and 256 MB of memory.
	#[ must_use ]
	pub fn with_passphrase( phrase: &str , file: Uuid , kind: SealedKind ) -> ( Self , Vec<u8> ) {
		let ( key , salt ) = ( Key::random() , random::<SALT_SIZE>() );
		let fields = phrase_fields( file , kind , &salt , PHRASE_COST );
		let sealed = seal(
			&phrase_key( phrase , &salt , PHRASE_COST ) ,
			random() ,
			LABEL_FILE_PHRASE ,
			&fields ,
			&key.0 ,
		);
		let start =
			[ &[ WITH_PASSPHRASE , kind as u8 ] , file.as_bytes() , &fields[ 17.. ] , &sealed ].concat();
		( Self { key , file , number: 0 } , start )
	}

	/// Seals the next piece.
	#[ must_use ]
	pub fn seal( &mut self , part: &[ u8 ] , is_last: bool ) -> Vec<u8> {
		let fields = part_fields( self.file , self.number , is_last );
		self.number += 1;
		seal( &self.key , random() , LABEL_FILE_PART , &fields , part )
	}
}

/// Opens the pieces of one file, in their order.
#[ derive( Debug ) ]
pub struct FileOpener {
	key: Key ,
	file: Uuid ,
	number: u64 ,
}

impl FileOpener {
	/// Takes the first `START_SIZE` bytes.
	///
	/// # Errors
	///
	/// If this key does not open it, or it is of another kind.
	pub fn new( key: &BoxKey , kind: SealedKind , start: &[ u8 ] ) -> Result<Self , CannotOpen> {
		let sealed = match start {
			[ TO_PUBLIC_KEY , own , rest @ .. ]
				if *own == kind as u8 && rest.len() == 16 + BOX_SIZE =>
			{
				rest
			}
			_ => return Err( CannotOpen ) ,
		};
		let ( file , sealed ) = sealed.split_at( 16 );
		let file = Uuid::from_slice( file ).map_err( |_| CannotOpen )?;
		let raw = open_box( key , LABEL_FILE_BOX , &box_fields( file , kind ) , sealed )?;
		let raw = zeroize::Zeroizing::new( raw );
		let key = <[ u8; KEY_SIZE ]>::try_from( raw.as_slice() ).map( Key ).map_err( |_| CannotOpen )?;
		Ok( Self { key , file , number: 0 } )
	}

	/// Takes the first `PHRASE_START_SIZE` bytes of a file with a passphrase.
	///
	/// # Errors
	///
	/// If this passphrase does not open it, or it is of another kind.
	pub fn with_passphrase(
		phrase: &str ,
		kind: SealedKind ,
		start: &[ u8 ] ,
	) -> Result<Self , CannotOpen> {
		let sealed = match start {
			[ WITH_PASSPHRASE , own , rest @ .. ]
				if *own == kind as u8 && start.len() == PHRASE_START_SIZE =>
			{
				rest
			}
			_ => return Err( CannotOpen ) ,
		};
		let ( file , sealed ) = sealed.split_at( 16 );
		let file = Uuid::from_slice( file ).map_err( |_| CannotOpen )?;
		let ( salt , sealed ) = sealed.split_first_chunk::<SALT_SIZE>().ok_or( CannotOpen )?;
		let ( cost , sealed ) = sealed.split_first_chunk::<12>().ok_or( CannotOpen )?;
		// Any other numbers could be there only to take all of the memory.
		if *cost != cost_bytes( PHRASE_COST ) {
			return Err( CannotOpen );
		}
		let fields = phrase_fields( file , kind , salt , PHRASE_COST );
		let key = phrase_key( phrase , salt , PHRASE_COST );
		let raw = Zeroizing::new( open( &key , LABEL_FILE_PHRASE , &fields , sealed )? );
		let key = <[ u8; KEY_SIZE ]>::try_from( raw.as_slice() ).map( Key ).map_err( |_| CannotOpen )?;
		Ok( Self { key , file , number: 0 } )
	}

	/// The UUID that the file says it has, which its key is bound to.
	#[ must_use ]
	pub fn file( &self ) -> Uuid {
		self.file
	}

	/// Opens the next piece.
	///
	/// # Errors
	///
	/// If it is not that piece of this file.
	pub fn open( &mut self , sealed: &[ u8 ] , is_last: bool ) -> Result<Vec<u8> , CannotOpen> {
		let part = open(
			&self.key ,
			LABEL_FILE_PART ,
			&part_fields( self.file , self.number , is_last ) ,
			sealed ,
		)?;
		self.number += 1;
		Ok( part )
	}
}

pub( super ) fn box_fields( file: Uuid , kind: SealedKind ) -> Vec<u8> {
	[ file.as_bytes() , &[ kind as u8 ] ].concat()
}

fn cost_bytes( cost: [ u32; 3 ] ) -> [ u8; 12 ] {
	let mut bytes = [ 0; 12 ];
	for ( into , number ) in bytes.as_chunks_mut::<4>().0.iter_mut().zip( cost ) {
		*into = number.to_be_bytes();
	}
	bytes
}

pub( super ) fn phrase_fields(
	file: Uuid ,
	kind: SealedKind ,
	salt: &[ u8; SALT_SIZE ] ,
	cost: [ u32; 3 ] ,
) -> Vec<u8> {
	[ &box_fields( file , kind )[ .. ] , salt , &cost_bytes( cost ) ].concat()
}

/// What Argon2id makes of a passphrase. The same letters count, however a keyboard writes them.
pub( super ) fn phrase_key( phrase: &str , salt: &[ u8 ] , [ memory , rounds , lanes ]: [ u32; 3 ] ) -> Key {
	let phrase = Zeroizing::new( phrase.nfc().collect::<String>() );
	let params = Params::new( memory , rounds , lanes , Some( KEY_SIZE ) ).expect( "the numbers are good" );
	let mut room = vec![ Block::default(); params.block_count() ];
	let mut key = Key( [ 0; KEY_SIZE ] );
	Argon2::new( Algorithm::Argon2id , argon2::Version::V0x13 , params )
		.hash_password_into_with_memory( phrase.as_bytes() , salt , &mut key.0 , &mut room )
		.expect( "the sizes are good" );
	key
}

pub( super ) fn part_fields( file: Uuid , number: u64 , is_last: bool ) -> Vec<u8> {
	[ file.as_bytes() , &number.to_be_bytes() , &[ u8::from( is_last ) ] ].concat()
}

/// Counts and hashes what goes by: BLAKE2b-256 as `hash_piece` gives it.
#[ derive( Default ) ]
pub struct Sum {
	hash: Hasher ,
	size: u64 ,
}

impl Sum {
	pub fn add( &mut self , bytes: &[ u8 ] ) {
		self.hash.add( bytes );
		self.size += bytes.len() as u64;
	}

	/// Gives the size and the hash.
	#[ must_use ]
	pub fn end( self ) -> ( u64 , String ) {
		( self.size , self.hash.end() )
	}
}

/// What a store such as Drive gives back for what it got, so that the two can be compared. MD5
/// protects nothing here: whoever changes a file on purpose is found by the seal.
#[ derive( Default ) ]
pub struct SentSum {
	md5: Md5 ,
	size: u64 ,
}

impl SentSum {
	pub fn add( &mut self , bytes: &[ u8 ] ) {
		self.md5.update( bytes );
		self.size += bytes.len() as u64;
	}

	/// Gives the size and the MD5 in hex.
	#[ must_use ]
	pub fn end( self ) -> ( u64 , String ) {
		let sum = self.md5.finalize();
		( self.size , sum.iter().map( |byte| format!( "{byte:02x}" ) ).collect() )
	}
}
