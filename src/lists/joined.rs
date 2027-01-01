//! Groups that were merged into another one. The docs of one that went come under the other, which a
//! browser does, and its people are on that one's list. The group itself stays as it was, with what
//! was shared with it, and only is not shown any more. So nothing is lost when it is taken apart.

use std::collections::BTreeMap;

use anyhow::Result;
use jiff::Timestamp;
use serde::{ Deserialize , Serialize };

use super::Sight;
use super::store::{ Head , everyone , find };
use super::text::{ Kind , List };
use crate::encryption::Uuid;
use crate::store::{ GROUP_DOCS , GROUPS_JOINED , LIST_CHANGES , Tx , WriteTx };
use crate::wire::Failure;

/// A group that went into another one.
#[ derive( Clone , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
pub( crate ) struct Joined {
	pub into: Uuid ,
	pub by: Uuid ,
	pub at: Timestamp ,
	/// The number of the version that the other one had before.
	pub before: u64 ,
	/// Whether it is being taken apart.
	#[ serde( default ) ]
	pub is_parting: bool ,
}

/// A doc, with its collection.
pub( crate ) type Place = ( Uuid , Uuid );

fn place_of( group: Uuid , ( collection , doc ): Place ) -> Vec<u8> {
	[ group.as_bytes() , collection.as_bytes() , doc.as_bytes() ].concat()
}

/// A group that an account manages.
fn managed( sight: &Sight , id: Uuid ) -> Result<( Head , List )> {
	let missing = || Failure::not_found( "There is no such group." );
	let found = find( sight.tx , id )?;
	let found = found.filter( |( head , list )| list.kind == Kind::Group && head.gone.is_none() );
	let found = found.ok_or_else( missing )?;
	let own = sight.in_list( id )?.ok_or_else( missing )?;
	if !own.manages || everyone( sight.tx )? == Some( id ) {
		return Err( Failure::not_allowed( "You cannot change this group." ).into() );
	}
	Ok( found )
}

/// The groups that went into another one which is still there, each with its record.
pub( crate ) fn joined( tx: &Tx ) -> Result<BTreeMap<Uuid , Joined>> {
	let mut found = BTreeMap::new();
	for ( place , one ) in tx.all::<Joined>( GROUPS_JOINED )? {
		if find( tx , one.into )?.is_some_and( |( head , _ )| head.gone.is_none() ) {
			found.insert( Uuid::from_slice( &place )? , one );
		}
	}
	Ok( found )
}

/// Those that an account can take apart.
pub( crate ) fn joined_of( sight: &Sight ) -> Result<Vec<( Uuid , String , Joined )>> {
	let mut found = Vec::new();
	for ( id , one ) in joined( sight.tx )? {
		if let ( Ok( ( head , _ ) ) , Ok( _ ) ) = ( managed( sight , id ) , managed( sight , one.into ) ) {
			found.push( ( id , head.name.unwrap_or_default() , one ) );
		}
	}
	found.sort_by_key( |( id , _ , one )| ( one.at , *id ) );
	Ok( found )
}

/// Notes that a group goes into another one. Whoever does it manages both.
pub( crate ) fn join( tx: &WriteTx , account: Uuid , from: Uuid , into: Uuid ) -> Result<()> {
	let sight = Sight::new( tx , account );
	let ( _ , ( head , _ ) ) = ( managed( &sight , from )? , managed( &sight , into )? );
	let all = joined( tx )?;
	if from == into || all.contains_key( &from ) || all.contains_key( &into ) {
		let problem = "One of these groups is a part of another one already.";
		return Err( Failure::not_possible( problem ).into() );
	}
	forget( tx , from )?;
	let one = Joined {
		into ,
		by: account ,
		at: Timestamp::now() ,
		before: head.number ,
		is_parting: false ,
	};
	tx.replace( GROUPS_JOINED , from.as_bytes() , &one )
}

/// The record of a group that an account can take apart.
pub( crate ) fn read_joined( sight: &Sight , from: Uuid ) -> Result<Joined> {
	let missing = || Failure::not_found( "There is no such merge." );
	let one = joined( sight.tx )?.remove( &from ).ok_or_else( missing )?;
	managed( sight , from )?;
	managed( sight , one.into )?;
	Ok( one )
}

/// Begins to take one apart.
pub( crate ) fn part( tx: &WriteTx , account: Uuid , from: Uuid ) -> Result<()> {
	let one = read_joined( &Sight::new( tx , account ) , from )?;
	// A group that went into this one meanwhile is no reason to wait, because it has its own record.
	tx.replace( GROUPS_JOINED , from.as_bytes() , &Joined { is_parting: true , ..one } )
}

/// Forgets a merge with everything that came along.
pub( crate ) fn forget( tx: &WriteTx , from: Uuid ) -> Result<()> {
	for place in tx.places( GROUP_DOCS , from.as_bytes() , None , usize::MAX )? {
		tx.delete( GROUP_DOCS , &place )?;
	}
	tx.delete( GROUPS_JOINED , from.as_bytes() )
}

/// The docs that are under a list, each once.
pub( crate ) fn docs_under( tx: &Tx , list: Uuid ) -> Result<Vec<Place>> {
	let mut found = Vec::new();
	for ( place , doc ) in tx.list::<Uuid>( LIST_CHANGES , list.as_bytes() , None , usize::MAX )? {
		found.push( ( Uuid::from_slice( &place[ 16..32 ] )? , doc ) );
	}
	found.sort_unstable();
	found.dedup();
	Ok( found )
}

/// Remembers that docs come from a group, so that they go back to it.
pub( crate ) fn note_docs( tx: &WriteTx , from: Uuid , docs: &[ Place ] ) -> Result<()> {
	docs.iter().try_for_each( |doc| tx.replace( GROUP_DOCS , &place_of( from , *doc ) , &() ) )
}

/// The docs that came from a group.
pub( crate ) fn docs_from( tx: &Tx , from: Uuid ) -> Result<Vec<Place>> {
	let places = tx.places( GROUP_DOCS , from.as_bytes() , None , usize::MAX )?;
	let read = |place: &Vec<u8>| {
		anyhow::Ok( ( Uuid::from_slice( &place[ 16..32 ] )? , Uuid::from_slice( &place[ 32.. ] )? ) )
	};
	places.iter().map( read ).collect()
}
