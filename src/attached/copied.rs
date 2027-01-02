//! The files of a doc that is in a mirror. The copy of a file has a key that follows from that of the
//! original, and so the same one each time. Its bytes are sealed anew, because their place is a part
//! of the seal.

use std::collections::BTreeSet;
use std::fs;
use std::os::unix::fs::FileExt as _;
use std::path::Path;

use anyhow::{ Context as _ , Result };
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use jiff::Timestamp;

use super::info::Info;
use super::record::{ Gone , Record , add , find , folder_of , mark , of_doc };
use super::stream::read_sealed;
use super::{ key_of , open_info };
use crate::backup::early;
use crate::docs::FilesKeys;
use crate::encryption::{
	FileKey , FilesKey , Uuid , hash_text , open_piece , seal_file_info , seal_piece , wrap_file_key ,
};
use crate::store::{ Tx , WriteTx , private_folder };
use crate::wire::Failure;

/// A file of a doc that the host can open.
pub( crate ) struct Shown {
	pub id: Uuid ,
	pub key: FileKey ,
	/// What is known of it, as text.
	pub info: String ,
	pub size: u64 ,
	pub piece: u64 ,
}

/// What is known of a file whose bytes are in the folder of their new instance.
#[ derive( Clone , Debug ) ]
pub( crate ) struct Brought {
	pub info: String ,
	pub size: u64 ,
	pub piece: u64 ,
}

/// Whether two texts say the same of a file.
pub( crate ) fn is_same_info( one: &str , other: &str ) -> bool {
	let read = |text: &str| Info::read( text.as_bytes() ).map( |info| info.write() ).ok();
	one == other || read( one ).is_some_and( |one| Some( one ) == read( other ) )
}

/// The finished files of a doc. A browser makes small copies again where it needs them.
pub( crate ) fn shown_to_mirror( tx: &Tx , doc: ( Uuid , Uuid ) , keys: &FilesKeys ) -> Result<Vec<Shown>> {
	let mut shown = Vec::new();
	for id in of_doc( tx , doc , None , usize::MAX )? {
		let is_one = |one: &Record| one.is_done && one.gone.is_none() && one.copy_of.is_none();
		let Some( record ) = find( tx , id )?.filter( is_one ) else { continue };
		let key = key_of( keys , id , &record )?;
		let info = open_info( &key , id , &record )?.write();
		shown.push( Shown { id , key , info , size: record.size , piece: record.piece } );
	}
	Ok( shown )
}

/// A short text that is another one as soon as a doc has other files. It needs no key.
pub( crate ) fn mark_of( tx: &Tx , doc: ( Uuid , Uuid ) ) -> Result<String> {
	let mut all = Vec::new();
	for id in of_doc( tx , doc , None , usize::MAX )? {
		let is_one = |one: &Record| one.is_done && one.gone.is_none() && one.copy_of.is_none();
		if let Some( record ) = find( tx , id )?.filter( is_one ) {
			all.push( format!( "{id} {}" , record.info ) );
		}
	}
	all.sort();
	let none = all.is_empty();
	Ok( if none { String::new() } else { URL_SAFE_NO_PAD.encode( hash_text( &all.join( "\n" ) ) ) } )
}

/// Seals the bytes of a file for its copy and writes them into the folder of another instance. It can
/// end at any time and be done again.
pub( crate ) fn bring_bytes(
	data_dir: &Path ,
	( from , source , key ): ( Uuid , ( Uuid , &Record ) , &FileKey ) ,
	( to , copy ): ( Uuid , &FileKey ) ,
) -> Result<()> {
	let ( old , record ) = source;
	let file = fs::File::open( folder_of( data_dir , from ).join( old.to_string() ) )?;
	let folder = folder_of( data_dir , to );
	private_folder( &folder )?;
	let id = copy.id();
	let out = fs::File::create( folder.join( id.to_string() ) )?;
	for number in 0..record.pieces() {
		let piece = open_piece( key , old , number , &read_sealed( &file , record , number )? );
		let piece = piece.context( "a piece of a file" )?;
		out.write_all_at( &seal_piece( copy , id , number , &piece ) , record.start_of( number ) )?;
	}
	out.sync_all()?;
	Ok( () )
}

/// Adds a file whose bytes are there, or takes it out of the trash.
pub( crate ) fn add_mirrored(
	tx: &WriteTx ,
	( id , key ): ( Uuid , &FileKey ) ,
	brought: Brought ,
	( collection , doc , account ): ( Uuid , Uuid , Uuid ) ,
	( files , older_keys ): ( &FilesKey , u64 ) ,
) -> Result<()> {
	let info = URL_SAFE_NO_PAD.encode( seal_file_info( key , id , brought.info.as_bytes() ) );
	if let Some( there ) = find( tx , id )? {
		if ( there.collection , there.doc ) != ( collection , doc ) {
			return Err( Failure::id_taken().into() );
		}
		if there.gone.is_some() {
			mark( tx , id , &there , None )?;
		}
		let there = find( tx , id )?.context( "a file is gone" )?;
		return super::record::save( tx , id , &Record { info , ..there } );
	}
	let now = Timestamp::now();
	let record = Record {
		collection ,
		doc ,
		account ,
		key: URL_SAFE_NO_PAD.encode( wrap_file_key( files , doc , id , key ) ) ,
		older_keys ,
		info ,
		size: brought.size ,
		piece: brought.piece ,
		arrived: BTreeSet::new() ,
		is_done: true ,
		is_from_lambda: false ,
		by: None ,
		created_at: now ,
		touched_at: now ,
		copy_of: None ,
		copies: std::collections::BTreeMap::new() ,
		gone: None ,
	};
	add( tx , id , &record )?;
	early::come_back( tx , collection , id )
}

/// Puts a file into the trash, because it is gone on the other side.
pub( crate ) fn drop_mirrored( tx: &WriteTx , id: Uuid , by: Uuid , at: Timestamp ) -> Result<()> {
	match find( tx , id )?.filter( |one| one.gone.is_none() ) {
		Some( record ) => mark( tx , id , &record , Some( Gone { at , by } ) ) ,
		None => Ok( () ) ,
	}
}
