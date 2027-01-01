//! Accounts that were merged into another one of the same instance. Lists go on naming the one that
//! went, and whoever has the one that stays is on them in its place. So a merge changes no list,
//! nobody else has to do anything for it, and taking it apart leaves everything as it was.

use std::collections::{ BTreeMap , BTreeSet };

use anyhow::Result;
use serde::{ Deserialize , Serialize };

use super::Sight;
use super::store::{ JOINED , Reaches , pair };
use super::text::{ List , Who };
use crate::encryption::Uuid;
use crate::json::Json;
use crate::store::{ LIST_NUMBERS , LISTS_OF , STANDS , Tx , WriteTx };

/// Who stands for an account that was merged.
#[ derive( Clone , Copy , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
pub( crate ) struct Stands {
	pub into: Uuid ,
	/// Whether they have the greater right where both are on one list, and not the lesser one.
	#[ serde( default , skip_serializing_if = "std::ops::Not::not" ) ]
	pub takes_more: bool ,
	/// How often somebody had come to a list when this began or ended. Browsers that know less begin
	/// anew, because they hear of everything from the other account only now.
	#[ serde( default ) ]
	pub at: u64 ,
	/// Whether the merge was taken apart. What was signed until then still counts.
	#[ serde( default , skip_serializing_if = "std::ops::Not::not" ) ]
	pub is_over: bool ,
	/// The account into which it was merged before that one was merged too. It goes back to that one
	/// when the later merge is taken apart.
	#[ serde( default , skip_serializing_if = "Option::is_none" ) ]
	pub via: Option<Uuid> ,
}

/// The place of a merge: the account that went, and the one that stays. One that is taken apart can go
/// into another one afterwards, and what was signed meanwhile still counts.
fn place_of( from: Uuid , into: Uuid ) -> Vec<u8> {
	[ from.as_bytes() , into.as_bytes() ].concat()
}

/// Every one of an instance. There are few, and mostly none.
pub( super ) fn all( tx: &Tx ) -> Result<Vec<( Uuid , Stands )>> {
	let found = tx.all::<Stands>( STANDS )?.into_iter();
	found.map( |( place , one )| Ok( ( Uuid::from_slice( &place[ ..16 ] )? , one ) ) ).collect()
}

/// The accounts that one stands for now, and whether it has the greater right there.
pub( crate ) fn behind( tx: &Tx , account: Uuid ) -> Result<Vec<( Uuid , bool )>> {
	let found = all( tx )?.into_iter().filter( |( _ , one )| one.into == account && !one.is_over );
	Ok( found.map( |( id , one )| ( id , one.takes_more ) ).collect() )
}

/// The accounts for which this one stands or stood, for a browser that checks what was signed about it.
pub( crate ) fn show( tx: &Tx , account: Uuid ) -> Result<Vec<Json>> {
	let found = all( tx )?.into_iter().filter( |( _ , one )| one.into == account );
	let shown = found.map( |( id , one )| {
		Json::object( [
			( "account" , id.into() ) ,
			( "takes_more" , one.takes_more.into() ) ,
			( "is_over" , one.is_over.into() ) ,
		])
	});
	Ok( shown.collect() )
}

/// The accounts for which another one stands now, each with that one.
pub( crate ) fn merged( tx: &Tx ) -> Result<BTreeMap<Uuid , Uuid>> {
	let found = all( tx )?.into_iter().filter( |( _ , one )| !one.is_over );
	Ok( found.map( |( id , one )| ( id , one.into ) ).collect() )
}

/// An account with all that it stands for, itself first.
pub( crate ) fn with_behind( tx: &Tx , account: Uuid ) -> Result<Vec<Uuid>> {
	let more = behind( tx , account )?.into_iter().map( |( id , _ )| id );
	Ok( std::iter::once( account ).chain( more ).collect() )
}

/// What a browser of an account has to know at least, or it begins anew.
pub( crate ) fn since( tx: &Tx , account: Uuid ) -> Result<u64> {
	let found = all( tx )?.into_iter().filter( |( _ , one )| one.into == account );
	Ok( found.map( |( _ , one )| one.at ).max().unwrap_or( 0 ) )
}

/// The accounts that stand for some now, which mostly are the same.
pub( crate ) fn fronts( tx: &Tx , accounts: BTreeSet<Uuid> ) -> Result<BTreeSet<Uuid>> {
	let all = all( tx )?;
	let front = |id: Uuid| {
		let found = all.iter().find( |( one , stands )| *one == id && !stands.is_over );
		found.map_or( id , |( _ , stands )| stands.into )
	};
	Ok( accounts.into_iter().map( front ).collect() )
}

/// As whom an account changes a list: as the one that manages it, or else as one that is on it. It is
/// the account itself if none of them is. `ever` counts merges that were taken apart.
pub( super ) fn acts_as( tx: &Tx , list: &List , account: Uuid , ever: bool ) -> Result<Uuid> {
	if list.is_managed_by( account ) {
		return Ok( account );
	}
	let found = all( tx )?.into_iter().filter( |( _ , one )| one.into == account );
	let found: Vec<_> = found.filter( |( _ , one )| ever || !one.is_over ).map( |( id , _ )| id ).collect();
	if let Some( manager ) = found.iter().find( |id| list.is_managed_by( **id ) ) {
		return Ok( *manager );
	}
	if list.has( account ) {
		return Ok( account );
	}
	let on = found.iter().find( |id| list.is_on( Who::Account( **id ) ) );
	Ok( on.copied().unwrap_or( account ) )
}

/// Whether an account gets to a list under its own name.
pub( crate ) fn gets_to( tx: &Tx , account: Uuid , list: Uuid ) -> Result<bool> {
	Ok( tx.get::<Reaches>( LISTS_OF , &pair( account , list ) )?.is_some() )
}

/// The lists on which two accounts are with different rights.
pub( crate ) fn clashes( tx: &Tx , one: Uuid , other: Uuid ) -> Result<Vec<Uuid>> {
	let ( first , second ) = ( Sight::new( tx , one ) , Sight::new( tx , other ) );
	let mut found = Vec::new();
	for ( _ , id ) in super::feed::alone( tx , one )? {
		if let ( Some( a ) , Some( b ) ) = ( first.in_list( id )? , second.in_list( id )? )
			&& a != b
		{
			found.push( id );
		}
	}
	found.sort_unstable();
	Ok( found )
}

/// Saves who stands for one from now on, with a number that no browser knows yet.
fn put( tx: &WriteTx , from: Uuid , one: Stands ) -> Result<()> {
	let at = tx.get::<u64>( LIST_NUMBERS , JOINED )?.unwrap_or( 0 ) + 1;
	tx.put( LIST_NUMBERS , JOINED , &at )?;
	tx.replace( STANDS , &place_of( from , one.into ) , &Stands { at , ..one } )
}

/// Has an account stand for another one, and for all that this one stood for. Doing it again changes
/// nothing.
pub( crate ) fn begin( tx: &WriteTx , from: Uuid , into: Uuid , takes_more: bool ) -> Result<()> {
	let all = all( tx )?;
	let mut now = all.iter().filter( |( _ , one )| !one.is_over );
	if now.any( |( id , one )| *id == from && one.into == into ) {
		return Ok( () );
	}
	for ( id , one ) in all.iter().filter( |( _ , one )| one.into == from && !one.is_over ) {
		put( tx , *id , Stands { is_over: true , ..*one } )?;
		put( tx , *id , Stands { into , via: Some( from ) , ..*one } )?;
	}
	put( tx , from , Stands { into , takes_more , at: 0 , is_over: false , via: None } )
}

/// Ends that. What came with the account goes back to it.
pub( crate ) fn end( tx: &WriteTx , from: Uuid , into: Uuid ) -> Result<()> {
	for ( id , one ) in all( tx )?.into_iter().filter( |( _ , one )| one.into == into && !one.is_over ) {
		if id == from || one.via == Some( from ) {
			put( tx , id , Stands { is_over: true , ..one } )?;
		}
		if one.via == Some( from ) {
			put( tx , id , Stands { into: from , via: None , ..one } )?;
		}
	}
	Ok( () )
}
