//! What is saved of links and drop boxes.

use anyhow::{ Context as _ , Result };
use jiff::Timestamp;
use serde::{ Deserialize , Serialize };

use super::text::{ Kind , Text };
use crate::docs;
use crate::encryption::{ SecretHash , Uuid };
use crate::lists;
use crate::people::Instance;
use crate::store::{ BOX_ENTRIES , BOXES , OPEN_LINK_KEYS , OPEN_LINKS , Tx , WriteTx };

/// A link, as its maker signed it.
#[ derive( Clone , Debug , Serialize , Deserialize ) ]
pub( super ) struct Saved {
	pub text: String ,
	/// In Base64url.
	pub signature: String ,
	/// The account that made it, and with which of its keys.
	pub by: Uuid ,
	pub key_number: u64 ,
	/// Of the secret in its address.
	pub secret: SecretHash ,
	pub made: Timestamp ,
}

/// The secrets of a list from one number to another, sealed for a link.
#[ derive( Clone , Debug , Serialize , Deserialize ) ]
pub( super ) struct SealedRange {
	pub to: u64 ,
	/// In Base64url.
	pub key: String ,
}

/// A drop box, which belongs to a doc.
#[ derive( Clone , Debug , Serialize , Deserialize ) ]
pub( super ) struct Drop {
	pub collection: Uuid ,
	pub doc: Uuid ,
	pub by: Uuid ,
	pub made: Timestamp ,
	/// What entries are sealed to, in Base64url.
	pub public: String ,
	/// The secret that this follows from, in Base64url. It is sealed like the key of a file, or as
	/// it is if the host can read the doc.
	pub key: String ,
	pub is_plain: bool ,
	/// How many keys for files the doc had before the one that it is sealed with.
	pub older_keys: u64 ,
	#[ serde( default ) ]
	pub ends: Option<Timestamp> ,
	/// How many entries can be in it.
	pub most: u64 ,
	#[ serde( default ) ]
	pub closed: Option<Timestamp> ,
}

/// One thing that somebody put into a box.
#[ derive( Clone , Debug , Serialize , Deserialize ) ]
pub( super ) struct Entry {
	pub at: Timestamp ,
	/// The account, if it did not come through a link.
	#[ serde( default ) ]
	pub by: Option<Uuid> ,
	/// In Base64url.
	pub sealed: String ,
}

/// A link that works, as far as its instance knows.
#[ derive( Clone , Debug ) ]
pub( crate ) struct Found {
	pub text: Text ,
	pub by: Uuid ,
	pub secret: SecretHash ,
}

impl Drop {
	pub fn is_open( &self , now: Timestamp ) -> bool {
		self.closed.is_none() && self.ends.is_none_or( |ends| ends > now )
	}
}

impl Saved {
	pub fn read( &self ) -> Result<Text> {
		Text::read( &self.text ).map_err( |wrong| anyhow::anyhow!( "a link that was saved: {wrong}" ) )
	}
}

pub( super ) fn ranges_of( tx: &Tx , link: Uuid ) -> Result<Vec<( u64 , SealedRange )>> {
	let found = tx.list::<SealedRange>( OPEN_LINK_KEYS , link.as_bytes() , None , usize::MAX )?;
	found.into_iter()
		.map( |( place , range )| Ok( ( u64::from_be_bytes( place[ 16.. ].try_into()? ) , range ) ) )
		.collect()
}

/// The last secret of its list that a link has.
pub( super ) fn covered( tx: &Tx , link: Uuid ) -> Result<u64> {
	Ok( ranges_of( tx , link )?.last().map_or( 0 , |( _ , range )| range.to ) )
}

pub( super ) fn remove( tx: &WriteTx , id: Uuid ) -> Result<()> {
	tx.delete( OPEN_LINKS , id.as_bytes() )?;
	tx.delete_all( OPEN_LINK_KEYS , id.as_bytes() )
}

/// The list that a link shows, and who made it. There is none if it ended or leads to a box.
pub( crate ) type Shown = Option<( Uuid , Uuid )>;

/// What the link with this ID shows, if it is one. Whether its maker still may show the list is for
/// whoever asks.
pub( crate ) fn view_of( tx: &Tx , id: Uuid , now: Timestamp ) -> Result<Option<Shown>> {
	let Some( saved ) = tx.get::<Saved>( OPEN_LINKS , id.as_bytes() )? else { return Ok( None ) };
	let text = saved.read()?;
	let list = text.list.filter( |_| !text.is_over( now ) );
	Ok( Some( list.map( |list| ( list , saved.by ) ) ) )
}

/// The view links that show a list.
pub( crate ) fn views_of( tx: &Tx , list: Uuid ) -> Result<Vec<Uuid>> {
	let mut found = Vec::new();
	for ( place , saved ) in tx.all::<Saved>( OPEN_LINKS )? {
		if saved.read()?.list == Some( list ) {
			found.push( Uuid::from_slice( &place ).context( "the place of a link" )? );
		}
	}
	Ok( found )
}

/// Finds a link that has not ended and whose maker still may give away what it gives.
pub( super ) fn find(
	tx: &Tx ,
	instance: &Instance ,
	id: Uuid ,
	now: Timestamp ,
) -> Result<Option<Found>> {
	let Some( saved ) = tx.get::<Saved>( OPEN_LINKS , id.as_bytes() )? else { return Ok( None ) };
	let text = saved.read()?;
	let holds = match ( text.kind , text.list , text.drop ) {
		_ if text.is_over( now ) => false ,
		( Kind::View , Some( list ) , _ ) => {
			lists::find( tx , list )?.is_some_and( |( _ , list )| list.is_managed_by( saved.by ) )
		}
		( Kind::Send , _ , Some( drop ) ) => match tx.get::<Drop>( BOXES , drop.as_bytes() )? {
			Some( drop ) if drop.is_open( now ) => {
				docs::is_shared_by( tx , instance , ( drop.collection , drop.doc ) , saved.by )?
			}
			_ => false ,
		} ,
		_ => false ,
	};
	Ok( holds.then_some( Found { text , by: saved.by , secret: saved.secret } ) )
}

/// What an account put on the disk with its links, and what came into its boxes.
///
/// # Errors
///
/// Those of the disk.
pub( crate ) fn size_of( tx: &Tx , account: Uuid ) -> Result<u64> {
	let mut size = 0;
	for ( place , _ ) in tx.all::<Saved>( OPEN_LINKS )?.iter().filter( |( _ , one )| one.by == account ) {
		size += tx.size_of( OPEN_LINKS , place )? + tx.size_of( OPEN_LINK_KEYS , place )?;
	}
	for ( place , _ ) in tx.all::<Drop>( BOXES )?.iter().filter( |( _ , one )| one.by == account ) {
		size += tx.size_of( BOXES , place )? + tx.size_of( BOX_ENTRIES , place )?;
	}
	Ok( size )
}

/// Takes the links away that ended or that nobody answers for any more, and boxes that are closed
/// and empty.
///
/// # Errors
///
/// Those of the disk.
pub( crate ) fn end_over( tx: &WriteTx , now: Timestamp ) -> Result<()> {
	for ( place , saved ) in tx.all::<Saved>( OPEN_LINKS )? {
		let text = saved.read()?;
		let is_there = match ( text.list , text.drop ) {
			( Some( list ) , _ ) => {
				lists::find( tx , list )?.is_some_and( |( _ , list )| list.is_managed_by( saved.by ) )
			}
			( _ , Some( drop ) ) => {
				let found = tx.get::<Drop>( BOXES , drop.as_bytes() )?;
				found.is_some_and( |drop| drop.is_open( now ) )
			}
			_ => false ,
		};
		if text.is_over( now ) || !is_there {
			stop( tx , Uuid::from_slice( &place )? , &text , now )?;
		}
	}
	for ( place , drop ) in tx.all::<Drop>( BOXES )? {
		if drop.closed.is_some() && tx.places( BOX_ENTRIES , &place , None , 1 )?.is_empty() {
			tx.delete( BOXES , &place )?;
		}
	}
	Ok( () )
}

/// Whether there is anything for `end_over` to do because of the time.
///
/// # Errors
///
/// Those of the disk.
pub( crate ) fn has_over( tx: &Tx , now: Timestamp ) -> Result<bool> {
	for ( _ , saved ) in tx.all::<Saved>( OPEN_LINKS )? {
		if saved.read()?.is_over( now ) {
			return Ok( true );
		}
	}
	Ok( false )
}

/// Takes a link away. Whoever had it could open the list, so that needs a new secret.
pub( super ) fn stop( tx: &WriteTx , id: Uuid , text: &Text , now: Timestamp ) -> Result<()> {
	remove( tx , id )?;
	if let Some( list ) = text.list
		&& lists::find( tx , list )?.is_some()
	{
		lists::mark_due( tx , list , now )?;
	}
	Ok( () )
}

/// Takes away the links that an account made.
///
/// # Errors
///
/// Those of the disk.
pub( crate ) fn forget_account( tx: &WriteTx , account: Uuid , now: Timestamp ) -> Result<()> {
	for ( place , saved ) in tx.all::<Saved>( OPEN_LINKS )? {
		if saved.by == account {
			stop( tx , Uuid::from_slice( &place )? , &saved.read()? , now )?;
		}
	}
	Ok( () )
}

/// Takes away the boxes that are meant, by their collection and doc, with everything in them.
pub( crate ) fn remove_boxes( tx: &WriteTx , is_meant: impl Fn( Uuid , Uuid ) -> bool ) -> Result<()> {
	let mut gone = Vec::new();
	for ( place , drop ) in tx.all::<Drop>( BOXES )? {
		if is_meant( drop.collection , drop.doc ) {
			tx.delete( BOXES , &place )?;
			tx.delete_all( BOX_ENTRIES , &place )?;
			gone.push( Uuid::from_slice( &place ).context( "the place of a box" )? );
		}
	}
	if gone.is_empty() {
		return Ok( () );
	}
	remove_links_to( tx , &gone )
}

/// Copies the boxes of some docs into another database, with what is in them. Links stay behind:
/// one that was stopped since would work again there.
pub( crate ) fn copy_some( from: &Tx , out: &WriteTx , has: impl Fn( Uuid , Uuid ) -> bool ) -> Result<()> {
	for ( place , drop ) in from.all::<Drop>( BOXES )? {
		if has( drop.collection , drop.doc ) {
			copy_one( from , out , &place , &drop )?;
		}
	}
	Ok( () )
}

/// Adds the boxes of a doc from another database, for its collection here.
pub( crate ) fn take_in(
	from: &Tx ,
	out: &WriteTx ,
	( collection , doc ): ( Uuid , Uuid ) ,
	to: Uuid ,
) -> Result<()> {
	for ( place , drop ) in from.all::<Drop>( BOXES )? {
		let is_taken = out
			.get::<Drop>( BOXES , &place )?
			.is_some_and( |there| ( there.collection , there.doc ) != ( to , doc ) );
		if ( drop.collection , drop.doc ) == ( collection , doc ) && !is_taken {
			copy_one( from , out , &place , &Drop { collection: to , ..drop } )?;
		}
	}
	Ok( () )
}

/// A number that is another one when something came into a box of a collection.
pub( crate ) fn entries_in( tx: &Tx , collection: Uuid ) -> Result<u64> {
	let mut sum = 0u64;
	for ( place , drop ) in tx.all::<Drop>( BOXES )? {
		if drop.collection != collection {
			continue;
		}
		for entry in tx.places( BOX_ENTRIES , &place , None , usize::MAX )? {
			let id = entry[ 16.. ].first_chunk().copied().unwrap_or_default();
			sum = sum.wrapping_add( u64::from_be_bytes( id ) );
		}
	}
	Ok( sum )
}

/// What came into the boxes of a collection after a moment, in the order of the times: when, the
/// box and the entry. It is only of docs that the account can read.
pub( crate ) fn entries_since(
	tx: &Tx ,
	instance: &Instance ,
	( collection , account ): ( Uuid , Uuid ) ,
	since: Timestamp ,
) -> Result<Vec<( Timestamp , Uuid , Uuid )>> {
	let mut found = Vec::new();
	for ( place , drop ) in tx.all::<Drop>( BOXES )? {
		if drop.collection != collection
			|| !docs::is_read_by( tx , instance , ( collection , drop.doc ) , account )?
		{
			continue;
		}
		let id = Uuid::from_slice( &place ).context( "the place of a box" )?;
		for ( place , entry ) in tx.list::<Entry>( BOX_ENTRIES , &place , None , usize::MAX )? {
			if entry.at > since {
				found.push( ( entry.at , id , Uuid::from_slice( &place[ 16.. ] )? ) );
			}
		}
	}
	found.sort_unstable();
	Ok( found )
}

fn copy_one( from: &Tx , out: &WriteTx , place: &[ u8 ] , drop: &Drop ) -> Result<()> {
	out.put( BOXES , place , drop )?;
	for ( place , entry ) in from.list::<Entry>( BOX_ENTRIES , place , None , usize::MAX )? {
		out.put( BOX_ENTRIES , &place , &entry )?;
	}
	Ok( () )
}

/// Takes away every link to some boxes.
pub( super ) fn remove_links_to( tx: &WriteTx , boxes: &[ Uuid ] ) -> Result<()> {
	for ( place , saved ) in tx.all::<Saved>( OPEN_LINKS )? {
		if saved.read()?.drop.is_some_and( |drop| boxes.contains( &drop ) ) {
			remove( tx , Uuid::from_slice( &place )? )?;
		}
	}
	Ok( () )
}
