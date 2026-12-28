//! End-to-end docs that a request with an API key opens and changes. The secret of the key opens
//! the keys of collections that browsers sealed for it, and only as far as its account signed.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use anyhow::{ Context as _ , Result };
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

use super::Meta;
use super::escrow::{ number_of , source_of };
use super::rights::{ Subkey , kept_right , newest_list };
use crate::api_keys::Opener;
use crate::api_keys::rights::{ May , Right , RightKind };
use crate::encryption::{
	CollectionKey , DocKey , SignKey , SubkeyOf , Uuid , WRAPPED_KEY_SIZE , WrappedFor , open_subkey ,
	unwrap_for_collection , wrap_for_collection ,
};
use crate::lists;
use crate::store::{ KEY_SUBKEYS , Tx };
use crate::wire::Reach;

/// What one request can open with its API key.
pub( super ) struct ByKey<'a> {
	tx: &'a Tx ,
	opener: Arc<Opener> ,
	account: Uuid ,
	right: Right ,
	/// A lambda that was called with the key adds docs as the key, and opens none.
	only_adds: bool ,
	/// The keys of collections that were opened already.
	opened: RefCell<HashMap<SubkeyOf , Option<Rc<CollectionKey>>>> ,
	/// Whether whoever manages a list lets keys open its docs.
	lists: RefCell<HashMap<Uuid , bool>> ,
}

/// A new key of a doc, as it is saved.
pub( super ) struct NewKey {
	pub key: DocKey ,
	pub wrapped: Vec<u8> ,
	/// Of the key of the account, or the secret of the list.
	pub number: u64 ,
}

impl<'a> ByKey<'a> {
	/// There is none if this is no request with an API key, or if its account signed nothing for
	/// it that still counts.
	pub fn of( tx: &'a Tx , reach: &Reach ) -> Result<Option<Self>> {
		let Some( opener ) = &reach.opener else { return Ok( None ) };
		let Some( list ) = newest_list( tx , reach.account )? else { return Ok( None ) };
		let Some( ( kept , right ) ) = kept_right( tx , opener.key )? else { return Ok( None ) };
		// Whoever writes on the disk cannot put another key in its place.
		let is_own = list.has( opener.key , &kept.text )
			&& right.kind == RightKind::Key
			&& right.id == opener.key
			&& right.account == reach.account
			&& ( opener.is_all || right.named().is_some() )
			&& right.signer().as_ref() == Some( &opener.sign_key().public() )
			&& right.box_key().as_ref() == Some( &opener.box_key().public() );
		Ok( is_own.then( || Self {
			tx ,
			opener: Arc::clone( opener ) ,
			account: reach.account ,
			right ,
			only_adds: reach.run.is_some() ,
			opened: RefCell::default() ,
			lists: RefCell::default() ,
		}))
	}

	pub fn may_change( &self , collection: Uuid ) -> bool {
		self.right.may( collection ) == Some( May::Change )
	}

	/// The API key, which its changes name.
	pub fn id( &self ) -> Uuid {
		self.opener.key
	}

	pub fn signer( &self ) -> &SignKey {
		self.opener.sign_key()
	}

	fn is_allowed( &self , whose: Uuid ) -> Result<bool> {
		if whose == self.account {
			return Ok( true );
		}
		if let Some( known ) = self.lists.borrow().get( &whose ) {
			return Ok( *known );
		}
		let is_allowed = lists::find( self.tx , whose )?.is_some_and( |( head , _ )| !head.no_keys );
		self.lists.borrow_mut().insert( whose , is_allowed );
		Ok( is_allowed )
	}

	fn open( &self , of: SubkeyOf ) -> Result<Option<Vec<u8>>> {
		let Some( kept ) = self.tx.get::<Subkey>( KEY_SUBKEYS , &of.place() )? else {
			return Ok( None );
		};
		let sealed = URL_SAFE_NO_PAD.decode( &kept.sealed )?;
		// A browser can have sealed something else. Then it opens nothing.
		Ok( open_subkey( self.opener.box_key() , of , &sealed ).ok().map( |raw| raw.to_vec() ) )
	}

	/// What wraps the keys of the docs in a collection that are under this.
	fn wraps(
		&self ,
		collection: Uuid ,
		whose: Uuid ,
		number: u64 ,
	) -> Result<Option<Rc<CollectionKey>>> {
		if self.right.may( collection ).is_none() || !self.is_allowed( whose )? {
			return Ok( None );
		}
		let of = SubkeyOf { key: self.opener.key , whose , number , item: collection };
		if let Some( known ) = self.opened.borrow().get( &of ) {
			return Ok( known.clone() );
		}
		let found = self.open( of )?.and_then( CollectionKey::read ).map( Rc::new );
		self.opened.borrow_mut().insert( of , found.clone() );
		Ok( found )
	}

	/// The key of a doc, if this can open it.
	pub fn key( &self , collection: Uuid , doc: Uuid , meta: &Meta ) -> Result<Option<DocKey>> {
		if self.only_adds {
			return Ok( None );
		}
		let Some( ( whose , wrapped_for ) ) = source_of( meta ) else { return Ok( None ) };
		let number = number_of( wrapped_for );
		let wrapped = URL_SAFE_NO_PAD.decode( &meta.key )?;
		if wrapped.len() == WRAPPED_KEY_SIZE {
			let wraps = self.wraps( collection , whose , number )?;
			return Ok( wraps.and_then( |wraps| {
				unwrap_for_collection( &wraps , collection , doc , wrapped_for , &wrapped ).ok()
			}));
		}
		// A lambda made it, and its key is sealed to the account. A browser sealed it for this key
		// by itself.
		if self.right.may( collection ).is_none() || !self.is_allowed( whose )? {
			return Ok( None );
		}
		let of = SubkeyOf { key: self.opener.key , whose , number , item: doc };
		Ok( self.open( of )?.and_then( DocKey::read ) )
	}

	/// Makes a new key for a doc: one of the account, or one under this list. It is wrapped with
	/// the newest that this API key has, as browsers seal the next one a little later.
	pub fn make( &self , collection: Uuid , doc: Uuid , list: Option<Uuid> ) -> Result<Option<NewKey>> {
		let whose = list.unwrap_or( self.account );
		let prefix = [ self.opener.key.as_bytes() , whose.as_bytes() ].concat();
		let mut places = self.tx.places( KEY_SUBKEYS , &prefix , None , usize::MAX )?;
		while let Some( place ) = places.pop() {
			let of = SubkeyOf::read( &place ).context( "the place of a sealed key" )?;
			if of.item != collection {
				continue;
			}
			if let Some( wraps ) = self.wraps( collection , whose , of.number )? {
				let wrapped_for = match list {
					Some( list ) => WrappedFor::List( list , of.number ) ,
					None => WrappedFor::Account( of.number ) ,
				};
				let key = DocKey::random();
				let wrapped = wrap_for_collection( &wraps , collection , doc , wrapped_for , &key );
				return Ok( Some( NewKey { key , wrapped , number: of.number } ) );
			}
		}
		Ok( None )
	}
}
