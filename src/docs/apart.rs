//! The docs of an account that was merged, when that is taken apart. Most of them still name the
//! account and go back by themselves. Only those that the other account changed or shared since have to
//! be given back, and the end-to-end ones need a browser for that.

use anyhow::Result;
use jiff::Timestamp;

use super::carrying::{ Resigned , sign_again };
use super::copies::Kept;
use super::write::{ Who , Writer };
use super::{ AT_ONCE , Docs , LONGEST_WAIT , Meta , doc_place };
use crate::attached;
use crate::carry::SignedIn;
use crate::encryption::{ SignPublicKey , Uuid };
use crate::lists::{ self , Under };
use crate::people::Instance;
use crate::room::Asker;
use crate::store::{ COPIES , DOC_META , Tx , WriteTx };
use crate::wire::Failure;

/// The accounts of a merge: the one that went, and the one that stands for it.
#[ derive( Clone , Copy , Debug ) ]
pub( crate ) struct Pair {
	pub from: Uuid ,
	pub into: Uuid ,
}

impl Pair {
	/// Whether a doc came from the account that went.
	fn is_theirs( self , meta: &Meta ) -> bool {
		!meta.is_gone_for_good() && ( meta.owner == self.from || meta.side == Some( self.from ) )
	}

	/// Whether it has to be given back: it names the other account, or a list on which the one that went
	/// is not.
	fn needs_work( self , tx: &Tx , meta: &Meta ) -> Result<bool> {
		if !self.is_theirs( meta ) {
			return Ok( false );
		}
		let Some( under ) = meta.list else { return Ok( meta.owner != self.from ) };
		Ok( !lists::gets_to( tx , self.from , under.list )? )
	}
}

/// What goes back.
#[ derive( Clone , Debug , Default , PartialEq , Eq ) ]
pub( crate ) struct Returns {
	pub docs: u64 ,
	/// How many of them need a browser.
	pub sealed: u64 ,
	/// Those that others were given since, as their collection and UUID. They are only theirs again.
	pub shared: Vec<( Uuid , Uuid )> ,
}

impl Docs {
	/// Counts what goes back. An account that is not there any more has to be on a list by its own name.
	pub( crate ) fn count_returns( &self , instance: &Instance , pair: Pair ) -> Result<Returns> {
		let mut returns = Returns::default();
		self.each_return( instance , pair , |tx , place , meta| {
			returns.docs += 1;
			if pair.needs_work( tx , meta )? {
				returns.sealed += u64::from( meta.sealed.is_some() );
				if meta.list.is_some() {
					returns.shared.push( place );
				}
			}
			Ok( true )
		})?;
		Ok( returns )
	}

	/// The end-to-end docs that a browser has to give back, at most this many.
	pub( crate ) fn returns_due(
		&self ,
		instance: &Instance ,
		pair: Pair ,
		most: usize ,
	) -> Result<Vec<( Uuid , Uuid )>> {
		let mut found = Vec::new();
		self.each_return( instance , pair , |tx , place , meta| {
			if meta.sealed.is_some() && pair.needs_work( tx , meta )? {
				found.push( place );
			}
			Ok( found.len() < most )
		})?;
		Ok( found )
	}

	fn each_return(
		&self ,
		instance: &Instance ,
		pair: Pair ,
		mut work: impl FnMut( &Tx , ( Uuid , Uuid ) , &Meta ) -> Result<bool> ,
	) -> Result<()> {
		for collection in instance.collections.all() {
			let mut after = None::<Vec<u8>>;
			loop {
				let ( last , goes_on ) = instance.database.view( |tx| {
					let part = tx.list::<Meta>(
						DOC_META ,
						collection.id.as_bytes() ,
						after.as_deref() ,
						AT_ONCE ,
					)?;
					for ( place , meta ) in part.iter().filter( |( _ , meta )| pair.is_theirs( meta ) ) {
						if !work( tx , ( collection.id , Uuid::from_slice( &place[ 16.. ] )? ) , meta )?
						{
							return Ok( ( None , false ) );
						}
					}
					let is_last = part.len() < AT_ONCE;
					Ok( (
						part.last().filter( |_| !is_last ).map( |( place , _ )| place.clone() ) ,
						true ,
					))
				})?;
				if !goes_on {
					return Ok( () );
				}
				after = last;
				if after.is_none() {
					break;
				}
			}
		}
		Ok( () )
	}

	/// Takes docs that a browser signed again for the account that comes back.
	pub( crate ) fn give_back_signed(
		&self ,
		instance: &Instance ,
		pair: Pair ,
		signed: &[ Resigned ] ,
		signer: &SignPublicKey ,
	) -> Result<()> {
		self.return_some( instance , |writer| {
			for one in signed {
				let place = doc_place( one.collection , one.doc );
				let Some( meta ) = writer.tx.get::<Meta>( DOC_META , &place )? else { continue };
				if meta.sealed.is_none() || !pair.needs_work( writer.tx , &meta )? {
					continue;
				}
				if one.list.is_some() {
					return Err( Failure::bad_signature().into() );
				}
				let body = writer.tx.body( &place )?.ok_or_else( Failure::other_outcome )?;
				let mut next = meta.clone();
				sign_again( ( instance.id , one.collection , signer ) , one , &body , &mut next )?;
				writer.give_back( pair , ( one.collection , one.doc ) , &meta , next )?;
			}
			Ok( () )
		})
	}

	/// Gives back what the host can read, and then has `last` end the merge in the same write as the
	/// check that nothing waits for a browser any more. It says no if something does.
	pub( crate ) fn give_back_rest(
		&self ,
		instance: &Instance ,
		pair: Pair ,
		leaves_rest: bool ,
		last: impl FnOnce( &WriteTx ) -> Result<()> ,
	) -> Result<bool> {
		let mut found = Vec::new();
		self.each_return( instance , pair , |tx , place , meta| {
			if meta.sealed.is_none() && pair.needs_work( tx , meta )? {
				found.push( place );
			}
			Ok( true )
		})?;
		for some in found.chunks( AT_ONCE ) {
			self.return_some( instance , |writer| {
				some.iter().try_for_each( |place| writer.give_back_open( pair , *place ) )
			})?;
		}
		// From here on nobody saves anything until the merge is over.
		self.return_some( instance , |writer| {
			let all = writer.tx.all::<Meta>( DOC_META )?;
			for ( place , mut meta ) in all.into_iter().filter( |( _ , meta )| pair.is_theirs( meta ) ) {
				let doc = ( Uuid::from_slice( &place[ ..16 ] )? , Uuid::from_slice( &place[ 16.. ] )? );
				if !pair.needs_work( writer.tx , &meta )? {
					if meta.side.take().is_some() {
						writer.tx.replace( DOC_META , &place , &meta )?;
					}
					if meta.list.is_none() {
						// Only the host knows which those are that the other account changed last.
						lists::lose_doc( writer.tx , pair.into , doc.0 , doc.1 , writer.now )?;
					}
				} else if meta.sealed.is_none() {
					writer.give_back_open( pair , doc )?;
					lists::lose_doc( writer.tx , pair.into , doc.0 , doc.1 , writer.now )?;
				} else if leaves_rest {
					// It stays with the one that could open it last.
					let list = meta.list;
					( meta.side , meta.owner ) =
						( None , if list.is_some() { pair.into } else { meta.owner } );
					writer.tx.replace( DOC_META , &place , &meta )?;
				} else {
					return Ok( false );
				}
			}
			last( writer.tx )?;
			Ok( true )
		})
	}

	fn return_some<T>(
		&self ,
		instance: &Instance ,
		work: impl FnOnce( &mut Writer ) -> Result<T> ,
	) -> Result<T> {
		let turn = instance.database.turn( Asker::HOST , LONGEST_WAIT );
		let _turn = turn.ok_or_else( Failure::no_room )?;
		let done = self.commit( instance , Who::host( Timestamp::now() ) , work )?;
		for collection in instance.collections.all() {
			self.indexes.hold().forget( collection.stamp );
		}
		Ok( done )
	}
}

impl Writer<'_> {
	fn give_back_open( &mut self , pair: Pair , ( collection , doc ): ( Uuid , Uuid ) ) -> Result<()> {
		let meta: Option<Meta> = self.tx.get( DOC_META , &doc_place( collection , doc ) )?;
		let Some( meta ) = meta else { return Ok( () ) };
		if meta.sealed.is_some() || !pair.needs_work( self.tx , &meta )? {
			return Ok( () );
		}
		let next = Meta { list: None::<Under> , ..meta.clone() };
		self.give_back( pair , ( collection , doc ) , &meta , next )
	}

	/// Writes a doc as one of the account that comes back. Its old copies stay as they were signed. The
	/// other account still stands for it, and hears that it is gone when that ends.
	fn give_back(
		&mut self ,
		pair: Pair ,
		( collection , doc ): ( Uuid , Uuid ) ,
		old: &Meta ,
		mut next: Meta ,
	) -> Result<()> {
		( next.owner , next.side ) = ( pair.from , None );
		self.leave_list( collection , doc , old , &mut next )?;
		self.number( collection , doc , &mut next )?;
		self.tx.put( DOC_META , &doc_place( collection , doc ) , &next )?;
		for ( place , mut kept ) in
			self.tx.list::<Kept>( COPIES , &doc_place( collection , doc ) , None , usize::MAX )?
		{
			if kept.meta.owner != pair.into {
				continue;
			}
			if kept.meta.sealed.is_some() {
				let account = kept.meta.signer();
				let was =
					SignedIn { instance: self.instance.id , collection , account , id: None };
				kept.meta.signed_in.get_or_insert_with( || Box::new( was ) );
			}
			kept.meta.owner = pair.from;
			self.tx.put( COPIES , &place , &kept )?;
		}
		attached::pass_on( self.tx , ( collection , doc ) , pair.into , pair.from )
	}
}
