use anyhow::{ Context as _ , Result };

use super::fields::read_chosen;
use super::past::Past;
use super::read::{ STEP , say_closed , size_of };
use super::reader::Reader;
use super::{
	Clock , Docs , LONGEST_WAIT , Meta , collection , doc_place , may_read , read_data , sight_in ,
};
use crate::collections::Collection;
use crate::encryption::Uuid;
use crate::indexes::{ Entries , Indexed , Load , Record };
use crate::json::{ Json , Object };
use crate::people::Instance;
use crate::query::{ Found , Query , Run };
use crate::room::{ Asker , Held , Share };
use crate::store::{ DOC_INDEX , DOC_META , Tx };
use crate::wire::{ Access , Call , Failure , Input , Kind };

/// How many docs one query can open.
const MOST_OPENED: usize = 10_000;

impl Docs {
	/// Finds docs of one collection by what is in them.
	pub( super ) fn query( &self , call: &Call , input: &Input ) -> Result<Json> {
		let reach = call.reach()?;
		let asker = reach.asker();
		let _turn = self.turns.take( asker , LONGEST_WAIT ).map_err( |_| Failure::no_room() )?;
		let instance = self.instance( reach )?;
		let collection = collection( reach , &instance , input , Access::Read )?;
		let chosen = read_chosen( input )?;
		let query = Query::read( input , &collection.indexes.text )?;
		let shows = |reader: &Reader , found , closed| {
			let show = |doc , meta: &Meta| reader.show( doc , meta , chosen.as_deref() );
			let page = self.page( call , reader , &query , found , show )?;
			Ok( Json::object( page.into_iter().chain( say_closed( closed ) ) ) )
		};
		if call.caller.kind() == Kind::Page && input.value( "at" ).is_some() {
			// No index knows how it was, so each doc is opened.
			return instance.database.view( |tx| {
				let past = Past::read( tx , &instance , &collection , call , input , &self.looks )?;
				let past = past.context( "a page asked for it" )?;
				let ( mut run , mut count , clock ) = ( query.start() , 0 , self.clock() );
				each_doc( tx , collection.id , |doc , meta| {
					count += 1;
					if count > MOST_OPENED {
						return Err( Failure::too_big( MOST_OPENED as u64 , count as u64 ).into() );
					}
					if clock.is_over() {
						return Err( Failure::timed_out().into() );
					}
					if let Some( ( _ , data , _held ) ) = past.state( doc , &meta )? {
						run.take( doc , &data )?;
					}
					Ok( () )
				})?;
				let show = |doc , meta: &Meta| past.show( doc , meta , chosen.as_deref() );
				let reader = Reader::new( tx , &instance , &collection , call )?;
				let page = self.page( call , &reader , &query , run.finish() , show )?;
				Ok( Json::object( page ) )
			});
		}
		let used = query.fields();
		let unknown = used.iter().find( |field| !collection.indexes.has( field ) );

		// Runs it over the docs themselves.
		let scan = |tx: &Tx| {
			let ( mut run , mut closed ) = ( query.start() , 0 );
			let reader = Reader::new( tx , &instance , &collection , call )?;
			let sight = sight_in( tx , reach , &collection );
			each_doc( tx , collection.id , |doc , meta| {
				if !may_read( &sight , &collection , &meta )? {
					return Ok( () );
				}
				let data = if !used.is_empty() || meta.sealed.is_some() {
					reader.data( doc , &meta )?
				} else {
					Some( ( Object::new() , Held::of( Share::Answers ) ) )
				};
				match data {
					Some( ( data , _held ) ) => run.take( doc , &data )? ,
					None => closed += 1 ,
				}
				Ok( () )
			})?;
			shows( &reader , run.finish() , closed )
		};

		if collection.indexes.is_empty() || unknown.is_some() {
			return instance.database.view( |tx| {
				if let Some( field ) = unknown {
					let ( mut count , sight ) = ( 0 , sight_in( tx , reach , &collection ) );
					each_doc( tx , collection.id , |_ , meta| {
						count += usize::from( may_read( &sight , &collection , &meta )? );
						Ok( () )
					})?;
					if count > MOST_OPENED {
						return Err( Failure::needs_index( &field.to_string() ).into() );
					}
				}
				scan( tx )
			});
		}
		loop {
			let load = |tx: &Tx , most: u64| load( tx , &collection , most );
			let look = |tx: &Tx , entries: &Entries<Meta>| {
				let ( mut run , sight ) = ( query.start() , sight_in( tx , reach , &collection ) );
				for ( doc , entry ) in entries {
					if may_read( &sight , &collection , &entry.about )? {
						run.take( *doc , &Indexed { fields: &collection.indexes , entry } )?;
					}
				}
				Ok( run )
			};
			let finish = |tx: &Tx , run: Option<Run>| {
				let Some( mut run ) = run else { return scan( tx ) };
				let reader = Reader::new( tx , &instance , &collection , call )?;
				let ( mut closed , sight ) = ( 0 , sight_in( tx , reach , &collection ) );
				if Collection::state( tx , collection.id )?.has_sealed {
					each_doc( tx , collection.id , |doc , meta| {
						if has_record( &meta ) || !may_read( &sight , &collection , &meta )? {
							return Ok( () );
						}
						match reader.data( doc , &meta )? {
							Some( ( data , _held ) ) => run.take( doc , &data )? ,
							None => closed += 1 ,
						}
						Ok( () )
					})?;
				}
				shows( &reader , run.finish() , closed )
			};
			if let Some( answer ) =
				self.indexes.read( collection.stamp , &instance.database , load , look , finish )?
			{
				return Ok( answer );
			}
			make_again( &instance , &collection , asker , || self.clock() )?;
		}
	}

	/// Opens the docs that were found, as many as fit in one answer.
	fn page(
		&self ,
		call: &Call ,
		reader: &Reader ,
		query: &Query ,
		found: Found ,
		show: impl Fn( Uuid , &Meta ) -> Result<Option<Json>> ,
	) -> Result<Vec<( &'static str , Json )>> {
		let ( mut items , mut size ) = ( Vec::new() , 0 );
		for ( _ , extra ) in &found.extras {
			let own = size_of( extra );
			size += own;
			call.hold( extra , own )?;
		}
		if size > self.settings.limits.call {
			return Err( Failure::too_big( self.settings.limits.call , size ).into() );
		}
		let mut last = None;
		let mut more = found.more;
		let clock = self.clock();
		for place in &found.places {
			if !items.is_empty() && clock.is_over() {
				more = true;
				break;
			}
			let at = doc_place( reader.collection , place.doc );
			let meta: Meta = reader.tx.get( DOC_META , &at )?.expect( "it was just found" );
			let doc = show( place.doc , &meta )?.expect( "it was just open" );
			let own = size_of( &doc );
			size += own;
			// A page has at least one doc, or the caller would not get on.
			if size > self.settings.limits.call && !items.is_empty() {
				more = true;
				break;
			}
			call.hold( &doc , own )?;
			items.push( doc );
			last = Some( place );
		}
		let next = last.filter( |_| more ).map( |last| query.cursor( last ) ).unwrap_or_default();
		let next = Json::from( next );
		call.hold( &next , size_of( &next ) )?;
		let parts = [ ( "items" , Json::List( items ) ) , ( "next" , next ) ];
		Ok( parts.into_iter().chain( found.extras ).collect() )
	}
}

/// Goes through every doc of a collection in the order of the UUIDs, also those that are
/// deleted or someone else's. Only a few of them are in memory at a time.
pub( super ) fn each_doc(
	tx: &Tx ,
	collection: Uuid ,
	mut work: impl FnMut( Uuid , Meta ) -> Result<()> ,
) -> Result<()> {
	let prefix = collection.as_bytes();
	let mut after: Option<Vec<u8>> = None;
	loop {
		let found = tx.list::<Meta>( DOC_META , prefix , after.as_deref() , STEP )?;
		let is_last = found.len() < STEP;
		for ( at , meta ) in found {
			work( Uuid::from_slice( &at[ prefix.len().. ] )? , meta )?;
			after = Some( at );
		}
		if is_last {
			return Ok( () );
		}
	}
}

/// Whether the host can find a doc by what is in it.
fn has_record( meta: &Meta ) -> bool {
	meta.gone.is_none() && meta.sealed.is_none()
}

/// Reads the index records of a collection, as long as they take no more than `most` bytes.
/// Some are missing if one is not there or was made for other fields.
fn load( tx: &Tx , collection: &Collection , most: u64 ) -> Result<Load<Meta>> {
	let ( mut entries , mut size , mut is_missing ) = ( Entries::new() , 0 , false );
	each_doc( tx , collection.id , |doc , meta| {
		if is_missing || size > most || !has_record( &meta ) {
			return Ok( () );
		}
		match tx.get::<Record>( DOC_INDEX , &doc_place( collection.id , doc ) )? {
			Some( record ) if record.is_for( &collection.indexes ) => {
				let entry = record.open( meta )?;
				size += entry.size();
				entries.insert( doc , entry );
			}
			_ => is_missing = true ,
		}
		Ok( () )
	})?;
	Ok( match ( is_missing , size > most ) {
		( true , _ ) => Load::Missing ,
		( _ , true ) => Load::TooLarge ,
		_ => Load::Entries( entries ) ,
	})
}

/// Makes the index records that the settings ask for. Every later write keeps them so.
fn make_again(
	instance: &Instance ,
	collection: &Collection ,
	asker: Asker ,
	clock: impl Fn() -> Clock ,
) -> Result<()> {
	let mut after: Option<Vec<u8>> = None;
	loop {
		// Whoever waits to save comes in between.
		let turn = instance.database.turn( asker , LONGEST_WAIT ).ok_or_else( Failure::no_room )?;
		let last = instance.database.update( |tx| {
			let prefix = collection.id.as_bytes();
			let found = tx.list::<Meta>( DOC_META , prefix , after.as_deref() , STEP )?;
			let clock = clock();
			for ( at , meta ) in &found {
				let old: Option<Record> = tx.get( DOC_INDEX , at )?;
				if has_record( meta ) && !old.is_some_and( |old| old.is_for( &collection.indexes ) ) {
					let doc = Uuid::from_slice( &at[ prefix.len().. ] )?;
					let ( data , _held ) = read_data( tx , instance , collection.id , doc , meta )?;
					tx.replace( DOC_INDEX , at , &collection.indexes.record( &data ) )?;
					if clock.is_over() {
						return Ok( Some( at.clone() ) );
					}
				}
			}
			Ok( found.last().filter( |_| found.len() == STEP ).map( |( at , _ )| at.clone() ) )
		})?;
		drop( turn );
		if last.is_none() {
			return Ok( () );
		}
		after = last;
	}
}
