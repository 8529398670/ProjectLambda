//! Who holds the owner key. One secret opens the owner's own accounts, and the host
//! never has it: it keeps a sealed copy for each device, passkey and recovery key,
//! and a list of them that the owner key itself has signed.
//!
//! The host checks each change of that list before it saves it, and each device
//! checks all of it again. So a host that lies about who is on it is noticed.

mod list;
mod save;

use anyhow::{ Context as _ , Result };
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{ Deserialize , Serialize };

use crate::encryption::{ BoxPublicKey , SignPublicKey , Statement , Uuid };
use crate::json::Json;
use crate::store::{ ACCOUNT_KEYS , HOLDERS , OWNER_LISTS , Tx };
use crate::wire::Failure;
use list::{ HolderKind , List , Version , Wrong };
pub use save::{ AccountKeys , Change };
pub( crate ) use save::{ LONGEST_APP_KEYS , LONGEST_KEY , add_account , read_id , read_sealed };

/// What the host has of one holder: enough to seal to it and to know it again.
#[ derive( Clone , Debug , Serialize , Deserialize ) ]
struct HolderRecord {
	kind: HolderKind ,
	/// Its whole public keys, in base64url.
	#[ serde( rename = "box" ) ]
	seal: String ,
	sign: String ,
	/// The owner secret, sealed to it.
	key: String ,
	/// What a passkey or the recovery key knows the host and the list by. Only it can
	/// open or make one.
	anchor: Option<String> ,
}

/// What a passkey or the recovery key shows to sign in a device.
pub struct SignIn<'a> {
	pub holder: Uuid ,
	/// The hash of the connection that it came through.
	pub handshake: &'a [ u8; 32 ] ,
	pub device_box: &'a BoxPublicKey ,
	pub device_sign: &'a SignPublicKey ,
	pub signature: &'a [ u8 ] ,
}

/// Whether a passkey or the recovery key signed this. A device is no way in: it has a
/// session of its own.
///
/// # Errors
///
/// Those of the disk.
pub fn lets_in( tx: &Tx , sign_in: &SignIn<'_> ) -> Result<bool> {
	let found: Option<HolderRecord> = tx.get( HOLDERS , sign_in.holder.as_bytes() )?;
	let Some( found ) = found.filter( |found| found.kind != HolderKind::Device ) else {
		return Ok( false );
	};
	let key = read_sign_key( &found.sign ).context( "the key of a holder" )?;
	let statement =
		Statement::holder_sign_in( sign_in.handshake , sign_in.device_box , sign_in.device_sign );
	Ok( key.check( &statement , sign_in.signature ).is_ok() )
}

/// What a device needs to open the owner secret, or what the passkey or recovery key
/// needs that signed it in: the sealed secret, the list from one version on, and the
/// sealed keys of the accounts. For a new secret it also needs the public keys of every
/// holder, and `is_signed_in` tells which devices are gone. `is_due` says that there has
/// to be one, though nobody on the list is gone.
///
/// # Errors
///
/// Those of the disk.
pub fn read(
	tx: &Tx ,
	device: Uuid ,
	entered_with: Option<Uuid> ,
	from: Option<u64> ,
	is_due: bool ,
	is_signed_in: impl Fn( Uuid ) -> Result<bool> ,
) -> Result<Json> {
	let mut holder = Json::Null;
	for id in [ Some( device ) , entered_with ].into_iter().flatten() {
		if let Some( found ) = tx.get::<HolderRecord>( HOLDERS , id.as_bytes() )? {
			holder = Json::object( [
				( "id" , id.into() ) ,
				( "key" , found.key.into() ) ,
				( "anchor" , found.anchor.into() ) ,
			] );
			break;
		}
	}
	let mut holders = Vec::new();
	for ( place , found ) in tx.all::<HolderRecord>( HOLDERS )? {
		let id = Uuid::from_slice( &place )?;
		let gone = found.kind == HolderKind::Device && !is_signed_in( id )?;
		holders.push( Json::object( [
			( "id" , id.into() ) ,
			( "box" , found.seal.into() ) ,
			( "sign" , found.sign.into() ) ,
			( "gone" , gone.into() ) ,
		] ) );
	}
	let mut accounts = Vec::new();
	for ( place , key ) in tx.all::<String>( ACCOUNT_KEYS )? {
		let ( account , number ) = read_place( &place )?;
		accounts.push( Json::object( [
			( "id" , account.into() ) ,
			( "number" , number.into() ) ,
			( "key" , key.into() ) ,
		] ) );
	}
	let mut answer = vec![
		( "device" , device.into() ) ,
		( "holder" , holder ) ,
		( "holders" , Json::List( holders ) ) ,
		( "versions" , versions_from( tx , from )? ) ,
		( "accounts" , Json::List( accounts ) ) ,
	];
	if is_due {
		answer.push( ( "is_due" , true.into() ) );
	}
	Ok( Json::object( answer ) )
}

/// The list alone, from one version on.
///
/// # Errors
///
/// Those of the disk.
pub fn read_list( tx: &Tx , from: Option<u64> ) -> Result<Json> {
	Ok( Json::object( [ ( "versions" , versions_from( tx , from )? ) ] ) )
}

/// Without a number there are none.
fn versions_from( tx: &Tx , from: Option<u64> ) -> Result<Json> {
	let mut versions = Vec::new();
	if let Some( from ) = from {
		let before = from.checked_sub( 1 ).map( u64::to_be_bytes );
		let after = before.as_ref().map( <[ u8; 8 ]>::as_slice );
		for ( _ , version ) in tx.list::<Version>( OWNER_LISTS , &[] , after , usize::MAX )? {
			versions.push( Json::object( [
				( "text" , version.text.into() ) ,
				( "signature" , version.signature.into() ) ,
			] ) );
		}
	}
	Ok( Json::List( versions ) )
}

/// The number of the newest owner key, or 0 if there is none.
///
/// # Errors
///
/// Those of the disk.
pub fn key_number( tx: &Tx ) -> Result<u64> {
	let Some( newest ) = newest( tx )? else { return Ok( 0 ) };
	Ok( List::read( &newest.text ).map_err( Failure::from )?.key_number )
}

/// Whether something is on the list, so that it can open the owner secret.
///
/// # Errors
///
/// Those of the disk.
pub fn is_holder( tx: &Tx , id: Uuid ) -> Result<bool> {
	Ok( tx.get::<HolderRecord>( HOLDERS , id.as_bytes() )?.is_some() )
}

/// Whether setup has made a first version.
///
/// # Errors
///
/// Those of the disk.
pub fn has_list( tx: &Tx ) -> Result<bool> {
	Ok( newest( tx )?.is_some() )
}

/// Checks that each version follows from the one before, and gives every key that the owner had.
///
/// # Errors
///
/// If one does not, and those of the disk.
pub( crate ) fn check_lists( tx: &Tx ) -> Result<Vec<SignPublicKey>> {
	let ( mut before , mut signers ) = ( None::<Version> , Vec::new() );
	for ( _ , version ) in tx.all::<Version>( OWNER_LISTS )? {
		let checked = List::read( &version.text ).and_then( |list| {
			let signature =
				URL_SAFE_NO_PAD.decode( &version.signature ).map_err( |_| Wrong::Signature )?;
			// An owner who started over goes on with another number.
			list.follows( before.as_ref() , list.key_number , &version.text , &signature )?;
			list.signer()
		} );
		let place = before.as_ref().map_or( 0 , |_| signers.len() ) + 1;
		let signer = checked
			.map_err( |_| anyhow::anyhow!( "version {place} of the owner's list is not right" ) )?;
		signers.push( signer );
		before = Some( version );
	}
	Ok( signers )
}

/// The newest version, if there is any.
fn newest( tx: &Tx ) -> Result<Option<Version>> {
	Ok( tx.all( OWNER_LISTS )?.pop().map( |( _ , version )| version ) )
}

/// Where the key of an account with this number is.
pub( crate ) fn place_of( account: Uuid , number: u64 ) -> Vec<u8> {
	[ account.as_bytes() , &number.to_be_bytes() ].concat()
}

pub( crate ) fn read_place( place: &[ u8 ] ) -> Result<( Uuid , u64 )> {
	let ( account , number ) = place.split_at_checked( 16 ).context( "the place of an account key" )?;
	Ok( ( Uuid::from_slice( account )? , u64::from_be_bytes( number.try_into()? ) ) )
}

pub( crate ) fn read_sign_key( text: &str ) -> Option<SignPublicKey> {
	SignPublicKey::read( &URL_SAFE_NO_PAD.decode( text ).ok()? ).ok()
}

fn read_box_key( text: &str ) -> Option<BoxPublicKey> {
	BoxPublicKey::read( &URL_SAFE_NO_PAD.decode( text ).ok()? ).ok()
}
