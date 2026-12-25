//! The permits of keyed calls. Each is kept while a doc's last change was made with it, so
//! that every device can check that change.

use std::collections::{ BTreeMap , BTreeSet };

use anyhow::{ Context as _ , Result };
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{ Deserialize , Serialize };

use super::copies::Kept;
use super::{ Meta , each };
use crate::actions;
use crate::encryption::{ SignPublicKey , Uuid };
use crate::json::{ Json , Object };
use crate::lambdas::Keyed;
use crate::owner::read_sign_key;
use crate::store::{ ACTION_NOTES , COPIES , DOC_META , PERMITS , Tx , WriteTx };

#[ derive( Serialize , Deserialize ) ]
struct Permit {
	/// Exactly what the account signed.
	text: String ,
	/// In Base64url.
	signature: String ,
	/// Which key of the account signed it.
	key_number: u64 ,
	/// How many docs were changed last with it.
	docs: u64 ,
}

/// The permit of a doc's last change, if a lambda made it.
pub( super ) fn permit_of( meta: &Meta ) -> Option<Uuid> {
	meta.sealed.as_ref().and_then( |sealed| sealed.permit )
}

/// Notes that a doc's last change is now one of this call.
pub( super ) fn hold( tx: &WriteTx , keyed: &Keyed ) -> Result<()> {
	let place = keyed.id.as_bytes();
	let mut permit = tx.get( PERMITS , place )?.unwrap_or_else( || Permit {
		text: keyed.text.clone() ,
		signature: keyed.signature.clone() ,
		key_number: keyed.key_number ,
		docs: 0 ,
	} );
	permit.docs += 1;
	tx.put( PERMITS , place , &permit )
}

/// Notes that a doc's last change is no longer one with this permit. The last doc takes the
/// permit with it.
pub( crate ) fn release( tx: &WriteTx , id: Uuid ) -> Result<()> {
	let mut permit: Permit = tx.get( PERMITS , id.as_bytes() )?.context( "a permit is missing" )?;
	permit.docs -= 1;
	if permit.docs == 0 {
		tx.delete( PERMITS , id.as_bytes() )
	} else {
		tx.put( PERMITS , id.as_bytes() , &permit )
	}
}

/// Notes that one more thing from another database is there because of a permit.
pub( super ) fn take( from: &Tx , out: &WriteTx , id: Uuid ) -> Result<()> {
	let place = id.as_bytes();
	let permit = match out.get( PERMITS , place )? {
		Some( permit ) => Some( permit ) ,
		None => from.get( PERMITS , place )?.map( |permit: Permit| Permit { docs: 0 , ..permit } ) ,
	};
	let mut permit = permit.context( "a permit is missing" )?;
	permit.docs += 1;
	out.put( PERMITS , place , &permit )
}

/// Counts anew what each permit is needed for, and leaves only those that are.
pub( super ) fn recount( tx: &WriteTx ) -> Result<()> {
	let mut counts = BTreeMap::<Uuid , u64>::new();
	let mut count = |permit: Option<Uuid>| {
		if let Some( permit ) = permit {
			*counts.entry( permit ).or_default() += 1;
		}
		Ok( () )
	};
	each::<Meta>( tx , DOC_META , |_ , meta| count( permit_of( &meta ) ) )?;
	each::<Kept>( tx , COPIES , |_ , kept| count( permit_of( &kept.meta ) ) )?;
	each::<actions::Kept>( tx , ACTION_NOTES , |_ , note| match note {
		actions::Kept::Sealed( note ) => count( note.permit ) ,
		_ => Ok( () ) ,
	} )?;
	for ( place , mut permit ) in tx.all::<Permit>( PERMITS )? {
		match counts.remove( &Uuid::from_slice( &place )? ) {
			Some( docs ) => {
				permit.docs = docs;
				tx.put( PERMITS , &place , &permit )?;
			}
			None => tx.delete( PERMITS , &place )? ,
		}
	}
	anyhow::ensure!( counts.is_empty() , "a permit is missing" );
	Ok( () )
}

/// What an account signed about a lambda.
pub( super ) struct OfAccount {
	/// Which key of the account that was.
	pub number: u64 ,
	pub text: String ,
	pub signature: Vec<u8> ,
}

/// The key that signs for the lambda of a permit, and what the account signed about it.
pub( super ) fn signer_of( tx: &Tx , id: Uuid ) -> Result<( SignPublicKey , OfAccount )> {
	#[ derive( Deserialize ) ]
	struct Signer {
		sign: String ,
	}
	let permit: Permit = tx.get( PERMITS , id.as_bytes() )?.context( "a permit is missing" )?;
	let Signer { sign } = serde_json::from_str( &permit.text )?;
	let signer = read_sign_key( &sign ).context( "a permit has no key" )?;
	let signature = URL_SAFE_NO_PAD.decode( &permit.signature )?;
	Ok( ( signer , OfAccount { number: permit.key_number , text: permit.text , signature } ) )
}

/// The permits that one answer needs, each once.
#[ derive( Default ) ]
pub( super ) struct Permits( BTreeSet<Uuid> );

impl Permits {
	/// Adds the permit of a doc, and gives how many bytes that adds to the answer.
	pub fn add( &mut self , tx: &Tx , meta: &Meta ) -> Result<u64> {
		permit_of( meta ).map_or( Ok( 0 ) , |id| self.add_id( tx , id ) )
	}

	/// The same for a permit itself.
	pub fn add_id( &mut self , tx: &Tx , id: Uuid ) -> Result<u64> {
		if self.0.insert( id ) { Ok( show( tx , id )?.to_string().len() as u64 ) } else { Ok( 0 ) }
	}

	/// The field of the answer, if it needs one.
	pub fn field( &self , tx: &Tx ) -> Result<Option<( &'static str , Json )>> {
		if self.0.is_empty() {
			return Ok( None );
		}
		let shown = self.0.iter().map( |id| Ok( ( id.to_string() , show( tx , *id )? ) ) );
		Ok( Some( ( "permits" , Json::Object( shown.collect::<Result<Object>>()? ) ) ) )
	}
}

fn show( tx: &Tx , id: Uuid ) -> Result<Json> {
	let permit: Permit = tx.get( PERMITS , id.as_bytes() )?.context( "a permit is missing" )?;
	Ok( Json::object( [
		( "text" , permit.text.into() ) ,
		( "signature" , permit.signature.into() ) ,
		( "key_number" , permit.key_number.into() ) ,
	] ) )
}
