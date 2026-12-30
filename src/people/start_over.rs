//! For an owner who has lost every device, every passkey and the recovery key. The next link from
//! `host owner-link` leads to a new recovery key and new keys for the accounts. What only the
//! old ones open goes to the trash, and the old owner list is kept as long as that, in case the
//! recovery key turns up.
//!
//! Both change places each time, so nothing that was made in between is lost either.

use anyhow::Result;
use jiff::{ SignedDuration , Timestamp };
use serde::{ Deserialize , Serialize };
use serde_json::Value;

use super::passwords::forget_ways;
use super::restoring::end_all_of;
use super::sessions::Way;
use super::{ Account , People , SignedText , find_owner };
use crate::activity::{ self , By };
use crate::encryption::Uuid;
use crate::json::Json;
use crate::owner::{ self , Whose };
use crate::store::{
	ACCOUNT_KEYS , ACCOUNT_PUBLIC , ACCOUNTS , Bucket , HOLDERS , LINKS , OWNER_LISTS , OWNER_RECOVERY ,
	PICKS , SET_ASIDE , Tx , WriteTx ,
};

const KEPT_FOR: SignedDuration = SignedDuration::from_hours( 30 * 24 );

/// What makes up an owner list and all that hangs on it.
/// The last one also has the keys of others, which stay.
const LIST: [ Bucket; 6 ] =
	[ OWNER_LISTS , HOLDERS , ACCOUNT_KEYS , ACCOUNT_PUBLIC , OWNER_RECOVERY , PICKS ];

/// Where `SET_ASIDE` has the other list, the number of the first key of a new one, and what is
/// still to be done with the docs.
const OTHER: &[ u8 ] = b"other";
const FIRST: &[ u8 ] = b"first";
const DOCS: &[ u8 ] = b"docs";

/// How many numbers are left out for new keys, so that the old list can go on as well and no
/// number ever stands for two keys.
const ROOM: u64 = 1000;

/// An owner list that is not in use.
#[ derive( Clone , Debug , Serialize , Deserialize ) ]
struct Other {
	/// When it was set aside, in whole seconds. The docs went to the trash at the same time.
	at: Timestamp ,
	last_key: u64 ,
	/// The records of each bucket of `LIST`.
	records: Vec<Vec<( Vec<u8> , Value )>> ,
	/// The public keys of the owner's accounts.
	public: Vec<( Uuid , Option<SignedText> )> ,
}

/// What has to happen to the docs that only one of the two lists opens.
#[ derive( Clone , Copy , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
pub( crate ) struct Sorting {
	/// When those went to the trash that cannot be opened now.
	pub at: Timestamp ,
	/// Which of the trash come back, by when they went there.
	pub back: Option<Timestamp> ,
}

impl People {
	/// Sets the owner list aside, or puts the other one back. The owner is signed out everywhere. It gives
	/// what is wrong if it cannot be done. The docs are sorted afterwards.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn start_over( &self , is_back: bool ) -> Result<Result<() , &'static str>> {
		let now = Timestamp::from_second( ( self.now )().as_second() )?;
		let done = self.database.update( |tx| {
			let other = other( tx )?.filter( |other| other.at + KEPT_FOR > now );
			let has_list = owner::has_list( tx , Whose::Owner )?;
			let sorting = if is_back {
				let Some( other ) = other else {
					return Ok( Err( "there is no older owner list to go back to" ) );
				};
				let current = take( tx , now )?;
				put( tx , &other )?;
				tx.delete( SET_ASIDE , FIRST )?;
				if has_list {
					tx.put( SET_ASIDE , OTHER , &current )?;
				} else {
					tx.delete( SET_ASIDE , OTHER )?;
				}
				Sorting { at: now , back: Some( other.at ) }
			} else {
				if !has_list {
					return Ok( Err(
						"there is no owner list. host owner-link leads to a new one" ,
					));
				}
				let current = take( tx , now )?;
				let last = other.map_or( 0 , |other| other.last_key ).max( current.last_key );
				tx.replace( SET_ASIDE , FIRST , &( last + ROOM ) )?;
				tx.put( SET_ASIDE , OTHER , &current )?;
				Sorting { at: now , back: None }
			};
			tx.replace( SET_ASIDE , DOCS , &sorting )?;
			if let Some( ( owner , _ ) ) = find_owner( tx )? {
				// The old devices keep what they have, because `--back` may need it.
				end_all_of( tx , owner , Way::PutOut )?;
				forget_ways( tx , owner )?;
			}
			tx.delete_all( LINKS , &[] )?;
			#[ cfg( feature = "portal" ) ]
			crate::portal::end( tx , None )?;
			let what = if is_back { "start_over_back" } else { "start_over" };
			activity::note( tx , now , By::Machine , what , "" )?;
			Ok( Ok( () ) )
		})?;
		self.end_page_keys()?;
		Ok( done )
	}

	/// What is still to be done with the docs.
	pub( crate ) fn sorting( &self ) -> Result<Option<Sorting>> {
		self.database.view( |tx| tx.get( SET_ASIDE , DOCS ) )
	}

	/// That it is done.
	pub( crate ) fn sorted( &self ) -> Result<()> {
		self.database.update( |tx| tx.delete( SET_ASIDE , DOCS ) )
	}

	/// The accounts and the numbers of the keys that the owner list in use opens.
	pub( crate ) fn opened_keys( &self ) -> Result<Vec<( Uuid , u64 )>> {
		self.database.view( |tx| {
			let places = tx.places( ACCOUNT_KEYS , &[] , None , usize::MAX )?;
			places.iter().map( |place| owner::read_place( place ) ).collect()
		})
	}

	/// The owner's own accounts.
	pub( crate ) fn owned_accounts( &self ) -> Result<Vec<Uuid>> {
		self.database.view( |tx| {
			let Some( ( owner , _ ) ) = find_owner( tx )? else { return Ok( Vec::new() ) };
			Ok( accounts_of( tx , owner )?.into_iter().map( |( id , _ )| id ).collect() )
		})
	}

	/// Leaves nothing of a list that was set aside for long enough.
	pub( crate ) fn forget_other_list( &self , now: Timestamp ) -> Result<()> {
		let is_over = |tx: &Tx| Ok( other( tx )?.is_some_and( |other| other.at + KEPT_FOR <= now ) );
		if self.database.view( is_over )? {
			// The owner can have started over meanwhile, and that sets another list aside.
			self.database
				.update( |tx| if is_over( tx )? { tx.delete( SET_ASIDE , OTHER ) } else { Ok( () ) } )?;
		}
		Ok( () )
	}
}

/// A backup from before the owner started over still has docs that nobody can open.
pub( crate ) fn sort_after_restore( tx: &WriteTx ) -> Result<()> {
	match other( tx )? {
		Some( other ) => tx.put( SET_ASIDE , DOCS , &Sorting { at: other.at , back: None } ) ,
		None => Ok( () ) ,
	}
}

fn other( tx: &Tx ) -> Result<Option<Other>> {
	tx.get( SET_ASIDE , OTHER )
}

/// The number of the first key of a new list, while the host waits for one.
pub( super ) fn first_key( tx: &Tx ) -> Result<Option<u64>> {
	tx.get( SET_ASIDE , FIRST )
}

/// There is a new list.
pub( super ) fn has_begun( tx: &WriteTx ) -> Result<()> {
	tx.delete( SET_ASIDE , FIRST )
}

/// What a browser needs to make a new list, or nothing.
pub( super ) fn show( tx: &Tx ) -> Result<Json> {
	let ( Some( first ) , Some( ( owner , _ ) ) ) = ( first_key( tx )? , find_owner( tx )? ) else {
		return Ok( Json::Null );
	};
	let accounts = accounts_of( tx , owner )?.into_iter().map( |( id , _ )| Json::from( id ) );
	Ok( Json::object( [ ( "key_number" , first.into() ) , ( "accounts" , Json::List( accounts.collect() ) ) ] ) )
}

pub( super ) fn accounts_of( tx: &Tx , person: Uuid ) -> Result<Vec<( Uuid , Account )>> {
	let mut found = Vec::new();
	for ( place , account ) in tx.all::<Account>( ACCOUNTS )? {
		if account.person == person {
			found.push( ( Uuid::from_slice( &place )? , account ) );
		}
	}
	Ok( found )
}

/// Takes the list in use away, with everything that hangs on it.
fn take( tx: &WriteTx , at: Timestamp ) -> Result<Other> {
	let last_key = owner::key_number( tx , Whose::Owner )?;
	let mut records = Vec::new();
	let accounts = match find_owner( tx )? {
		Some( ( owner , _ ) ) => accounts_of( tx , owner )? ,
		None => Vec::new() ,
	};
	let is_own = |place: &[ u8 ]| accounts.iter().any( |( id , _ )| place.starts_with( id.as_bytes() ) );
	for bucket in LIST {
		let mut all = tx.all::<Value>( bucket )?;
		all.retain( |( place , _ )| bucket != ACCOUNT_PUBLIC || is_own( place ) );
		for ( place , _ ) in &all {
			tx.delete( bucket , place )?;
		}
		records.push( all );
	}
	let mut public = Vec::new();
	for ( id , mut account ) in accounts {
		public.push( ( id , account.public.take() ) );
		tx.put( ACCOUNTS , id.as_bytes() , &account )?;
	}
	Ok( Other { at , last_key , records , public } )
}

fn put( tx: &WriteTx , other: &Other ) -> Result<()> {
	for ( bucket , records ) in LIST.into_iter().zip( &other.records ) {
		for ( place , record ) in records {
			tx.put( bucket , place , record )?;
		}
	}
	for ( id , public ) in &other.public {
		if let Some( mut account ) = tx.get::<Account>( ACCOUNTS , id.as_bytes() )? {
			account.public.clone_from( public );
			tx.put( ACCOUNTS , id.as_bytes() , &account )?;
		}
	}
	Ok( () )
}
