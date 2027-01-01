//! Who holds the owner key. One secret opens the owner's own accounts, and the host
//! never has it: it keeps a sealed copy for each device, passkey and recovery key,
//! and a list of them that the owner key itself has signed. Every other person has the
//! same for their accounts, in buckets of its own.
//!
//! The host checks each change of that list before it saves it, and each device
//! checks all of it again. So a host that lies about who is on it is noticed.

mod list;
mod public;
mod recovery;
mod save;

use std::collections::{ BTreeSet , HashMap };

use anyhow::{ Context as _ , Result };
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::de::DeserializeOwned;
use serde::{ Deserialize , Serialize };

use crate::encryption::{ BoxPublicKey , SignPublicKey , Statement , Uuid , hash_text };
use crate::json::Json;
use crate::pick;
use crate::store::{
	ACCOUNT_KEYS , ACCOUNT_PUBLIC , Bucket , HOLDERS , OWNER_LISTS , PERSON_HOLDERS , PERSON_KEYS ,
	PERSON_LISTS , Tx , WriteTx ,
};
use crate::wire::Failure;
use list::{ HolderKind , List , Version , Wrong };
pub( crate ) use public::{ first_text_hash , is_followed , save_text , texts_of };
pub( crate ) use recovery::{
	check_owner , is_by_owner , owner_hash , owner_texts , read_wraps , save_owner_text , save_wrap ,
	save_wraps , wrap_of ,
};
pub use save::{ AccountKeys , Change };
pub( crate ) use save::{
	LONGEST_APP_KEYS , LONGEST_KEY , add_account , read_id , read_id_of , read_sealed ,
};

/// Whose secret it is.
#[ derive( Clone , Copy , Debug , PartialEq , Eq , Hash ) ]
pub enum Whose {
	/// The owner of the host.
	Owner ,
	/// Somebody else.
	Person( Uuid ) ,
}

impl Whose {
	fn person( self ) -> Option<Uuid> {
		match self {
			Self::Owner => None ,
			Self::Person( id ) => Some( id ) ,
		}
	}

	const fn lists( self ) -> Bucket {
		if let Self::Owner = self { OWNER_LISTS } else { PERSON_LISTS }
	}

	const fn holders( self ) -> Bucket {
		if let Self::Owner = self { HOLDERS } else { PERSON_HOLDERS }
	}

	const fn keys( self ) -> Bucket {
		if let Self::Owner = self { ACCOUNT_KEYS } else { PERSON_KEYS }
	}

	/// Where something of theirs is in one of these buckets.
	fn place( self , place: &[ u8 ] ) -> Vec<u8> {
		[ self.person().as_ref().map_or( &[] as &[ u8 ] , |id| id.as_bytes() ) , place ].concat()
	}

	/// All that they have in one of these buckets, by the rest of its place.
	fn all<T: DeserializeOwned>( self , tx: &Tx , bucket: Bucket ) -> Result<Vec<( Vec<u8> , T )>> {
		let prefix = self.place( &[] );
		let mut found = tx.list( bucket , &prefix , None , usize::MAX )?;
		for ( place , _ ) in &mut found {
			place.drain( ..prefix.len() );
		}
		Ok( found )
	}

	fn holder( self , tx: &Tx , id: Uuid ) -> Result<Option<HolderRecord>> {
		tx.get( self.holders() , &self.place( id.as_bytes() ) )
	}
}

/// What the host has of one holder: enough to seal to it and to know it again.
#[ derive( Clone , Debug , Serialize , Deserialize ) ]
struct HolderRecord {
	kind: HolderKind ,
	/// Its whole public keys, in base64url.
	#[ serde( rename = "box" ) ]
	seal: String ,
	sign: String ,
	/// The secret, sealed to it.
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

/// Whose list has this holder.
fn whose_holder( tx: &Tx , id: Uuid ) -> Result<Option<Whose>> {
	if tx.get::<HolderRecord>( HOLDERS , id.as_bytes() )?.is_some() {
		return Ok( Some( Whose::Owner ) );
	}
	for place in tx.places( PERSON_HOLDERS , &[] , None , usize::MAX )? {
		let ( person , holder ) = place.split_at_checked( 16 ).context( "the place of a holder" )?;
		if holder == id.as_bytes() {
			return Ok( Some( Whose::Person( Uuid::from_slice( person )? ) ) );
		}
	}
	Ok( None )
}

/// Whose passkey or recovery key signed this, if one did. A device is no way in: it has a
/// session of its own.
///
/// # Errors
///
/// Those of the disk.
pub fn lets_in( tx: &Tx , sign_in: &SignIn<'_> ) -> Result<Option<Whose>> {
	let Some( whose ) = whose_holder( tx , sign_in.holder )? else { return Ok( None ) };
	let found = whose.holder( tx , sign_in.holder )?;
	let Some( found ) = found.filter( |found| found.kind != HolderKind::Device ) else {
		return Ok( None );
	};
	let key = read_sign_key( &found.sign ).context( "the key of a holder" )?;
	let statement =
		Statement::holder_sign_in( sign_in.handshake , sign_in.device_box , sign_in.device_sign );
	Ok( key.check( &statement , sign_in.signature ).is_ok().then_some( whose ) )
}

/// The passkeys on somebody's list.
///
/// # Errors
///
/// Those of the disk.
pub( crate ) fn passkeys_of( tx: &Tx , whose: Whose ) -> Result<Vec<Uuid>> {
	let all = whose.all::<HolderRecord>( tx , whose.holders() )?.into_iter();
	let passkeys = all.filter( |( _ , found )| found.kind == HolderKind::Passkey );
	passkeys.map( |( place , _ )| Ok( Uuid::from_slice( &place )? ) ).collect()
}

/// What a device needs to open the secret, or what the passkey or recovery key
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
	whose: Whose ,
	device: Uuid ,
	entered_with: Option<Uuid> ,
	from: Option<u64> ,
	is_due: bool ,
	is_signed_in: impl Fn( Uuid ) -> Result<bool> ,
) -> Result<Json> {
	let mut holder = Json::Null;
	for id in [ Some( device ) , entered_with ].into_iter().flatten() {
		if let Some( found ) = whose.holder( tx , id )? {
			holder = Json::object( [
				( "id" , id.into() ) ,
				( "key" , found.key.into() ) ,
				( "anchor" , found.anchor.into() ) ,
			]);
			break;
		}
	}
	let mut holders = Vec::new();
	for ( place , found ) in whose.all::<HolderRecord>( tx , whose.holders() )? {
		let id = Uuid::from_slice( &place )?;
		let gone = found.kind == HolderKind::Device && !is_signed_in( id )?;
		holders.push( Json::object( [
			( "id" , id.into() ) ,
			( "box" , found.seal.into() ) ,
			( "sign" , found.sign.into() ) ,
			( "gone" , gone.into() ) ,
		]));
	}
	let mut accounts = Vec::new();
	for ( place , key ) in whose.all::<String>( tx , whose.keys() )? {
		let ( account , number ) = read_place( &place )?;
		accounts.push( Json::object( [
			( "id" , account.into() ) ,
			( "number" , number.into() ) ,
			( "key" , key.into() ) ,
		]));
	}
	let mut answer = vec![
		( "device" , device.into() ) ,
		( "holder" , holder ) ,
		( "holders" , Json::List( holders ) ) ,
		( "versions" , versions_from( tx , whose , from )? ) ,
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
pub fn read_list( tx: &Tx , whose: Whose , from: Option<u64> ) -> Result<Json> {
	Ok( Json::object( [ ( "versions" , versions_from( tx , whose , from )? ) ] ) )
}

/// Without a number there are none.
fn versions_from( tx: &Tx , whose: Whose , from: Option<u64> ) -> Result<Json> {
	let mut versions = Vec::new();
	if let Some( from ) = from {
		let after = from.checked_sub( 1 ).map( |before| whose.place( &before.to_be_bytes() ) );
		let found = tx.list( whose.lists() , &whose.place( &[] ) , after.as_deref() , usize::MAX )?;
		for ( _ , version ) in found {
			let version: Version = version;
			versions.push( Json::object( [
				( "text" , version.text.into() ) ,
				( "signature" , version.signature.into() ) ,
			]));
		}
	}
	Ok( Json::List( versions ) )
}

/// The number of their newest key, or 0 if there is none.
///
/// # Errors
///
/// Those of the disk.
pub fn key_number( tx: &Tx , whose: Whose ) -> Result<u64> {
	let Some( newest ) = newest( tx , whose )? else { return Ok( 0 ) };
	Ok( List::read( &newest.text , whose ).map_err( Failure::from )?.key_number )
}

/// Whether something is on the list, so that it can open the secret.
///
/// # Errors
///
/// Those of the disk.
pub fn is_holder( tx: &Tx , whose: Whose , id: Uuid ) -> Result<bool> {
	Ok( whose.holder( tx , id )?.is_some() )
}

/// Whether there is a first version, which setup or joining makes.
///
/// # Errors
///
/// Those of the disk.
pub fn has_list( tx: &Tx , whose: Whose ) -> Result<bool> {
	Ok( newest( tx , whose )?.is_some() )
}

/// Every key that the owner and each other person had.
pub( crate ) type ListKeys = HashMap<Whose , Vec<SignPublicKey>>;

/// Checks that each version of every list follows from the one before, and the same for what the
/// owner says about their key.
///
/// # Errors
///
/// If one does not, and those of the disk.
pub( crate ) fn check_lists( tx: &Tx ) -> Result<ListKeys> {
	let mut everybody = BTreeSet::new();
	for place in tx.places( PERSON_LISTS , &[] , None , usize::MAX )? {
		everybody.insert( place.get( ..16 ).context( "the place of a list" )?.to_vec() );
	}
	let owners = check_list( tx , Whose::Owner )?;
	check_owner( tx , &owners )?;
	pick::check_all( tx , &owners )?;
	let mut found = HashMap::from( [ ( Whose::Owner , owners ) ] );
	for person in everybody {
		let whose = Whose::Person( Uuid::from_slice( &person )? );
		found.insert( whose , check_list( tx , whose )? );
	}
	Ok( found )
}

fn check_list( tx: &Tx , whose: Whose ) -> Result<Vec<SignPublicKey>> {
	let ( mut before , mut signers ) = ( None::<Version> , Vec::new() );
	for ( _ , version ) in whose.all::<Version>( tx , whose.lists() )? {
		let checked = List::read( &version.text , whose ).and_then( |list| {
			let signature =
				URL_SAFE_NO_PAD.decode( &version.signature ).map_err( |_| Wrong::Signature )?;
			// An owner who started over goes on with another number.
			list.follows( before.as_ref() , list.key_number , &version.text , &signature )?;
			list.signer()
		});
		let place = before.as_ref().map_or( 0 , |_| signers.len() ) + 1;
		let signer = checked.map_err( |_| match whose {
			Whose::Owner => anyhow::anyhow!( "version {place} of the owner's list is not right" ) ,
			Whose::Person( id ) => {
				anyhow::anyhow!( "version {place} of the list of the person {id} is not right" )
			}
		})?;
		signers.push( signer );
		before = Some( version );
	}
	Ok( signers )
}

/// The newest version, if there is any.
fn newest( tx: &Tx , whose: Whose ) -> Result<Option<Version>> {
	let found = tx.list_back( whose.lists() , &whose.place( &[] ) , None , 1 )?;
	Ok( found.into_iter().next().map( |( _ , version )| version ) )
}

/// The hash of the text of somebody's first list, which others know their keys by.
pub( crate ) fn first_hash( tx: &Tx , whose: Whose ) -> Result<Option<String>> {
	let found = tx.list::<Version>( whose.lists() , &whose.place( &[] ) , None , 1 )?;
	Ok( found.first().map( |( _ , version )| hash_text( &version.text ) ) )
}

/// The text of somebody's first list. Whoever invited them checks it against their proof.
pub( crate ) fn first_text( tx: &Tx , whose: Whose ) -> Result<Option<String>> {
	let found = tx.list::<Version>( whose.lists() , &whose.place( &[] ) , None , 1 )?;
	Ok( found.into_iter().next().map( |( _ , version )| version.text ) )
}

/// Where the key of an account with this number is.
pub( crate ) fn place_of( account: Uuid , number: u64 ) -> Vec<u8> {
	[ account.as_bytes() , &number.to_be_bytes() ].concat()
}

pub( crate ) fn read_place( place: &[ u8 ] ) -> Result<( Uuid , u64 )> {
	let ( account , number ) = place.split_at_checked( 16 ).context( "the place of an account key" )?;
	Ok( ( Uuid::from_slice( account )? , u64::from_be_bytes( number.try_into()? ) ) )
}

/// Whether whoever it is has sealed keys of an account.
pub( crate ) fn has_keys( tx: &Tx , whose: Whose , account: Uuid ) -> Result<bool> {
	Ok( !tx.places( whose.keys() , &whose.place( account.as_bytes() ) , None , 1 )?.is_empty() )
}

/// Whether there is a sealed key of an account with this number.
pub( crate ) fn has_key( tx: &Tx , whose: Whose , account: Uuid , number: u64 ) -> Result<bool> {
	Ok( tx.get::<String>( whose.keys() , &whose.place( &place_of( account , number ) ) )?.is_some() )
}

/// Every sealed key of somebody's accounts.
pub( crate ) fn sealed_keys( tx: &Tx , whose: Whose ) -> Result<Json> {
	let mut found = Vec::new();
	for ( place , key ) in whose.all::<String>( tx , whose.keys() )? {
		let ( account , number ) = read_place( &place )?;
		found.push( Json::object( [
			( "id" , account.into() ) ,
			( "number" , number.into() ) ,
			( "key" , key.into() ) ,
		]));
	}
	Ok( Json::List( found ) )
}

/// Deletes the sealed keys of an account that somebody else has now. Its public ones stay.
pub( crate ) fn forget_sealed( tx: &WriteTx , whose: Whose , account: Uuid ) -> Result<()> {
	tx.delete_all( whose.keys() , &whose.place( account.as_bytes() ) )
}

/// Deletes what somebody could come back with after a merge. What they signed stays.
pub( crate ) fn forget_way_back( tx: &WriteTx , person: Uuid ) -> Result<()> {
	let whose = Whose::Person( person );
	tx.delete_all( whose.keys() , &whose.place( &[] ) )?;
	tx.delete_all( whose.holders() , &whose.place( &[] ) )?;
	tx.delete( crate::store::PERSON_RECOVERY , person.as_bytes() )
}

/// Deletes the keys of an account.
pub( crate ) fn forget_account( tx: &WriteTx , whose: Whose , account: Uuid ) -> Result<()> {
	tx.delete_all( whose.keys() , &whose.place( account.as_bytes() ) )?;
	tx.delete_all( ACCOUNT_PUBLIC , account.as_bytes() )
}

/// Deletes the sealed keys of a removed account, and all that opened them if the person has no
/// place any more. That waits for the last keys, because docs in another instance can still need
/// them.
pub( crate ) fn forget_secrets(
	tx: &WriteTx ,
	person: Uuid ,
	account: Uuid ,
	is_out: bool ,
) -> Result<()> {
	let whose = Whose::Person( person );
	tx.delete_all( whose.keys() , &whose.place( account.as_bytes() ) )?;
	if is_out && whose.all::<String>( tx , whose.keys() )?.is_empty() {
		tx.delete_all( whose.holders() , &whose.place( &[] ) )?;
		tx.delete( crate::store::PERSON_RECOVERY , person.as_bytes() )?;
	}
	Ok( () )
}

pub( crate ) fn read_sign_key( text: &str ) -> Option<SignPublicKey> {
	SignPublicKey::read( &URL_SAFE_NO_PAD.decode( text ).ok()? ).ok()
}

/// Reads a public key to seal to, in Base64url.
pub( crate ) fn read_box_key( text: &str ) -> Option<BoxPublicKey> {
	BoxPublicKey::read( &URL_SAFE_NO_PAD.decode( text ).ok()? ).ok()
}
