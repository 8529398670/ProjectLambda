//! Deleted docs, until they are deleted for good, and docs that delete themselves.

use std::collections::BTreeSet;
use std::time::{ Duration , Instant };

use anyhow::{ Context as _ , Result };
use jiff::Timestamp;
use serde::{ Deserialize , Serialize };

use super::carrying::check_held;
use super::copies::{ self , Kept , body_of };
use super::fields::read_chosen;
use super::permits::{ Permits , permit_of , release };
use super::read::{ read_limit , say_closed , size_of };
use super::reader::Reader;
use super::sealed::feed_place;
use super::sharing::may_share;
use super::write::{ Who , Writer };
use super::{
	Docs , LONGEST_WAIT , Meta , check_id , check_right , collection , doc_place , id_place , knows ,
	sight_in ,
};
use crate::actions;
use crate::attached;
use crate::backup::early;
use crate::collections::{ Collection , Keep };
use crate::encryption::Uuid;
use crate::json::Json;
use crate::keeping::{ after , trusted_now };
use crate::links;
use crate::lists;
use crate::lists::text::Can;
use crate::people::Instance;
use crate::people::start_over::Sorting;
use crate::room::Asker;
use crate::store::{
	COLLECTIONS , COPIES , DOC_BODY , DOC_IDS , DOC_INDEX , DOC_META , GONE_EARLY , TO_DELETE , Tx ,
	WriteTx ,
};
use crate::wire::{ Access , Call , Failure , Input };

/// How many docs go in one step. Others can save in between.
const AT_ONCE: usize = 100;

/// How long one step of the host takes at most, as others wait for it. It does one doc at least.
pub( super ) const LONGEST_STEP: Duration = Duration::from_millis( 250 );

/// That a doc is deleted.
#[ derive( Clone , Copy , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
pub( super ) struct Gone {
	pub at: Timestamp ,
	/// The account that did it. There is none if its time was over.
	pub by: Option<Uuid> ,
	/// Whether only this is left of it.
	pub for_good: bool ,
}

/// What `TO_DELETE` has.
#[ derive( Clone , Copy , Debug , PartialEq , Eq ) ]
#[ repr( u8 ) ]
pub( crate ) enum Due {
	/// A doc that has a time of its own, by that.
	End = b'e' ,
	/// A file in the trash, by when it was deleted.
	File = b'f' ,
	/// A doc in the trash, by when it was deleted.
	Trash = b't' ,
}

impl Due {
	pub fn prefix( self , collection: Uuid ) -> Vec<u8> {
		[ collection.as_bytes() , &[ self as u8 ][ .. ] ].concat()
	}

	pub fn place( self , collection: Uuid , at: Timestamp , id: Uuid ) -> Vec<u8> {
		let second = u64::try_from( at.as_second() ).unwrap_or( 0 );
		[ &self.prefix( collection )[ .. ] , &second.to_be_bytes() , id.as_bytes() ].concat()
	}

	/// Those of a collection up to a time, the oldest first.
	pub fn until(
		self ,
		tx: &Tx ,
		collection: Uuid ,
		end: Timestamp ,
		most: usize ,
	) -> Result<Vec<Uuid>> {
		let prefix = self.prefix( collection );
		let end = u64::try_from( end.as_second() ).unwrap_or( 0 );
		let mut found = Vec::new();
		for place in tx.places( TO_DELETE , &prefix , None , most )? {
			let ( at , id ) = place[ prefix.len().. ].split_at( 8 );
			if u64::from_be_bytes( at.try_into()? ) > end {
				break;
			}
			found.push( Uuid::from_slice( id )? );
		}
		Ok( found )
	}
}

/// Something that a backup still had, although it was deleted for good since then.
#[ derive( Clone , Copy , Debug ) ]
pub( crate ) struct Lost {
	pub kind: early::Kind ,
	pub collection: Uuid ,
	pub id: Uuid ,
	/// When the host said so, and the number of the file in which it did, if it was in one.
	pub at: Timestamp ,
	pub number: Option<u64> ,
}

impl Docs {
	/// Leaves nothing of these after a restore, and says how many were still there.
	pub( crate ) fn lose( &self , instance: &Instance , lost: &[ Lost ] ) -> Result<usize> {
		let mut count = 0;
		for one in lost {
			if one.kind == early::Kind::Collection {
				let is_there = instance.database.view( |tx| {
					Ok( !tx.places( COLLECTIONS , one.id.as_bytes() , None , 1 )?.is_empty() )
				})?;
				if is_there {
					self.purge_collection( instance , one.id , one.at , None )?;
					count += 1;
				}
			}
		}
		for some in lost.chunks( AT_ONCE ) {
			count += self.commit( instance , Who::host( Timestamp::now() ) , |writer| {
				let mut count = 0;
				for one in some {
					count += usize::from( writer.lose( one )? );
					// A backup from even earlier has it too.
					let Lost { kind , collection , at , number , .. } = *one;
					let sent = number;
					let early = early::Early { kind , collection , at , sent , is_back: false };
					writer.tx.put( GONE_EARLY , one.id.as_bytes() , &early )?;
				}
				Ok( count )
			})?;
		}
		Ok( count )
	}
}

impl Docs {
	/// Starts over without the owner list, or puts the other one back, and sorts the docs. It
	/// gives what is wrong if it cannot be done.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn start_over( &self , is_back: bool ) -> Result<Result<() , &'static str>> {
		// One that was ended in the middle comes first, because the docs go by one time each.
		self.sort_for_owner()?;
		if let Err( problem ) = self.people.start_over( is_back )? {
			return Ok( Err( problem ) );
		}
		self.sort_for_owner().map( Ok )
	}

	/// Has the trash take what the owner cannot open any more, after the owner started over, and
	/// brings back what can be opened again. It can end at any time and be done again.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn sort_for_owner( &self ) -> Result<()> {
		let Some( Sorting { at , back } ) = self.people.sorting()? else { return Ok( () ) };
		let known: BTreeSet<_> = self.people.opened_keys()?.into_iter().collect();
		let owned: BTreeSet<_> = self.people.owned_accounts()?.into_iter().collect();
		for instance in self.people.instances() {
			// Docs still name an account that was merged into one of them.
			let merged = instance.database.view( lists::merged )?.into_iter();
			let merged = merged.filter( |( _ , into )| owned.contains( into ) ).map( |( id , _ )| id );
			let owned: BTreeSet<_> = owned.iter().copied().chain( merged ).collect();
			for collection in instance.collections.all() {
				self.sort_collection( &instance , &collection , at , |meta| {
					let sealed = meta.sealed.as_ref()?;
					// What is under a list opens for the others who are on it.
					if meta.list.is_some() || !owned.contains( &meta.owner ) {
						return None;
					}
					let opens = known.contains( &( meta.owner , sealed.key_number ) );
					match meta.gone {
						None if !opens => Some( Move::Away ) ,
						Some( Gone { at , by: None , for_good: false } )
							if opens && Some( at ) == back =>
						{
							Some( Move::Back )
						}
						_ => None ,
					}
				})?;
			}
		}
		self.people.sorted()
	}

	fn sort_collection(
		&self ,
		instance: &Instance ,
		collection: &Collection ,
		at: Timestamp ,
		moves: impl Fn( &Meta ) -> Option<Move> ,
	) -> Result<()> {
		let mut after = None::<Vec<u8>>;
		loop {
			let found = instance.database.view( |tx| {
				tx.list::<Meta>( DOC_META , collection.id.as_bytes() , after.as_deref() , AT_ONCE )
			})?;
			let Some( ( last , _ ) ) = found.last() else { return Ok( () ) };
			after = Some( last.clone() );
			if found.iter().all( |( _ , meta )| moves( meta ).is_none() ) {
				continue;
			}
			let turn = instance.database.turn( Asker::HOST , LONGEST_WAIT );
			let _turn = turn.ok_or_else( Failure::no_room )?;
			self.commit( instance , Who::host( at ) , |writer| {
				for ( place , _ ) in &found {
					let doc = Uuid::from_slice( &place[ 16.. ] )?;
					// Someone can have changed it meanwhile.
					let Some( meta ) = writer.tx.get::<Meta>( DOC_META , place )? else { continue };
					match moves( &meta ) {
						Some( Move::Away ) => drop( writer.end( collection , doc , meta )? ) ,
						Some( Move::Back ) => writer.bring_back( collection.id , doc , &meta )? ,
						None => {}
					}
				}
				Ok( () )
			})?;
		}
	}
}

/// Where a doc goes when the owner list is another one.
enum Move {
	Away ,
	Back ,
}

impl Writer<'_> {
	/// Takes an end-to-end doc out of the trash as it was, although nobody signs that.
	pub fn bring_back( &mut self , collection: Uuid , doc: Uuid , old: &Meta ) -> Result<()> {
		let mut meta = Meta { gone: None , ..old.clone() };
		self.number( collection , doc , &mut meta )?;
		self.tx.put( DOC_META , &doc_place( collection , doc ) , &meta )?;
		list_due( self.tx , collection , doc , Some( old ) , Some( &meta ) )
	}

	fn lose( &mut self , lost: &Lost ) -> Result<bool> {
		match lost.kind {
			early::Kind::Collection => Ok( false ) ,
			early::Kind::Doc => {
				let meta: Option<Meta> =
					self.tx.get( DOC_META , &doc_place( lost.collection , lost.id ) )?;
				let Some( meta ) = meta else { return Ok( false ) };
				self.erase( lost.collection , lost.id , &meta )?;
				Ok( !meta.is_gone_for_good() )
			}
			early::Kind::File => {
				let Some( record ) = attached::find( self.tx , lost.id )? else { return Ok( false ) };
				self.gone.extend( attached::remove( self.tx , lost.id , &record )? );
				Ok( true )
			}
		}
	}
}

impl Meta {
	/// When it deletes itself, if it does.
	pub fn ends_at( &self , keep: &Keep ) -> Option<Timestamp> {
		let end = keep.delete_after.map( |time| after( self.changed_at , time ) );
		self.delete_at.into_iter().chain( end ).min().filter( |_| self.gone.is_none() )
	}

	/// Whether that is past.
	pub fn is_over( &self , keep: &Keep ) -> bool {
		self.ends_at( keep ).is_some_and( |end| end <= trusted_now() )
	}

	pub fn is_gone_for_good( &self ) -> bool {
		self.gone.is_some_and( |gone| gone.for_good )
	}

	/// Whether its last change says that it is deleted. Nobody signs that its time was over.
	pub fn says_deleted( &self ) -> bool {
		self.gone.is_some_and( |gone| gone.by.is_some() )
	}

	/// Where it is in the list of what goes once its time is over.
	fn due( &self , collection: Uuid , doc: Uuid ) -> Option<Vec<u8>> {
		match self.gone {
			Some( gone ) => ( !gone.for_good ).then( || Due::Trash.place( collection , gone.at , doc ) ) ,
			None => self.delete_at.map( |at| Due::End.place( collection , at , doc ) ) ,
		}
	}
}

/// Keeps the list of what goes once its time is over as it has to be after a change.
pub( super ) fn list_due(
	tx: &WriteTx ,
	collection: Uuid ,
	doc: Uuid ,
	old: Option<&Meta> ,
	new: Option<&Meta> ,
) -> Result<()> {
	let due = |meta: Option<&Meta>| meta.and_then( |meta| meta.due( collection , doc ) );
	let ( old , new ) = ( due( old ) , due( new ) );
	if old != new {
		if let Some( old ) = old {
			tx.delete( TO_DELETE , &old )?;
		}
		if let Some( new ) = new {
			tx.put( TO_DELETE , &new , &() )?;
		}
	}
	Ok( () )
}

/// The last state of a deleted doc.
pub( super ) fn last_state(
	tx: &Tx ,
	collection: Uuid ,
	doc: Uuid ,
	meta: &Meta ,
) -> Result<( Meta , Vec<u8> )> {
	if !meta.says_deleted() {
		let body = tx.body( &doc_place( collection , doc ) )?.context( "a doc has no body" )?;
		return Ok( ( meta.clone() , body ) );
	}
	let Kept { meta , .. } =
		copies::newest( tx , collection , doc )?.context( "a deleted doc has no old copy" )?;
	let body = body_of( tx , collection , doc , meta.revision )?;
	Ok( ( meta , body ) )
}

impl Writer<'_> {
	/// Deletes a doc whose time is over. It gives what is left of it.
	pub fn end( &mut self , collection: &Collection , doc: Uuid , old: Meta ) -> Result<Option<Meta>> {
		self.leave_index( collection , doc )?;
		if collection.keep.is_throwaway {
			self.erase( collection.id , doc , &old )?;
			return Ok( None );
		}
		let mut meta = old.clone();
		meta.gone = Some( Gone { at: self.now , by: None , for_good: false } );
		self.number( collection.id , doc , &mut meta )?;
		self.tx.put( DOC_META , &doc_place( collection.id , doc ) , &meta )?;
		list_due( self.tx , collection.id , doc , Some( &old ) , Some( &meta ) )?;
		Ok( Some( meta ) )
	}

	/// Leaves nothing of a doc.
	pub( super ) fn erase( &mut self , collection: Uuid , doc: Uuid , meta: &Meta ) -> Result<()> {
		let place = doc_place( collection , doc );
		actions::forget( self.tx , collection , Some( doc ) )?;
		self.remove_files( collection , doc , meta )?;
		copies::remove_all( self.tx , &place )?;
		if let Some( permit ) = permit_of( meta ) {
			release( self.tx , permit )?;
		}
		list_due( self.tx , collection , doc , Some( meta ) , None )?;
		let ( bucket , change ) = feed_place( collection , meta );
		self.tx.delete( bucket , &change )?;
		let id = id_place( self.instance , collection , &meta.id );
		if self.tx.get::<Uuid>( DOC_IDS , &id )? == Some( doc ) {
			self.tx.delete( DOC_IDS , &id )?;
		}
		for bucket in [ DOC_META , DOC_BODY , DOC_INDEX ] {
			self.tx.delete( bucket , &place )?;
		}
		Ok( () )
	}

	/// Deletes a doc of the trash for good. The record that it was deleted stays, with nothing in
	/// it, so that a device which was away sees that nobody hides the doc.
	pub fn purge( &mut self , from: &Collection , doc: Uuid , old: &Meta ) -> Result<()> {
		check_held( self.tx , old )?;
		let ( collection , place ) = ( from.id , doc_place( from.id , doc ) );
		if let Some( gone ) = old.gone.filter( |_| !from.keep.is_throwaway ) {
			let until = after( gone.at , from.keep.in_trash() );
			early::note( self.tx , early::Kind::Doc , collection , doc , until )?;
		}
		actions::forget( self.tx , collection , Some( doc ) )?;
		self.remove_files( collection , doc , old )?;
		copies::remove_all( self.tx , &place )?;
		let mut meta = old.clone();
		meta.gone = meta.gone.map( |gone| Gone { for_good: true , ..gone } );
		meta.has_new_files = false;
		if !old.says_deleted() {
			// What it has is its last state.
			if let Some( permit ) = permit_of( old ) {
				release( self.tx , permit )?;
			}
			( meta.sealed , meta.files_keys ) = ( None , None );
			self.tx.delete( DOC_BODY , &place )?;
		}
		list_due( self.tx , collection , doc , Some( old ) , Some( &meta ) )?;
		self.tx.put( DOC_META , &place , &meta )
	}

	/// The files of a doc that is deleted for good go with it.
	pub fn remove_files( &mut self , collection: Uuid , doc: Uuid , meta: &Meta ) -> Result<()> {
		if self.boxes.is_none() {
			self.boxes = Some( links::OfDocs::read( self.tx )? );
		}
		if let Some( boxes ) = &mut self.boxes {
			boxes.remove( self.tx , ( collection , doc ) )?;
		}
		if meta.files_keys.is_some() || meta.has_new_files {
			self.gone.extend( attached::remove_of_doc( self.tx , collection , doc )? );
		}
		Ok( () )
	}

	/// Finds a doc in the trash.
	pub fn in_trash( &mut self , collection: &Collection , id: &str ) -> Result<( Uuid , Meta )> {
		let found = self.look_up( collection , id )?;
		if let Some( ( _ , meta ) ) = &found
			&& meta.gone.is_some()
			&& knows( &self.sight , meta )?
		{
			check_right( &self.sight , meta , Can::Change )?;
		}
		let known = found.as_ref().map( |( _ , meta )| knows( &self.sight , meta ) ).transpose()?;
		match found.filter( |_| known == Some( true ) ) {
			Some( ( _ , meta ) ) if meta.is_gone_for_good() => Err( Failure::gone_for_good().into() ) ,
			Some( found ) if found.1.gone.is_some() => Ok( found ) ,
			_ => Err( Failure::not_found( "There is no such doc in the trash." ).into() ) ,
		}
	}

	/// What a doc of the trash was, for whoever can open it.
	pub fn before_trash(
		&self ,
		collection: Uuid ,
		doc: Uuid ,
		meta: &Meta ,
	) -> Result<( Meta , Vec<u8> )> {
		last_state( self.tx , collection , doc , meta )
	}
}

impl Docs {
	/// Gives the deleted docs of a collection as they were, the last deleted first.
	pub( super ) fn trash( &self , call: &Call , input: &Input ) -> Result<Json> {
		let reach = call.reach()?;
		let instance = self.instance( reach )?;
		let collection = collection( reach , &instance , input , Access::Read )?;
		let ( chosen , limit ) = ( read_chosen( input )? , read_limit( input )? );
		let prefix = Due::Trash.prefix( collection.id );
		let mut before = read_cursor( input , &prefix )?;
		let only = input.optional_text( "id" )?.map( |id| check_id( "id" , id ) ).transpose()?;
		if before.is_none() {
			self.end_due( &instance , &collection , trusted_now() )?;
		}
		instance.database.view( |tx| {
			let reader = Reader::new( tx , &instance , &collection , call )?;
			let ( mut items , mut size , mut permits ) = ( Vec::new() , 0 , Permits::default() );
			let ( mut closed , clock ) = ( 0 , self.clock() );
			let sight = sight_in( tx , reach , &collection );
			loop {
				let found = tx.places_back( TO_DELETE , &prefix , before.as_deref() , AT_ONCE )?;
				let is_end = found.len() < AT_ONCE;
				for place in found {
					let doc = Uuid::from_slice( &place[ prefix.len() + 8.. ] )?;
					let meta: Meta = tx
						.get( DOC_META , &doc_place( collection.id , doc ) )?
						.context( "the trash has a doc that is not there" )?;
					if only.is_some_and( |only| only != meta.id ) || !knows( &sight , &meta )? {
						before = Some( place );
						continue;
					}
					let is_full = items.len() == limit || !items.is_empty() && clock.is_over();
					let ( was , body ) = last_state( tx , collection.id , doc , &meta )?;
					let shown = if is_full {
						None
					} else {
						reader.show_as( doc , &was , &body , chosen.as_deref() )?
					};
					let own = shown.as_ref().map_or( 0 , size_of );
					if is_full || size + own > self.settings.limits.call && !items.is_empty() {
						return trash_page(
							items ,
							before.as_deref() ,
							&prefix ,
							closed ,
							&permits ,
							tx ,
						);
					}
					before = Some( place );
					let Some( Json::Object( mut shown ) ) = shown else {
						closed += 1;
						continue;
					};
					let gone = meta.gone.context( "it is in the trash" )?;
					let until = after( gone.at , collection.keep.in_trash() );
					let mut deleted = show_gone( gone.at , gone.by , until );
					if let Json::Object( deleted ) = &mut deleted
						&& !may_share( &sight , &meta )?
					{
						deleted.insert( "can_purge".to_owned() , false.into() );
					}
					shown.insert( "deleted".to_owned() , deleted );
					let shown = Json::Object( shown );
					size += own + permits.add( tx , &was )?;
					call.hold( &shown , own )?;
					items.push( shown );
				}
				if is_end {
					return trash_page( items , None , &prefix , closed , &permits , tx );
				}
			}
		})
	}

	/// Deletes docs of the trash for good, one or all of a collection.
	pub( super ) fn purge( &self , call: &Call , input: &Input ) -> Result<Json> {
		let reach = call.reach()?;
		let instance = self.instance( reach )?;
		let collection = collection( reach , &instance , input , Access::Write )?;
		if !input.flag( "all" )? {
			let id = check_id( "id" , input.text( "id" )? )?.to_owned();
			return self.save( call , reach , &instance , &[] , |writer| {
				writer.enter( &collection )?;
				let ( doc , meta ) = writer.in_trash( &collection , &id )?;
				if !writer.may_share( &meta )? {
					return Err( Failure::not_for_good().into() );
				}
				writer.purge( &collection , doc , &meta )?;
				Ok( Json::object( [ ( "purged" , 1_u64.into() ) ] ) )
			});
		}
		if input.value( "id" ).is_some() {
			return Err( Failure::bad_input( "id" , "Send either id or all." ).into() );
		}
		// There can be many of others in it. Nobody waits while this looks for its own.
		let own = instance.database.view( |tx| {
			let sight = sight_in( tx , reach , &collection );
			let mut own = Due::Trash.until( tx , collection.id , Timestamp::MAX , usize::MAX )?;
			let mut wrong = None;
			own.retain( |doc| {
				let is_own = || {
					let meta: Option<Meta> =
						tx.get( DOC_META , &doc_place( collection.id , *doc ) )?;
					may_share( &sight , &meta.context( "the trash has a doc that is not there" )? )
				};
				wrong.is_none()
					&& is_own().unwrap_or_else( |error| {
						wrong = Some( error );
						false
					})
			});
			wrong.map_or( Ok( own ) , Err )
		})?;
		self.save( call , reach , &instance , &[] , |writer| {
			// The wait for a turn does not count.
			let ( mut purged , clock ) = ( 0_u64 , self.clock() );
			writer.enter( &collection )?;
			// The rest goes with the next call.
			for doc in own {
				let meta: Option<Meta> =
					writer.tx.get( DOC_META , &doc_place( collection.id , doc ) )?;
				// Somebody can have brought it back since, or deleted it for good.
				let is_there = |meta: &Meta| meta.gone.is_some_and( |gone| !gone.for_good );
				let Some( meta ) = meta.filter( is_there ) else { continue };
				if writer.may_share( &meta )? {
					if purged > 0 && clock.is_over() {
						return Ok( Json::object( [
							( "purged" , purged.into() ) ,
							( "more" , true.into() ) ,
						]));
					}
					writer.purge( &collection , doc , &meta )?;
					purged += 1;
				}
			}
			Ok( Json::object( [ ( "purged" , purged.into() ) ] ) )
		})
	}

	/// Deletes the docs whose time is over, and for good those that were in the trash for long
	/// enough.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn sweep( &self , instance: &Instance , now: Timestamp ) -> Result<()> {
		for collection in instance.collections.all() {
			self.end_due( instance , &collection , now )?;
			let end = || instance.collections.trash_end( &collection , now );
			self.empty_until( instance , &collection , end , now )?;
		}
		Ok( () )
	}

	/// Deletes the docs of a collection whose time is over. That is done now and then, and before
	/// anyone looks into the trash.
	pub( super ) fn end_due(
		&self ,
		instance: &Instance ,
		collection: &Collection ,
		now: Timestamp ,
	) -> Result<()> {
		let ( id , keep ) = ( collection.id , &collection.keep );
		if keep.delete_after.is_some() {
			let is_over = |meta: &Meta| meta.ends_at( keep ).is_some_and( |end| end <= now );
			let mut after: Option<Vec<u8>> = None;
			loop {
				let found = instance.database.view( |tx| {
					tx.list::<Meta>( DOC_META , id.as_bytes() , after.as_deref() , AT_ONCE )
				})?;
				let Some( ( last , _ ) ) = found.last() else { break };
				after = Some( last.clone() );
				let over = found.iter().filter( |( _ , meta )| is_over( meta ) );
				let over = over.map( |( place , _ )| Ok( Uuid::from_slice( &place[ 16.. ] )? ) );
				let over = over.collect::<Result<Vec<_>>>()?;
				if !self.end_all( instance , collection , &over , now )? {
					return Ok( () );
				}
			}
		}
		loop {
			let look = |tx: &Tx| Due::End.until( tx , id , now , AT_ONCE );
			let over = instance.database.view( look )?;
			if over.is_empty() || !self.end_all( instance , collection , &over , now )? {
				return Ok( () );
			}
		}
	}

	/// It ends early, and says so with false, if the settings of the collection are others by now. The
	/// next round goes by those.
	fn end_all(
		&self ,
		instance: &Instance ,
		collection: &Collection ,
		docs: &[ Uuid ] ,
		now: Timestamp ,
	) -> Result<bool> {
		let mut left = docs;
		while !left.is_empty() {
			let turn = instance.database.turn( Asker::HOST , LONGEST_WAIT );
			let _turn = turn.ok_or_else( Failure::no_room )?;
			let count = self.commit( instance , Who::host( now ) , |writer| {
				if !instance.collections.is_current( collection ) {
					return Ok( None );
				}
				let ( mut count , start ) = ( 0 , Instant::now() );
				for doc in left.iter().take( AT_ONCE ) {
					if count > 0 && start.elapsed() > LONGEST_STEP {
						break;
					}
					count += 1;
					let place = doc_place( collection.id , *doc );
					// Someone can have changed it meanwhile.
					if let Some( meta ) = writer.tx.get::<Meta>( DOC_META , &place )?
						&& meta.ends_at( &collection.keep ).is_some_and( |end| end <= now )
					{
						writer.end( collection , *doc , meta )?;
					}
				}
				Ok( Some( count ) )
			})?;
			let Some( count ) = count else { return Ok( false ) };
			left = &left[ count.. ];
		}
		Ok( true )
	}

	/// Deletes for good what was deleted until `end`, whoever's it is.
	pub( super ) fn empty_trash(
		&self ,
		instance: &Instance ,
		collection: &Collection ,
		end: Timestamp ,
		now: Timestamp ,
	) -> Result<()> {
		self.empty_until( instance , collection , || Some( end ) , now )
	}

	/// The same until `end`, which is asked for again at each step. It stops where there is none.
	fn empty_until(
		&self ,
		instance: &Instance ,
		collection: &Collection ,
		end: impl Fn() -> Option<Timestamp> ,
		now: Timestamp ,
	) -> Result<()> {
		loop {
			let turn = instance.database.turn( Asker::HOST , LONGEST_WAIT );
			let _turn = turn.ok_or_else( Failure::no_room )?;
			let is_end = self.commit( instance , Who::host( now ) , |writer| {
				let Some( end ) = end() else { return Ok( true ) };
				let docs = Due::Trash.until( writer.tx , collection.id , end , AT_ONCE )?;
				let start = Instant::now();
				for ( count , doc ) in docs.iter().enumerate() {
					if count > 0 && start.elapsed() > LONGEST_STEP {
						return Ok( false );
					}
					let place = doc_place( collection.id , *doc );
					let meta: Option<Meta> = writer.tx.get( DOC_META , &place )?;
					let meta = meta.context( "the trash has a doc that is not there" )?;
					writer.purge( collection , *doc , &meta )?;
				}
				Ok( docs.len() < AT_ONCE )
			})?;
			if is_end {
				return Ok( () );
			}
		}
	}

	/// Leaves no old copies and no trash of a collection that were there at `end`. What can still
	/// come back keeps the one state for that, unless the trash goes too.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub( crate ) fn shorten(
		&self ,
		instance: &Instance ,
		collection: &Collection ,
		( copies , trash ): ( bool , bool ) ,
		end: Timestamp ,
	) -> Result<()> {
		if trash {
			self.empty_trash( instance , collection , end , Timestamp::now() )?;
		}
		if copies {
			self.remove_copies( instance , collection , |times , is_gone| {
				let last = times.len() - usize::from( is_gone );
				( 0..last ).filter( |index| times[ *index ] <= end ).collect()
			})?;
		}
		Ok( () )
	}
}

/// What the old copies of a collection take, and those of its deleted docs, in bytes.
pub( super ) fn size_of_old( tx: &Tx , collection: Uuid ) -> Result<( u64 , u64 )> {
	let prefix = Due::Trash.prefix( collection );
	let size = |prefix: &[ u8 ]| {
		anyhow::Ok( tx.size_of( COPIES , prefix )? + tx.size_of( crate::store::COPY_BODY , prefix )? )
	};
	let mut trash = 0;
	for place in tx.places( TO_DELETE , &prefix , None , usize::MAX )? {
		let doc = Uuid::from_slice( &place[ prefix.len() + 8.. ] )?;
		trash += size( &doc_place( collection , doc ) )?;
	}
	Ok( ( size( collection.as_bytes() )?.saturating_sub( trash ) , trash ) )
}

/// Who deleted something and when, and until when it can come back.
pub( crate ) fn show_gone( at: Timestamp , by: Option<Uuid> , until: Timestamp ) -> Json {
	Json::object( [ ( "at" , at.into() ) , ( "by" , by.into() ) , ( "until" , until.into() ) ] )
}

/// A cursor is the time and the UUID of the last one.
pub( crate ) fn write_cursor( place: &[ u8 ] , prefix: &[ u8 ] ) -> String {
	use base64::Engine as _;
	base64::engine::general_purpose::URL_SAFE_NO_PAD.encode( &place[ prefix.len().. ] )
}

pub( crate ) fn read_cursor( input: &Input , prefix: &[ u8 ] ) -> Result<Option<Vec<u8>> , Failure> {
	let Some( text ) = input.optional_text( "cursor" )?.filter( |text| !text.is_empty() ) else {
		return Ok( None );
	};
	let wrong = || Failure::bad_input( "cursor" , "That cursor is not good." );
	let rest = super::read_bytes( input , "cursor" ).map_err( |_| wrong() )?;
	if rest.len() != 24 || text.len() != 32 {
		return Err( wrong() );
	}
	Ok( Some( [ prefix , &rest ].concat() ) )
}

fn trash_page(
	items: Vec<Json> ,
	last: Option<&[ u8 ]> ,
	prefix: &[ u8 ] ,
	closed: u64 ,
	permits: &Permits ,
	tx: &Tx ,
) -> Result<Json> {
	let next = last.map( |place| write_cursor( place , prefix ) ).unwrap_or_default();
	let parts = [ ( "items" , Json::List( items ) ) , ( "next" , next.into() ) ];
	Ok( Json::object( parts.into_iter().chain( say_closed( closed ) ).chain( permits.field( tx )? ) ) )
}

/// Reads when a doc deletes itself. The inner one is missing if it does not any more.
pub( super ) fn read_delete_at( input: &Input ) -> Result<Option<Option<Timestamp>> , Failure> {
	let text = match input.given( "delete_at" ) {
		None => return Ok( None ) ,
		Some( Json::Null ) => return Ok( Some( None ) ) ,
		Some( Json::Text( text ) ) => text.as_str() ,
		Some( _ ) => "" ,
	};
	let wrong =
		|| Failure::bad_input( "delete_at" , "delete_at must be a time to come, in RFC 3339." );
	let at: Timestamp = text.parse().map_err( |_| wrong() )?;
	let at = Timestamp::from_second( at.as_second() ).map_err( |_| wrong() )?;
	if at <= Timestamp::now() { Err( wrong() ) } else { Ok( Some( Some( at ) ) ) }
}

/// What a doc is, for a device that knew it before.
pub( super ) fn describe_gone( meta: &Meta ) -> Option<( String , Json )> {
	let gone = meta.gone?;
	let name = if gone.by.is_some() { "deleted" } else { "expired" };
	Some( ( name.to_owned() , true.into() ) )
}
