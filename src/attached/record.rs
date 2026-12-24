//! What the host saves of each file, and where its bytes are.

use std::collections::{ BTreeMap , BTreeSet };
use std::path::{ Path , PathBuf };
use std::{ fs , io };

use anyhow::Result;
use jiff::Timestamp;
use serde::{ Deserialize , Serialize };

use crate::encryption::{ BODY_GROWS , Uuid };
use crate::log;
use crate::store::{ FILES , FILES_OF_DOC , Tx , WriteTx , instance_dir };

#[ derive( Clone , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
pub struct Record {
	pub collection: Uuid ,
	pub doc: Uuid ,
	/// The account whose storage it takes.
	pub account: Uuid ,
	/// The file's own key, wrapped with the one that new files of the doc had, in Base64url.
	pub key: String ,
	/// How many keys for files the doc had before that one.
	pub older_keys: u64 ,
	/// What only those can read who can open the file, in Base64url.
	pub info: String ,
	/// Of the contents, in bytes. For what a lambda sends it is not known before the end.
	pub size: u64 ,
	/// How much of it is in each piece but the last.
	pub piece: u64 ,
	/// The numbers of the pieces that are on the disk, until all are.
	pub arrived: BTreeSet<u64> ,
	pub is_done: bool ,
	/// Whether a lambda sends it. Then only the end of that says that all of it is there.
	pub is_from_lambda: bool ,
	pub created_at: Timestamp ,
	/// When the last piece came.
	pub touched_at: Timestamp ,
	/// The file that this is a small copy of, and which one.
	pub copy_of: Option<( Uuid , String )> ,
	/// Its own small copies.
	pub copies: BTreeMap<String , Uuid> ,
}

impl Record {
	pub fn pieces( &self ) -> u64 {
		self.size.div_ceil( self.piece )
	}

	/// How long a piece is before it is sealed.
	pub fn length_of( &self , number: u64 ) -> u64 {
		self.piece.min( self.size.saturating_sub( number * self.piece ) )
	}

	/// Where a piece starts on the disk. Each has a fixed place, so they can come in any order.
	pub fn start_of( &self , number: u64 ) -> u64 {
		number * ( self.piece + BODY_GROWS as u64 )
	}
}

fn doc_prefix( collection: Uuid , doc: Uuid ) -> Vec<u8> {
	[ collection.as_bytes() , doc.as_bytes() ].concat()
}

fn doc_place( record: &Record , id: Uuid ) -> Vec<u8> {
	[ doc_prefix( record.collection , record.doc ).as_slice() , id.as_bytes() ].concat()
}

pub fn find( tx: &Tx , id: Uuid ) -> Result<Option<Record>> {
	tx.get( FILES , id.as_bytes() )
}

pub fn save( tx: &WriteTx , id: Uuid , record: &Record ) -> Result<()> {
	tx.put( FILES , id.as_bytes() , record )
}

pub fn add( tx: &WriteTx , id: Uuid , record: &Record ) -> Result<()> {
	tx.put( FILES_OF_DOC , &doc_place( record , id ) , &() )?;
	save( tx , id , record )
}

/// The files of a doc whose UUIDs come after `after`, in the order of these.
pub fn of_doc(
	tx: &Tx ,
	( collection , doc ): ( Uuid , Uuid ) ,
	after: Option<Uuid> ,
	most: usize ,
) -> Result<Vec<Uuid>> {
	let prefix = doc_prefix( collection , doc );
	let after = after.map( |id| [ prefix.as_slice() , id.as_bytes() ].concat() );
	let found = tx.list::<()>( FILES_OF_DOC , &prefix , after.as_deref() , most )?;
	found.into_iter().map( |( place , () )| Ok( Uuid::from_slice( &place[ prefix.len().. ] )? ) ).collect()
}

/// Removes a file with its small copies. It gives those whose bytes have to go once that is
/// saved.
pub fn remove( tx: &WriteTx , id: Uuid , record: &Record ) -> Result<Vec<Uuid>> {
	if let Some( ( original , name ) ) = &record.copy_of
		&& let Some( mut original_record ) = find( tx , *original )?
		&& original_record.copies.get( name ) == Some( &id )
	{
		original_record.copies.remove( name );
		save( tx , *original , &original_record )?;
	}
	let mut gone = vec![ id ];
	// An unfinished copy is not in the list of the original yet.
	for other in of_doc( tx , ( record.collection , record.doc ) , None , usize::MAX )? {
		let found = find( tx , other )?;
		if found.is_some_and( |found| found.copy_of.is_some_and( |( original , _ )| original == id ) ) {
			gone.push( other );
		}
	}
	for id in &gone {
		tx.delete( FILES , id.as_bytes() )?;
		tx.delete( FILES_OF_DOC , &doc_place( record , *id ) )?;
	}
	Ok( gone )
}

/// The same for all files of a doc.
pub fn remove_of_doc( tx: &WriteTx , collection: Uuid , doc: Uuid ) -> Result<Vec<Uuid>> {
	let gone = of_doc( tx , ( collection , doc ) , None , usize::MAX )?;
	for id in &gone {
		tx.delete( FILES , id.as_bytes() )?;
		tx.delete( FILES_OF_DOC , &[ &doc_prefix( collection , doc ) , id.as_bytes() ].concat() )?;
	}
	Ok( gone )
}

/// How many files each collection has, small copies too, and what they take in bytes.
pub fn sizes( tx: &Tx ) -> Result<BTreeMap<Uuid , ( u64 , u64 )>> {
	let mut sizes = BTreeMap::new();
	for ( _ , record ) in tx.all::<Record>( FILES )? {
		let ( count , bytes ) = sizes.entry( record.collection ).or_default();
		*count += 1;
		*bytes += record.size;
	}
	Ok( sizes )
}

/// The same for all files of a collection.
pub fn remove_of_collection( tx: &WriteTx , collection: Uuid ) -> Result<Vec<Uuid>> {
	let mut gone = Vec::new();
	for ( place , () ) in tx.list::<()>( FILES_OF_DOC , collection.as_bytes() , None , usize::MAX )? {
		let id = Uuid::from_slice( &place[ 32.. ] )?;
		tx.delete( FILES , id.as_bytes() )?;
		gone.push( id );
	}
	tx.delete_all( FILES_OF_DOC , collection.as_bytes() )?;
	Ok( gone )
}

pub fn folder_of( data_dir: &Path , instance: Uuid ) -> PathBuf {
	instance_dir( data_dir , instance ).join( "files" )
}

/// Deletes the bytes of files that no record names any more. What is left after an error goes
/// with the next sweep.
pub fn unlink( data_dir: &Path , instance: Uuid , gone: &[ Uuid ] ) {
	let folder = folder_of( data_dir , instance );
	for id in gone {
		if let Err( error ) = fs::remove_file( folder.join( id.to_string() ) )
			&& error.kind() != io::ErrorKind::NotFound
		{
			log!( "[error] the bytes of a file could not be deleted: {error}" );
		}
	}
}
