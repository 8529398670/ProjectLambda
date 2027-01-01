//! What a browser has not heard of yet. It gets one text to come back with, which says nothing: it
//! is sealed by the host, always as long, and different each time.

use std::collections::BTreeMap;

use anyhow::Result;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use jiff::{ SignedDuration , Timestamp };
use serde::{ Deserialize , Serialize };

use super::stands::with_behind;
use super::store::{ Reaches , pair };
use crate::collections::Collection;
use crate::encryption::{ RecordKey , Uuid , open_record , seal_record };
use crate::keeping::trusted_now;
use crate::links;
use crate::store::{ LISTS_OF , LOST , Tx , WriteTx };
use crate::wire::Failure;

/// What these texts are sealed for, beside the collection and the account.
const PLACE: &str = "positions";

/// How long it is said that somebody lost a doc.
const TOLD_FOR: SignedDuration = SignedDuration::from_hours( 366 * 24 );

/// How far a browser has come in one collection.
#[ derive( Clone , Copy , Debug , Default , PartialEq , Eq ) ]
pub( crate ) struct Position {
	/// The last change that it knows, of all that it could see then.
	pub change: u64 ,
	/// The last list that it knows, by the number of when the account came to it.
	pub joined: u64 ,
	/// How far it has come in the list after that.
	pub within: u64 ,
}

impl Position {
	fn place( collection: Uuid , account: Uuid ) -> Vec<u8> {
		pair( collection , account )
	}

	pub fn read(
		key: &RecordKey ,
		collection: Uuid ,
		account: Uuid ,
		text: Option<&str> ,
	) -> Result<Self , Failure> {
		let Some( text ) = text.filter( |text| !text.is_empty() ) else { return Ok( Self::default() ) };
		let wrong = || Failure::bad_input( "after" , "That position is not good." );
		let sealed = URL_SAFE_NO_PAD.decode( text ).map_err( |_| wrong() )?;
		let raw = open_record( key , PLACE , &Self::place( collection , account ) , &sealed );
		let raw = <[ u8; 24 ]>::try_from( raw.map_err( |_| wrong() )? ).map_err( |_| wrong() )?;
		let number =
			|at: usize| raw[ at..at + 8 ].iter().fold( 0 , |sum , byte| sum << 8 | u64::from( *byte ) );
		Ok( Self { change: number( 0 ) , joined: number( 8 ) , within: number( 16 ) } )
	}

	pub fn show( self , key: &RecordKey , collection: Uuid , account: Uuid ) -> String {
		let raw = [ self.change , self.joined , self.within ].map( u64::to_be_bytes ).concat();
		let place = Self::place( collection , account );
		URL_SAFE_NO_PAD.encode( seal_record( key , PLACE , &place , &raw ) )
	}
}

/// The lists that an account gets to, with the number of when it came to each, in that order.
/// One that it gets to in more than one way counts from the last of them.
pub( crate ) fn of_account( tx: &Tx , account: Uuid ) -> Result<Vec<( u64 , Uuid )>> {
	let own = with_behind( tx , account )?;
	let [ account ] = own[ .. ] else {
		let mut all = BTreeMap::<Uuid , u64>::new();
		for account in own {
			for ( at , list ) in alone( tx , account )? {
				let last = all.entry( list ).or_default();
				*last = at.max( *last );
			}
		}
		let mut found: Vec<_> = all.into_iter().map( |( list , at )| ( at , list ) ).collect();
		found.sort_unstable();
		return Ok( found );
	};
	alone( tx , account )
}

/// The same without the accounts that were merged into it.
pub( super ) fn alone( tx: &Tx , account: Uuid ) -> Result<Vec<( u64 , Uuid )>> {
	let found = tx.list::<Reaches>( LISTS_OF , account.as_bytes() , None , usize::MAX )?;
	let mut found = found
		.into_iter()
		.map( |( place , one )| Ok( ( one.at , Uuid::from_slice( &place[ 16.. ] )? ) ) )
		.collect::<Result<Vec<_>>>()?;
	found.sort_unstable();
	if found.is_empty()
		&& let Some( ( list , _ ) ) = links::view_of( tx , account , trusted_now() )?.flatten()
	{
		// A link has had its list from the start.
		found.push( ( 1 , list ) );
	}
	Ok( found )
}

/// What an account can no longer read.
#[ derive( Clone , Copy , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
pub( crate ) struct Lost {
	pub at: Timestamp ,
	/// One doc, or else everything under a list.
	#[ serde( default ) ]
	pub doc: Option<Uuid> ,
	#[ serde( default ) ]
	pub list: Option<Uuid> ,
}

/// Remembers something that an account lost, for each of its browsers.
pub( super ) fn lose( tx: &WriteTx , account: Uuid , collection: Uuid , lost: Lost ) -> Result<()> {
	let number = Collection::next_change( tx , collection , false )?;
	let place = [ &pair( account , collection )[ .. ] , &number.to_be_bytes() ].concat();
	tx.put( LOST , &place , &lost )
}

pub( crate ) fn lose_doc(
	tx: &WriteTx ,
	account: Uuid ,
	collection: Uuid ,
	doc: Uuid ,
	at: Timestamp ,
) -> Result<()> {
	lose( tx , account , collection , Lost { at , doc: Some( doc ) , list: None } )
}

/// Forgets what every browser has had a year to hear of.
pub( crate ) fn thin_lost( tx: &WriteTx , now: Timestamp ) -> Result<()> {
	for ( place , lost ) in tx.all::<Lost>( LOST )? {
		if lost.at + TOLD_FOR < now {
			tx.delete( LOST , &place )?;
		}
	}
	Ok( () )
}
