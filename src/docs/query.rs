use anyhow::Result;

use super::fields::read_chosen;
use super::paths::Path;
use super::read::{ STEP , say_closed , size_of };
use super::reader::Reader;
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
		let shows = |reader: &Reader , found , closed| {
			let page = self.page( reader , &query , found , chosen.as_deref() )?;
			Ok( Json::object( page.into_iter().chain( say_closed( closed ) ) ) )
		};
		let used = query.fields();
		let unknown = used.iter().find( |field| !collection.indexes.has( field ) );

		if collection.indexes.is_empty() || unknown.is_some() {
			return instance.database.view( |tx| {
				let mut docs = all_docs( tx , collection.id )?;
				docs.retain( |( _ , meta )| may( reach.account , meta , Access::Read ) );
				if let Some( field ) = unknown
					&& docs.len() > MOST_OPENED
				{
					return Err( Failure::needs_index( &field.to_string() ).into() );
				}
				let ( mut run , mut closed ) = ( query.start() , 0 );
				let reader = Reader::new( tx , &instance , collection.id , call );
				for ( doc , meta ) in docs {
					let data = if unknown.is_some() || meta.sealed.is_some() {
						reader.data( doc , &meta )?
					} else {
						Some( Object::new() )
					};
					match data {
						Some( data ) => run.take( doc , &data )? ,
						None => closed += 1 ,
					}
				}
				shows( &reader , run.finish() , closed )
			} );
		}
		loop {
			let load = |tx: &Tx| load( tx , &collection );
			let work = |tx: &Tx , entries: &Entries<Meta>| {
				let reader = Reader::new( tx , &instance , collection.id , call );
				let mut run = query.start();
				for ( doc , entry ) in entries {
					if may( reach.account , &entry.about , Access::Read ) {
						run.take( *doc , &Indexed { fields: &collection.indexes , entry } )?;
					}
				}
				let mut closed = 0;
				if Collection::state( tx , collection.id )?.has_sealed {
					for ( doc , meta ) in all_docs( tx , collection.id )? {
						if has_record( &meta ) || !may( reach.account , &meta , Access::Read ) {
							continue;
						}
						match reader.data( doc , &meta )? {
							Some( data ) => run.take( doc , &data )? ,
							None => closed += 1 ,
						}
					}
				}
				shows( &reader , run.finish() , closed )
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
		reader: &Reader ,
		query: &Query ,
		found: Found ,
		chosen: Option<&[ Path ]> ,
	) -> Result<Vec<( &'static str , Json )>> {
		let ( mut items , mut size ) = ( Vec::new() , 0 );
		let mut last = None;
		let mut more = found.more;
		for place in &found.places {
			let at = doc_place( reader.collection , place.doc );
			let meta: Meta = reader.tx.get( DOC_META , &at )?.expect( "it was just found" );
			let doc = reader.show( place.doc , &meta , chosen )?.expect( "it was just open" );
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
		Ok( parts.into_iter().chain( found.extras ).collect() )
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

/// Whether the host can find a doc by what is in it.
fn has_record( meta: &Meta ) -> bool {
	!meta.deleted && meta.sealed.is_none()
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
