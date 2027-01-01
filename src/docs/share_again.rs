//! Docs that somebody shared one by one and took along to another instance. There they are only
//! theirs at first. This keeps who had each of them, so that their browser can share it again with
//! those who are there too. The host names them, so the person is asked first.

use std::collections::BTreeSet;

use anyhow::Result;
use jiff::Timestamp;
use serde::{ Deserialize , Serialize };

use super::sharing::read_id;
use super::{ Docs , Meta , carrying , doc_place };
use crate::carry;
use crate::encryption::Uuid;
use crate::json::Json;
use crate::lists::text::{ Can , Kind , Who };
use crate::lists::{ self , Sight };
use crate::people::People;
use crate::store::{ DOC_META , SHARED_BEFORE , Tx , WriteTx };
use crate::wire::{ Call , Input };

/// How many docs one answer has.
const AT_ONCE: usize = 1000;

/// Who had a doc in the place that it came from.
#[ derive( Clone , Debug , Serialize , Deserialize ) ]
struct Before {
	collection: Uuid ,
	members: Vec<Had> ,
}

#[ derive( Clone , Debug , Serialize , Deserialize ) ]
struct Had {
	is_group: bool ,
	id: Uuid ,
	can: Can ,
	manages: bool ,
	until: Option<Timestamp> ,
}

fn place_of( account: Uuid , doc: Uuid ) -> Vec<u8> {
	[ account.as_bytes() , doc.as_bytes() ].concat()
}

/// Notes who was on the list of a doc that goes along with its owner.
pub( super ) fn note(
	from: &Tx ,
	out: &WriteTx ,
	( owner , collection , doc ): ( Uuid , Uuid , Uuid ) ,
	list: Uuid ,
) -> Result<()> {
	let Some( ( _ , list ) ) = lists::find( from , list )? else { return Ok( () ) };
	let members = list.members.iter().filter_map( |one| {
		let who = one.who()?;
		Some( Had {
			is_group: matches!( who , Who::Group( _ ) ) ,
			id: who.id() ,
			can: one.can ,
			manages: one.manages ,
			until: one.until ,
		})
	});
	let before = Before { collection , members: members.collect() };
	out.replace( SHARED_BEFORE , &place_of( owner , doc ) , &before )
}

impl Docs {
	/// The docs of an account that it can share again, each with those of before who are here.
	pub( super ) fn shared_before( &self , call: &Call , _: &Input ) -> Result<Json> {
		let reach = call.reach()?;
		let instance = self.instance( reach )?;
		let now = Timestamp::now();
		instance.database.view( |tx| {
			let mut items = Vec::new();
			let sight = Sight::new( tx , reach.account );
			for ( place , before ) in
				tx.list::<Before>( SHARED_BEFORE , reach.account.as_bytes() , None , usize::MAX )?
			{
				if items.len() == AT_ONCE {
					break;
				}
				let doc = Uuid::from_slice( &place[ 16.. ] )?;
				let Some( meta ) =
					tx.get::<Meta>( DOC_META , &doc_place( before.collection , doc ) )?
				else {
					continue;
				};
				if meta.owner != reach.account || meta.list.is_some() || meta.gone.is_some() {
					continue;
				}
				if let Some( id ) = meta.arriving
					&& !carrying::counts( tx , id )?
				{
					continue;
				}
				let ( mut members , mut seen ) = ( Vec::new() , BTreeSet::new() );
				for one in &before.members {
					if one.until.is_some_and( |until| until <= now ) {
						continue;
					}
					let Some( id ) = self.now_of( &sight , ( reach.account , instance.id ) , one )?
					else {
						continue;
					};
					if !seen.insert( id ) {
						continue;
					}
					members.push( Json::object( [
						( if one.is_group { "group" } else { "account" } , id.into() ) ,
						( "can" , one.can.as_str().into() ) ,
						( "manages" , one.manages.into() ) ,
						( "until" , one.until.into() ) ,
					]));
				}
				if !members.is_empty() {
					items.push( Json::object( [
						( "collection" , before.collection.into() ) ,
						( "uuid" , doc.into() ) ,
						( "id" , meta.id.into() ) ,
						( "members" , Json::List( members ) ) ,
					]));
				}
			}
			Ok( Json::object( [ ( "items" , Json::List( items ) ) ] ) )
		})
	}

	/// What somebody of before is in this instance now, if they are here.
	fn now_of(
		&self ,
		sight: &Sight ,
		( account , instance ): ( Uuid , Uuid ) ,
		one: &Had ,
	) -> Result<Option<Uuid>> {
		let host = self.people.database();
		if !one.is_group {
			let there = host.view( |tx| People::there_of( tx , one.id , instance ) )?;
			return Ok( there.filter( |id| *id != account ) );
		}
		let Some( id ) = host.view( |tx| carry::newest_of( tx , one.id ) )? else { return Ok( None ) };
		let is_here = lists::find( sight.tx , id )?
			.is_some_and( |( head , list )| head.gone.is_none() && list.kind == Kind::Group );
		Ok( ( is_here && sight.in_list( id )?.is_some() ).then_some( id ) )
	}

	/// Forgets who had a doc, once it is shared again or the person does not want that.
	pub( super ) fn forget_before( &self , call: &Call , input: &Input ) -> Result<Json> {
		let reach = call.reach()?;
		let doc = read_id( input , "uuid" )?;
		let instance = self.instance( reach )?;
		instance.database.update( |tx| tx.delete( SHARED_BEFORE , &place_of( reach.account , doc ) ) )?;
		Ok( Json::Null )
	}
}
