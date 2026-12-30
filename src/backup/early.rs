//! What was deleted for good before its time in the trash was over. A backup from before that
//! still has it, so whoever restores one has to know.

use anyhow::Result;
use jiff::Timestamp;
use serde::{ Deserialize , Serialize };

use crate::encryption::Uuid;
use crate::store::{ GONE_EARLY , Tx , WriteTx };

#[ derive( Clone , Copy , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
#[ serde( rename_all = "lowercase" ) ]
pub enum Kind {
	Doc ,
	File ,
	/// With everything in it.
	Collection ,
}

/// What is known of one, by its UUID.
#[ derive( Clone , Copy , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
pub struct Early {
	pub kind: Kind ,
	pub collection: Uuid ,
	pub at: Timestamp ,
	/// The number of the file that has it, once that was sent.
	pub sent: Option<u64> ,
	/// It came back with an import since then, and stays after a restore.
	#[ serde( default , skip_serializing_if = "std::ops::Not::not" ) ]
	pub is_back: bool ,
}

/// Notes one, unless it was in the trash for long enough. That is over at `until`.
pub fn note( tx: &WriteTx , kind: Kind , collection: Uuid , id: Uuid , until: Timestamp ) -> Result<()> {
	let at = Timestamp::now();
	if until <= at {
		return Ok( () );
	}
	let early = Early { kind , collection , at , sent: None , is_back: false };
	tx.replace( GONE_EARLY , id.as_bytes() , &early )
}

/// Notes that something is there again, if a restore would take it away. A file that says so can
/// be out already, so the next one says that it is back.
pub fn come_back( tx: &WriteTx , collection: Uuid , id: Uuid ) -> Result<()> {
	let Some( early ) = tx.get::<Early>( GONE_EARLY , id.as_bytes() )? else { return Ok( () ) };
	// A doc is known by its collection too, and stays gone in the other one.
	if early.is_back || early.kind == Kind::Doc && early.collection != collection {
		return Ok( () );
	}
	let early = Early { collection , at: Timestamp::now() , sent: None , is_back: true , ..early };
	tx.put( GONE_EARLY , id.as_bytes() , &early )
}

pub fn all( tx: &Tx ) -> Result<Vec<( Uuid , Early )>> {
	let all = tx.all( GONE_EARLY )?.into_iter();
	all.map( |( place , early )| Ok( ( Uuid::from_slice( &place )? , early ) ) ).collect()
}

/// Forgets what every backup that is still there knows by itself.
pub fn forget( tx: &WriteTx , before: Timestamp ) -> Result<()> {
	for ( id , early ) in all( tx )? {
		if early.at < before {
			tx.delete( GONE_EARLY , id.as_bytes() )?;
		}
	}
	Ok( () )
}
