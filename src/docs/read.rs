use std::collections::HashSet;

use anyhow::Result;

use super::fields::read_chosen;
use super::past::Past;
use super::permits::Permits;
use super::reader::Reader;
use super::sealed::show_under;
use super::{
	Docs , Meta , check_id , collection , doc_place , find , may_read , no_doc , sight_in , written ,
};
use crate::encryption::{ NotUuid , Uuid };
use crate::json::{ Json , Object };
use crate::lists::Sight;
use crate::store::{ DOC_META , Tx };
use crate::wire::{ Access , Call , Failure , Input , Kind };

/// How many docs one call can ask for.
const MOST: usize = 500;
const USUAL: usize = 100;

/// How many docs `docs.list` looks at in one step. Not all have to be the caller's.
pub( super ) const STEP: usize = 200;

impl Docs {
	/// Gives one doc for an `id`, and those there are for `ids`.
	pub( super ) fn get( &self , call: &Call , input: &Input ) -> Result<Json> {
		let reach = call.reach()?;
		let instance = self.instance( reach )?;
		let collection = collection( reach , &instance , input , Access::Read )?;
		let chosen = read_chosen( input )?;
		let chosen = chosen.as_deref();
		let read = |tx: &Tx , sight: &Sight , id: &str| {
			let Some( ( doc , meta ) ) = find( tx , &instance , collection.id , id )? else {
				return Ok( None );
			};
			if !may_read( sight , &collection , &meta )? {
				return Ok( None );
			}
			let shown =
				Reader::new( tx , &instance , &collection , call )?.show( doc , &meta , chosen )?;
			let shown = shown.ok_or_else( || Failure::no_key( id ) )?;
			anyhow::Ok( Some( ( shown , meta ) ) )
		};

		let ids = match ( input.optional_text( "id" )? , input.optional_list( "ids" )? ) {
			( Some( id ) , None ) => {
				let id = check_id( "id" , id )?;
				let doc = instance.database.view( |tx| {
					let Some( past ) =
						Past::read( tx , &instance , &collection , call , input , &self.looks )?
					else {
						let sight = sight_in( tx , reach , &collection );
						return Ok( read( tx , &sight , id )?.map( |( doc , _ )| doc ) );
					};
					match past.find( &[ id ] )?.get( id ) {
						Some( docs ) => {
							let shown = past.show_one( docs , chosen , &self.clock() )?;
							Ok( shown.map( |( shown , _ )| shown ) )
						}
						None => Ok( None ) ,
					}
				})?;
				let doc = doc.ok_or_else( no_doc )?;
				call.hold( &doc , size_of( &doc ) )?;
				return Ok( doc );
			}
			( None , Some( ids ) ) => read_ids( ids )? ,
			_ => return Err( Failure::bad_input( "id" , "Send either id or ids." ).into() ) ,
		};
		instance.database.view( |tx| {
			let ( mut items , mut missing ) = ( Vec::new() , Vec::new() );
			let ( mut size , mut permits ) = ( 0 , Permits::default() );
			let ( clock , sight ) = ( self.clock() , sight_in( tx , reach , &collection ) );
			let past = Past::read( tx , &instance , &collection , call , input , &self.looks )?;
			let found = past.as_ref().map( |past| past.find( &ids ) ).transpose()?;
			let read = |id: &str| match ( &past , &found ) {
				( Some( past ) , Some( found ) ) => {
					let Some( docs ) = found.get( id ) else { return Ok( None ) };
					past.show_one( docs , chosen , &clock )
				}
				_ => read( tx , &sight , id ) ,
			};
			for ( index , id ) in ids.into_iter().enumerate() {
				if index > 0 && clock.is_over() {
					return Err( Failure::timed_out().into() );
				}
				let Some( ( doc , meta ) ) = read( id )? else {
					missing.push( id.into() );
					continue;
				};
				let own = size_of( &doc );
				size += own;
				if call.caller.kind() == Kind::Page {
					size += permits.add( tx , &meta )?;
				}
				if size > self.settings.limits.call {
					return Err( Failure::too_big( self.settings.limits.call , size ).into() );
				}
				call.hold( &doc , own )?;
				items.push( doc );
			}
			let parts = [ ( "items" , Json::List( items ) ) , ( "missing" , Json::List( missing ) ) ];
			Ok( Json::object( parts.into_iter().chain( permits.field( tx )? ) ) )
		})
	}

	/// Gives one page of the docs of a collection, in the order of their UUIDs.
	pub( super ) fn list( &self , call: &Call , input: &Input ) -> Result<Json> {
		let reach = call.reach()?;
		let instance = self.instance( reach )?;
		let collection = collection( reach , &instance , input , Access::Read )?;
		let place = collection.id;
		let ( chosen , limit ) = ( read_chosen( input )? , read_limit( input )? );
		let mut after = match input.optional_text( "cursor" )? {
			None | Some( "" ) => None ,
			Some( cursor ) => {
				let doc = cursor.parse().map_err( |_: NotUuid| {
					Failure::bad_input( "cursor" , "That cursor is not good." )
				})?;
				Some( doc_place( place , doc ) )
			}
		};

		instance.database.view( |tx| {
			let reader = Reader::new( tx , &instance , &collection , call )?;
			let past = Past::read( tx , &instance , &collection , call , input , &self.looks )?;
			let sight = sight_in( tx , reach , &collection );
			let mut items = Vec::new();
			let mut size = 0;
			let mut last = None;
			let mut closed = 0;
			let clock = self.clock();
			loop {
				let prefix = place.as_bytes();
				let found = tx.list::<Meta>( DOC_META , prefix , after.as_deref() , STEP )?;
				let end = found.len() < STEP;
				for ( at , meta ) in found {
					if past.is_some() || may_read( &sight , &collection , &meta )? {
						if items.len() == limit || last.is_some() && clock.is_over() {
							return Ok( page( items , last , closed ) );
						}
						let uuid = Uuid::from_slice( &at[ prefix.len().. ] )?;
						let shown = match &past {
							Some( past ) => past.show( uuid , &meta , chosen.as_deref() )? ,
							None => reader.show( uuid , &meta , chosen.as_deref() )? ,
						};
						if past.is_some() && shown.is_none() {
							( last , after ) = ( Some( uuid ) , Some( at ) );
							continue;
						}
						let Some( doc ) = shown else {
							closed += 1;
							// Or the next page would count it again.
							last = Some( uuid );
							after = Some( at );
							continue;
						};
						let own = size_of( &doc );
						size += own;
						// A page has at least one doc, or the caller would not get on.
						if size > self.settings.limits.call && !items.is_empty() {
							return Ok( page( items , last , closed ) );
						}
						call.hold( &doc , own )?;
						items.push( doc );
						last = Some( uuid );
					}
					after = Some( at );
				}
				if end {
					return Ok( page( items , None , closed ) );
				}
			}
		})
	}
}

/// Reads how many docs one page has at most.
pub( crate ) fn read_limit( input: &Input ) -> Result<usize , Failure> {
	match input.optional_number( "limit" )?.map( usize::try_from ) {
		None => Ok( USUAL ) ,
		Some( Ok( limit @ 1..=MOST ) ) => Ok( limit ) ,
		Some( _ ) => Err( Failure::bad_input( "limit" , &format!( "limit can be 1 to {MOST}." ) ) ) ,
	}
}

/// `last` is the last doc that a page with more after it looked at.
fn page( items: Vec<Json> , last: Option<Uuid> , closed: u64 ) -> Json {
	let next = last.map( |doc| doc.to_string() ).unwrap_or_default();
	let parts = [ ( "items" , Json::List( items ) ) , ( "next" , next.into() ) ];
	Json::object( parts.into_iter().chain( say_closed( closed ) ) )
}

/// Tells how many docs an answer leaves out because this call cannot open them.
pub( super ) fn say_closed( closed: u64 ) -> Option<( &'static str , Json )> {
	( closed > 0 ).then( || ( "closed" , closed.into() ) )
}

/// Reads the list of IDs. One that is there twice counts once.
fn read_ids( ids: &[ Json ] ) -> Result<Vec<&str> , Failure> {
	if ids.len() > MOST {
		return Err( Failure::bad_input( "ids" , &format!( "ids can have {MOST} at most." ) ) );
	}
	let mut seen = HashSet::new();
	let mut read = Vec::new();
	for id in ids {
		let Json::Text( id ) = id else {
			return Err( Failure::bad_input( "ids" , "ids must be a list of texts." ) );
		};
		if seen.insert( check_id( "ids" , id )? ) {
			read.push( id.as_str() );
		}
	}
	Ok( read )
}

pub( super ) fn size_of( doc: &Json ) -> u64 {
	doc.to_string().len() as u64
}

/// Gives all that is known of a doc but what is in it. `hides` leaves out whose it is. One of an
/// account that was merged is shown as of the one that stands for it, with the one that signed it.
pub( super ) fn describe(
	sight: &Sight ,
	meta: &Meta ,
	( collection , doc ): ( Uuid , Uuid ) ,
	hides: bool ,
) -> Result<Object> {
	let delete_at = meta.delete_at.map( |at| ( "delete_at".to_owned() , at.into() ) );
	let parts = [
		( "id" , meta.id.as_str().into() ) ,
		( "uuid" , doc.into() ) ,
		( "revision" , meta.revision.into() ) ,
		( "mode" , meta.mode.as_str().into() ) ,
		( "created_at" , meta.created_at.into() ) ,
		( "changed_at" , meta.changed_at.into() ) ,
	]
	.map( |( name , value ): ( &str , Json )| ( name.to_owned() , value ) );
	let list = meta.list.map( |under| ( "list".to_owned() , show_under( under ) ) );
	// Without a list only the one whose it is gets to see it.
	let is_shared = list.is_some();
	let whose = if is_shared { sight.front( meta.owner )? } else { sight.account };
	let owner = Some( ( "owner".to_owned() , whose.into() ) );
	let is_told = is_shared || meta.owner != whose;
	let by = is_told.then( || ( "by".to_owned() , meta.signer().into() ) );
	let side = meta.side.map( |side| ( "side".to_owned() , side.into() ) );
	let whose = owner.into_iter().chain( by ).chain( side ).filter( |_| !hides );
	let mut shown = parts.into_iter().chain( delete_at ).chain( list ).chain( whose ).collect();
	if meta.owner == collection {
		written::hide_people( &mut shown , meta , sight )?;
	}
	Ok( shown )
}
