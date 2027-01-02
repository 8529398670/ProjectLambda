//! A doc as the files that are attached to it need it.

use std::sync::Arc;

use anyhow::{ Context as _ , Result };
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

use super::escrow::Escrow;
use super::past::{ check_known , was_there };
use super::query::each_doc;
use super::sealed::feed_place;
use super::sharing::may_share;
use super::{
	Meta , check_id , check_right , collection , doc_key , doc_place , find , is_there , knows , may_read ,
	no_doc , sight_in , written ,
};
use crate::actions::Moment;
use crate::collections::Collection;
use crate::encryption::{ DocKey , FilesKey , Uuid , open_body , unwrap_files_keys };
use crate::lists::text::Can;
use crate::lists::{ self , Sight };
use crate::owner::AccountKeys;
use crate::people::Instance;
use crate::store::{ DOC_META , Tx , WriteTx };
use crate::wire::{ Access , Call , Failure , Input , Reach };

/// A doc that a caller can see, with what it takes to open its files.
pub( crate ) struct Holder {
	pub collection: Arc<Collection> ,
	pub doc: Uuid ,
	meta: Meta ,
}

/// The keys that the files of a doc were attached with.
pub( crate ) struct FilesKeys {
	/// The oldest first.
	older: Vec<FilesKey> ,
	/// The one for new files.
	pub own: FilesKey ,
}

impl FilesKeys {
	/// Finds the one of a file by how many there were before it.
	pub fn of( &self , before: u64 ) -> Option<&FilesKey> {
		let before = usize::try_from( before ).ok()?;
		self.older.get( before ).or( ( before == self.older.len() ).then_some( &self.own ) )
	}
}

/// The keys for the files of a doc, if the host can read it.
pub( super ) fn plain_keys( instance: &Instance , doc: Uuid , meta: &Meta ) -> Result<Option<FilesKeys>> {
	if meta.sealed.is_some() {
		return Ok( None );
	}
	let key = doc_key( instance , doc , meta )?;
	let older = match &meta.files_keys {
		Some( wrapped ) => unwrap_files_keys( &key , doc , &URL_SAFE_NO_PAD.decode( wrapped )? )? ,
		None => Vec::new() ,
	};
	Ok( Some( FilesKeys { older , own: FilesKey::of( &key ) } ) )
}

impl Holder {
	/// Finds the doc that a request names.
	pub fn named(
		tx: &Tx ,
		instance: &Instance ,
		reach: &Reach ,
		input: &Input ,
		want: Access ,
	) -> Result<Self> {
		let collection = collection( reach , instance , input , want )?;
		let id = check_id( "doc" , input.text( "doc" )? )?;
		let found = find( tx , instance , collection.id , id )?;
		let found = found.filter( |( _ , meta )| is_there( &collection , meta ) );
		let ( doc , meta ) = found.ok_or_else( no_doc )?;
		let can = if want == Access::Write { Can::Change } else { Can::Read };
		check_right( &sight_in( tx , reach , &collection ) , &meta , can )?;
		let holder = Self { collection , doc , meta };
		holder.check( tx , instance , reach , want )?;
		Ok( holder )
	}

	/// Finds a doc by its UUID. There is none if the caller cannot see it.
	pub fn of(
		tx: &Tx ,
		instance: &Instance ,
		reach: &Reach ,
		( collection , doc ): ( Uuid , Uuid ) ,
		want: Access ,
	) -> Result<Option<Self>> {
		let all = instance.collections.all();
		let Some( collection ) = all.into_iter().find( |one| one.id == collection ) else {
			return Ok( None );
		};
		let Some( access ) = reach.collections.get( &collection.name ) else { return Ok( None ) };
		let meta: Option<Meta> = tx.get( DOC_META , &doc_place( collection.id , doc ) )?;
		let sight = sight_in( tx , reach , &collection );
		let Some( meta ) = meta else { return Ok( None ) };
		if !may_read( &sight , &collection , &meta )? {
			return Ok( None );
		}
		if *access == Access::Add {
			return Ok( None );
		}
		if *access < want {
			let message = format!( "This page or lambda can only read {}." , collection.name );
			return Err( Failure::not_allowed( &message ).into() );
		}
		if want == Access::Write {
			written::check_writer( reach , &collection )?;
			check_right( &sight , &meta , Can::Change )?;
		}
		let holder = Self { collection , doc , meta };
		holder.check( tx , instance , reach , want )?;
		Ok( Some( holder ) )
	}

	/// The same two for a doc as it was after an action.
	pub fn named_past(
		tx: &Tx ,
		call: &Call ,
		instance: &Instance ,
		input: &Input ,
		moment: &Moment ,
	) -> Result<Self> {
		let collection = collection( call.reach()? , instance , input , Access::Read )?;
		check_known( tx , &collection , moment )?;
		let id = check_id( "doc" , input.text( "doc" )? )?;
		let sight = sight_in( tx , call.reach()? , &collection );
		let was = |doc: Uuid , meta: &Meta| {
			Ok::<_ , anyhow::Error>(
				knows( &sight , meta )? && was_there( &sight , &collection , doc , meta , moment )? ,
			)
		};
		let mut found = None;
		if let Some( ( doc , meta ) ) = find( tx , instance , collection.id , id )?
			&& was( doc , &meta )?
		{
			found = Some( ( doc , meta ) );
		}
		if found.is_none() {
			each_doc( tx , collection.id , |doc , meta| {
				if found.is_none() && meta.id == id && was( doc , &meta )? {
					found = Some( ( doc , meta ) );
				}
				Ok( () )
			})?;
		}
		let ( doc , meta ) = found.ok_or_else( no_doc )?;
		Ok( Self { collection , doc , meta } )
	}

	pub fn past(
		tx: &Tx ,
		instance: &Instance ,
		reach: &Reach ,
		( collection , doc ): ( Uuid , Uuid ) ,
		moment: &Moment ,
	) -> Result<Option<Self>> {
		let all = instance.collections.all();
		let Some( collection ) = all.into_iter().find( |one| one.id == collection ) else {
			return Ok( None );
		};
		if !reach.reads( &collection.name ) {
			return Ok( None );
		}
		check_known( tx , &collection , moment )?;
		let meta: Option<Meta> = tx.get( DOC_META , &doc_place( collection.id , doc ) )?;
		let Some( meta ) = meta else { return Ok( None ) };
		let sight = sight_in( tx , reach , &collection );
		if !knows( &sight , &meta )? {
			return Ok( None );
		}
		let is_there = was_there( &sight , &collection , doc , &meta , moment )?;
		Ok( is_there.then_some( Self { collection , doc , meta } ) )
	}

	/// Checks what a lambda or an API key may do with a doc that the host cannot open.
	fn check( &self , tx: &Tx , instance: &Instance , reach: &Reach , want: Access ) -> Result<()> {
		if !self.is_sealed()
			|| reach.run.is_none() && reach.keyed.is_none() && reach.key.is_none()
		{
			return Ok( () );
		}
		let given = reach.keyed.as_ref();
		let given = given.filter( |keyed| keyed.key( self.collection.id , self.doc ).is_some() );
		let Some( keyed ) = given else {
			// The rights of the account are what counts then, and those are checked already.
			let found = match Escrow::of( tx , instance , reach )? {
				Some( escrow ) if want == Access::Write => {
					escrow.key_to_change( self.collection.id , self.doc , &self.meta )?
				}
				Some( escrow ) => escrow.key( self.collection.id , self.doc , &self.meta )? ,
				None => None ,
			};
			return Ok( found.map( |_| () ).ok_or_else( || Failure::no_key( self.id() ) )? );
		};
		if want == Access::Write && !keyed.may_change( self.collection.id , self.doc , self.id() ) {
			let message = "This lambda was not allowed to change that doc.";
			return Err( Failure::not_allowed( message ).into() );
		}
		Ok( () )
	}

	/// Whether a call can delete files of it for good.
	pub fn may_erase( &self , tx: &Tx , reach: &Reach ) -> Result<bool> {
		may_share( &sight_in( tx , reach , &self.collection ) , &self.meta )
	}

	pub fn check_erase( &self , tx: &Tx , reach: &Reach ) -> Result<()> {
		if self.may_erase( tx , reach )? { Ok( () ) } else { Err( Failure::not_for_good().into() ) }
	}

	/// Fails if an account does not decide who else can use the doc.
	pub fn check_share( &self , tx: &Tx , account: Uuid ) -> Result<()> {
		if may_share( &Sight::new( tx , account ) , &self.meta )? {
			Ok( () )
		} else {
			Err( Failure::not_allowed( "Only who manages the doc can do that." ).into() )
		}
	}

	pub fn id( &self ) -> &str {
		&self.meta.id
	}

	/// Whether the host cannot open the doc.
	pub fn is_sealed( &self ) -> bool {
		self.meta.sealed.is_some()
	}

	/// The keys for the files, opened.
	pub fn files_keys( &self , tx: &Tx , instance: &Instance , reach: &Reach ) -> Result<FilesKeys> {
		let key = self.key( tx , instance , reach )?;
		// A device can have given the doc a new key since the lambda got the one it has.
		let is_old = |_| Failure::no_key( self.id() );
		let older = if let Some( wrapped ) = &self.meta.files_keys {
			unwrap_files_keys( &key , self.doc , &URL_SAFE_NO_PAD.decode( wrapped )? )
				.map_err( is_old )?
		} else {
			if self.is_sealed() {
				let body = tx.body( &doc_place( self.collection.id , self.doc ) )?;
				let body = body.context( "every doc has a body" )?;
				open_body( &key , self.doc , self.meta.revision , &body ).map_err( is_old )?;
			}
			Vec::new()
		};
		Ok( FilesKeys { older , own: FilesKey::of( &key ) } )
	}

	/// Checks that a device wrapped the key of a new file with what the doc has now, and that
	/// this is no older than the account's own key.
	pub fn is_newest( &self , tx: &Tx , input: &Input , keys: Option<&AccountKeys> ) -> Result<()> {
		if input.optional_number( "revision" )? != Some( self.meta.revision ) {
			return Err( Failure::changed( Some( self.meta.revision ) ).into() );
		}
		// Under a list it is the secret of the list that counts. The last change can be somebody
		// else's, whose keys have other numbers.
		if let Some( under ) = self.meta.list {
			let found = lists::find( tx , under.list )?;
			let is_newest = found.is_some_and( |( _ , list )| list.secret.number == under.secret );
			return is_newest.then_some( () ).ok_or_else( || Failure::sharing_changed().into() );
		}
		let newest = keys.ok_or_else( Failure::bad_signature )?.number;
		let is_newest =
			self.meta.sealed.as_ref().is_none_or( |sealed| sealed.key_number == newest );
		is_newest.then_some( () ).ok_or_else( || Failure::other_account_key( newest ).into() )
	}

	/// Notes that a file is attached with the key that the doc has now, and gives how many there
	/// were before.
	pub fn attach( &mut self , tx: &WriteTx ) -> Result<u64> {
		if !self.meta.has_new_files {
			self.meta.has_new_files = true;
			if self.is_sealed() {
				// So that every device hears of it, although the doc itself is as it was.
				let collection = self.collection.id;
				let ( bucket , place ) = feed_place( collection , &self.meta );
				tx.delete( bucket , &place )?;
				self.meta.change = Collection::next_change( tx , collection , true )?;
				let ( bucket , place ) = feed_place( collection , &self.meta );
				tx.put( bucket , &place , &self.doc )?;
			}
			tx.put( DOC_META , &doc_place( self.collection.id , self.doc ) , &self.meta )?;
		}
		self.meta.older_files_keys()
	}

	/// The key of an end-to-end doc that the host can open by itself for a lambda.
	fn host_key( &self , tx: &Tx , instance: &Instance , reach: &Reach ) -> Result<Option<DocKey>> {
		let escrow = Escrow::of( tx , instance , reach )?;
		escrow.map_or( Ok( None ) , |escrow| escrow.key( self.collection.id , self.doc , &self.meta ) )
	}

	fn key( &self , tx: &Tx , instance: &Instance , reach: &Reach ) -> Result<DocKey> {
		if !self.is_sealed() {
			return doc_key( instance , self.doc , &self.meta );
		}
		let found =
			reach.keyed.as_ref().and_then( |keyed| keyed.key( self.collection.id , self.doc ) );
		let found = match found {
			None => self.host_key( tx , instance , reach )? ,
			found => found ,
		};
		Ok( found.ok_or_else( || Failure::no_key( self.id() ) )? )
	}
}
