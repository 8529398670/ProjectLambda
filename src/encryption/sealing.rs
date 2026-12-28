use std::fmt;

use chacha20poly1305::aead::{ Aead , Payload };
use chacha20poly1305::{ KeyInit , XChaCha20Poly1305 , XNonce };
use zeroize::Zeroizing;

use super::subkeys::{
	CollectionKey , DocKey , FileKey , FilesKey , Key , MessageKey , RecordKey , WrapKey ,
};
use super::{ KEY_SIZE , Uuid , random };

// Every sealed value starts with one byte that names its algorithm. This list is
// the only one, and a number is never used again for something else. 0x00 is
// never used, so an empty or zeroed value cannot open. Signatures count from 0x81,
// in signing.rs.
const XCHACHA: u8 = 0x01;
/// X-Wing, then XChaCha20-Poly1305.
pub( super ) const HYBRID: u8 = 0x02;

pub( super ) const NONCE_SIZE: usize = 24;
pub( super ) const TAG_SIZE: usize = 16;

/// How much longer a sealed body is than what is in it.
pub const BODY_GROWS: usize = 1 + NONCE_SIZE + TAG_SIZE;
/// The size of a doc's key that is sealed with another key.
pub const WRAPPED_KEY_SIZE: usize = BODY_GROWS + KEY_SIZE;

// Labels say what kind of thing is sealed, so one kind never opens as another.
pub( super ) const LABEL_RECORD: &str = "record";
pub( super ) const LABEL_DOC_BODY: &str = "doc.body";
pub( super ) const LABEL_DOC_KEY: &str = "doc.key";
pub( super ) const LABEL_ACCOUNT_DOC_KEY: &str = "doc.key.account";
pub( super ) const LABEL_JOB_RESULT: &str = "job.result";
pub( super ) const LABEL_EVENT: &str = "wire.event";
pub( super ) const LABEL_BESIDE: &str = "wire.beside";
const LABEL_LIST_DOC_KEY: &str = "doc.key.list";
pub( super ) const LABEL_ESCROW: &str = "escrow.keys";
pub( super ) const LABEL_KEY_SUBKEYS: &str = "key.subkeys";
const LABEL_DOC_UNDO: &str = "doc.undo";
const LABEL_DOC_FILES: &str = "doc.files";
const LABEL_FILE_KEY: &str = "file.key";
const LABEL_BOX_KEY: &str = "box.key";
const LABEL_FILE_INFO: &str = "file.info";
const LABEL_FILE_PIECE: &str = "file.piece";

/// The one answer for sealed bytes that do not open. Whether the key was wrong or
/// the bytes were changed cannot be told apart.
#[ derive( Debug , PartialEq , Eq ) ]
pub struct CannotOpen;

impl fmt::Display for CannotOpen {
	fn fmt( &self , out: &mut fmt::Formatter<'_> ) -> fmt::Result {
		out.write_str( "sealed bytes do not open" )
	}
}

impl std::error::Error for CannotOpen {}

/// Seals a value of a database for one place in it. Moved to another bucket or
/// place, it does not open. A bucket's name must not contain 0x00.
#[ must_use ]
pub fn seal_record( key: &RecordKey , bucket: &str , place: &[ u8 ] , value: &[ u8 ] ) -> Vec<u8> {
	seal( &key.0 , random() , LABEL_RECORD , &record_fields( bucket , place ) , value )
}

/// # Errors
///
/// If it was not sealed with this key for this place.
pub fn open_record(
	key: &RecordKey ,
	bucket: &str ,
	place: &[ u8 ] ,
	sealed: &[ u8 ] ,
) -> Result<Vec<u8> , CannotOpen> {
	open( &key.0 , LABEL_RECORD , &record_fields( bucket , place ) , sealed )
}

/// Seals a doc's body for one revision of one doc.
#[ must_use ]
pub fn seal_body( key: &DocKey , doc: Uuid , revision: u64 , body: &[ u8 ] ) -> Vec<u8> {
	seal( &key.0 , random() , LABEL_DOC_BODY , &body_fields( doc , revision ) , body )
}

/// # Errors
///
/// If it was not sealed with this key for this doc and revision.
pub fn open_body(
	key: &DocKey ,
	doc: Uuid ,
	revision: u64 ,
	sealed: &[ u8 ] ,
) -> Result<Vec<u8> , CannotOpen> {
	open( &key.0 , LABEL_DOC_BODY , &body_fields( doc , revision ) , sealed )
}

/// Seals the note about one change of a doc: how it is taken back.
#[ must_use ]
pub fn seal_note( key: &DocKey , doc: Uuid , revision: u64 , action: Uuid , note: &[ u8 ] ) -> Vec<u8> {
	seal( &key.0 , random() , LABEL_DOC_UNDO , &note_fields( doc , revision , action ) , note )
}

/// # Errors
///
/// If it was not sealed with this key for this change.
pub fn open_note(
	key: &DocKey ,
	doc: Uuid ,
	revision: u64 ,
	action: Uuid ,
	sealed: &[ u8 ] ,
) -> Result<Vec<u8> , CannotOpen> {
	open( &key.0 , LABEL_DOC_UNDO , &note_fields( doc , revision , action ) , sealed )
}

fn note_fields( doc: Uuid , revision: u64 , action: Uuid ) -> Vec<u8> {
	[ doc.as_bytes() , &revision.to_be_bytes()[ .. ] , action.as_bytes() ].concat()
}

/// Seals a doc's key, so that the host can open that doc.
#[ must_use ]
pub fn wrap_doc_key( key: &WrapKey , doc: Uuid , doc_key: &DocKey ) -> Vec<u8> {
	seal( &key.0 , random() , LABEL_DOC_KEY , doc.as_bytes() , &doc_key.0.0 )
}

/// # Errors
///
/// If it was not wrapped with this key for this doc.
pub fn unwrap_doc_key( key: &WrapKey , doc: Uuid , wrapped: &[ u8 ] ) -> Result<DocKey , CannotOpen> {
	unwrap( &key.0 , LABEL_DOC_KEY , doc.as_bytes() , wrapped ).map( DocKey )
}

/// What the key of a doc is wrapped for, besides the host.
#[ derive( Clone , Copy , Debug , PartialEq , Eq , PartialOrd , Ord , Hash ) ]
pub enum WrappedFor {
	/// An account, with the number of its key.
	Account( u64 ) ,
	/// A list, with the number of its secret.
	List( Uuid , u64 ) ,
}

impl WrappedFor {
	fn label( self ) -> &'static str {
		match self {
			Self::Account( _ ) => LABEL_ACCOUNT_DOC_KEY ,
			Self::List( .. ) => LABEL_LIST_DOC_KEY ,
		}
	}

	fn fields( self , collection: Uuid , doc: Uuid ) -> Vec<u8> {
		match self {
			Self::Account( number ) => account_doc_key_fields( collection , doc , number ) ,
			Self::List( list , number ) => [
				collection.as_bytes() ,
				doc.as_bytes() ,
				list.as_bytes() ,
				&number.to_be_bytes()[ .. ] ,
			]
			.concat() ,
		}
	}
}

/// Wraps the key of a doc as a browser does it.
#[ must_use ]
pub fn wrap_for_collection(
	key: &CollectionKey ,
	collection: Uuid ,
	doc: Uuid ,
	whose: WrappedFor ,
	doc_key: &DocKey ,
) -> Vec<u8> {
	seal( &key.0 , random() , whose.label() , &whose.fields( collection , doc ) , &doc_key.0.0 )
}

/// # Errors
///
/// If it was not wrapped with this key for this doc.
pub fn unwrap_for_collection(
	key: &CollectionKey ,
	collection: Uuid ,
	doc: Uuid ,
	whose: WrappedFor ,
	wrapped: &[ u8 ] ,
) -> Result<DocKey , CannotOpen> {
	unwrap( &key.0 , whose.label() , &whose.fields( collection , doc ) , wrapped ).map( DocKey )
}

/// Seals the keys that older files of a doc were attached with, the oldest first, with the doc's
/// own key.
#[ must_use ]
pub fn wrap_files_keys( key: &DocKey , doc: Uuid , older: &[ FilesKey ] ) -> Vec<u8> {
	let all = zeroize::Zeroizing::new( older.iter().flat_map( |one| one.0.0 ).collect::<Vec<_>>() );
	seal( &key.0 , random() , LABEL_DOC_FILES , doc.as_bytes() , &all )
}

/// # Errors
///
/// If they were not wrapped with this key for this doc.
pub fn unwrap_files_keys(
	key: &DocKey ,
	doc: Uuid ,
	wrapped: &[ u8 ] ,
) -> Result<Vec<FilesKey> , CannotOpen> {
	let all = zeroize::Zeroizing::new( open( &key.0 , LABEL_DOC_FILES , doc.as_bytes() , wrapped )? );
	let ( keys , rest ) = all.as_chunks::<KEY_SIZE>();
	rest.is_empty().then( || keys.iter().map( |one| FilesKey( Key( *one ) ) ).collect() ).ok_or( CannotOpen )
}

/// How many keys are in so many wrapped bytes. There is always one at least.
#[ must_use ]
pub fn count_files_keys( size: usize ) -> Option<u64> {
	let all = size.checked_sub( BODY_GROWS ).filter( |all| *all > 0 && all % KEY_SIZE == 0 )?;
	Some( ( all / KEY_SIZE ) as u64 )
}

/// Seals the key of a file with the one that the files of its doc have at the time.
#[ must_use ]
pub fn wrap_file_key( key: &FilesKey , doc: Uuid , file: Uuid , own: &FileKey ) -> Vec<u8> {
	seal( &key.0 , random() , LABEL_FILE_KEY , &file_key_fields( doc , file ) , &own.0.0 )
}

/// # Errors
///
/// If it was not wrapped with this key for this file of this doc.
pub fn unwrap_file_key(
	key: &FilesKey ,
	doc: Uuid ,
	file: Uuid ,
	wrapped: &[ u8 ] ,
) -> Result<FileKey , CannotOpen> {
	unwrap( &key.0 , LABEL_FILE_KEY , &file_key_fields( doc , file ) , wrapped ).map( FileKey )
}

/// Opens the secret that the key of a drop box follows from.
///
/// # Errors
///
/// If it was not sealed with this key for this box of this doc.
pub fn open_box_secret(
	key: &FilesKey ,
	doc: Uuid ,
	drop: Uuid ,
	sealed: &[ u8 ] ,
) -> Result<Zeroizing<Vec<u8>> , CannotOpen> {
	open( &key.0 , LABEL_BOX_KEY , &file_key_fields( doc , drop ) , sealed ).map( Zeroizing::new )
}

/// Seals what is known of a file besides its contents.
#[ must_use ]
pub fn seal_file_info( key: &FileKey , file: Uuid , info: &[ u8 ] ) -> Vec<u8> {
	seal( &key.0 , random() , LABEL_FILE_INFO , file.as_bytes() , info )
}

/// # Errors
///
/// If it was not sealed with this key for this file.
pub fn open_file_info( key: &FileKey , file: Uuid , sealed: &[ u8 ] ) -> Result<Vec<u8> , CannotOpen> {
	open( &key.0 , LABEL_FILE_INFO , file.as_bytes() , sealed )
}

/// Seals one piece of a file. The first one has the number 0.
#[ must_use ]
pub fn seal_piece( key: &FileKey , file: Uuid , number: u64 , piece: &[ u8 ] ) -> Vec<u8> {
	seal( &key.0 , random() , LABEL_FILE_PIECE , &body_fields( file , number ) , piece )
}

/// # Errors
///
/// If it was not sealed with this key as this piece of this file.
pub fn open_piece(
	key: &FileKey ,
	file: Uuid ,
	number: u64 ,
	sealed: &[ u8 ] ,
) -> Result<Vec<u8> , CannotOpen> {
	open( &key.0 , LABEL_FILE_PIECE , &body_fields( file , number ) , sealed )
}

fn unwrap( key: &Key , label: &str , fields: &[ u8 ] , wrapped: &[ u8 ] ) -> Result<Key , CannotOpen> {
	let raw = zeroize::Zeroizing::new( open( key , label , fields , wrapped )? );
	<[ u8; KEY_SIZE ]>::try_from( raw.as_slice() ).map( Key ).map_err( |_| CannotOpen )
}

fn file_key_fields( doc: Uuid , file: Uuid ) -> Vec<u8> {
	[ doc.as_bytes() , file.as_bytes() ].concat()
}

/// Which way a message on a sealed connection goes. Each has a key of its own.
#[ derive( Clone , Copy , Debug , PartialEq , Eq ) ]
pub enum Way {
	ToHost ,
	ToShell ,
}

impl Way {
	pub( super ) fn label( self ) -> &'static str {
		match self {
			Self::ToHost => "wire.to-host" ,
			Self::ToShell => "wire.to-shell" ,
		}
	}
}

/// Seals one message for its place in one connection.
#[ must_use ]
pub fn seal_message(
	key: &MessageKey ,
	way: Way ,
	connection: Uuid ,
	number: u64 ,
	message: &[ u8 ] ,
) -> Vec<u8> {
	seal( &key.0 , random() , way.label() , &message_fields( connection , number ) , message )
}

/// # Errors
///
/// If it was not sealed with this key for this place, going this way.
pub fn open_message(
	key: &MessageKey ,
	way: Way ,
	connection: Uuid ,
	number: u64 ,
	sealed: &[ u8 ] ,
) -> Result<Vec<u8> , CannotOpen> {
	open( &key.0 , way.label() , &message_fields( connection , number ) , sealed )
}

/// Seals one event of the stream that answers a message. The first one has the number 1.
#[ must_use ]
pub fn seal_event(
	key: &MessageKey ,
	connection: Uuid ,
	message: u64 ,
	number: u64 ,
	event: &[ u8 ] ,
) -> Vec<u8> {
	seal( &key.0 , random() , LABEL_EVENT , &event_fields( connection , message , number ) , event )
}

/// Seals the bytes that go beside one message. Which way they go is in the key.
#[ must_use ]
pub fn seal_beside( key: &MessageKey , connection: Uuid , number: u64 , bytes: &[ u8 ] ) -> Vec<u8> {
	seal( &key.0 , random() , LABEL_BESIDE , &message_fields( connection , number ) , bytes )
}

/// # Errors
///
/// If they were not sealed with this key for this place.
pub fn open_beside(
	key: &MessageKey ,
	connection: Uuid ,
	number: u64 ,
	sealed: &[ u8 ] ,
) -> Result<Vec<u8> , CannotOpen> {
	open( &key.0 , LABEL_BESIDE , &message_fields( connection , number ) , sealed )
}

pub( super ) fn event_fields( connection: Uuid , message: u64 , number: u64 ) -> Vec<u8> {
	[ connection.as_bytes() , &message.to_be_bytes()[ .. ] , &number.to_be_bytes() ].concat()
}

fn message_fields( connection: Uuid , number: u64 ) -> Vec<u8> {
	[ connection.as_bytes() , &number.to_be_bytes() ].concat()
}

pub( super ) fn account_doc_key_fields( collection: Uuid , doc: Uuid , key_number: u64 ) -> Vec<u8> {
	[ collection.as_bytes() , doc.as_bytes() , &key_number.to_be_bytes() ].concat()
}

fn record_fields( bucket: &str , place: &[ u8 ] ) -> Vec<u8> {
	[ bucket.as_bytes() , &[ 0 ] , place ].concat()
}

pub( super ) fn body_fields( doc: Uuid , revision: u64 ) -> Vec<u8> {
	[ doc.as_bytes() , &revision.to_be_bytes() ].concat()
}

/// What a sealed value is tied to: label, 0x00, algorithm ID and the fields.
fn associated( label: &str , algorithm: u8 , fields: &[ u8 ] ) -> Vec<u8> {
	[ label.as_bytes() , &[ 0 , algorithm ] , fields ].concat()
}

/// Takes the nonce only so that the known answers can be tested. Everything else
/// passes `random()`: 24 random bytes are so many that two are never the same by
/// chance.
pub( super ) fn seal(
	key: &Key ,
	nonce: [ u8; NONCE_SIZE ] ,
	label: &str ,
	fields: &[ u8 ] ,
	value: &[ u8 ] ,
) -> Vec<u8> {
	let sealed = encrypt( key , nonce , XCHACHA , label , fields , value );
	[ &[ XCHACHA ] , nonce.as_slice() , &sealed ].concat()
}

pub( super ) fn open(
	key: &Key ,
	label: &str ,
	fields: &[ u8 ] ,
	sealed: &[ u8 ] ,
) -> Result<Vec<u8> , CannotOpen> {
	let rest = match sealed {
		[ XCHACHA , rest @ .. ] if rest.len() >= NONCE_SIZE + TAG_SIZE => rest ,
		_ => return Err( CannotOpen ) ,
	};
	let ( nonce , sealed ) = rest.split_first_chunk::<NONCE_SIZE>().ok_or( CannotOpen )?;
	decrypt( key , *nonce , XCHACHA , label , fields , sealed )
}

pub( super ) fn encrypt(
	key: &Key ,
	nonce: [ u8; NONCE_SIZE ] ,
	algorithm: u8 ,
	label: &str ,
	fields: &[ u8 ] ,
	value: &[ u8 ] ,
) -> Vec<u8> {
	let cipher = XChaCha20Poly1305::new( &key.0.into() );
	let payload = Payload { msg: value , aad: &associated( label , algorithm , fields ) };
	cipher.encrypt( &XNonce::from( nonce ) , payload ).expect( "the value is under 256 GB" )
}

pub( super ) fn decrypt(
	key: &Key ,
	nonce: [ u8; NONCE_SIZE ] ,
	algorithm: u8 ,
	label: &str ,
	fields: &[ u8 ] ,
	sealed: &[ u8 ] ,
) -> Result<Vec<u8> , CannotOpen> {
	let cipher = XChaCha20Poly1305::new( &key.0.into() );
	let payload = Payload { msg: sealed , aad: &associated( label , algorithm , fields ) };
	cipher.decrypt( &XNonce::from( nonce ) , payload ).map_err( |_| CannotOpen )
}
