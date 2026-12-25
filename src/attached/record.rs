//! What the host saves of each file, and where its bytes are.

use std::collections::btree_map::Entry;
use std::collections::{ BTreeMap , BTreeSet };
use std::path::{ Path , PathBuf };
use std::{ fs , io };

use anyhow::Result;
use jiff::Timestamp;
use serde::{ Deserialize , Serialize };

use crate::actions;
use crate::docs::Due;
use crate::encryption::{ BODY_GROWS , Uuid };
use crate::log;
use crate::store::{ FILES , FILES_OF_DOC , TO_DELETE , Tx , WriteTx , instance_dir };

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
	/// Whether it is in the trash. Its small copies are there with it.
	pub gone: Option<Gone> ,
}

/// That a file is in the trash.
#[ derive( Clone , Copy , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
pub struct Gone {
	pub at: Timestamp ,
	/// The account that deleted it.
	pub by: Uuid ,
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

/// A file with its small copies, also those that are not finished. These are not in the list of
/// the original yet.
fn with_copies( tx: &Tx , id: Uuid , record: &Record ) -> Result<Vec<( Uuid , Record )>> {
	let mut all = vec![ ( id , record.clone() ) ];
	for other in of_doc( tx , ( record.collection , record.doc ) , None , usize::MAX )? {
		if let Some( found ) = find( tx , other )?
			&& found.copy_of.as_ref().is_some_and( |( original , _ )| *original == id )
		{
			all.push( ( other , found ) );
		}
	}
	Ok( all )
}

/// Puts a file into the trash with its small copies, or takes it out again if `gone` is nothing.
pub fn mark( tx: &WriteTx , id: Uuid , record: &Record , gone: Option<Gone> ) -> Result<()> {
	for ( own , mut one ) in with_copies( tx , id , record )? {
		one.gone = gone;
		save( tx , own , &one )?;
	}
	leave_trash( tx , id , record )?;
	if let Some( gone ) = gone {
		tx.put( TO_DELETE , &Due::File.place( record.collection , gone.at , id ) , &() )?;
	}
	Ok( () )
}

fn leave_trash( tx: &WriteTx , id: Uuid , record: &Record ) -> Result<()> {
	match record.gone {
		Some( gone ) => tx.delete( TO_DELETE , &Due::File.place( record.collection , gone.at , id ) ) ,
		None => Ok( () ) ,
	}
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
	leave_trash( tx , id , record )?;
	let gone: Vec<_> = with_copies( tx , id , record )?.into_iter().map( |( id , _ )| id ).collect();
	for id in &gone {
		actions::forget( tx , record.collection , Some( *id ) )?;
		tx.delete( FILES , id.as_bytes() )?;
		tx.delete( FILES_OF_DOC , &doc_place( record , *id ) )?;
	}
	Ok( gone )
}

/// The same for all files of a doc.
pub fn remove_of_doc( tx: &WriteTx , collection: Uuid , doc: Uuid ) -> Result<Vec<Uuid>> {
	let gone = of_doc( tx , ( collection , doc ) , None , usize::MAX )?;
	for id in &gone {
		if let Some( record ) = find( tx , *id )? {
			leave_trash( tx , *id , &record )?;
		}
		actions::forget( tx , collection , Some( *id ) )?;
		tx.delete( FILES , id.as_bytes() )?;
		tx.delete( FILES_OF_DOC , &[ &doc_prefix( collection , doc ) , id.as_bytes() ].concat() )?;
	}
	Ok( gone )
}

/// The files of one collection, small copies too.
#[ derive( Clone , Copy , Debug , Default ) ]
pub struct Sizes {
	pub count: u64 ,
	pub bytes: u64 ,
	/// What those in the trash take, and those of deleted docs. The others are in `bytes`.
	pub trash: u64 ,
}

/// How many files each collection has, and what they take in bytes.
pub fn sizes( tx: &Tx ) -> Result<BTreeMap<Uuid , Sizes>> {
	let ( mut sizes , mut deleted ) = ( BTreeMap::<_ , Sizes>::new() , BTreeMap::new() );
	for ( _ , record ) in tx.all::<Record>( FILES )? {
		let own = sizes.entry( record.collection ).or_default();
		if let Entry::Vacant( entry ) = deleted.entry( record.collection ) {
			let docs = Due::Trash.until( tx , record.collection , Timestamp::MAX , usize::MAX )?;
			entry.insert( docs.into_iter().collect::<BTreeSet<_>>() );
		}
		if record.gone.is_some() || deleted[ &record.collection ].contains( &record.doc ) {
			own.trash += record.size;
		} else {
			own.count += 1;
			own.bytes += record.size;
		}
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

/// Every file by its UUID, with its collection, and whether all of it is there.
pub fn all_of( tx: &Tx ) -> Result<Vec<( Uuid , Uuid , bool )>> {
	let all = tx.all::<Record>( FILES )?.into_iter();
	all.map( |( place , record )| Ok( ( Uuid::from_slice( &place )? , record.collection , record.is_done ) ) )
		.collect()
}
