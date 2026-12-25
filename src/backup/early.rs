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
}

/// Notes one, unless it was in the trash for long enough. That is over at `until`.
pub fn note( tx: &WriteTx , kind: Kind , collection: Uuid , id: Uuid , until: Timestamp ) -> Result<()> {
	let at = Timestamp::now();
	if until <= at {
		return Ok( () );
	}
	tx.put( GONE_EARLY , id.as_bytes() , &Early { kind , collection , at , sent: None } )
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
