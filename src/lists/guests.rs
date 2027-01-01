//! What a link between instances lets its guests do with lists. A guest is an account like any other,
//! so the lists that browsers signed go on naming it when a tick is taken away. What is here says at
//! once that it does not count, and what the lists say counts again with the tick.

use std::collections::BTreeSet;

use anyhow::Result;
use jiff::Timestamp;
use serde::{ Deserialize , Serialize };

use super::save::{ mark_due , settle_account };
use super::store::{ everyone , find };
use super::text::{ List , Rights };
use crate::encryption::Uuid;
use crate::store::{ GUESTS , LIST_HEADS , Tx , WriteTx };

/// What one guest can have now.
#[ derive( Clone , Copy , Debug , Default , PartialEq , Eq , Serialize , Deserialize ) ]
pub( crate ) struct Guest {
	/// Whether anything can be shared with it. Otherwise no list counts for it.
	pub shares: bool ,
	/// Whether it is in the group of everybody.
	pub counts: bool ,
}

/// What an account has that is not a guest.
const AT_HOME: Guest = Guest { shares: true , counts: true };

/// What an account can have. Everybody who is at home has it all.
pub( super ) fn guest( tx: &Tx , account: Uuid ) -> Result<Guest> {
	Ok( tx.get( GUESTS , account.as_bytes() )?.unwrap_or( AT_HOME ) )
}

impl Guest {
	/// Whether a list can count for it, where `everyone` is the group of everybody.
	fn can_have( self , list: Uuid , everyone: Option<Uuid> ) -> bool {
		self.shares && ( self.counts || everyone != Some( list ) )
	}

	/// What a list says of the account. `group` gives a group that is on the list.
	pub fn rights<'a>(
		self ,
		list: &List ,
		account: Uuid ,
		everyone: Option<Uuid> ,
		now: Timestamp ,
		mut group: impl FnMut( Uuid ) -> Option<&'a List> ,
	) -> Option<Rights> {
		if !self.can_have( list.id , everyone ) {
			return None;
		}
		list.rights( account , now , |id| group( id ).filter( |_| self.can_have( id , everyone ) ) )
	}
}

/// Whether an account is in the group of everybody.
pub( crate ) fn counts( tx: &Tx , account: Uuid ) -> Result<bool> {
	let guest = guest( tx , account )?;
	Ok( guest.shares && guest.counts )
}

/// The accounts on the lists that an account gets to, and on the groups of those. It can know who
/// they are, also if it cannot find them.
pub( crate ) fn met_by( tx: &Tx , account: Uuid ) -> Result<BTreeSet<Uuid>> {
	let mut found = BTreeSet::new();
	if !guest( tx , account )?.shares {
		return Ok( found );
	}
	let ( mut left , mut seen ) = ( Vec::new() , BTreeSet::new() );
	left.extend( super::feed::alone( tx , account )?.into_iter().map( |( _ , list )| list ) );
	while let Some( id ) = left.pop() {
		if !seen.insert( id ) {
			continue;
		}
		if let Some( ( _ , list ) ) = find( tx , id )? {
			found.extend( list.accounts() );
			left.extend( list.groups() );
		}
	}
	Ok( found )
}

/// Whether this is what a guest has.
pub( crate ) fn has_guest( tx: &Tx , account: Uuid , now: Guest ) -> Result<bool> {
	Ok( tx.get::<Guest>( GUESTS , account.as_bytes() )? == Some( now ) )
}

/// Saves what a guest can have now. What it loses it cannot open any more, and the lists that it is
/// on wait for a new secret. It says whether anything changed.
///
/// # Errors
///
/// Those of the disk.
pub( crate ) fn set_guest( tx: &WriteTx , account: Uuid , now: Guest , at: Timestamp ) -> Result<bool> {
	let before: Option<Guest> = tx.get( GUESTS , account.as_bytes() )?;
	if before == Some( now ) {
		return Ok( false );
	}
	tx.replace( GUESTS , account.as_bytes() , &now )?;
	// A new one is on no list yet.
	let Some( before ) = before else { return Ok( true ) };
	let everyone = everyone( tx )?;
	for place in tx.places( LIST_HEADS , &[] , None , usize::MAX )? {
		let id = Uuid::from_slice( &place )?;
		let Some( ( head , list ) ) = find( tx , id )? else { continue };
		let is_lost = before.can_have( id , everyone ) && !now.can_have( id , everyone );
		// What was sealed for it stays, because nobody else may have the secret of a list that it
		// manages. The host gives it out only while the list counts.
		if is_lost && list.has( account ) && !head.is_hosts && head.gone.is_none() {
			mark_due( tx , id , at )?;
		}
		settle_account( tx , &list , account , at )?;
	}
	Ok( true )
}

/// Forgets a guest that is gone.
///
/// # Errors
///
/// Those of the disk.
pub( super ) fn forget_guest( tx: &WriteTx , account: Uuid ) -> Result<()> {
	tx.delete( GUESTS , account.as_bytes() ).map( drop )
}

/// Whether the secret of a list is still sealed for an account.
#[ cfg( test ) ]
pub( crate ) fn test_has_key( tx: &Tx , list: Uuid , account: Uuid ) -> Result<bool> {
	super::store::has_key( tx , list , account )
}
