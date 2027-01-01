//! What accounts signed themselves, for whoever has them. After a device was removed they have
//! newer keys, and a browser signs again with those what still counts.

use std::sync::Arc;

use anyhow::Result;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

use super::store::Saved;
use super::{ Links , no_link , read_uuid };
use crate::docs::read_bytes;
use crate::encryption::{ Statement , Uuid };
use crate::json::Json;
use crate::lists;
use crate::people::{ Instance , Member };
use crate::store::OPEN_LINKS;
use crate::wire::{ Call , Failure , Input };

impl Links {
	/// Every account of whoever is signed in, with its instance.
	fn own_accounts( &self , call: &Call ) -> Result<Vec<( Member , Arc<Instance> )>> {
		let mut found = Vec::new();
		for member in self.people.accounts_of( call.signed_in()?.person )? {
			if let Some( instance ) = self.people.instance( member.instance ) {
				found.push( ( member , instance ) );
			}
		}
		Ok( found )
	}

	/// Gives the lists whose newest version each account signed, its links, and whom it knows.
	pub( super ) fn read_signed( &self , call: &Call , _: &Input ) -> Result<Json> {
		let mut items = Vec::new();
		for ( Member { id: account , .. } , instance ) in self.own_accounts( call )? {
			let ( lists , links ) = instance.database.view( |tx| {
				let mut links = Vec::new();
				for ( place , saved ) in tx.all::<Saved>( OPEN_LINKS )? {
					if saved.by == account {
						links.push( Json::object( [
							( "id" , Uuid::from_slice( &place )?.into() ) ,
							( "text" , saved.text.into() ) ,
							( "signature" , saved.signature.into() ) ,
							( "key_number" , saved.key_number.into() ) ,
						]));
					}
				}
				Ok( ( lists::signed_by( tx , account )? , links ) )
			})?;
			// Those that it stands for know people too.
			let behind = instance.database.view( |tx| lists::with_behind( tx , account ) )?;
			for one in behind.into_iter().skip( 1 ) {
				items.push( Json::object( [
					( "account" , one.into() ) ,
					( "is_behind" , true.into() ) ,
					( "lists" , Json::List( Vec::new() ) ) ,
					( "links" , Json::List( Vec::new() ) ) ,
					( "known" , Json::List( self.people.known_by( one )? ) ) ,
				]));
			}
			items.push( Json::object( [
				( "account" , account.into() ) ,
				( "lists" , Json::List( lists ) ) ,
				( "links" , Json::List( links ) ) ,
				( "known" , Json::List( self.people.known_by( account )? ) ) ,
			]));
		}
		Ok( Json::object( [ ( "items" , Json::List( items ) ) ] ) )
	}

	/// Saves the signature of a link by a newer key of whoever made it.
	pub( super ) fn sign_link( &self , call: &Call , input: &Input ) -> Result<Json> {
		let ( account , id ) = ( read_uuid( input , "account" )? , read_uuid( input , "id" )? );
		let mut own = self.own_accounts( call )?.into_iter();
		let ( _ , instance ) = own.find( |( one , _ )| one.id == account ).ok_or_else( no_link )?;
		let signature = read_bytes( input , "signature" )?;
		let keys = self.people.account_keys( account )?.ok_or_else( Failure::bad_signature )?;
		if input.optional_number( "key_number" )? != Some( keys.number ) {
			return Err( Failure::other_account_key( keys.number ).into() );
		}
		instance.database.update( |tx| {
			let saved = tx.get::<Saved>( OPEN_LINKS , id.as_bytes() )?;
			let saved = saved.filter( |one| one.by == account ).ok_or_else( no_link )?;
			keys.sign
				.check( &Statement::link_text( &saved.text ) , &signature )
				.map_err( |_| Failure::bad_signature() )?;
			let signature = URL_SAFE_NO_PAD.encode( &signature );
			let saved = Saved { signature , key_number: keys.number , ..saved };
			tx.put( OPEN_LINKS , id.as_bytes() , &saved )
		})?;
		Ok( Json::object( [] ) )
	}
}
