//! Merges two groups and takes them apart. A browser of whoever manages both puts the docs of one
//! under the other, because nothing else can open them. The host says which those are.

use anyhow::Result;

use super::sharing::read_id;
use super::{ Docs , Meta , doc_place };
use crate::encryption::Uuid;
use crate::json::Json;
use crate::lists::{ self , Sight };
use crate::store::{ DOC_META , Tx };
use crate::wire::{ Call , Failure , Input };

/// How many docs one answer has.
const AT_ONCE: usize = 50;

/// Those of some docs that are under a list and not in the trash, with the ID of each.
fn here( tx: &Tx , docs: Vec<( Uuid , Uuid )> , list: Uuid ) -> Result<Vec<( Uuid , Uuid , String )>> {
	let mut found = Vec::new();
	for ( collection , doc ) in docs {
		if let Some( meta ) = tx.get::<Meta>( DOC_META , &doc_place( collection , doc ) )?
			&& meta.gone.is_none()
			&& meta.list.is_some_and( |under| under.list == list )
		{
			found.push( ( collection , doc , meta.id ) );
		}
	}
	Ok( found )
}

/// The docs that still have to go to the other group.
fn due( tx: &Tx , from: Uuid , one: &lists::Joined ) -> Result<Vec<( Uuid , Uuid , String )>> {
	if one.is_parting {
		here( tx , lists::docs_from( tx , from )? , one.into )
	} else {
		here( tx , lists::docs_under( tx , from )? , from )
	}
}

impl Docs {
	pub( super ) fn join_groups( &self , call: &Call , input: &Input ) -> Result<Json> {
		let reach = call.reach()?;
		let instance = self.instance( reach )?;
		let ( from , into ) = ( read_id( input , "id" )? , read_id( input , "into" )? );
		instance.database.update( |tx| lists::join( tx , reach.account , from , into ) )?;
		Ok( Json::Null )
	}

	/// The groups that can be taken apart, or with `id` what a merge of that one would bring.
	pub( super ) fn joined_groups( &self , call: &Call , input: &Input ) -> Result<Json> {
		let reach = call.reach()?;
		let instance = self.instance( reach )?;
		if input.value( "id" ).is_some() {
			let id = read_id( input , "id" )?;
			return instance.database.view( |tx| {
				let may = Sight::new( tx , reach.account ).in_list( id )?;
				if !may.is_some_and( |own| own.manages ) {
					return Err( Failure::not_found( "There is no such group." ).into() );
				}
				let docs = here( tx , lists::docs_under( tx , id )? , id )?.len() as u64;
				let shared = lists::count_with( tx , id )?;
				Ok( Json::object( [ ( "docs" , docs.into() ) , ( "shared" , shared.into() ) ] ) )
			});
		}
		instance.database.view( |tx| {
			let mut items = Vec::new();
			for ( id , name , one ) in lists::joined_of( &Sight::new( tx , reach.account ) )? {
				items.push( Json::object( [
					( "id" , id.into() ) ,
					( "name" , name.into() ) ,
					( "into" , one.into.into() ) ,
					( "at" , one.at.into() ) ,
					( "before" , one.before.into() ) ,
					( "is_parting" , one.is_parting.into() ) ,
					( "left" , ( due( tx , id , &one )?.len() as u64 ).into() ) ,
				]));
			}
			Ok( Json::object( [ ( "items" , Json::List( items ) ) ] ) )
		})
	}

	/// Gives some of the docs that a browser still has to move, and remembers where they are from.
	pub( super ) fn join_due( &self , call: &Call , input: &Input ) -> Result<Json> {
		let reach = call.reach()?;
		let instance = self.instance( reach )?;
		let from = read_id( input , "id" )?;
		let ( found , left ) = instance.database.update( |tx| {
			let one = lists::read_joined( &Sight::new( tx , reach.account ) , from )?;
			let mut found = due( tx , from , &one )?;
			let left = found.len() as u64;
			found.truncate( AT_ONCE );
			if !one.is_parting {
				let places: Vec<_> =
					found.iter().map( |( collection , doc , _ )| ( *collection , *doc ) ).collect();
				lists::note_docs( tx , from , &places )?;
			}
			Ok( ( found , left ) )
		})?;
		let items = found.into_iter().map( |( collection , _ , id )| {
			Json::object( [ ( "collection" , collection.into() ) , ( "id" , id.into() ) ] )
		});
		let parts = [ ( "items" , Json::List( items.collect() ) ) , ( "left" , left.into() ) ];
		Ok( Json::object( parts ) )
	}

	pub( super ) fn part_groups( &self , call: &Call , input: &Input ) -> Result<Json> {
		let reach = call.reach()?;
		let instance = self.instance( reach )?;
		let from = read_id( input , "id" )?;
		instance.database.update( |tx| lists::part( tx , reach.account , from ) )?;
		Ok( Json::Null )
	}

	/// Ends that, once every doc is back.
	pub( super ) fn parted_groups( &self , call: &Call , input: &Input ) -> Result<Json> {
		let reach = call.reach()?;
		let instance = self.instance( reach )?;
		let from = read_id( input , "id" )?;
		instance.database.update( |tx| {
			let one = lists::read_joined( &Sight::new( tx , reach.account ) , from )?;
			if !one.is_parting || !due( tx , from , &one )?.is_empty() {
				return Err( Failure::other_outcome().into() );
			}
			lists::forget_joined( tx , from )
		})?;
		Ok( Json::Null )
	}
}
