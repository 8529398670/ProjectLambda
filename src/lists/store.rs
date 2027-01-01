//! What is saved of each list.

use std::collections::{ BTreeMap , BTreeSet };

use anyhow::{ Context as _ , Result };
use jiff::Timestamp;
use serde::{ Deserialize , Serialize };

use super::stands::{ fronts , with_behind };
use super::text::{ Kind , List , Who };
use crate::encryption::Uuid;
use crate::json::Json;
use crate::store::{ LIST_HEADS , LIST_KEYS , LIST_NUMBERS , LIST_OLDER , LISTS , LISTS_OF , Tx , WriteTx };

/// What the host knows of a list besides its texts.
#[ derive( Clone , Debug , Serialize , Deserialize ) ]
pub( crate ) struct Head {
	/// That of the newest version.
	pub number: u64 ,
	/// Only a group has one. It is a record like the names of people.
	#[ serde( default ) ]
	pub name: Option<String> ,
	/// Whether an admin gave it that name. Settings that name a group mean only such a one, as
	/// anybody can make a group and call it what they like.
	#[ serde( default , skip_serializing_if = "std::ops::Not::not" ) ]
	pub is_admins: bool ,
	/// Who gave it that name. For them it means this group too.
	#[ serde( default , skip_serializing_if = "Option::is_none" ) ]
	pub named_by: Option<Uuid> ,
	/// Since when somebody is off the list who had its secret.
	#[ serde( default ) ]
	pub due: Option<Timestamp> ,
	/// When the next right on it ends.
	#[ serde( default ) ]
	pub next_end: Option<Timestamp> ,
	/// Whether the host made it, for docs that it can read. Nobody signed that, and nothing that is
	/// end-to-end goes under it.
	#[ serde( default , skip_serializing_if = "std::ops::Not::not" ) ]
	pub is_hosts: bool ,
	/// When the group was deleted. It stays, so that no browser takes another one for it.
	#[ serde( default , skip_serializing_if = "Option::is_none" ) ]
	pub gone: Option<Timestamp> ,
	/// Whether whoever manages it lets no API key open its docs.
	#[ serde( default , skip_serializing_if = "std::ops::Not::not" ) ]
	pub no_keys: bool ,
	/// Who gets to it, if it only came along with what was carried here. Nothing new goes under it.
	#[ serde( default , skip_serializing_if = "Option::is_none" ) ]
	pub heirs: Option<Heirs> ,
}

/// Who opens what was under a list in another place.
#[ derive( Clone , Debug , Default , PartialEq , Eq , Serialize , Deserialize ) ]
pub( crate ) struct Heirs {
	/// The accounts here, each with the one that it was there.
	pub accounts: BTreeMap<Uuid , Uuid> ,
	/// The group that came after this one. The secret is sealed for it like for a group that is on
	/// the list.
	pub group: Option<Uuid> ,
}

/// One version, as it was signed.
#[ derive( Clone , Debug , Serialize , Deserialize ) ]
pub( super ) struct Version {
	pub text: String ,
	/// In Base64url.
	pub signature: String ,
	/// The account that signed it, and with which of its keys.
	pub by: Uuid ,
	pub key_number: u64 ,
}

/// The secret of a list, sealed for one member.
#[ derive( Clone , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
pub( crate ) struct SealedSecret {
	/// Which secret of the list it is.
	pub secret: u64 ,
	/// Which key of the account it is sealed to, or which secret of the group.
	pub number: u64 ,
	/// In Base64url.
	pub key: String ,
}

/// That an account gets to a list, by itself or through a group.
#[ derive( Clone , Copy , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
pub( super ) struct Reaches {
	/// Counts up with everybody who comes to a list, so a browser finds those that are new.
	pub at: u64 ,
	/// Whether the secret is sealed for it already.
	pub opens: bool ,
}

impl Who {
	pub( crate ) fn id( self ) -> Uuid {
		match self {
			Self::Account( id ) | Self::Group( id ) => id ,
		}
	}
}

pub( super ) fn pair( one: Uuid , other: Uuid ) -> Vec<u8> {
	[ one.as_bytes() , other.as_bytes() ].concat()
}

pub( super ) fn version_place( list: Uuid , number: u64 ) -> Vec<u8> {
	[ list.as_bytes() , &number.to_be_bytes()[ .. ] ].concat()
}

/// The newest version of a list, with what else is known of it.
pub( crate ) fn find( tx: &Tx , id: Uuid ) -> Result<Option<( Head , List )>> {
	Ok( newest( tx , id )?.map( |( head , list , _ )| ( head , list ) ) )
}

pub( super ) fn newest( tx: &Tx , id: Uuid ) -> Result<Option<( Head , List , Version )>> {
	let Some( head ) = tx.get::<Head>( LIST_HEADS , id.as_bytes() )? else { return Ok( None ) };
	let version = tx.get::<Version>( LISTS , &version_place( id , head.number ) )?;
	let version = version.context( "a list has no text" )?;
	let list = List::read( &version.text )
		.map_err( |wrong| anyhow::anyhow!( "a list that was saved: {wrong:?}" ) )?;
	Ok( Some( ( head , list , version ) ) )
}

/// Whether the secret of a list is sealed for a member.
pub( super ) fn has_key( tx: &Tx , list: Uuid , member: Uuid ) -> Result<bool> {
	Ok( tx.get::<SealedSecret>( LIST_KEYS , &pair( list , member ) )?.is_some() )
}

/// Who gets to a list that came along from another place.
pub( super ) fn heirs_of( tx: &Tx , id: Uuid ) -> Result<Option<Heirs>> {
	Ok( tx.get::<Head>( LIST_HEADS , id.as_bytes() )?.and_then( |head| head.heirs ) )
}

/// Whether the secret of a list is sealed for an account, or for a group whose secret is.
pub( super ) fn opens( tx: &Tx , list: &List , account: Uuid ) -> Result<bool> {
	if has_key( tx , list.id , account )? {
		return Ok( true );
	}
	for member in &list.members {
		if let Some( Who::Group( group ) ) = member.who()
			&& has_key( tx , list.id , group )?
			&& has_key( tx , group , account )?
		{
			return Ok( true );
		}
	}
	Ok( false )
}

/// The group of everybody in the instance, once a browser has made it.
pub( super ) const EVERYONE: &[ u8 ] = b"everyone";

/// Where `LIST_NUMBERS` has how often somebody came to a list.
pub( super ) const JOINED: &[ u8 ] = b"joined";

pub( super ) fn everyone( tx: &Tx ) -> Result<Option<Uuid>> {
	tx.get( LIST_NUMBERS , EVERYONE )
}

/// All that a browser of an account needs of a list to check it and to open its docs. The versions
/// are those after `after`. There is nothing if the account does not get to the list, or to one
/// that this group is on. The owner gets to one that nobody manages any more, but not to its docs.
pub( crate ) fn read(
	tx: &Tx ,
	account: Uuid ,
	id: Uuid ,
	after: u64 ,
	is_lost: impl Fn( &List ) -> bool ,
) -> Result<Option<Json>> {
	let Some( ( head , list ) ) = find( tx , id )? else { return Ok( None ) };
	let own = with_behind( tx , account )?;
	let gets_to = |list: Uuid| {
		let mut found = false;
		for account in &own {
			found |= tx.get::<Reaches>( LISTS_OF , &pair( *account , list ) )?.is_some();
		}
		Ok::<_ , anyhow::Error>( found )
	};
	let is_everyone = everyone( tx )? == Some( id ) && super::guests::guest( tx , account )?.counts;
	let mut is_seen = gets_to( id )? || is_everyone || is_lost( &list );
	if !is_seen && list.kind == Kind::Group {
		for place in tx.places( LISTS_OF , id.as_bytes() , None , usize::MAX )? {
			is_seen |= gets_to( Uuid::from_slice( &place[ 16.. ] )? )?;
		}
	}
	// One that came along from another place has nobody on it here who is counted above.
	if !is_seen && head.heirs.is_some() {
		is_seen = super::Sight::new( tx , account ).in_list( id )?.is_some();
	}
	let heirs = head.heirs.clone().unwrap_or_default();
	if !is_seen {
		return Ok( None );
	}
	let place = version_place( id , after );
	let versions = tx.list::<Version>( LISTS , id.as_bytes() , Some( &place ) , usize::MAX )?;
	let versions = versions.into_iter().map( |( _ , one )| {
		Json::object( [
			( "text" , one.text.into() ) ,
			( "signature" , one.signature.into() ) ,
			( "by" , one.by.into() ) ,
			( "key_number" , one.key_number.into() ) ,
		])
	});
	let versions = Json::List( versions.collect() );
	let mut keys = Vec::new();
	let was = own.iter().find_map( |account| heirs.accounts.get( account ) ).copied();
	let heir = heirs.group.map( Who::Group );
	for member in list.members.iter().filter_map( super::text::Member::who ).chain( heir ) {
		let is_own = match member {
			Who::Account( id ) => was.map_or_else( || own.contains( &id ) , |was| was == id ) ,
			Who::Group( _ ) => false ,
		};
		if !is_own && !matches!( member , Who::Group( _ ) ) {
			continue;
		}
		if let Some( sealed ) = tx.get::<SealedSecret>( LIST_KEYS , &pair( id , member.id() ) )? {
			keys.push( Json::object( [
				( "member" , member.id().into() ) ,
				( "secret" , sealed.secret.into() ) ,
				( "number" , sealed.number.into() ) ,
				( "key" , sealed.key.into() ) ,
			]));
		}
	}
	let older = tx.list::<String>( LIST_OLDER , id.as_bytes() , None , usize::MAX )?;
	let older = older.into_iter().map( |( place , key )| {
		let number = u64::from_be_bytes( place[ 16.. ].try_into()? );
		Ok( Json::object( [ ( "secret" , number.into() ) , ( "key" , key.into() ) ] ) )
	});
	Ok( Some( Json::object( [
		( "id" , id.into() ) ,
		( "name" , head.name.into() ) ,
		( "due" , head.due.into() ) ,
		( "no_keys" , head.no_keys.into() ) ,
		( "versions" , versions ) ,
		( "keys" , Json::List( keys ) ) ,
		( "older" , Json::List( older.collect::<Result<_>>()? ) ) ,
		( "was" , was.into() ) ,
		( "heir" , heirs.group.into() ) ,
	])))
}

/// The lists that an account gets to and signed last.
pub( crate ) fn signed_by( tx: &Tx , account: Uuid ) -> Result<Vec<Json>> {
	let own = with_behind( tx , account )?;
	let mut found = Vec::new();
	for ( _ , id ) in super::feed::of_account( tx , account )? {
		let Some( ( head , _ , version ) ) = newest( tx , id )? else { continue };
		if own.contains( &version.by ) && !head.is_hosts {
			found.push( Json::object( [
				( "id" , id.into() ) ,
				( "text" , version.text.into() ) ,
				( "signature" , version.signature.into() ) ,
				( "key_number" , version.key_number.into() ) ,
			]));
		}
	}
	Ok( found )
}

/// Notes whether API keys can open the docs of a list.
pub( crate ) fn allow_keys( tx: &WriteTx , id: Uuid , is_allowed: bool ) -> Result<()> {
	let head: Option<Head> = tx.get( LIST_HEADS , id.as_bytes() )?;
	let head = head.context( "a list has no head" )?;
	tx.put( LIST_HEADS , id.as_bytes() , &Head { no_keys: !is_allowed , ..head } )
}

/// The accounts that get to a list now, by themselves or through a group. One that was merged is the
/// one that stands for it.
pub( crate ) fn accounts_in( tx: &Tx , id: Uuid ) -> Result<BTreeSet<Uuid>> {
	let Some( ( _ , list ) ) = find( tx , id )? else { return Ok( BTreeSet::new() ) };
	let mut all: BTreeSet<_> = list.accounts().collect();
	for group in list.groups() {
		all.extend( find( tx , group )?.iter().flat_map( |( _ , group )| group.accounts() ) );
	}
	let mut found = BTreeSet::new();
	for account in all {
		if tx.get::<Reaches>( LISTS_OF , &pair( account , id ) )?.is_some() {
			found.insert( account );
		}
	}
	fronts( tx , found )
}
