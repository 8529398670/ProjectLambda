//! Why somebody cannot open a doc, for an admin who helps them. It asks what a real request asks.

use std::collections::BTreeSet;

use anyhow::Result;

use super::{ Collection , Meta , doc_place , find , is_there , knows };
use crate::encryption::Uuid;
use crate::keeping::trusted_now;
use crate::lists::text::Who;
use crate::lists::{ self , Sight };
use crate::people::Instance;
use crate::store::{ DOC_META , Tx };

/// The first rule that keeps somebody from a doc.
#[ derive( Clone , Copy , Debug , PartialEq , Eq ) ]
pub( crate ) enum Kept {
	InTrash ,
	NotShared ,
	ShareEnded ,
	/// It is shared with them, and no browser has given them its key yet.
	NoKey ,
}

impl Kept {
	pub const fn as_str( self ) -> &'static str {
		match self {
			Self::InTrash => "in_trash" ,
			Self::NotShared => "not_shared" ,
			Self::ShareEnded => "share_ended" ,
			Self::NoKey => "no_key" ,
		}
	}
}

/// The account that a doc is of, and what keeps somebody from it, if anything does. There is nothing
/// if there is no such doc.
pub( crate ) fn what_keeps(
	instance: &Instance ,
	collection: &Collection ,
	id: &str ,
	account: Uuid ,
) -> Result<Option<( Uuid , Option<Kept> )>> {
	instance.database.view( |tx| {
		let found = find( tx , instance , collection.id , id )?;
		let Some( ( _ , doc ) ) = found.filter( |( _ , doc )| !doc.is_gone_for_good() ) else {
			return Ok( None );
		};
		let sight = Sight::new( tx , account );
		let kept = if !is_there( collection , &doc ) {
			Some( Kept::InTrash )
		} else if knows( &sight , &doc )? {
			None
		} else {
			Some( by_list( &sight , &doc )? )
		};
		Ok( Some( ( sight.front( doc.owner )? , kept ) ) )
	})
}

/// Whether an account can open the doc with this UUID.
pub( crate ) fn opens_doc(
	tx: &Tx ,
	instance: &Instance ,
	( collection , doc ): ( Uuid , Uuid ) ,
	account: Uuid ,
) -> Result<bool> {
	let all = instance.collections.all();
	let Some( collection ) = all.iter().find( |one| one.id == collection ) else { return Ok( false ) };
	let meta: Option<Meta> = tx.get( DOC_META , &doc_place( collection.id , doc ) )?;
	let Some( meta ) = meta.filter( |meta| is_there( collection , meta ) ) else { return Ok( false ) };
	knows( &Sight::new( tx , account ) , &meta )
}

/// The accounts that can share a doc: whoever it is of, and who manages the list it is on.
pub( crate ) fn who_can_share(
	instance: &Instance ,
	collection: &Collection ,
	id: &str ,
) -> Result<BTreeSet<Uuid>> {
	instance.database.view( |tx| {
		let Some( ( _ , doc ) ) = find( tx , instance , collection.id , id )? else {
			return Ok( BTreeSet::new() );
		};
		let mut found = BTreeSet::from( [ doc.owner ] );
		let sight = Sight::new( tx , doc.owner );
		let list = doc.list.map( |under| sight.list( under.list ) ).transpose()?.flatten();
		for member in list.iter().flat_map( |list| &list.members ).filter( |member| member.manages ) {
			if let Some( Who::Account( account ) ) = member.who() {
				found.insert( account );
			}
		}
		lists::fronts( tx , found )
	})
}

fn by_list( sight: &Sight , doc: &Meta ) -> Result<Kept> {
	let Some( under ) = doc.list else { return Ok( Kept::NotShared ) };
	if sight.in_list( under.list )?.is_some() {
		return Ok( Kept::NoKey );
	}
	let now = trusted_now();
	let Some( list ) = sight.list( under.list )? else { return Ok( Kept::NotShared ) };
	for member in &list.members {
		let is_over = |until: Option<jiff::Timestamp>| until.is_some_and( |until| until <= now );
		let had = match member.who() {
			Some( Who::Account( one ) ) => sight.is_own( one )? && is_over( member.until ) ,
			Some( Who::Group( group ) ) => match sight.list( group )? {
				Some( group ) => group.members.iter().any( |one| {
					one.who() == Some( Who::Account( sight.account ) )
						&& ( is_over( one.until ) || is_over( member.until ) )
				}) ,
				None => false ,
			} ,
			None => false ,
		};
		if had {
			return Ok( Kept::ShareEnded );
		}
	}
	Ok( Kept::NotShared )
}
