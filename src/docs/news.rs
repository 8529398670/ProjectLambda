//! What a page that is open is told of docs that changed: which ones, and nothing of what is in
//! them. It asks for those itself.

use std::fmt::Write as _;
use std::sync::Arc;

use anyhow::Result;
use jiff::Timestamp;

use super::carrying::check_held;
use super::sealed::feed_place;
use super::{ Docs , Meta , collection , doc_place , find , may_read , no_doc , rights , written };
use crate::collections::Collection;
use crate::encryption::{ Uuid , short_hash };
use crate::json::Json;
use crate::lists::text::Can;
use crate::lists::{ self , Position , Sight };
use crate::live::Place;
use crate::people::Instance;
use crate::store::{ DOC_META , LIST_CHANGES , Tx , WriteTx };
use crate::wire::{ Access , Call , Caller , Input , Reach };

/// How many docs one event names.
pub( super ) const MOST: usize = 200;

/// What changed in one collection since a position.
pub( crate ) struct News {
	pub items: Vec<Json> ,
	pub lost: Vec<Json> ,
	pub next: String ,
	pub more: bool ,
	/// Whether the host was put back to an earlier time since.
	pub is_anew: bool ,
}

/// One doc that changed, for a trigger.
pub( crate ) struct Change {
	pub id: String ,
	pub uuid: Uuid ,
	pub revision: u64 ,
	/// `made`, `changed`, `deleted` or `files`.
	pub what: &'static str ,
	/// The action that did it.
	pub action: Uuid ,
}

/// The same as [`News`], for a trigger.
pub( crate ) struct Changed {
	pub items: Vec<Change> ,
	pub next: String ,
	pub more: bool ,
	pub is_anew: bool ,
}

impl Docs {
	/// Says which docs changed after a position, at most so many. Those that were made after a
	/// moment are new.
	pub( crate ) fn changes_for(
		&self ,
		reach: &Arc<Reach> ,
		collection: &Collection ,
		after: &str ,
		since: Timestamp ,
		most: usize ,
	) -> Result<Changed> {
		let call = Call::by_host( Arc::clone( reach ) );
		let instance = self.instance( reach )?;
		instance.database.view( |tx| {
			let brief = Some( most );
			let found = self.changes_after( &call , &instance , tx , collection , after , brief )?;
			let mut items = Vec::new();
			for uuid in found.named {
				let meta: Option<Meta> = tx.get( DOC_META , &doc_place( collection.id , uuid ) )?;
				let Some( meta ) = meta else { continue };
				items.push( Change {
					uuid ,
					revision: meta.revision ,
					what: match &meta {
						Meta { gone: Some( _ ) , .. } => "deleted" ,
						Meta { created_at , .. } if *created_at > since => "made" ,
						Meta { is_of_files: true , .. } => "files" ,
						_ => "changed" ,
					} ,
					action: meta.numbered_by.unwrap_or( meta.action ) ,
					id: meta.id ,
				});
			}
			Ok( Changed { items , next: found.next , more: !found.is_all , is_anew: found.is_ahead } )
		})
	}

	/// Says which docs changed after a position, as far as somebody can read them now, and what
	/// they cannot read any more.
	pub( crate ) fn news(
		&self ,
		reach: &Arc<Reach> ,
		collection: &Collection ,
		after: &str ,
	) -> Result<News> {
		let mut call = Call::by_host( Arc::clone( reach ) );
		if reach.visit.is_some() {
			call.caller = Caller::Visitor( Arc::clone( reach ) );
		}
		let instance = self.instance( reach )?;
		instance.database.view( |tx| {
			let brief = Some( MOST );
			let found = self.changes_after( &call , &instance , tx , collection , after , brief )?;
			Ok( News {
				items: found.items ,
				lost: found.lost ,
				next: found.next ,
				more: !found.is_all ,
				is_anew: found.is_ahead ,
			})
		})
	}

	/// Where somebody is who knows everything as it is now.
	pub( crate ) fn position_now( &self , reach: &Reach , collection: &Collection ) -> Result<String> {
		let instance = self.instance( reach )?;
		instance.database.view( |tx| {
			let change = Collection::state( tx , collection.id )?.newest_change;
			let lists = lists::of_account( tx , reach.account )?;
			let joined = lists.last().map_or( 0 , |( joined , _ )| *joined );
			let joined = joined.max( lists::since( tx , reach.account )? );
			let at = Position { change , joined , within: 0 };
			Ok( at.show( &instance.keys.records , collection.id , reach.account ) )
		})
	}

	/// Two short texts about the lists that docs of a collection are under, as an account sees them
	/// now. The first is another one when what it may do there changed, and the second when
	/// anybody on them did.
	pub( crate ) fn lists_now( &self , reach: &Reach , collection: &Collection ) -> Result<[ Uuid; 2 ]> {
		let instance = self.instance( reach )?;
		instance.database.view( |tx| {
			let sight = Sight::new( tx , reach.account );
			let ( mut rights , mut who ) = ( String::new() , String::new() );
			for ( _ , list ) in lists::of_account( tx , reach.account )? {
				let prefix = [ list.as_bytes() , collection.id.as_bytes() ].concat();
				if tx.places( LIST_CHANGES , &prefix , None , 1 )?.is_empty() {
					continue;
				}
				let number = lists::find( tx , list )?.map_or( 0 , |( head , _ )| head.number );
				write!( who , "{list} {number} " )?;
				// Whoever shares a doc of their own can do with it what they could before.
				let found = sight.in_list( list )?;
				if let Some( found ) =
					found.filter( |one| !( one.manages && one.can == Can::Change ) )
				{
					write!( rights , "{list} {} {} " , found.can.as_str() , found.manages )?;
				}
			}
			Ok( [ short_hash( &rights ) , short_hash( &who ) ] )
		})
	}

	/// Fails for a position that this account was not given.
	pub( crate ) fn check_position(
		&self ,
		reach: &Reach ,
		collection: &Collection ,
		text: &str ,
	) -> Result<()> {
		let instance = self.instance( reach )?;
		Position::read( &instance.keys.records , collection.id , reach.account , Some( text ) )?;
		Ok( () )
	}

	/// Finds the doc that an input names, if the caller can read it.
	pub( crate ) fn find_open(
		&self ,
		reach: &Reach ,
		instance: &Instance ,
		input: &Input ,
	) -> Result<( Uuid , Uuid )> {
		let collection = collection( reach , instance , input , Access::Read )?;
		let id = input.text( "doc" )?;
		instance.database.view( |tx| {
			let ( doc , meta ) = find( tx , instance , collection.id , id )?.ok_or_else( no_doc )?;
			if !may_read( &Sight::new( tx , reach.account ) , &collection , &meta )? {
				return Err( no_doc().into() );
			}
			Ok( ( collection.id , doc ) )
		})
	}
}

/// What somebody can do with a doc or as somebody in a group, as it is now. There is nothing if
/// they cannot even read it.
pub( crate ) fn open_place( reach: &Reach , instance: &Instance , place: &Place ) -> Result<Option<Can>> {
	instance.database.view( |tx| {
		let sight = Sight::new( tx , reach.account );
		let ( id , doc ) = match place {
			Place::Group( group ) => return Ok( sight.in_list( *group )?.map( |found| found.can ) ) ,
			Place::Doc { collection , doc } => ( *collection , *doc ) ,
		};
		let all = instance.collections.all();
		let Some( collection ) = all.iter().find( |one| one.id == id ) else { return Ok( None ) };
		let Some( meta ) = tx.get::<Meta>( DOC_META , &doc_place( id , doc ) )? else {
			return Ok( None );
		};
		if !may_read( &sight , collection , &meta )? {
			return Ok( None );
		}
		if collection.is_written() {
			// Whoever has only a link sends nothing.
			if reach.visit.is_some() {
				return Ok( Some( Can::Read ) );
			}
			return written::what_can( &meta , &sight ).map( Some );
		}
		Ok( rights( &sight , &meta )?.map( |found| found.can ) )
	})
}

/// The list that a doc is under now.
pub( crate ) fn list_of( tx: &Tx , collection: Uuid , doc: Uuid ) -> Result<Option<Uuid>> {
	let meta: Option<Meta> = tx.get( DOC_META , &doc_place( collection , doc ) )?;
	Ok( meta.and_then( |meta| meta.list ).map( |under| under.list ) )
}

/// Lets every device hear that the files of a doc changed, although the doc itself is as it was.
pub( crate ) fn note_files( tx: &WriteTx , collection: Uuid , doc: Uuid , action: Uuid ) -> Result<()> {
	let place = doc_place( collection , doc );
	let Some( mut meta ) = tx.get::<Meta>( DOC_META , &place )? else { return Ok( () ) };
	check_held( tx , &meta )?;
	let ( bucket , old ) = feed_place( collection , &meta );
	tx.delete( bucket , &old )?;
	meta.change = Collection::next_change( tx , collection , meta.sealed.is_some() )?;
	( meta.numbered_by , meta.is_of_files ) = ( Some( action ) , true );
	let ( bucket , new ) = feed_place( collection , &meta );
	tx.put( bucket , &new , &doc )?;
	tx.put( DOC_META , &place , &meta )
}
