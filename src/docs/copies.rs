//! The earlier states of docs. Each has all that the doc had, so an old copy of an end-to-end
//! doc is checked and opened as the doc itself is.

use std::time::Duration;

use anyhow::{ Context as _ , Result };
use jiff::Timestamp;
use serde::{ Deserialize , Serialize };

use super::fields::read_chosen;
use super::permits::{ Permits , permit_of , release };
use super::read::size_of;
use super::reader::Reader;
use super::write::Writer;
use super::{ AT_ONCE , Docs , Meta , check_id , collection , doc_place , find , knows , no_doc };
use crate::collections::{ Collection , Keep };
use crate::encryption::Uuid;
use crate::json::Json;
use crate::keeping::after;
use crate::lists::{ self , Sight };
use crate::people::Instance;
use crate::store::{ COPIES , COPY_BODY , DOC_BODY , Tx , WriteTx };
use crate::wire::{ Access , Call , Failure , Input };

/// How many states one answer has.
const STEP: usize = 50;

/// One earlier state, without its body.
#[ derive( Clone , Debug , Serialize , Deserialize ) ]
pub( super ) struct Kept {
	pub meta: Meta ,
	/// When something newer took its place.
	pub kept_at: Timestamp ,
	/// Of the body, in bytes.
	size: u64 ,
}

pub( super ) fn copy_place( collection: Uuid , doc: Uuid , revision: u64 ) -> Vec<u8> {
	[ &doc_place( collection , doc )[ .. ] , &revision.to_be_bytes() ].concat()
}

/// Whether a state becomes an old copy when `new` takes its place. The saves of one person
/// become one, so that a text that is being written does not leave hundreds.
fn is_kept( keep: &Keep , old: &Meta , new: &Meta , now: Timestamp , keeps_all: bool ) -> bool {
	let is_other = new.gone.is_some() || new.by != old.by;
	!keep.is_throwaway
		&& old.gone.is_none()
		&& ( keeps_all || is_other || now >= after( old.joined_at , keep.join_saves ) )
}

/// The newest one of a doc.
pub( super ) fn newest( tx: &Tx , collection: Uuid , doc: Uuid ) -> Result<Option<Kept>> {
	let found = tx.list_back( COPIES , &doc_place( collection , doc ) , None , 1 )?;
	Ok( found.into_iter().next().map( |( _ , kept )| kept ) )
}

pub( super ) fn body_of( tx: &Tx , collection: Uuid , doc: Uuid , revision: u64 ) -> Result<Vec<u8>> {
	tx.old_body( &copy_place( collection , doc , revision ) )?.context( "an old copy has no body" )
}

fn remove( tx: &WriteTx , place: &[ u8 ] , kept: &Kept ) -> Result<()> {
	if let Some( permit ) = permit_of( &kept.meta ) {
		release( tx , permit )?;
	}
	tx.delete( COPIES , place )?;
	tx.delete( COPY_BODY , place )
}

/// Removes all of a doc, or of a whole collection.
pub( super ) fn remove_all( tx: &WriteTx , prefix: &[ u8 ] ) -> Result<()> {
	while remove_some( tx , prefix )? {}
	Ok( () )
}

/// Removes some of them, and says whether there were any.
pub( super ) fn remove_some( tx: &WriteTx , prefix: &[ u8 ] ) -> Result<bool> {
	let found = tx.list::<Kept>( COPIES , prefix , None , AT_ONCE )?;
	for ( place , kept ) in &found {
		remove( tx , place , kept )?;
	}
	Ok( !found.is_empty() )
}

/// What all old copies of the docs of an account take, in bytes, with those of accounts that were
/// merged into it.
///
/// # Errors
///
/// Those of the disk.
pub( crate ) fn size_of_copies( tx: &Tx , account: Uuid ) -> Result<u64> {
	let own = lists::with_behind( tx , account )?;
	let all = tx.all::<Kept>( COPIES )?.into_iter();
	Ok( all.filter( |( _ , kept )| own.contains( &kept.meta.owner ) ).map( |( _ , kept )| kept.size ).sum() )
}

/// What the docs of an account take, in bytes: those that are there, and those in the trash. Those of
/// accounts that were merged into it count too.
///
/// # Errors
///
/// Those of the disk.
pub( crate ) fn size_of_docs( tx: &Tx , account: Uuid ) -> Result<( u64 , u64 )> {
	let own = lists::with_behind( tx , account )?;
	let ( mut there , mut gone ) = ( 0 , 0 );
	super::each::<Meta>( tx , super::DOC_META , |place , meta| {
		if own.contains( &meta.owner ) {
			let size = tx.size_of( DOC_BODY , place )?;
			*( if meta.gone.is_none() { &mut there } else { &mut gone } ) += size;
		}
		Ok( () )
	})?;
	Ok( ( there , gone ) )
}

impl super::Docs {
	/// What the docs under a list take, with their old copies.
	pub( crate ) fn size_under( &self , instance: &Instance , list: Uuid ) -> Result<u64> {
		instance.database.view( |tx| {
			let mut size = 0;
			let is_in = |meta: &Meta| meta.list.is_some_and( |under| under.list == list );
			super::each::<Meta>( tx , super::DOC_META , |place , meta| {
				if is_in( &meta ) {
					size += tx.size_of( DOC_BODY , place )?;
					for ( copy , _ ) in tx.list::<Kept>( COPIES , place , None , usize::MAX )? {
						size += tx.size_of( COPY_BODY , &copy )?;
					}
				}
				Ok( () )
			})?;
			Ok( size )
		})
	}
}

/// Which of the old copies of one doc go, by their places in the list. They come in the order
/// in which they were made.
fn old_ones( times: &[ Timestamp ] , is_gone: bool , keep: &Keep , now: Timestamp ) -> Vec<usize> {
	let day = |at: Timestamp| at.as_second().div_euclid( 24 * 60 * 60 );
	let is_past = |at: Timestamp , time: Duration| after( at , time ) <= now;
	let goes = |( index , at ): ( usize , &Timestamp )| {
		let next = times.get( index + 1 );
		// It is what comes back.
		if next.is_none() && is_gone || !is_past( *at , keep.all_copies ) {
			return None;
		}
		let is_last = next.is_none_or( |next| day( *next ) != day( *at ) );
		( !is_last || is_past( *at , keep.daily_copies ) ).then_some( index )
	};
	times.iter().enumerate().filter_map( goes ).collect()
}

impl Writer<'_> {
	/// Keeps the state that `new` takes the place of, if that is one to keep. The body is still
	/// the old one.
	pub fn keep_old(
		&mut self ,
		collection: &Collection ,
		doc: Uuid ,
		old: &Meta ,
		new: &mut Meta ,
	) -> Result<()> {
		if !is_kept( &collection.keep , old , new , self.now , self.keeps_all ) {
			return permit_of( old ).map_or( Ok( () ) , |permit| release( self.tx , permit ) );
		}
		let body = self.tx.body( &doc_place( collection.id , doc ) )?.context( "a doc has no body" )?;
		// Deleting always works, also when the disk is full.
		if new.gone.is_none() {
			self.take_room( body.len() as u64 )?;
		}
		let place = copy_place( collection.id , doc , old.revision );
		let kept = Kept { meta: old.clone() , kept_at: self.now , size: body.len() as u64 };
		self.tx.put( COPIES , &place , &kept )?;
		self.tx.put_old_body( &place , &body )?;
		new.joined_at = self.now;
		Ok( () )
	}
}

impl Docs {
	/// Gives the earlier states of a doc, the newest first.
	pub( super ) fn copies( &self , call: &Call , input: &Input ) -> Result<Json> {
		let reach = call.reach()?;
		let instance = self.instance( reach )?;
		let collection = collection( reach , &instance , input , Access::Read )?;
		let id = check_id( "id" , input.text( "id" )? )?;
		let chosen = read_chosen( input )?;
		let ( only , mut before ) =
			( input.optional_number( "revision" )? , input.optional_number( "before" )? );
		if let Some( only ) = only {
			before = only.checked_add( 1 );
		}
		instance.database.view( |tx| {
			let found = find( tx , &instance , collection.id , id )?;
			let ( doc , meta ) = found.ok_or_else( no_doc )?;
			let sight = Sight::new( tx , reach.account );
			let is_kept = !meta.is_gone_for_good() && !meta.is_over( &collection.keep );
			if !is_kept || !knows( &sight , &meta )? {
				return Err( no_doc().into() );
			}
			let reader = Reader::new( tx , &instance , &collection , call )?;
			let before = before.map( |revision| copy_place( collection.id , doc , revision ) );
			let most = if only.is_some() { 1 } else { STEP };
			let kept: Vec<( _ , Kept )> =
				tx.list_back( COPIES , &doc_place( collection.id , doc ) , before.as_deref() , most )?;
			let ( mut items , mut size , mut permits ) = ( Vec::new() , 0 , Permits::default() );
			let ( mut closed , mut last , clock ) = ( 0_u64 , None , self.clock() );
			let mut more = kept.len() == most && only.is_none();
			for ( _ , Kept { meta , kept_at , .. } ) in kept {
				if only.is_some_and( |only| only != meta.revision ) {
					break;
				}
				// From before they came to it, such as while only its owner had it.
				if !knows( &sight , &meta )? {
					last = Some( meta.revision );
					continue;
				}
				let body = body_of( tx , collection.id , doc , meta.revision )?;
				let Some( Json::Object( mut shown ) ) =
					reader.show_as( doc , &meta , &body , chosen.as_deref() )?
				else {
					( closed , last ) = ( closed + 1 , Some( meta.revision ) );
					continue;
				};
				shown.insert( "by".to_owned() , meta.by.into() );
				shown.insert( "kept_at".to_owned() , kept_at.into() );
				let shown = Json::Object( shown );
				let own = size_of( &shown );
				size += own;
				if !items.is_empty() && ( size > self.settings.limits.call || clock.is_over() ) {
					more = true;
					break;
				}
				size += permits.add( tx , &meta )?;
				call.hold( &shown , own )?;
				items.push( shown );
				last = Some( meta.revision );
			}
			if only.is_some() && items.is_empty() && closed == 0 {
				return Err( Failure::not_found( "There is no such old copy." ).into() );
			}
			let parts = [ ( "items" , Json::List( items ) ) , ( "next" , last.filter( |_| more ).into() ) ];
			let closed = super::read::say_closed( closed );
			Ok( Json::object( parts.into_iter().chain( closed ).chain( permits.field( tx )? ) ) )
		})
	}

	/// Removes old copies that are not to be kept any longer: after a while only the last one of
	/// each day stays, and after a longer one none.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn thin( &self , instance: &Instance , now: Timestamp ) -> Result<()> {
		for collection in instance.collections.all() {
			self.remove_copies( instance , &collection , |times , is_gone| {
				old_ones( times , is_gone , &collection.keep , now )
			})?;
		}
		Ok( () )
	}

	/// Removes the old copies of a collection that `which` names for each doc, by the times when
	/// they were made. Others can save in between.
	pub( super ) fn remove_copies(
		&self ,
		instance: &Instance ,
		collection: &Collection ,
		which: impl Fn( &[ Timestamp ] , bool ) -> Vec<usize> ,
	) -> Result<()> {
		let prefix = collection.id.as_bytes();
		let mut after: Option<Vec<u8>> = None;
		loop {
			let next = instance.database.view( |tx| {
				let found = tx.places( COPIES , prefix , after.as_deref() , 1 )?;
				Ok( found.into_iter().next() )
			})?;
			let Some( next ) = next else { return Ok( () ) };
			let doc = Uuid::from_slice( &next[ 16..32 ] )?;
			let place = doc_place( collection.id , doc );
			// Most docs have nothing to remove, and then nobody waits.
			let look = |tx: &Tx| {
				let all = tx.list::<Kept>( COPIES , &place , None , usize::MAX )?;
				let meta: Option<Meta> = tx.get( super::DOC_META , &place )?;
				let times: Vec<_> = all.iter().map( |( _ , kept )| kept.kept_at ).collect();
				let gone = which( &times , meta.is_some_and( |meta| meta.gone.is_some() ) );
				anyhow::Ok( gone.into_iter().map( |index| all[ index ].clone() ).collect::<Vec<_>>() )
			};
			if !instance.database.view( look )?.is_empty() {
				instance.database.update( |tx| {
					look( tx )?.iter().try_for_each( |( place , kept )| remove( tx , place , kept ) )
				})?;
			}
			after = Some( [ &place[ .. ] , &[ u8::MAX; 9 ] ].concat() );
		}
	}
}

#[ cfg( test ) ]
mod tests {
	use super::*;
	use crate::config::units::{ DAY , HOUR };

	/// Four saves a day for more than a year, and what is left at the end of that.
	#[ test ]
	fn a_year_of_saves() {
		let keep = Keep::default();
		let start: Timestamp = "2025-01-01T00:00:00Z".parse().unwrap();
		let mut times: Vec<Timestamp> = Vec::new();
		let mut now = start;
		for day in 0..400_u32 {
			for hour in [ 3 , 9 , 15 , 21 ] {
				times.push( start + DAY * day + HOUR * hour );
			}
			now = start + DAY * ( day + 1 ) + HOUR;
			for index in old_ones( &times , false , &keep , now ).into_iter().rev() {
				times.remove( index );
			}
		}
		let ( young , old ): ( Vec<Timestamp> , Vec<Timestamp> ) =
			times.iter().partition( |at| **at + keep.all_copies > now );
		assert_eq!( young.len() , 120 );
		assert_eq!( old.len() , 365 - 30 );
		assert!( old.iter().all( |at| at.to_string().contains( "T21:" ) ) );

		// All go in time, but not the state of a deleted doc that can come back.
		let later = now + DAY * 400;
		assert_eq!( old_ones( &times , false , &keep , later ).len() , times.len() );
		assert_eq!( old_ones( &times , true , &keep , later ).len() , times.len() - 1 );
	}
}
