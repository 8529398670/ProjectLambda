//! Checks every list of an instance, as the test of a restore does it: that each version follows
//! from the one before, and who signed it.

use anyhow::{ Context as _ , Result , anyhow , ensure };
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

use super::Under;
use super::groups::everyone_of;
use super::stands::acts_as;
use super::store::{ Head , Version , everyone , find , version_place };
use super::text::{ Kind , List , Wrong };
use crate::docs::check::Signers;
use crate::encryption::{ Statement , Uuid };
use crate::store::{ LIST_HEADS , LISTS , Tx };

/// What was found.
#[ derive( Clone , Debug , Default , PartialEq , Eq ) ]
pub( crate ) struct Found {
	pub lists: u64 ,
	/// The versions that were signed with a key of which the host has no public half any more.
	pub unknown: u64 ,
	/// What is wrong, by what it is about.
	pub wrong: Vec<String> ,
}

/// Goes through all of them, in one instance. `is_owners` says whether an account is one of the owner.
pub( crate ) fn check_all(
	tx: &Tx ,
	instance: Uuid ,
	signers: &Signers ,
	is_owners: impl Fn( Uuid ) -> Result<bool> ,
) -> Result<Found> {
	let mut found = Found::default();
	if everyone( tx )?.is_some_and( |id| id != everyone_of( instance ) ) {
		found.wrong.push( "another group is the one of everybody".to_owned() );
	}
	for place in tx.places( LIST_HEADS , &[] , None , usize::MAX )? {
		let id = Uuid::from_slice( &place )?;
		found.lists += 1;
		match check( tx , id , signers , &is_owners ) {
			Ok( unknown ) => found.unknown += unknown ,
			Err( error ) => found.wrong.push( format!( "the list {id}: {error:#}" ) ) ,
		}
	}
	for place in tx.places( LISTS , &[] , None , usize::MAX )? {
		let id = place.get( ..16 ).context( "it is in no place for lists" )?;
		if tx.places( LIST_HEADS , id , None , 1 )?.is_empty() {
			found.wrong.push( format!( "the list {} has no head" , Uuid::from_slice( id )? ) );
		}
	}
	Ok( found )
}

/// Gives how many of the versions could not be checked.
fn check(
	tx: &Tx ,
	id: Uuid ,
	signers: &Signers ,
	is_owners: impl Fn( Uuid ) -> Result<bool> ,
) -> Result<u64> {
	let head: Head = tx.get( LIST_HEADS , id.as_bytes() )?.context( "it is gone" )?;
	let versions = tx.list::<Version>( LISTS , id.as_bytes() , None , usize::MAX )?;
	let ( mut before , mut unknown ) = ( None::<( List , String )> , 0 );
	for ( place , version ) in versions {
		let list = List::read( &version.text ).map_err( say )?;
		let number = list.number;
		ensure!( list.id == id && place == version_place( id , number ) , "it is in another place" );
		// Nobody signs what the host makes for docs that it can read.
		if head.is_hosts {
			let is_plain = list.kind == Kind::List && head.name.is_none() && !head.is_admins;
			let is_first = version.signature.is_empty() && number == 1;
			ensure!( is_plain && is_first , "the host did not make it" );
		} else {
			let old = before.as_ref().map( |( list , text )| ( list , text.as_str() ) );
			let by = old.map( |( old , _ )| acts_as( tx , old , version.by , true ) ).transpose()?;
			list.follows( old , by.unwrap_or( version.by ) , is_owners( version.by )? )
				.map_err( say )
				.with_context( || format!( "version {number}" ) )?;
			match signers.get( &( version.by , version.key_number ) ) {
				Some( signer ) => signer
					.check(
						&Statement::list_text( &version.text ) ,
						&URL_SAFE_NO_PAD.decode( &version.signature )? ,
					)
					.with_context( || format!( "version {number}" ) )? ,
				None => unknown += 1 ,
			}
		}
		before = Some( ( list , version.text ) );
	}
	let last = before.as_ref().map( |( list , _ )| list.number );
	let groups: Vec<_> = before.iter().flat_map( |( list , _ )| list.groups() ).collect();
	ensure!( last == Some( head.number ) , "it does not end where it should" );
	for group in groups {
		let is_group = find( tx , group )?.is_some_and( |( _ , group )| group.kind == Kind::Group );
		ensure!( is_group , "{group} is on it and is no group" );
	}
	Ok( unknown )
}

fn say( wrong: Wrong ) -> anyhow::Error {
	match wrong {
		Wrong::Text( problem ) => anyhow!( problem ) ,
		wrong => anyhow!( "it is not right: {wrong:?}" ) ,
	}
}

/// Whether there is the version that a doc says it is under, with a secret that it can have had.
pub( crate ) fn has_version( tx: &Tx , under: Under ) -> Result<bool> {
	let place = version_place( under.list , under.number );
	let Some( version ) = tx.get::<Version>( LISTS , &place )? else { return Ok( false ) };
	Ok( List::read( &version.text ).is_ok_and( |list| under.secret <= list.secret.number ) )
}
