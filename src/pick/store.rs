//! Where the versions of the pick are, and how a new one gets there.

use anyhow::{ Context as _ , Result , ensure };
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{ Deserialize , Serialize };

use super::text::{ Pick , Wrong };
use crate::encryption::{ SignPublicKey , Statement };
use crate::json::Json;
use crate::owner::{ self , Whose };
use crate::store::{ PICKS , Tx , WriteTx };
use crate::wire::{ Failure , Input };

/// More than any pick has, in letters.
const LONGEST: usize = 400_000;

/// A version as it is kept.
#[ derive( Clone , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
pub( crate ) struct Signed {
	pub text: String ,
	/// In base64url.
	pub signature: String ,
}

impl Signed {
	pub fn to_json( &self ) -> Json {
		Json::object( [
			( "text" , self.text.as_str().into() ) ,
			( "signature" , self.signature.as_str().into() ) ,
		] )
	}
}

impl From<Wrong> for Failure {
	fn from( wrong: Wrong ) -> Self {
		match wrong {
			// Another browser was first.
			Wrong::Order => Self::changed( None ) ,
			_ => Self::bad_input( "text" , "This is not a pick." ) ,
		}
	}
}

/// The newest version. There is none until the owner picked something.
pub( crate ) fn newest( tx: &Tx ) -> Result<Option<( Pick , Signed )>> {
	let Some( ( _ , signed ) ) = tx.list_back::<Signed>( PICKS , &[] , None , 1 )?.pop() else {
		return Ok( None );
	};
	let pick = Pick::read( &signed.text ).ok().context( "the pick cannot be read" )?;
	Ok( Some( ( pick , signed ) ) )
}

/// All of them, the oldest first.
pub( crate ) fn all( tx: &Tx ) -> Result<Vec<Signed>> {
	Ok( tx.all::<Signed>( PICKS )?.into_iter().map( |( _ , signed )| signed ).collect() )
}

/// Saves a new version, if the owner's newest key signed it.
///
/// # Errors
///
/// `changed` if another browser was first, `bad_input` or `bad_signature` if it is not right, and
/// those of the disk.
pub( crate ) fn save( tx: &WriteTx , input: &Input ) -> Result<()> {
	let signed = Signed {
		text: input.text( "text" )?.to_owned() ,
		signature: input.text( "signature" )?.to_owned() ,
	};
	if signed.text.len() > LONGEST {
		return Err( Failure::too_big( LONGEST as u64 , signed.text.len() as u64 ).into() );
	}
	let pick = Pick::read( &signed.text ).map_err( Failure::from )?;
	if pick.key_number != owner::key_number( tx , Whose::Owner )? {
		return Err( Failure::list_changed().into() );
	}
	let before = newest( tx )?;
	let before = before.as_ref().map( |( pick , signed )| ( pick , signed.text.as_str() ) );
	pick.follows( before ).map_err( Failure::from )?;
	if !owner::is_by_owner( tx , &Statement::pick( &signed.text ) , &signed.signature )? {
		return Err( Failure::bad_signature().into() );
	}
	tx.put( PICKS , &pick.number.to_be_bytes() , &signed )
}

/// Whether the newest version is one of the owner's newest key. Every new key signs it again.
pub( crate ) fn is_current( tx: &Tx ) -> Result<bool> {
	let number = owner::key_number( tx , Whose::Owner )?;
	Ok( newest( tx )?.is_none_or( |( pick , _ )| pick.key_number == number ) )
}

/// Checks that each version comes after the one before, with the keys that the owner had.
///
/// # Errors
///
/// If one does not, and those of the disk.
pub( crate ) fn check_all( tx: &Tx , owners: &[ SignPublicKey ] ) -> Result<()> {
	let mut before = None::<( Pick , String )>;
	for ( _ , signed ) in tx.all::<Signed>( PICKS )? {
		let place = before.as_ref().map_or( 1 , |( pick , _ )| pick.number + 1 );
		let is_right = Pick::read( &signed.text ).ok().filter( |pick| {
			let old = before.as_ref().map( |( pick , text )| ( pick , text.as_str() ) );
			let statement = Statement::pick( &signed.text );
			let signature = URL_SAFE_NO_PAD.decode( &signed.signature ).unwrap_or_default();
			pick.follows( old ).is_ok()
				&& owners.iter().any( |key| key.check( &statement , &signature ).is_ok() )
		} );
		ensure!( is_right.is_some() , "version {place} of the overall pick is not right" );
		before = is_right.map( |pick| ( pick , signed.text ) );
	}
	Ok( () )
}
