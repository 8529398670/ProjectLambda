use anyhow::Result;

use super::fields::read_chosen;
use super::paths::Path;
use super::read::{ STEP , show , size_of };
use super::{ Docs , Meta , collection , doc_place , may , read_data };
use crate::collections::Collection;
use crate::encryption::Uuid;
use crate::indexes::{ Entries , Indexed , Record };
use crate::json::{ Json , Object };
use crate::people::Instance;
use crate::query::{ Found , Query };
use crate::store::{ DOC_INDEX , DOC_META , Tx };
use crate::wire::{ Access , Call , Failure , Input };

/// How many docs one query can open.
const MOST_OPENED: usize = 10_000;

impl Docs {
	/// Finds docs of one collection by what is in them.
	pub( super ) fn query( &self , call: &Call , input: &Input ) -> Result<Json> {
		let reach = call.reach()?;
		let instance = self.instance( reach )?;
		let collection = collection( reach , &instance , input , Access::Read )?;
		let chosen = read_chosen( input )?;
		let query = Query::read( input , &collection.indexes.text )?;
		let shows = |tx: &Tx , found| {
			self.page( tx , &instance , &collection , &query , found , chosen.as_deref() )
		};
		let used = query.fields();
		let closed = used.iter().find( |field| !collection.indexes.has( field ) );

		if collection.indexes.is_empty() || closed.is_some() {
			return instance.database.view( |tx| {
				let mut docs = all_docs( tx , collection.id )?;
				docs.retain( |( _ , meta )| may( reach.account , meta , Access::Read ) );
				if let Some( field ) = closed
					&& docs.len() > MOST_OPENED
				{
					return Err( Failure::needs_index( &field.to_string() ).into() );
				}
				let mut run = query.start();
				for ( doc , meta ) in docs {
					let data = match closed {
						Some( _ ) => read_data( tx , &instance , collection.id , doc , &meta )? ,
						None => Object::new() ,
					};
					run.take( doc , &data )?;
				}
				shows( tx , run.finish() )
			} );
		}
		loop {
			let load = |tx: &Tx| load( tx , &collection );
			let work = |tx: &Tx , entries: &Entries<Meta>| {
				let mut run = query.start();
				for ( doc , entry ) in entries {
					if may( reach.account , &entry.about , Access::Read ) {
						run.take( *doc , &Indexed { fields: &collection.indexes , entry } )?;
					}
				}
				shows( tx , run.finish() )
			};
			if let Some( answer ) =
				self.indexes.read( collection.id , &instance.database , load , work )?
			{
				return Ok( answer );
			}
			make_again( &instance , &collection )?;
		}
	}

	/// Opens the docs that were found, as many as fit in one answer.
	fn page(
		&self ,
		tx: &Tx ,
		instance: &Instance ,
		collection: &Collection ,
		query: &Query ,
		found: Found ,
		chosen: Option<&[ Path ]> ,
	) -> Result<Json> {
		let ( mut items , mut size ) = ( Vec::new() , 0 );
		let mut last = None;
		let mut more = found.more;
		for place in &found.places {
			let at = doc_place( collection.id , place.doc );
			let meta: Meta = tx.get( DOC_META , &at )?.expect( "it was just found" );
			let doc = show( tx , instance , collection.id , place.doc , &meta , chosen )?;
			size += size_of( &doc );
			// A page has at least one doc, or the caller would not get on.
			if size > self.settings.limits.call && !items.is_empty() {
				more = true;
				break;
			}
			items.push( doc );
			last = Some( place );
		}
		let next = last.filter( |_| more ).map( |last| query.cursor( last ) ).unwrap_or_default();
		let parts = [ ( "items" , Json::List( items ) ) , ( "next" , next.into() ) ];
		Ok( Json::object( parts.into_iter().chain( found.extras ) ) )
	}
}

/// Gives every doc of a collection in the order of the UUIDs, also those that are deleted
/// or someone else's.
fn all_docs( tx: &Tx , collection: Uuid ) -> Result<Vec<( Uuid , Meta )>> {
	let prefix = collection.as_bytes();
	let found = tx.list::<Meta>( DOC_META , prefix , None , usize::MAX )?;
	found.into_iter()
		.map( |( at , meta )| Ok( ( Uuid::from_slice( &at[ prefix.len().. ] )? , meta ) ) )
		.collect()
}

fn has_record( meta: &Meta ) -> bool {
	!meta.deleted
}

/// Reads the index records of a collection. There are none if one is missing or was made
/// for other fields.
fn load( tx: &Tx , collection: &Collection ) -> Result<Option<Entries<Meta>>> {
	let mut entries = Entries::new();
	for ( doc , meta ) in all_docs( tx , collection.id )? {
		if !has_record( &meta ) {
			continue;
		}
		match tx.get::<Record>( DOC_INDEX , &doc_place( collection.id , doc ) )? {
			Some( record ) if record.is_for( &collection.indexes ) => {
				entries.insert( doc , record.open( meta )? );
			}
			_ => return Ok( None ) ,
		}
	}
	Ok( Some( entries ) )
}

/// Makes the index records that the settings ask for. Every later write keeps them so.
fn make_again( instance: &Instance , collection: &Collection ) -> Result<()> {
	let mut after: Option<Vec<u8>> = None;
	loop {
		// Other writers get their turn in between.
		let last = instance.database.update( |tx| {
			let prefix = collection.id.as_bytes();
			let found = tx.list::<Meta>( DOC_META , prefix , after.as_deref() , STEP )?;
			for ( at , meta ) in &found {
				let old: Option<Record> = tx.get( DOC_INDEX , at )?;
				if has_record( meta ) && !old.is_some_and( |old| old.is_for( &collection.indexes ) ) {
					let doc = Uuid::from_slice( &at[ prefix.len().. ] )?;
					let data = read_data( tx , instance , collection.id , doc , meta )?;
					tx.put( DOC_INDEX , at , &collection.indexes.record( &data ) )?;
				}
			}
			Ok( found.last().filter( |_| found.len() == STEP ).map( |( at , _ )| at.clone() ) )
		} )?;
		if last.is_none() {
			return Ok( () );
		}
		after = last;
	}
}
