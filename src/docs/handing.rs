//! What a removed account owned: how much that is, and passing it on or deleting it. The host can
//! pass on only what it can read. End-to-end docs go to the trash, or wait.

use std::collections::hash_map::Entry;
use std::collections::{ BTreeSet , HashMap };

use anyhow::Result;
use jiff::Timestamp;
use serde::{ Deserialize , Serialize };

use super::copies::Kept;
use super::write::{ Who , Writer };
use super::{ AT_ONCE , Docs , LONGEST_WAIT , Meta , doc_place , knows };
use crate::attached;
use crate::collections::Collection;
use crate::encryption::Uuid;
use crate::lists::{ self , Sight };
use crate::people::Instance;
use crate::room::Asker;
use crate::store::{ COPIES , DOC_META , HANDING_OVER };
use crate::wire::Failure;

/// How many docs of a collection are left.
#[ derive( Clone , Copy , Debug , Default , PartialEq , Eq , Serialize , Deserialize ) ]
pub( crate ) struct Left {
	/// Those that the host can read.
	pub docs: u64 ,
	/// The end-to-end ones.
	pub sealed: u64 ,
	/// How many are in the trash already.
	pub trash: u64 ,
}

/// The same for each collection that has some.
pub( crate ) type LeftIn = Vec<( Uuid , Left )>;

/// What becomes of them.
#[ derive( Clone , Copy , Debug , PartialEq , Eq ) ]
pub( crate ) enum Goes {
	To( Uuid ) ,
	Away ,
}

impl Docs {
	/// Counts what a removed account still owns, and notes it.
	pub( crate ) fn count_left( &self , instance: &Instance , account: Uuid ) -> Result<LeftIn> {
		let mut all = LeftIn::new();
		for collection in instance.collections.all() {
			let mut left = Left::default();
			self.each_of( instance , &collection , |_ , meta| {
				if meta.owner == account && !meta.is_gone_for_good() {
					*( match ( meta.gone , &meta.sealed ) {
						( Some( _ ) , _ ) => &mut left.trash ,
						( None , Some( _ ) ) => &mut left.sealed ,
						( None , None ) => &mut left.docs ,
					}) += 1;
				}
			})?;
			if left != Left::default() {
				all.push( ( collection.id , left ) );
			}
		}
		let place = account.as_bytes();
		if instance.database.view( |tx| tx.get::<LeftIn>( HANDING_OVER , place ) )?.as_ref()
			!= Some( &all )
		{
			instance.database.update( |tx| tx.replace( HANDING_OVER , place , &all ) )?;
		}
		Ok( all )
	}

	/// What was counted last. There is nothing if it was never counted.
	pub( crate ) fn left_by( instance: &Instance , account: Uuid ) -> Result<Option<LeftIn>> {
		instance.database.view( |tx| tx.get( HANDING_OVER , account.as_bytes() ) )
	}

	pub( super ) fn each_of(
		&self ,
		instance: &Instance ,
		collection: &Collection ,
		mut work: impl FnMut( Uuid , &Meta ) ,
	) -> Result<()> {
		let mut after = None::<Vec<u8>>;
		loop {
			let part = instance.database.view( |tx| {
				tx.list::<Meta>( DOC_META , collection.id.as_bytes() , after.as_deref() , AT_ONCE )
			})?;
			for ( place , meta ) in &part {
				work( Uuid::from_slice( &place[ 16.. ] )? , meta );
			}
			if part.len() < AT_ONCE {
				return Ok( () );
			}
			after = part.last().map( |( place , _ )| place.clone() );
		}
	}

	/// Passes on what a removed account shared with others who can still use it: to somebody who
	/// manages the list, or else to whoever can change most there. It can end at any time and be
	/// done again.
	pub( crate ) fn pass_on_shared( &self , instance: &Instance , from: Uuid ) -> Result<()> {
		let here: BTreeSet<_> =
			self.people.others_in( instance.id , false )?.into_iter().map( |one| one.id ).collect();
		for collection in instance.collections.all() {
			let mut found = Vec::new();
			self.each_of( instance , &collection , |doc , meta| {
				if meta.owner == from && meta.list.is_some() && !meta.is_gone_for_good() {
					found.push( doc );
				}
			})?;
			for some in found.chunks( AT_ONCE ) {
				let turn = instance.database.turn( Asker::HOST , LONGEST_WAIT );
				let _turn = turn.ok_or_else( Failure::no_room )?;
				let mut heirs = HashMap::new();
				self.commit( instance , Who::host( Timestamp::now() ) , |writer| {
					for doc in some {
						let meta: Option<Meta> =
							writer.tx.get( DOC_META , &doc_place( collection.id , *doc ) )?;
						let meta = meta.filter( |meta| meta.owner == from );
						let Some( ( meta , under ) ) =
							meta.and_then( |one| Some( ( one.clone() , one.list? ) ) )
						else {
							continue;
						};
						let heir = match heirs.entry( under.list ) {
							Entry::Occupied( known ) => *known.get() ,
							Entry::Vacant( place ) => {
								*place.insert( lists::heir_of( writer.tx , under.list , &here )? )
							}
						};
						if let Some( to ) = heir {
							writer.pass_on( collection.id , *doc , meta , to )?;
						}
					}
					Ok( () )
				})?;
			}
			if !found.is_empty() {
				self.indexes.hold().forget( collection.stamp );
			}
		}
		Ok( () )
	}

	/// Passes on or deletes what a removed account owned. It can end at any time and be done again.
	pub( crate ) fn hand_over( &self , instance: &Instance , from: Uuid , goes: Goes ) -> Result<LeftIn> {
		let goes_too = |meta: &Meta| {
			meta.owner == from
				&& !meta.is_gone_for_good()
				&& match goes {
					Goes::To( _ ) => meta.sealed.is_none() ,
					Goes::Away => meta.gone.is_none() ,
				}
		};
		for collection in instance.collections.all() {
			let mut found = Vec::new();
			self.each_of( instance , &collection , |doc , meta| {
				if goes_too( meta ) {
					found.push( doc );
				}
			})?;
			for some in found.chunks( AT_ONCE ) {
				let turn = instance.database.turn( Asker::HOST , LONGEST_WAIT );
				let _turn = turn.ok_or_else( Failure::no_room )?;
				self.commit( instance , Who::host( Timestamp::now() ) , |writer| {
					for doc in some {
						let place = doc_place( collection.id , *doc );
						// Its time can have been over meanwhile.
						let meta = writer.tx.get::<Meta>( DOC_META , &place )?;
						let Some( meta ) = meta.filter( goes_too ) else { continue };
						match goes {
							Goes::To( to ) => writer.pass_on( collection.id , *doc , meta , to )? ,
							Goes::Away => drop( writer.end( &collection , *doc , meta )? ) ,
						}
					}
					Ok( () )
				})?;
			}
			if !found.is_empty() {
				// The memory has the owner of each doc too.
				self.indexes.hold().forget( collection.stamp );
			}
		}
		self.count_left( instance , from )
	}
}

impl Writer<'_> {
	/// Gives a doc another owner, with its earlier states and its files. Who made which change
	/// stays as it was.
	pub( super ) fn pass_on(
		&mut self ,
		collection: Uuid ,
		doc: Uuid ,
		mut meta: Meta ,
		to: Uuid ,
	) -> Result<()> {
		let ( from , place ) = ( meta.owner , doc_place( collection , doc ) );
		let old = meta.clone();
		meta.owner = to;
		if meta.sealed.is_none() && !knows( &Sight::new( self.tx , to ) , &meta )? {
			// Nobody is left on its list.
			meta.list = None;
			self.leave_list( collection , doc , &old , &mut meta )?;
		}
		self.number( collection , doc , &mut meta )?;
		self.tx.put( DOC_META , &place , &meta )?;
		for ( place , mut kept ) in self.tx.list::<Kept>( COPIES , &place , None , usize::MAX )? {
			if kept.meta.owner == from && kept.meta.sealed.is_none() {
				kept.meta.owner = to;
				self.tx.put( COPIES , &place , &kept )?;
			}
		}
		attached::pass_on( self.tx , ( collection , doc ) , from , to )
	}
}
