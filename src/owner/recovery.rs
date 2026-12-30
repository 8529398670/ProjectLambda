//! How the owner can bring back the docs of somebody who has lost every way in. Everybody's
//! browser seals their secret to a key of the owner, which the owner key signs. The host has the
//! sealed secrets and can open none.

use anyhow::{ Result , ensure };
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{ Deserialize , Serialize };

use super::list::{ List , Version };
use super::save::read_signature;
use super::{ LONGEST_KEY , Whose , key_number , newest , read_box_key , read_sealed , read_sign_key };
use crate::encryption::{ SignPublicKey , Statement , Uuid , hash_text };
use crate::json::Json;
use crate::store::{ OWNER_RECOVERY , PERSON_RECOVERY , Tx , WriteTx };
use crate::wire::{ Failure , Input };

/// What the owner says about their key to everybody else. It names no device of theirs, as the
/// owner's list does.
#[ derive( Deserialize ) ]
#[ serde( deny_unknown_fields ) ]
struct OwnerText {
	/// The number of the owner key.
	number: u64 ,
	/// The hash of the text before it, whose key signed this one. The first has none, and signs
	/// itself.
	previous: Option<String> ,
	/// The owner's public key, in base64url.
	sign: String ,
	/// What to seal to.
	#[ serde( rename = "box" ) ]
	seal: String ,
}

/// The secret of a person, sealed for the owner.
#[ derive( Clone , Debug , Serialize , Deserialize ) ]
pub( crate ) struct Wrap {
	/// The number of the person's key.
	pub number: u64 ,
	/// The number of the owner key.
	owner: u64 ,
	key: String ,
}

impl Wrap {
	pub fn to_json( &self ) -> Json {
		Json::object( [
			( "number" , self.number.into() ) ,
			( "owner" , self.owner.into() ) ,
			( "key" , self.key.as_str().into() ) ,
		])
	}
}

impl OwnerText {
	/// Checks that it is good, and comes after the one before it if it says so.
	fn read( version: &Version , before: Option<&Version> ) -> Result<Self , Failure> {
		let wrong = |problem| Failure::bad_input( "owner_text" , problem );
		let read = |text: &str| -> Result<Self , Failure> {
			serde_json::from_str( text ).map_err( |_| wrong( "This is not about the owner's key." ) )
		};
		let own = read( &version.text )?;
		let sign = read_sign_key( &own.sign ).filter( |_| read_box_key( &own.seal ).is_some() );
		let mut signer = sign.ok_or_else( || wrong( "The owner's key is not good." ) )?;
		if let Some( previous ) = &own.previous {
			let before = before
				.filter( |before| hash_text( &before.text ) == *previous )
				.ok_or_else( || wrong( "It does not follow the one before." ) )?;
			let before = read( &before.text )?;
			if before.number >= own.number {
				return Err( wrong( "It does not follow the one before." ) );
			}
			signer = read_sign_key( &before.sign ).ok_or_else( Failure::bad_signature )?;
		}
		signer
			.check(
				&Statement::owner_recovery( &version.text ) ,
				&read_signature( &version.signature )? ,
			)
			.map_err( |_| Failure::bad_signature() )?;
		Ok( own )
	}
}

/// Every text about the owner's key, so that a browser that knows one can follow it from there.
pub( crate ) fn owner_texts( tx: &Tx ) -> Result<Json> {
	let all = tx.all::<Version>( OWNER_RECOVERY )?.into_iter().map( |( _ , version )| {
		Json::object( [ ( "text" , version.text.into() ) , ( "signature" , version.signature.into() ) ] )
	});
	Ok( Json::List( all.collect() ) )
}

/// The hash of the text about the owner's newest key. There is none until a browser of the owner
/// was open since the key is there.
pub( crate ) fn owner_hash( tx: &Tx ) -> Result<Option<String>> {
	let place = key_number( tx , Whose::Owner )?.to_be_bytes();
	Ok( tx.get::<Version>( OWNER_RECOVERY , &place )?.map( |version| hash_text( &version.text ) ) )
}

/// Saves what the owner says about their newest key.
///
/// # Errors
///
/// `bad_input` or `bad_signature` if it is not right, `changed` if there is a newer key, and those
/// of the disk.
pub( crate ) fn save_owner_text( tx: &WriteTx , input: &Input ) -> Result<()> {
	let version = Version {
		text: input.text( "text" )?.to_owned() ,
		signature: input.text( "signature" )?.to_owned() ,
	};
	let before = tx.list_back::<Version>( OWNER_RECOVERY , &[] , None , 1 )?.pop();
	let before = before.map( |( _ , version )| version );
	if before.as_ref() == Some( &version ) {
		return Ok( () );
	}
	let own = OwnerText::read( &version , before.as_ref() )?;
	let list = newest( tx , Whose::Owner )?.ok_or_else( Failure::list_changed )?;
	let list = List::read( &list.text , Whose::Owner ).map_err( Failure::from )?;
	let is_there = owner_hash( tx )?.is_some();
	if ( own.number , &own.sign ) != ( list.key_number , &list.sign ) || is_there {
		return Err( Failure::list_changed().into() );
	}
	tx.put( OWNER_RECOVERY , &own.number.to_be_bytes() , &version )
}

/// Checks every text, with the keys that the owner had.
pub( crate ) fn check_owner( tx: &Tx , owners: &[ SignPublicKey ] ) -> Result<()> {
	let mut before = None::<Version>;
	for ( _ , version ) in tx.all::<Version>( OWNER_RECOVERY )? {
		let is_own = OwnerText::read( &version , before.as_ref() ).is_ok_and( |own| {
			read_sign_key( &own.sign ).is_some_and( |sign| owners.contains( &sign ) )
		});
		ensure!( is_own , "what the owner says about their key is not right" );
		before = Some( version );
	}
	Ok( () )
}

/// Reads somebody's secret that their browser or the owner's sealed for the owner's newest key.
fn read_wrap( tx: &Tx , person: Uuid , input: &Input ) -> Result<Wrap> {
	let number = |name| {
		let missing = || Failure::bad_input( name , "A number is missing." );
		input.optional_number( name )?.ok_or_else( missing )
	};
	let key = read_sealed( input , "key" , LONGEST_KEY )?;
	let wrap = Wrap { number: number( "number" )? , owner: number( "owner" )? , key };
	let newest = ( key_number( tx , Whose::Person( person ) )? , key_number( tx , Whose::Owner )? );
	if ( wrap.number , wrap.owner ) != newest {
		return Err( Failure::list_changed().into() );
	}
	Ok( wrap )
}

/// Saves the secret of a person. Without one, what only opened an earlier secret goes.
pub( crate ) fn save_wrap( tx: &WriteTx , person: Uuid , input: Option<&Input> ) -> Result<()> {
	if let Some( input ) = input {
		let wrap = read_wrap( tx , person , input )?;
		return tx.replace( PERSON_RECOVERY , person.as_bytes() , &wrap );
	}
	let newest = key_number( tx , Whose::Person( person ) )?;
	if wrap_of( tx , person )?.is_some_and( |wrap| wrap.number != newest ) {
		tx.delete( PERSON_RECOVERY , person.as_bytes() )?;
	}
	Ok( () )
}

/// Saves what the owner's browser sealed again for a new owner key. Whoever has a newer secret
/// since then seals it by themselves.
pub( crate ) fn save_wraps( tx: &WriteTx , input: &Input ) -> Result<()> {
	for one in input.objects( "wraps" )? {
		let wrong = |_| Failure::bad_input( "wraps" , "person must be a UUID." );
		let person: Uuid = one.text( "person" )?.parse().map_err( wrong )?;
		let Some( old ) = wrap_of( tx , person )? else { continue };
		if one.optional_number( "number" )? == Some( old.number ) {
			tx.replace( PERSON_RECOVERY , person.as_bytes() , &read_wrap( tx , person , &one )? )?;
		}
	}
	Ok( () )
}

pub( crate ) fn wrap_of( tx: &Tx , person: Uuid ) -> Result<Option<Wrap>> {
	tx.get( PERSON_RECOVERY , person.as_bytes() )
}

/// All of them, for a browser of the owner that makes a new owner key.
pub( crate ) fn read_wraps( tx: &Tx ) -> Result<Json> {
	let mut all = Vec::new();
	for ( place , wrap ) in tx.all::<Wrap>( PERSON_RECOVERY )? {
		let Json::Object( mut fields ) = wrap.to_json() else { continue };
		fields.insert( "person".to_owned() , Uuid::from_slice( &place )?.into() );
		all.push( Json::Object( fields ) );
	}
	Ok( Json::List( all ) )
}

/// Whether the owner's newest key signed something.
pub( crate ) fn is_by_owner( tx: &Tx , statement: &Statement , signature: &str ) -> Result<bool> {
	let Some( newest ) = newest( tx , Whose::Owner )? else { return Ok( false ) };
	let list = List::read( &newest.text , Whose::Owner ).map_err( Failure::from )?;
	let signature = URL_SAFE_NO_PAD.decode( signature ).map_err( |_| Failure::bad_signature() )?;
	Ok( list.signer().map_err( Failure::from )?.check( statement , &signature ).is_ok() )
}
