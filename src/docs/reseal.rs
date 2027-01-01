//! Writes the docs of an instance into another database, for other keys of the host: all of them for
//! a new `secret.key`, or some for an export.

use std::collections::{ BTreeMap , BTreeSet };

use anyhow::{ Context as _ , Result };
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

use super::copies::Kept;
use super::escrow;
use super::sealed::feed_place;
use super::trash::list_due;
use super::{ Meta , each , permits , rights };
use crate::actions;
use crate::attached;
use crate::encryption::{ InstanceKeys , Uuid , hash_doc_id , unwrap_doc_key , wrap_doc_key };
use crate::links;
use crate::lists;
use crate::store::{
	Bucket , COLLECTIONS , COPIES , COPY_BODY , DOC_BODY , DOC_IDS , DOC_INDEX , DOC_META , Database ,
	ESCROW , PERMITS , RETRY_KEYS , RETRY_TIMES , Tx , WriteTx ,
};

/// The keys of the two databases.
pub( super ) struct Keys<'a> {
	pub old: &'a InstanceKeys ,
	pub new: &'a InstanceKeys ,
}

impl Keys<'_> {
	/// The keys of docs that the host reads are wrapped anew.
	pub fn rewrap( &self , doc: Uuid , meta: &mut Meta ) -> Result<()> {
		if meta.sealed.is_none() && !meta.key.is_empty() {
			let wrapped = URL_SAFE_NO_PAD.decode( &meta.key )?;
			let key = unwrap_doc_key( &self.old.doc_keys , doc , &wrapped )
				.context( "the key of a doc" )?;
			meta.key = URL_SAFE_NO_PAD.encode( wrap_doc_key( &self.new.doc_keys , doc , &key ) );
		}
		Ok( () )
	}

	/// The hidden ID follows from the key too.
	fn copy_id( &self , from: &Tx , out: &WriteTx , place: &[ u8 ] , doc: Uuid , id: &str ) -> Result<()> {
		let hidden =
			|keys: &InstanceKeys| [ &place[ ..16 ] , &hash_doc_id( &keys.doc_ids , id )[ .. ] ].concat();
		// Another doc can have the ID by now.
		if from.get::<Uuid>( DOC_IDS , &hidden( self.old ) )? == Some( doc ) {
			out.put( DOC_IDS , &hidden( self.new ) , &doc )?;
		}
		Ok( () )
	}
}

/// The collection and the doc of a place that starts with them.
fn read_place( place: &[ u8 ] ) -> Result<( Uuid , Uuid )> {
	let parts = ( place.get( ..16 ) , place.get( 16..32 ) );
	let ( Some( collection ) , Some( doc ) ) = parts else { anyhow::bail!( "the place of a doc" ) };
	Ok( ( Uuid::from_slice( collection )? , Uuid::from_slice( doc )? ) )
}

/// Writes everything.
pub( crate ) fn reseal(
	from: &Tx ,
	to: &Database ,
	instance: Uuid ,
	old: &InstanceKeys ,
	new: &InstanceKeys ,
) -> Result<()> {
	let keys = Keys { old , new };
	// Requests are known by a hash with the old key.
	let without = [ DOC_META , COPIES , DOC_IDS , RETRY_KEYS , RETRY_TIMES , ESCROW ];
	from.write_anew(
		to ,
		|bucket , _| !without.contains( &bucket ) ,
		|out| {
			each::<Meta>( from , DOC_META , |place , mut meta| {
				let ( _ , doc ) = read_place( place )?;
				keys.copy_id( from , out , place , doc , &meta.id )?;
				keys.rewrap( doc , &mut meta )?;
				out.put( DOC_META , place , &meta )
			})?;
			each::<Kept>( from , COPIES , |place , mut kept| {
				keys.rewrap( read_place( place )?.1 , &mut kept.meta )?;
				out.put( COPIES , place , &kept )
			})?;
			escrow::reseal( from , out , instance , old , new )
		} ,
	)
}

/// What of an instance goes into an export.
#[ derive( Debug , Default ) ]
pub( crate ) struct Chosen {
	/// By the collection, and only these docs if it says so.
	pub docs: BTreeMap<Uuid , Option<BTreeSet<Uuid>>> ,
	/// The app whose actions come along, so that they can still be undone.
	pub app: Option<Uuid> ,
}

impl Chosen {
	fn has( &self , collection: Uuid , doc: Uuid ) -> bool {
		let docs = self.docs.get( &collection );
		docs.is_some_and( |docs| docs.as_ref().is_none_or( |docs| docs.contains( &doc ) ) )
	}

	/// Whether a record goes along as it is. What hangs on several docs is made anew.
	fn takes( &self , bucket: Bucket , place: &[ u8 ] ) -> bool {
		match bucket {
			COLLECTIONS => Uuid::from_slice( place ).is_ok_and( |id| self.docs.contains_key( &id ) ) ,
			DOC_BODY | DOC_INDEX | COPY_BODY => {
				read_place( place ).is_ok_and( |( collection , doc )| self.has( collection , doc ) )
			}
			PERMITS => true ,
			_ => self.app.is_some() && actions::BUCKETS.contains( &bucket ) ,
		}
	}
}

/// Writes some docs, with their earlier states and what is known of their files. It gives these
/// files, each with how large it is on the disk.
pub( crate ) fn copy_some(
	from: &Tx ,
	to: &Database ,
	old: &InstanceKeys ,
	new: &InstanceKeys ,
	chosen: &Chosen ,
) -> Result<Vec<( Uuid , u64 )>> {
	let ( keys , mut files , mut lists ) = ( Keys { old , new } , Vec::new() , BTreeSet::new() );
	from.write_anew(
		to ,
		|bucket , place| chosen.takes( bucket , place ) ,
		|out| {
			each::<Meta>( from , DOC_META , |place , mut meta| {
				let ( collection , doc ) = read_place( place )?;
				if !chosen.has( collection , doc ) {
					return Ok( () );
				}
				keys.copy_id( from , out , place , doc , &meta.id )?;
				keys.rewrap( doc , &mut meta )?;
				// Where it goes, no move brings it.
				meta.arriving = None;
				rights::take( from , out , &meta , None )?;
				lists.extend( meta.list.map( |under| under.list ) );
				let ( bucket , change ) = feed_place( collection , &meta );
				out.put( bucket , &change , &doc )?;
				list_due( out , collection , doc , None , Some( &meta ) )?;
				out.put( DOC_META , place , &meta )
			})?;
			each::<Kept>( from , COPIES , |place , mut kept| {
				let ( collection , doc ) = read_place( place )?;
				if !chosen.has( collection , doc ) {
					return Ok( () );
				}
				lists.extend( kept.meta.list.map( |under| under.list ) );
				keys.rewrap( doc , &mut kept.meta )?;
				rights::take( from , out , &kept.meta , None )?;
				out.put( COPIES , place , &kept )
			})?;
			lists::copy_some( from , out , &lists )?;
			files =
				attached::copy_some( from , out , |collection , doc| chosen.has( collection , doc ) )?;
			links::copy_some( from , out , |collection , doc| chosen.has( collection , doc ) )?;
			if let Some( app ) = chosen.app {
				actions::keep_only( out , app , |collection| {
					chosen.docs.contains_key( &collection )
				})?;
			}
			for key in actions::keys_in( out )? {
				rights::take_key( from , out , key , None )?;
			}
			permits::recount( out )
		} ,
	)?;
	Ok( files )
}

/// The docs of a collection that are an account's own, also those in the trash and those of accounts
/// that were merged into it.
pub( crate ) fn owned_in( tx: &Tx , collection: Uuid , account: Uuid ) -> Result<BTreeSet<Uuid>> {
	let own = lists::with_behind( tx , account )?;
	let ( mut found , mut after ) = ( BTreeSet::new() , None::<Vec<u8>> );
	loop {
		let part =
			tx.list::<Meta>( DOC_META , collection.as_bytes() , after.as_deref() , super::AT_ONCE )?;
		for ( place , meta ) in &part {
			if own.contains( &meta.owner ) && !meta.is_gone_for_good() {
				found.insert( Uuid::from_slice( &place[ 16.. ] )? );
			}
		}
		if part.len() < super::AT_ONCE {
			return Ok( found );
		}
		after = part.last().map( |( place , _ )| place.clone() );
	}
}
