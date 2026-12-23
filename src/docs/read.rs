use std::collections::HashSet;

use anyhow::{ Context as _ , Result };

use super::fields::{ pick , read_chosen };
use super::paths::Path;
use super::{ Docs , Meta , check_id , collection , doc_place , find , may , no_doc , read_data };
use crate::encryption::{ NotUuid , Uuid };
use crate::json::{ Json , Object };
use crate::people::Instance;
use crate::store::{ DOC_META , Tx };
use crate::wire::{ Access , Call , Caller , Failure , Input };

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
		let place = collection( reach , &instance , input , Access::Read )?.id;
		let chosen = read_chosen( input )?;
		let chosen = chosen.as_deref();
		let read = |tx: &Tx , id: &str| match find( tx , &instance , place , id )? {
			Some( ( doc , meta ) ) if may( reach.account , &meta , Access::Read ) => {
				if !opens( call , &meta ) {
					return Err( Failure::no_key( id ).into() );
				}
				show( tx , &instance , place , doc , &meta , chosen ).map( Some )
			}
			_ => Ok( None ) ,
		};

		let ids = match ( input.optional_text( "id" )? , input.optional_list( "ids" )? ) {
			( Some( id ) , None ) => {
				let id = check_id( "id" , id )?;
				let doc = instance.database.view( |tx| read( tx , id ) )?;
				return Ok( doc.ok_or_else( no_doc )? );
			}
			( None , Some( ids ) ) => read_ids( ids )? ,
			_ => return Err( Failure::bad_input( "id" , "Send either id or ids." ).into() ) ,
		};
		instance.database.view( |tx| {
			let ( mut items , mut missing ) = ( Vec::new() , Vec::new() );
			let mut size = 0;
			for id in ids {
				let Some( doc ) = read( tx , id )? else {
					missing.push( id.into() );
					continue;
				};
				size += size_of( &doc );
				if size > self.settings.limits.call {
					return Err( Failure::too_big( self.settings.limits.call , size ).into() );
				}
				items.push( doc );
			}
			let missing = Json::List( missing );
			Ok( Json::object( [ ( "items" , Json::List( items ) ) , ( "missing" , missing ) ] ) )
		} )
	}

	/// Gives one page of the docs of a collection, in the order of their UUIDs.
	pub( super ) fn list( &self , call: &Call , input: &Input ) -> Result<Json> {
		let reach = call.reach()?;
		let instance = self.instance( reach )?;
		let place = collection( reach , &instance , input , Access::Read )?.id;
		let chosen = read_chosen( input )?;
		let limit = match input.optional_number( "limit" )?.map( usize::try_from ) {
			None => USUAL ,
			Some( Ok( limit @ 1..=MOST ) ) => limit ,
			Some( _ ) => {
				let message = format!( "limit can be 1 to {MOST}." );
				return Err( Failure::bad_input( "limit" , &message ).into() );
			}
		};
		let mut after = match input.optional_text( "cursor" )? {
			None | Some( "" ) => None ,
			Some( cursor ) => {
				let doc = cursor.parse().map_err( |_: NotUuid| {
					Failure::bad_input( "cursor" , "That cursor is not good." )
				} )?;
				Some( doc_place( place , doc ) )
			}
		};

		instance.database.view( |tx| {
			let mut items = Vec::new();
			let mut size = 0;
			let mut last = None;
			let mut closed = 0;
			loop {
				let prefix = place.as_bytes();
				let found = tx.list::<Meta>( DOC_META , prefix , after.as_deref() , STEP )?;
				let end = found.len() < STEP;
				for ( at , meta ) in found {
					if may( reach.account , &meta , Access::Read ) {
						if items.len() == limit {
							return Ok( page( items , last , closed ) );
						}
						if !opens( call , &meta ) {
							closed += 1;
							after = Some( at );
							continue;
						}
						let uuid = Uuid::from_slice( &at[ prefix.len().. ] )?;
						let doc = show( tx , &instance , place , uuid , &meta , chosen.as_deref() )?;
						size += size_of( &doc );
						// A page has at least one doc, or the caller would not get on.
						if size > self.settings.limits.call && !items.is_empty() {
							return Ok( page( items , last , closed ) );
						}
						items.push( doc );
						last = Some( uuid );
					}
					after = Some( at );
				}
				if end {
					return Ok( page( items , None , closed ) );
				}
			}
		} )
	}
}

/// `last` is the last doc of a page with more after it.
fn page( items: Vec<Json> , last: Option<Uuid> , closed: u64 ) -> Json {
	let next = last.map( |doc| doc.to_string() ).unwrap_or_default();
	let parts = [ ( "items" , Json::List( items ) ) , ( "next" , next.into() ) ];
	Json::object( parts.into_iter().chain( say_closed( closed ) ) )
}

/// Whether the answer can have a doc in it. The shell opens those that the host cannot, and
/// a lambda has no way to.
fn opens( call: &Call , meta: &Meta ) -> bool {
	meta.sealed.is_none() || matches!( call.caller , Caller::Page( _ ) )
}

/// Tells how many docs an answer leaves out because the host cannot open them.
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

/// Makes a doc as a caller sees it, with only the chosen fields if there are any. One that
/// the host cannot open is as it was saved.
pub( super ) fn show(
	tx: &Tx ,
	instance: &Instance ,
	collection: Uuid ,
	doc: Uuid ,
	meta: &Meta ,
	chosen: Option<&[ Path ]> ,
) -> Result<Json> {
	let mut shown = describe( meta , doc );
	if let Some( sealed ) = &meta.sealed {
		let body = tx.body( &doc_place( collection , doc ) )?.context( "a doc has no body" )?;
		shown.insert( "sealed".to_owned() , sealed.show( meta , &body ) );
		return Ok( Json::Object( shown ) );
	}
	let mut data = read_data( tx , instance , collection , doc , meta )?;
	if let Some( chosen ) = chosen {
		data = pick( &data , chosen );
	}
	shown.insert( "data".to_owned() , Json::Object( data ) );
	Ok( Json::Object( shown ) )
}

/// Gives all that is known of a doc but what is in it.
pub( super ) fn describe( meta: &Meta , doc: Uuid ) -> Object {
	[
		( "id" , meta.id.as_str().into() ) ,
		( "uuid" , doc.into() ) ,
		( "revision" , meta.revision.into() ) ,
		( "mode" , meta.mode.as_str().into() ) ,
		( "owner" , meta.owner.into() ) ,
		( "created_at" , meta.created_at.into() ) ,
		( "changed_at" , meta.changed_at.into() ) ,
	]
	.map( |( name , value ): ( &str , Json )| ( name.to_owned() , value ) )
	.into()
}
