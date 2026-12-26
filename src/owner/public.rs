//! What everybody else knows of a person's key: a chain of short texts, where each key signs the
//! next one. It names none of their devices, as their list does. The owner has the texts of
//! `recovery.rs` in its place.

use anyhow::Result;
use serde::{ Deserialize , Serialize };

use super::list::{ List , Version };
use super::recovery::owner_texts;
use super::save::read_signature;
use super::{ Whose , newest , read_sign_key };
use crate::encryption::{ Statement , Uuid , hash_text };
use crate::json::Json;
use crate::store::{ PERSON_PUBLIC , Tx , WriteTx };
use crate::wire::{ Failure , Input };

#[ derive( Serialize , Deserialize ) ]
#[ serde( deny_unknown_fields ) ]
struct PersonText {
	person: Uuid ,
	/// The number of their key.
	number: u64 ,
	/// The hash of the text before it, whose key signed this one. The first has none, and signs
	/// itself.
	previous: Option<String> ,
	/// The public key that signs their accounts, in base64url.
	sign: String ,
}

/// Every text about somebody's key, the first one first.
pub( crate ) fn texts_of( tx: &Tx , whose: Whose ) -> Result<Json> {
	let Whose::Person( person ) = whose else { return owner_texts( tx ) };
	let all = tx.list::<Version>( PERSON_PUBLIC , person.as_bytes() , None , usize::MAX )?;
	let all = all.into_iter().map( |( _ , version )| {
		Json::object( [ ( "text" , version.text.into() ) , ( "signature" , version.signature.into() ) ] )
	} );
	Ok( Json::List( all.collect() ) )
}

/// The hash of somebody's first text, which others vouch for.
pub( crate ) fn first_text_hash( tx: &Tx , person: Uuid ) -> Result<Option<String>> {
	let found = tx.list::<Version>( PERSON_PUBLIC , person.as_bytes() , None , 1 )?;
	Ok( found.first().map( |( _ , version )| hash_text( &version.text ) ) )
}

/// Whether the texts about somebody's key, if there are any, end with the key that they have now.
/// Nobody could follow a key that was left out.
pub( crate ) fn is_followed( tx: &Tx , person: Uuid ) -> Result<bool> {
	let last = tx.list_back::<Version>( PERSON_PUBLIC , person.as_bytes() , None , 1 )?.pop();
	let Some( ( _ , last ) ) = last else { return Ok( true ) };
	let last: PersonText = serde_json::from_str( &last.text )?;
	Ok( last.number == super::key_number( tx , Whose::Person( person ) )? )
}

/// Saves the text about somebody's newest key.
///
/// # Errors
///
/// `bad_input` or `bad_signature` if it is not right, `changed` if there is a newer key, and those
/// of the disk.
pub( crate ) fn save_text( tx: &WriteTx , person: Uuid , input: &Input ) -> Result<()> {
	let wrong = |problem| Failure::bad_input( "public_text" , problem );
	let version = Version {
		text: input.text( "text" )?.to_owned() ,
		signature: input.text( "signature" )?.to_owned() ,
	};
	let before = tx.list_back::<Version>( PERSON_PUBLIC , person.as_bytes() , None , 1 )?.pop();
	let before = before.map( |( _ , version )| version );
	if before.as_ref() == Some( &version ) {
		return Ok( () );
	}
	let read = |text: &str| -> Result<PersonText , Failure> {
		serde_json::from_str( text ).map_err( |_| wrong( "This is not about somebody's key." ) )
	};
	let own = read( &version.text )?;
	let follows = || wrong( "It does not follow the one before." );
	let mut signer = own.sign.clone();
	if let Some( before ) = &before {
		let old = read( &before.text )?;
		if own.previous.as_deref() != Some( &*hash_text( &before.text ) ) || old.number >= own.number
		{
			return Err( follows().into() );
		}
		signer = old.sign;
	} else if own.previous.is_some() {
		return Err( follows().into() );
	}
	read_sign_key( &signer )
		.ok_or_else( || wrong( "The key is not good." ) )?
		.check( &Statement::person_public( &version.text ) , &read_signature( &version.signature )? )
		.map_err( |_| Failure::bad_signature() )?;
	let whose = Whose::Person( person );
	let list = newest( tx , whose )?.ok_or_else( Failure::list_changed )?;
	let list = List::read( &list.text , whose ).map_err( Failure::from )?;
	if ( own.person , own.number , &own.sign ) != ( person , list.key_number , &list.sign ) {
		return Err( Failure::list_changed().into() );
	}
	let place = [ person.as_bytes() , &own.number.to_be_bytes()[ .. ] ].concat();
	tx.put( PERSON_PUBLIC , &place , &version )
}
