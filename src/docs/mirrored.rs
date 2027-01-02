//! What a mirror does with one doc: it reads how the doc is on a side, and writes there what both
//! sides have. What a mirror is, and when it does that, is in `src/carry/mirrors.rs`.

use std::collections::BTreeMap;
use std::sync::{ MutexGuard , PoisonError };

use anyhow::{ Context as _ , Result };
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use jiff::Timestamp;
use serde::{ Deserialize , Serialize };

use super::carrying::free_id;
use super::fields::What;
use super::holder::plain_keys;
use super::news::note_files;
use super::reader::data_for_host;
use super::write::{ Who , Writer };
use super::{ Docs , LONGEST_WAIT , Meta , doc_key , doc_place , id_place , read_data };
use crate::actions::{ How , Origin };
use crate::attached;
use crate::collections::{ Collection , Encryption };
use crate::encryption::{ DocKey , FileKey , FilesKey , Uuid , wrap_doc_key };
use crate::json::Object;
use crate::lists;
use crate::people::Instance;
use crate::room::Asker;
use crate::store::{ DOC_CHANGES , DOC_IDS , DOC_META , LIST_CHANGES , MIRROR_DOCS , Tx , WriteTx };
use crate::wire::Failure;

/// What an instance knows of a doc that is in a mirror. Its place starts with the doc, so one look
/// says which mirrors it is in.
///
/// The two sides take turns. The side with the original counts first and says what both have, and the
/// other one follows with the same number and says what it has. So nothing is ever put together twice,
/// also if the host stops in between, because each side saves this together with the doc.
#[ derive( Clone , Debug , PartialEq , Serialize , Deserialize ) ]
pub( crate ) struct Mirrored {
	pub collection: Uuid ,
	/// The doc on the other side.
	pub other: Uuid ,
	pub other_collection: Uuid ,
	/// The side that this one is on. Both can be in the same collection of one instance.
	pub side: usize ,
	/// Whether the mirror made this one. Such a doc is never passed on by another mirror.
	#[ serde( default , skip_serializing_if = "std::ops::Not::not" ) ]
	pub is_copy: bool ,
	/// Whether nobody can change it here, because it only follows the other one.
	#[ serde( default , skip_serializing_if = "std::ops::Not::not" ) ]
	pub is_locked: bool ,
	pub number: u64 ,
	/// Grows with each time that this side says something.
	pub stamp: u64 ,
	/// The revision that the doc had here then, and when it was last changed by a person.
	pub revision: u64 ,
	pub at: Timestamp ,
	/// What `attached::mark_of` said of its files then.
	#[ serde( default ) ]
	pub files: String ,
	/// Whether the mirror deleted it here, and not whoever has it.
	#[ serde( default , skip_serializing_if = "std::ops::Not::not" ) ]
	pub is_gone: bool ,
	/// Whether this side has exactly what the other one said last.
	#[ serde( default , skip_serializing_if = "std::ops::Not::not" ) ]
	pub is_same: bool ,
	/// What this side has, as it reads that itself: as text, or sealed by its device.
	pub own: String ,
	/// The same for the other side, if that one cannot read `own`.
	#[ serde( default , skip_serializing_if = "Option::is_none" ) ]
	pub sent: Option<Sealed> ,
	/// Who changed it last, and after how many triggers in a row.
	#[ serde( default ) ]
	pub by: String ,
	#[ serde( default ) ]
	pub depth: u32 ,
	#[ serde( default , skip_serializing_if = "Option::is_none" ) ]
	pub app: Option<Uuid> ,
}

/// Something for an account on the other side.
#[ derive( Clone , Debug , PartialEq , Serialize , Deserialize ) ]
pub( crate ) struct Sealed {
	pub text: String ,
	/// Whether it is sealed, and not for the host of a side that it can read.
	pub is_sealed: bool ,
	/// Who signed it. What the host has sealed itself is not signed.
	pub key_number: Option<u64> ,
	pub signature: Option<String> ,
}

/// A doc as it is on one side now.
#[ derive( Clone , Debug ) ]
pub( crate ) struct State {
	pub id: String ,
	pub owner: Uuid ,
	pub list: Option<Uuid> ,
	pub revision: u64 ,
	pub changed_at: Timestamp ,
	pub action: Uuid ,
	pub by: Uuid ,
	pub delete_at: Option<Timestamp> ,
	pub is_sealed: bool ,
	pub is_gone: bool ,
	/// Whether only the record that it was there is left.
	pub is_for_good: bool ,
	/// Whether a move brought it and it does not count yet.
	pub is_arriving: bool ,
	/// What `attached::mark_of` says of its files.
	pub files: String ,
}

/// A doc of a mirror: that one, the side that the doc is from, its collection and its UUID there.
pub( crate ) type Turned = ( Uuid , usize , Uuid , Uuid );

/// What a mirror writes into a doc.
pub( crate ) struct Write<'a> {
	pub collection: &'a Collection ,
	pub doc: Uuid ,
	/// Whose it is if it is new, and the ID that it has if that is free.
	pub account: Uuid ,
	pub id: &'a str ,
	pub list: Option<Uuid> ,
	/// The revision and the files that were seen. Nothing is written if it has others by now.
	pub revision: u64 ,
	pub files: String ,
	pub delete_at: Option<Timestamp> ,
	/// What is kept as an old copy first, because another value won.
	pub lost: Option<Object> ,
	/// Without any the doc goes to the trash.
	pub data: Option<Object> ,
	/// Whether it has that already.
	pub is_same: bool ,
	/// The files that come, whose bytes are there already, and those that go.
	pub brings: Vec<( Uuid , FileKey , attached::Brought )> ,
	pub drops: Vec<Uuid> ,
	pub origin: Origin ,
}

fn place( doc: Uuid , mirror: Uuid ) -> Vec<u8> {
	[ doc.as_bytes() , mirror.as_bytes() ].concat()
}

pub( crate ) fn find( tx: &Tx , doc: Uuid , mirror: Uuid ) -> Result<Option<Mirrored>> {
	tx.get( MIRROR_DOCS , &place( doc , mirror ) )
}

pub( crate ) fn save( tx: &WriteTx , doc: Uuid , mirror: Uuid , one: &Mirrored ) -> Result<()> {
	tx.replace( MIRROR_DOCS , &place( doc , mirror ) , one )
}

/// The mirrors that a doc is in.
pub( crate ) fn of_doc( tx: &Tx , doc: Uuid ) -> Result<Vec<( Uuid , Mirrored )>> {
	let found = tx.list::<Mirrored>( MIRROR_DOCS , doc.as_bytes() , None , usize::MAX )?.into_iter();
	found.map( |( place , one )| Ok( ( Uuid::from_slice( &place[ 16.. ] )? , one ) ) ).collect()
}

/// Whether a doc only follows another one.
pub( crate ) fn is_locked( tx: &Tx , doc: Uuid ) -> Result<bool> {
	Ok( of_doc( tx , doc )?.iter().any( |( _ , one )| one.is_locked ) )
}

/// Fails for such a doc.
pub( crate ) fn check_open( tx: &Tx , doc: Uuid ) -> Result<()> {
	if is_locked( tx , doc )? { Err( Failure::mirrored().into() ) } else { Ok( () ) }
}

/// The docs that an instance has in a mirror.
pub( crate ) fn docs_in( tx: &Tx , mirror: Uuid ) -> Result<Vec<( Uuid , Mirrored )>> {
	let mut found = Vec::new();
	for ( place , one ) in tx.all::<Mirrored>( MIRROR_DOCS )? {
		if place[ 16.. ] == *mirror.as_bytes() {
			found.push( ( Uuid::from_slice( &place[ ..16 ] )? , one ) );
		}
	}
	Ok( found )
}

/// Leaves nothing of the mirrors that are not in `known`. So their docs are like any others.
pub( crate ) fn forget_others( tx: &WriteTx , known: impl Fn( Uuid ) -> bool ) -> Result<()> {
	for place in tx.places( MIRROR_DOCS , &[] , None , usize::MAX )? {
		if !known( Uuid::from_slice( &place[ 16.. ] )? ) {
			tx.delete( MIRROR_DOCS , &place )?;
		}
	}
	Ok( () )
}

/// The docs of a collection that changed after a number: those that are nobody else's, and those under
/// a list that an account is on.
pub( crate ) fn changed_since(
	tx: &Tx ,
	account: Uuid ,
	collection: Uuid ,
	after: u64 ,
) -> Result<Vec<Uuid>> {
	let mut feeds = vec![ ( DOC_CHANGES , collection.as_bytes().to_vec() ) ];
	for ( _ , list ) in lists::of_account( tx , account )? {
		feeds.push( ( LIST_CHANGES , [ list.as_bytes() , collection.as_bytes() ].concat() ) );
	}
	let mut found = BTreeMap::new();
	for ( bucket , prefix ) in feeds {
		let start = [ &prefix[ .. ] , &after.to_be_bytes() ].concat();
		for ( place , doc ) in tx.list::<Uuid>( bucket , &prefix , Some( &start ) , usize::MAX )? {
			found.insert( u64::from_be_bytes( place[ prefix.len().. ].try_into()? ) , doc );
		}
	}
	Ok( found.into_values().collect() )
}

/// Reads how a doc is now.
pub( crate ) fn read( tx: &Tx , collection: Uuid , doc: Uuid ) -> Result<Option<State>> {
	let found: Option<Meta> = tx.get( DOC_META , &doc_place( collection , doc ) )?;
	let files = attached::mark_of( tx , ( collection , doc ) )?;
	Ok( found.map( |meta| State {
		files ,
		owner: meta.owner ,
		list: meta.list.map( |under| under.list ) ,
		revision: meta.revision ,
		changed_at: meta.changed_at ,
		action: meta.action ,
		by: meta.by ,
		delete_at: meta.delete_at ,
		is_sealed: meta.sealed.is_some() ,
		is_gone: meta.gone.is_some() ,
		is_for_good: meta.is_gone_for_good() ,
		is_arriving: meta.arriving.is_some() ,
		id: meta.id ,
	}))
}

/// What is in a doc that the host can open, and its files. There is none of it if it is deleted.
pub( crate ) fn contents(
	tx: &Tx ,
	instance: &Instance ,
	collection: Uuid ,
	doc: Uuid ,
) -> Result<Option<( Object , Vec<attached::Shown> )>> {
	let Some( meta ) = tx.get::<Meta>( DOC_META , &doc_place( collection , doc ) )? else {
		return Ok( None );
	};
	if meta.gone.is_some() || meta.sealed.is_some() {
		return Ok( None );
	}
	let data = data_for_host( tx , instance , collection , ( doc , &meta ) )?;
	let keys = plain_keys( instance , doc , &meta )?.context( "a doc has no keys for files" )?;
	let files = attached::shown_to_mirror( tx , ( collection , doc ) , &keys )?;
	Ok( data.map( |data| ( data , files ) ) )
}

impl Docs {
	/// Waits until nobody else takes a turn of a mirror.
	pub( crate ) fn mirroring( &self ) -> MutexGuard<'_ , ()> {
		self.mirroring.lock().unwrap_or_else( PoisonError::into_inner )
	}

	/// Notes that a device took a turn, and gives all such notes since the last time.
	pub( crate ) fn note_turn( &self , one: Turned ) {
		self.turned.lock().unwrap_or_else( PoisonError::into_inner ).push( one );
	}

	pub( crate ) fn turned( &self ) -> Vec<Turned> {
		std::mem::take( &mut self.turned.lock().unwrap_or_else( PoisonError::into_inner ) )
	}

	/// Writes what a mirror brings, together with what `note` saves about it, which gets the revision
	/// and the mark of the files that the doc has then. It says no if the doc changed since it was read.
	pub( crate ) fn write_mirrored(
		&self ,
		instance: &Instance ,
		write: Write<'_> ,
		note: impl FnOnce( &WriteTx , u64 , String ) -> Result<()> ,
	) -> Result<bool> {
		let _turn =
			instance.database.turn( Asker::HOST , LONGEST_WAIT ).ok_or_else( Failure::no_room )?;
		let who = Who {
			account: write.account ,
			action: write.origin.group ,
			keyed: None ,
			opens: None ,
			now: None ,
			origin: Some( write.origin.clone() ) ,
		};
		self.commit( instance , who , |writer| {
			let place = doc_place( write.collection.id , write.doc );
			let found: Option<Meta> = writer.tx.get( DOC_META , &place )?;
			let files = attached::mark_of( writer.tx , ( write.collection.id , write.doc ) )?;
			if found.as_ref().map_or( 0 , |old| old.revision ) != write.revision
				|| files != write.files
			{
				return Ok( false );
			}
			// The doc can have been closed to the host since.
			if found.as_ref().is_some_and( |old| old.sealed.is_some() || old.is_gone_for_good() ) {
				return Ok( false );
			}
			let of = ( write.collection.id , write.doc );
			let revision = if write.is_same && write.brings.is_empty() && write.drops.is_empty()
			{
				write.revision
			} else {
				writer.write_mirrored( write , found )?
			};
			note( writer.tx , revision , attached::mark_of( writer.tx , of )? )?;
			Ok( true )
		})
	}
}

impl Writer<'_> {
	fn write_mirrored( &mut self , write: Write<'_> , found: Option<Meta> ) -> Result<u64> {
		let Write { collection , doc , delete_at , .. } = write;
		let ( instance , place ) = ( self.instance , doc_place( collection.id , doc ) );
		// Of two values that met in one field, the history has both.
		( self.keeps_all , self.is_mirror ) = ( write.lost.is_some() , true );
		if found.is_none() {
			// Changes of what is there always arrive, but what is new needs a place.
			self.check_storage()?;
			let Some( data ) = &write.data else { return Ok( 0 ) };
			let ( data , _ ) = self.body( What::Replace( data.clone() ) , Object::new() )?;
			let key = DocKey::random();
			let id = free_id( self.tx , instance , ( collection.id , doc ) , write.id )?;
			let mut meta = self.new_meta( id , Encryption::HostReadable );
			meta.key = URL_SAFE_NO_PAD.encode( wrap_doc_key( &instance.keys.doc_keys , doc , &key ) );
			meta.delete_at = delete_at;
			meta.list = write.list.map( |list| self.newest_of( list ) ).transpose()?;
			self.tx.replace( DOC_IDS , &id_place( instance , collection.id , &meta.id ) , &doc )?;
			let noted = self.noted( collection , How::Made , &Object::new() , &data );
			self.put( collection , ( doc , &key ) , None , meta , &data , noted )?;
		} else if !write.is_same {
			let states = write.lost.map( Some ).into_iter().chain( [ write.data ] );
			for data in states {
				let old: Meta = self.tx.get( DOC_META , &place )?.context( "a doc is gone" )?;
				let key = doc_key( instance , doc , &old )?;
				let was_gone = old.gone.is_some();
				let before = if was_gone {
					Object::new()
				} else {
					read_data( self.tx , instance , collection.id , doc , &old )?.0
				};
				let how = match &data {
					None if was_gone => continue ,
					None => How::Deleted ,
					Some( _ ) if was_gone => How::Restored ,
					Some( _ ) => How::Whole ,
				};
				let mut meta = self.next_meta( collection , &old , data.is_none() );
				if data.is_some() {
					meta.delete_at = delete_at;
				}
				// Deleting always works, also when the disk is full.
				let after = match data {
					None => Object::new() ,
					Some( data ) => self.body( What::Replace( data ) , Object::new() )?.0 ,
				};
				let noted = self.noted( collection , how , &before , &after );
				self.put( collection , ( doc , &key ) , Some( &old ) , meta , &after , noted )?;
			}
		}
		let meta: Meta = self.tx.get( DOC_META , &place )?.context( "a doc was just saved" )?;
		if !write.brings.is_empty() || !write.drops.is_empty() {
			let keys = FilesKey::of( &doc_key( instance , doc , &meta )? );
			let older = meta.older_files_keys()?;
			for ( id , key , brought ) in write.brings {
				let under = ( collection.id , doc , self.account );
				attached::add_mirrored( self.tx , ( id , &key ) , brought , under , ( &keys , older ) )?;
			}
			for id in write.drops {
				attached::drop_mirrored( self.tx , id , self.account , self.now )?;
			}
			note_files( self.tx , collection.id , doc , self.action )?;
		}
		Ok( meta.revision )
	}

	/// Fails if the account has stored as much as it can.
	fn check_storage( &self ) -> Result<()> {
		let left = self.docs.people.storage_left( self.tx , self.account , 0 )?;
		if left == Some( 0 ) { Err( Failure::out_of_space().into() ) } else { Ok( () ) }
	}
}
