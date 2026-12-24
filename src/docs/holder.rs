//! A doc as the files that are attached to it need it.

use std::sync::Arc;

use anyhow::{ Context as _ , Result };
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

use super::sealed::{ change_place , read_files_key };
use super::{ Meta , check_id , collection , doc_key , doc_place , find , may , no_doc };
use crate::collections::Collection;
use crate::encryption::{ DocKey , FilesKey , Uuid , unwrap_files_key , wrap_files_key };
use crate::people::Instance;
use crate::store::{ DOC_CHANGES , DOC_META , Tx , WriteTx };
use crate::wire::{ Access , Failure , Input , Reach };

/// A doc that a caller can see, with what it takes to open its files.
pub( crate ) struct Holder {
	pub collection: Arc<Collection> ,
	pub doc: Uuid ,
	meta: Meta ,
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
		let found = found.filter( |( _ , meta )| may( reach.account , meta , want ) );
		let ( doc , meta ) = found.ok_or_else( no_doc )?;
		let holder = Self { collection , doc , meta };
		holder.check( reach , want )?;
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
		let Some( meta ) = meta.filter( |meta| may( reach.account , meta , Access::Read ) ) else {
			return Ok( None );
		};
		if *access < want {
			let message = format!( "This page or lambda can only read {}." , collection.name );
			return Err( Failure::not_allowed( &message ).into() );
		}
		let holder = Self { collection , doc , meta };
		holder.check( reach , want )?;
		Ok( Some( holder ) )
	}

	/// Checks what a lambda may do with a doc that the host cannot open.
	fn check( &self , reach: &Reach , want: Access ) -> Result<()> {
		if !self.is_sealed() || reach.run.is_none() && reach.keyed.is_none() {
			return Ok( () );
		}
		let no_key = || Failure::no_key( self.id() );
		let keyed = reach.keyed.as_ref().ok_or_else( no_key )?;
		keyed.key( self.collection.id , self.doc ).ok_or_else( no_key )?;
		if want == Access::Write && !keyed.may_change( self.collection.id , self.doc , self.id() ) {
			let message = "This lambda was not allowed to change that doc.";
			return Err( Failure::not_allowed( message ).into() );
		}
		Ok( () )
	}

	pub fn id( &self ) -> &str {
		&self.meta.id
	}

	/// Whether the host cannot open the doc.
	pub fn is_sealed( &self ) -> bool {
		self.meta.sealed.is_some()
	}

	/// The key for the files, opened. There is none before the first file.
	pub fn files_key( &self , instance: &Instance , reach: &Reach ) -> Result<Option<FilesKey>> {
		let Some( wrapped ) = &self.meta.files_key else { return Ok( None ) };
		let wrapped = URL_SAFE_NO_PAD.decode( wrapped ).context( "the key for files" )?;
		let key = self.key( instance , reach )?;
		match unwrap_files_key( &key , self.doc , self.meta.revision , &wrapped ) {
			Ok( key ) => Ok( Some( key ) ) ,
			// A device can have given the doc a new key since the lambda got the one it has.
			Err( _ ) if self.is_sealed() => Err( Failure::no_key( self.id() ).into() ) ,
			Err( error ) => Err( error ).context( "the key for files" ) ,
		}
	}

	/// The same, and makes one if there is none.
	pub fn make_files_key(
		&mut self ,
		tx: &WriteTx ,
		instance: &Instance ,
		reach: &Reach ,
	) -> Result<FilesKey> {
		if let Some( key ) = self.files_key( instance , reach )? {
			return Ok( key );
		}
		let files = FilesKey::random();
		let key = self.key( instance , reach )?;
		let wrapped = wrap_files_key( &key , self.doc , self.meta.revision , &files );
		self.save_files_key( tx , URL_SAFE_NO_PAD.encode( wrapped ) )?;
		Ok( files )
	}

	/// Takes the key for the files that a device made, if the doc has none yet. Without one it
	/// needs to have one already.
	pub fn take_files_key( &mut self , tx: &WriteTx , input: &Input ) -> Result<()> {
		let sent = read_files_key( input )?;
		let is_right = sent.is_some() != self.meta.files_key.is_some();
		let revision = input.optional_number( "revision" )?;
		if !is_right || sent.is_some() && revision != Some( self.meta.revision ) {
			return Err( Failure::changed( Some( self.meta.revision ) ).into() );
		}
		sent.map_or( Ok( () ) , |key| self.save_files_key( tx , key ) )
	}

	fn save_files_key( &mut self , tx: &WriteTx , wrapped: String ) -> Result<()> {
		self.meta.files_key = Some( wrapped );
		if self.is_sealed() {
			// So that every device hears of it, although the doc itself is as it was.
			let collection = self.collection.id;
			tx.delete( DOC_CHANGES , &change_place( collection , self.meta.change ) )?;
			self.meta.change = Collection::next_change( tx , collection , true )?;
			tx.put( DOC_CHANGES , &change_place( collection , self.meta.change ) , &self.doc )?;
		}
		tx.put( DOC_META , &doc_place( self.collection.id , self.doc ) , &self.meta )
	}

	fn key( &self , instance: &Instance , reach: &Reach ) -> Result<DocKey> {
		if !self.is_sealed() {
			return doc_key( instance , self.doc , &self.meta );
		}
		let found =
			reach.keyed.as_ref().and_then( |keyed| keyed.key( self.collection.id , self.doc ) );
		Ok( found.ok_or_else( || Failure::no_key( self.id() ) )? )
	}
}
