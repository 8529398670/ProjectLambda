use std::fmt;

use chacha20poly1305::aead::{ Aead , Payload };
use chacha20poly1305::{ KeyInit , XChaCha20Poly1305 , XNonce };

use super::subkeys::{ DocKey , Key , RecordKey , WrapKey };
use super::{ KEY_SIZE , Uuid , random };

// Every sealed value starts with one byte that names its algorithm. This list is
// the only one, and a number is never used again for something else. 0x00 is
// never used, so an empty or zeroed value cannot open. 0x02 is reserved for the
// hybrid sealed box.
const XCHACHA: u8 = 0x01;

const NONCE_SIZE: usize = 24;
const TAG_SIZE: usize = 16;

// Labels say what kind of thing is sealed, so one kind never opens as another.
pub( super ) const LABEL_RECORD: &str = "record";
pub( super ) const LABEL_DOC_BODY: &str = "doc.body";
pub( super ) const LABEL_DOC_KEY: &str = "doc.key";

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

/// Seals a doc's key, so that the host can open that doc.
#[ must_use ]
pub fn wrap_doc_key( key: &WrapKey , doc: Uuid , doc_key: &DocKey ) -> Vec<u8> {
     seal( &key.0 , random() , LABEL_DOC_KEY , doc.as_bytes() , &doc_key.0.0 )
}

/// # Errors
///
/// If it was not wrapped with this key for this doc.
pub fn unwrap_doc_key( key: &WrapKey , doc: Uuid , wrapped: &[ u8 ] ) -> Result<DocKey , CannotOpen> {
     let raw = zeroize::Zeroizing::new( open( &key.0 , LABEL_DOC_KEY , doc.as_bytes() , wrapped )? );
     let bytes = <[ u8; KEY_SIZE ]>::try_from( raw.as_slice() ).map_err( |_| CannotOpen )?;
     Ok( DocKey( Key( bytes ) ) )
}

fn record_fields( bucket: &str , place: &[ u8 ] ) -> Vec<u8> {
     [ bucket.as_bytes() , &[ 0 ] , place ].concat()
}

pub( super ) fn body_fields( doc: Uuid , revision: u64 ) -> Vec<u8> {
     [ doc.as_bytes() , &revision.to_be_bytes() ].concat()
}

/// What a sealed value is tied to: label, 0x00, algorithm ID and the fields.
fn associated( label: &str , fields: &[ u8 ] ) -> Vec<u8> {
     [ label.as_bytes() , &[ 0 , XCHACHA ] , fields ].concat()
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
     let cipher = XChaCha20Poly1305::new( &key.0.into() );
     let payload = Payload { msg: value , aad: &associated( label , fields ) };
     let sealed = cipher.encrypt( &XNonce::from( nonce ) , payload ).expect( "the value is under 256 GB" );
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
     let cipher = XChaCha20Poly1305::new( &key.0.into() );
     let payload = Payload { msg: sealed , aad: &associated( label , fields ) };
     cipher.decrypt( &XNonce::from( *nonce ) , payload ).map_err( |_| CannotOpen )
}
