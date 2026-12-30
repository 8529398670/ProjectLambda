//! What is saved of links and drop boxes.

use std::collections::{ HashMap , HashSet };

use anyhow::{ Context as _ , Result };
use jiff::Timestamp;
use serde::{ Deserialize , Serialize };

use super::text::{ Kind , Text };
use crate::backup::standing::Marks;
use crate::docs;
use crate::encryption::{ SecretHash , Uuid };
use crate::lists;
use crate::people::Instance;
use crate::store::{
	BOX_ENTRIES , BOX_TIMES , BOXES , Database , OPEN_LINK_KEYS , OPEN_LINKS , Tx , WriteTx ,
};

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
	/// What is in it. It is not known until something came into it here.
	#[ serde( default ) ]
	pub there: Option<There> ,
}

/// What is in a box, so that nobody goes through all of it for each entry. Strangers can fill it.
#[ derive( Clone , Copy , Debug , Default , Serialize , Deserialize ) ]
pub( super ) struct There {
	pub count: u64 ,
	/// When the newest entry came, also if it was deleted since.
	pub newest: Option<Timestamp> ,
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

	/// What is in this box, which is at `place`.
	pub fn there( &self , tx: &Tx , place: &[ u8 ] ) -> Result<There> {
		match self.there {
			Some( there ) => Ok( there ) ,
			None => count( tx , place , |_ , _| Ok( () ) ) ,
		}
	}

	/// The same, and after it the entries are found by their time. The box has to be saved then.
	pub fn learn( &mut self , tx: &WriteTx , place: &[ u8 ] ) -> Result<&mut There> {
		let there = match self.there {
			Some( there ) => there ,
			None => count( tx , place , |own , at| tx.put( BOX_TIMES , &time_place( own , at )? , &() ) )? ,
		};
		Ok( self.there.insert( there ) )
	}
}

impl Saved {
	pub fn read( &self ) -> Result<Text> {
		Text::read( &self.text ).map_err( |wrong| anyhow::anyhow!( "a link that was saved: {wrong}" ) )
	}
}

fn count(
	tx: &Tx ,
	place: &[ u8 ] ,
	mut work: impl FnMut( &[ u8 ] , Timestamp ) -> Result<()> ,
) -> Result<There> {
	let mut there = There::default();
	each_entry( tx , place , |own , entry| {
		there.count += 1;
		there.newest = there.newest.max( Some( entry.at ) );
		work( &own , entry.at )
	})?;
	Ok( there )
}

/// Finds the times of what is in the boxes of a collection that nothing came into since they are
/// kept, so that not every look of a trigger goes through all of it. Others save meanwhile.
fn learn_boxes( database: &Database , collection: Uuid ) -> Result<()> {
	let is_meant = |drop: &Drop| drop.collection == collection && drop.there.is_none();
	let all = database.view( |tx| tx.all::<Drop>( BOXES ) )?;
	for ( place , _ ) in all.into_iter().filter( |( _ , drop )| is_meant( drop ) ) {
		let mut times = Vec::new();
		let mut there = database.view( |tx| {
			count( tx , &place , |own , at| {
				times.push( ( own.to_vec() , at ) );
				Ok( () )
			})
		})?;
		database.update( |tx| {
			// Something can have come in or gone since.
			let Some( drop ) = tx.get::<Drop>( BOXES , &place )?.filter( is_meant ) else {
				return Ok( () );
			};
			let left: HashSet<_> =
				tx.places( BOX_ENTRIES , &place , None , usize::MAX )?.into_iter().collect();
			times.retain( |( own , _ )| left.contains( own ) );
			for ( own , at ) in &times {
				tx.put( BOX_TIMES , &time_place( own , *at )? , &() )?;
			}
			there.count = times.len() as u64;
			tx.put( BOXES , &place , &Drop { there: Some( there ) , ..drop } )
		})?;
	}
	Ok( () )
}

/// Where the time of an entry is, which is at `place` itself.
pub( super ) fn time_place( place: &[ u8 ] , at: Timestamp ) -> Result<Vec<u8>> {
	let ( id , entry ) = place.split_at_checked( 16 ).context( "the place of an entry" )?;
	Ok( [ id , &nanos( at ).to_be_bytes() , entry ].concat() )
}

/// No entry is from before 1970.
fn nanos( at: Timestamp ) -> u64 {
	u64::try_from( at.as_nanosecond().max( 0 ) ).unwrap_or( u64::MAX )
}

/// Goes through what is in a box, with one entry in memory at a time.
fn each_entry(
	tx: &Tx ,
	place: &[ u8 ] ,
	mut work: impl FnMut( Vec<u8> , Entry ) -> Result<()> ,
) -> Result<()> {
	let mut after: Option<Vec<u8>> = None;
	while let Some( ( own , entry ) ) = tx.list::<Entry>( BOX_ENTRIES , place , after.as_deref() , 1 )?.pop()
	{
		after = Some( own.clone() );
		work( own , entry )?;
	}
	Ok( () )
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

/// Takes some of what is in the boxes of a collection away, and says whether there was any.
pub( crate ) fn remove_entries( tx: &WriteTx , collection: Uuid , most: usize ) -> Result<bool> {
	for ( place , drop ) in tx.all::<Drop>( BOXES )? {
		if drop.collection != collection {
			continue;
		}
		for bucket in [ BOX_ENTRIES , BOX_TIMES ] {
			let found = tx.places( bucket , &place , None , most )?;
			for one in &found {
				tx.delete( bucket , one )?;
			}
			if !found.is_empty() {
				return Ok( true );
			}
		}
	}
	Ok( false )
}

/// Takes away the boxes of a collection with everything in them.
pub( crate ) fn remove_boxes( tx: &WriteTx , collection: Uuid ) -> Result<()> {
	let mut gone = Vec::new();
	for ( place , drop ) in tx.all::<Drop>( BOXES )? {
		if drop.collection == collection {
			tx.delete( BOXES , &place )?;
			tx.delete_all( BOX_ENTRIES , &place )?;
			tx.delete_all( BOX_TIMES , &place )?;
			gone.push( Uuid::from_slice( &place ).context( "the place of a box" )? );
		}
	}
	if gone.is_empty() {
		return Ok( () );
	}
	remove_links_to( tx , &gone )
}

/// The boxes of all docs, and the links to them, for when many docs go in one transaction.
#[ derive( Default ) ]
pub( crate ) struct OfDocs {
	boxes: HashMap<( Uuid , Uuid ) , Vec<Uuid>> ,
	/// They are only read if there is something to remove.
	links: Option<HashMap<Uuid , Vec<Uuid>>> ,
}

impl OfDocs {
	pub fn read( tx: &Tx ) -> Result<Self> {
		let mut found = Self::default();
		for ( place , drop ) in tx.all::<Drop>( BOXES )? {
			let id = Uuid::from_slice( &place ).context( "the place of a box" )?;
			found.boxes.entry( ( drop.collection , drop.doc ) ).or_default().push( id );
		}
		Ok( found )
	}

	/// Takes away the boxes of a doc with everything in them, and the links to them.
	pub fn remove( &mut self , tx: &WriteTx , doc: ( Uuid , Uuid ) ) -> Result<()> {
		let Some( boxes ) = self.boxes.remove( &doc ) else { return Ok( () ) };
		if self.links.is_none() {
			let mut links = HashMap::<Uuid , Vec<Uuid>>::new();
			for ( place , saved ) in tx.all::<Saved>( OPEN_LINKS )? {
				if let Some( drop ) = saved.read()?.drop {
					links.entry( drop ).or_default().push( Uuid::from_slice( &place )? );
				}
			}
			self.links = Some( links );
		}
		for id in boxes {
			tx.delete( BOXES , id.as_bytes() )?;
			tx.delete_all( BOX_ENTRIES , id.as_bytes() )?;
			tx.delete_all( BOX_TIMES , id.as_bytes() )?;
			let links = self.links.as_mut().and_then( |links| links.remove( &id ) );
			for link in links.unwrap_or_default() {
				remove( tx , link )?;
			}
		}
		Ok( () )
	}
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

/// For each of some collections a number that is another one when something came into one of its
/// boxes.
pub( crate ) fn entries_in( tx: &Tx , collections: &HashSet<Uuid> ) -> Result<HashMap<Uuid , u64>> {
	let mut sums = HashMap::new();
	if collections.is_empty() {
		return Ok( sums );
	}
	for ( place , drop ) in tx.all::<Drop>( BOXES )? {
		if !collections.contains( &drop.collection ) {
			continue;
		}
		let sum = sums.entry( drop.collection ).or_insert( 0u64 );
		// Each comes later than those before it. How many there are says nothing, as some are deleted.
		if let Some( There { newest , .. } ) = drop.there {
			*sum = sum.wrapping_add( newest.map_or( 0 , nanos ) );
			continue;
		}
		for entry in tx.places( BOX_ENTRIES , &place , None , usize::MAX )? {
			let id = entry[ 16.. ].first_chunk().copied().unwrap_or_default();
			*sum = sum.wrapping_add( u64::from_be_bytes( id ) );
		}
	}
	Ok( sums )
}

/// When the newest entry in the boxes of a collection came.
pub( crate ) fn newest_entry( tx: &Tx , collection: Uuid ) -> Result<Option<Timestamp>> {
	let mut newest = None;
	for ( place , drop ) in tx.all::<Drop>( BOXES )? {
		if drop.collection == collection {
			newest = newest.max( drop.there( tx , &place )?.newest );
		}
	}
	Ok( newest )
}

/// The boxes of a collection as they were at one moment: each with its doc and when the newest entry
/// came. Many triggers can wait for the same collection, and need this only once.
pub( crate ) struct Looked {
	boxes: Vec<( Uuid , Uuid , Timestamp )> ,
}

impl Looked {
	pub( crate ) fn at( database: &Database , collection: Uuid ) -> Result<Self> {
		learn_boxes( database , collection )?;
		let mut boxes = Vec::new();
		for ( place , drop ) in database.view( |tx| tx.all::<Drop>( BOXES ) )? {
			if drop.collection == collection
				&& let Some( newest ) = drop.there.and_then( |there| there.newest )
			{
				let id = Uuid::from_slice( &place ).context( "the place of a box" )?;
				boxes.push( ( id , drop.doc , newest ) );
			}
		}
		Ok( Self { boxes } )
	}
}

/// What came into the boxes of a collection after a moment, in the order of the times: when, the
/// box and the entry. It is only of docs that the account can read, and nothing that came after
/// somebody looked at the boxes: another box can have got something then too, and it is next.
pub( crate ) fn entries_since(
	tx: &Tx ,
	instance: &Instance ,
	( collection , account ): ( Uuid , Uuid ) ,
	looked: &Looked ,
	since: Timestamp ,
) -> Result<Vec<( Timestamp , Uuid , Uuid )>> {
	let mut found = Vec::new();
	let last = looked.boxes.iter().map( |one| one.2 ).max().unwrap_or( since );
	for ( id , doc , newest ) in &looked.boxes {
		if *newest <= since || !docs::is_read_by( tx , instance , ( collection , *doc ) , account )? {
			continue;
		}
		// Many triggers can look, and the box can be full of what is older.
		let place = id.as_bytes();
		let after = [ place , &nanos( since ).to_be_bytes() , &[ u8::MAX; 16 ] ].concat();
		for own in tx.places( BOX_TIMES , place , Some( &after ) , usize::MAX )? {
			let ( at , entry ) = own[ 16.. ].split_first_chunk().context( "the time of an entry" )?;
			let at = Timestamp::from_nanosecond( u64::from_be_bytes( *at ).into() )?;
			if at > last {
				break;
			}
			found.push( ( at , *id , Uuid::from_slice( entry )? ) );
		}
	}
	found.sort_unstable();
	Ok( found )
}

fn copy_one( from: &Tx , out: &WriteTx , place: &[ u8 ] , drop: &Drop ) -> Result<()> {
	each_entry( from , place , |place , entry| out.put( BOX_ENTRIES , &place , &entry ) )?;
	// There can have been something in it already where it goes.
	out.delete_all( BOX_TIMES , place )?;
	let mut own = Drop { there: None , ..drop.clone() };
	own.learn( out , place )?;
	out.put( BOXES , place , &own )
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

/// The boxes that something can still come into, for what a restore has to know.
pub( crate ) fn standing( tx: &Tx ) -> Result<Marks> {
	let mut found = Marks::new();
	for ( place , drop ) in tx.all::<Drop>( BOXES )? {
		if drop.closed.is_none() {
			found.insert( Uuid::from_slice( &place )?.to_string() , String::new() );
		}
	}
	Ok( found )
}

/// Closes the boxes that are not among these. What is in them stays.
pub( crate ) fn end_others( tx: &WriteTx , standing: &Marks , now: Timestamp ) -> Result<usize> {
	let mut ended = 0;
	for ( place , drop ) in tx.all::<Drop>( BOXES )? {
		if drop.closed.is_none() && !standing.contains_key( &Uuid::from_slice( &place )?.to_string() )
		{
			tx.put( BOXES , &place , &Drop { closed: Some( now ) , ..drop } )?;
			ended += 1;
		}
	}
	Ok( ended )
}
