//! What lets a browser find out whose key it is: the public keys of an account, how they follow
//! from the first ones, and who vouches for those. The host only passes it on.

use std::collections::HashSet;

use anyhow::Result;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{ Deserialize , Serialize };

use super::joining::read_uuid;
use super::leaving::{ Gone , any_account };
use super::sessions::still_signed_in;
use super::{ Account , People , Person , SignedText , read_person };
use crate::carry::went::{ Kind , Ways };
use crate::encryption::{ Statement , Uuid };
use crate::json::Json;
use crate::lists;
use crate::owner::{ self , AccountKeys };
use crate::store::{ ACCOUNT_PUBLIC , ACCOUNTS , GONE_ACCOUNTS , KNOWN_PEOPLE , PEOPLE , Tx };
use crate::wire::{ Call , Failure , Input };

/// How many accounts are looked up at once.
const MOST: usize = 1000;

/// That an account knows somebody by the first text about their key.
#[ derive( Clone , Debug , Serialize , Deserialize ) ]
pub( super ) struct Known {
	/// The number of the key that signed it.
	number: u64 ,
	hash: String ,
	signature: String ,
}

/// Whoever has an account in an instance, or had one.
fn people_in( tx: &Tx , instance: Uuid ) -> Result<HashSet<Uuid>> {
	let there = tx.all::<Account>( ACCOUNTS )?.into_iter().map( |( _ , account )| account );
	let gone = tx.all::<Gone>( GONE_ACCOUNTS )?.into_iter().map( |( _ , gone )| gone.account );
	let all = there.chain( gone ).filter( |account| account.instance == instance );
	Ok( all.map( |account| account.person ).collect() )
}

impl People {
	/// Gives all that says whose accounts these are. One that the caller has nothing to do with is
	/// left out, as is one that is not there.
	pub( super ) fn show_keys( &self , call: &Call , input: &Input ) -> Result<Json> {
		let wrong = || Failure::bad_input( "accounts" , "Give up to 1,000 UUIDs of accounts." );
		let accounts = input.optional_texts( "accounts" )?.ok_or_else( wrong )?;
		if accounts.len() > MOST {
			return Err( wrong().into() );
		}
		let accounts = accounts.iter().map( |id| id.parse().map_err( |_| wrong() ) );
		let accounts = accounts.collect::<Result<Vec<Uuid> , _>>()?;
		let instance = call.reach()?.instance;
		self.database.view( |tx| {
			let near = people_in( tx , instance )?;
			let is_near = |person: Uuid| {
				Ok::<_ , anyhow::Error>( near.contains( &person ) || read_person( tx , person )?.owner )
			};
			let ways = Ways::read( tx )?;
			// What came along from another place can be signed by somebody who never was here.
			let elsewhere = self.instance( instance );
			let elsewhere = elsewhere.map( |one| one.database.view( lists::signers_elsewhere ) );
			let elsewhere = elsewhere.transpose()?.unwrap_or_default();
			// An offer of a copy, or the switch for those, is between people who can be in different instances.
			let caller = call.reach()?.account;
			let caller = tx.get::<Account>( ACCOUNTS , caller.as_bytes() )?;
			let caller = caller.map( |own| read_person( tx , own.person ) ).transpose()?;
			// The owner can merge people of any two instances, and has to know who they are.
			let sees_all = caller.as_ref().is_some_and( |own| own.owner );
			let mirrors = caller.is_some_and( |own| own.owner || own.mirrors );
			let mut items = Vec::new();
			for id in accounts {
				let Some( account ) = any_account( tx , id )? else { continue };
				let person = read_person( tx , account.person )?;
				let is_far = !is_near( account.person )? && !elsewhere.contains( &id );
				if is_far && !sees_all && !( mirrors && person.mirrors ) {
					continue;
				}
				let keys =
					tx.list::<SignedText>( ACCOUNT_PUBLIC , id.as_bytes() , None , usize::MAX )?;
				let keys = keys.into_iter().map( |( _ , one )| {
					Json::object( [
						( "text" , one.text.into() ) ,
						( "signature" , one.signature.into() ) ,
					])
				});
				let mut known = Vec::new();
				for ( place , one ) in tx.list::<Known>(
					KNOWN_PEOPLE ,
					account.person.as_bytes() ,
					None ,
					usize::MAX ,
				)? {
					let by = Uuid::from_slice( &place[ 16.. ] )?;
					let Some( from ) = any_account( tx , by )? else { continue };
					if sees_all || is_near( from.person )? {
						known.push( Json::object( [
							( "account" , by.into() ) ,
							( "number" , one.number.into() ) ,
							( "hash" , one.hash.into() ) ,
							( "signature" , one.signature.into() ) ,
						]));
					}
				}
				let ( own , givers ) = ( ways.show( Kind::Account , id ) , ways.givers( id ) );
				let went = ( own.is_some() || !givers.is_empty() ).then( || {
					let mut people = Vec::new();
					for person in ways.named( &givers ) {
						let whose = tx
							.get::<Person>( PEOPLE , person.as_bytes() )?
							.map_or( owner::Whose::Person( person ) , |found| {
								found.whose( person )
							});
						people.push( Json::object( [
							( "person" , person.into() ) ,
							( "texts" , owner::texts_of( tx , whose )? ) ,
						]));
					}
					let before =
						givers.iter().filter_map( |person| ways.way( *person ) ).flatten();
					let there = self.instance( account.instance );
					let stands =
						there.map( |one| one.database.view( |tx| lists::show_stands( tx , id ) ) );
					let parts = [
						( "texts" , own.unwrap_or( Json::List( Vec::new() ) ) ) ,
						( "owner_texts" , owner::texts_of( tx , owner::Whose::Owner )? ) ,
						( "before" , Json::List( before.collect() ) ) ,
						( "people" , Json::List( people ) ) ,
						( "stands" , Json::List( stands.transpose()?.unwrap_or_default() ) ) ,
					];
					Ok::<_ , anyhow::Error>( ( "went" , Json::object( parts ) ) )
				});
				let parts = [
					( "account" , id.into() ) ,
					( "person" , account.person.into() ) ,
					( "is_owner" , person.owner.into() ) ,
					( "keys" , Json::List( keys.collect() ) ) ,
					( "texts" , owner::texts_of( tx , person.whose( account.person ) )? ) ,
					( "known" , Json::List( known ) ) ,
				];
				items.push( Json::object( parts.into_iter().chain( went.transpose()? ) ) );
			}
			Ok( Json::object( [ ( "items" , Json::List( items ) ) ] ) )
		})
	}

	/// Saves that one of the caller's accounts knows somebody by the first text about their key.
	pub( super ) fn trust( &self , call: &Call , input: &Input ) -> Result<()> {
		let signed_in = call.signed_in()?;
		let ( person , account ) = ( read_uuid( input , "person" )? , read_uuid( input , "account" )? );
		let missing = || Failure::bad_input( "number" , "number is missing." );
		let number = input.optional_number( "number" )?.ok_or_else( missing )?;
		let signature = input.text( "signature" )?.to_owned();
		let unknown = || Failure::not_found( "There is nobody like that." );
		self.database.update( |tx| {
			still_signed_in( tx , signed_in.session )?;
			let own: Option<Account> = tx.get( ACCOUNTS , account.as_bytes() )?;
			let own = own.filter( |own| own.person == signed_in.person ).ok_or_else( unknown )?;
			if !people_in( tx , own.instance )?.contains( &person ) {
				return Err( unknown().into() );
			}
			let hash = owner::first_text_hash( tx , person )?.ok_or_else( unknown )?;
			if input.text( "hash" )? != hash {
				return Err( Failure::list_changed().into() );
			}
			let raw = <[ u8; 32 ]>::try_from( URL_SAFE_NO_PAD.decode( &hash )? )
				.map_err( |_| anyhow::anyhow!( "a hash has another size" ) )?;
			let public: Option<SignedText> =
				tx.get( ACCOUNT_PUBLIC , &owner::place_of( account , number ) )?;
			AccountKeys::read( &public.ok_or_else( unknown )?.text )?
				.sign
				.check(
					&Statement::person_known( person , &raw ) ,
					&URL_SAFE_NO_PAD
						.decode( &signature )
						.map_err( |_| Failure::bad_signature() )? ,
				)
				.map_err( |_| Failure::bad_signature() )?;
			let place = place( person , account );
			tx.put( KNOWN_PEOPLE , &place , &Known { number , hash , signature } )
		})
	}

	/// Whom an account knows, as it signed that. The name is only there to show it to the account.
	pub( crate ) fn known_by( &self , account: Uuid ) -> Result<Vec<Json>> {
		self.database.view( |tx| {
			let mut found = Vec::new();
			for ( place , one ) in tx.all::<Known>( KNOWN_PEOPLE )? {
				if place[ 16.. ] != account.as_bytes()[ .. ] {
					continue;
				}
				let person = Uuid::from_slice( &place[ ..16 ] )?;
				let name = tx.get::<Person>( PEOPLE , person.as_bytes() )?.map( |one| one.name );
				found.push( Json::object( [
					( "person" , person.into() ) ,
					( "name" , name.into() ) ,
					( "number" , one.number.into() ) ,
					( "hash" , one.hash.into() ) ,
					( "signature" , one.signature.into() ) ,
				]));
			}
			Ok( found )
		})
	}

	/// Saves the text about the caller's newest key, for everybody else to follow.
	pub( super ) fn publish_person( &self , call: &Call , input: &Input ) -> Result<()> {
		let signed_in = call.signed_in()?;
		self.database.update( |tx| {
			still_signed_in( tx , signed_in.session )?;
			if read_person( tx , signed_in.person )?.owner {
				return Err( Failure::not_allowed( "The owner has other texts." ).into() );
			}
			owner::save_text( tx , signed_in.person , input )
		})
	}
}

fn place( person: Uuid , account: Uuid ) -> Vec<u8> {
	[ person.as_bytes() , account.as_bytes() ].concat()
}

/// Whether an account does not vouch yet for somebody who has said what their key is.
pub( super ) fn is_missing( tx: &Tx , person: Uuid , account: Uuid ) -> Result<bool> {
	Ok( owner::first_text_hash( tx , person )?.is_some()
		&& tx.get::<Known>( KNOWN_PEOPLE , &place( person , account ) )?.is_none() )
}
