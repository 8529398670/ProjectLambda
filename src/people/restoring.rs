//! The link that brings somebody back who has lost every way in. Only a browser of the owner can
//! make one, because it opens what the person's browser sealed for the owner.

use std::time::Duration;

use anyhow::Result;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use jiff::Timestamp;

use super::joining::read_uuid;
use super::links::{ For , OpensDocs };
use super::sessions::{ Way , devices_of , end_session };
use super::{ People , read_person };
use crate::encryption::{ Statement , Uuid };
use crate::json::Json;
use crate::owner::{ self , LONGEST_KEY , Whose , read_id , read_sealed };
use crate::store::{ Tx , WriteTx };
use crate::wire::{ Failure , Input , SignedIn };

/// How long such a link works. The browser says when it ends, because the owner signs that, and
/// its clock can be a little ahead.
const LONGEST: Duration = Duration::from_secs( 24 * 60 * 60 + 5 * 60 );

impl People {
	/// Gives what a browser of the owner needs for such a link: the person's sealed secret, and
	/// their list of devices, which says whether it is the right one.
	pub( super ) fn read_restore( &self , input: &Input ) -> Result<Json> {
		let person = read_uuid( input , "person" )?;
		self.database.view( |tx| {
			check_person( tx , person )?;
			let wrap = owner::wrap_of( tx , person )?;
			let list = owner::read_list( tx , Whose::Person( person ) , Some( 1 ) )?;
			let Json::Object( mut fields ) = list else { return Ok( Json::Null ) };
			fields.insert( "wrap".to_owned() , wrap.map( |wrap| wrap.to_json() ).into() );
			fields.insert( "name".to_owned() , read_person( tx , person )?.name.into() );
			Ok( Json::Object( fields ) )
		})
	}

	/// Makes the link.
	pub( super ) fn make_restore( &self , signed_in: SignedIn , input: &Input ) -> Result<Json> {
		let ( person , id ) = ( read_uuid( input , "person" )? , read_id( input )? );
		let sealed = read_sealed( input , "key" , LONGEST_KEY )?;
		let raw = URL_SAFE_NO_PAD.decode( &sealed ).map_err( |_| Failure::bad_signature() )?;
		let ends = input.optional_number( "ends" )?.unwrap_or_default();
		let signature = input.text( "signature" )?.to_owned();
		let wrong = || Failure::bad_input( "ends" , "It has to end within a day." );
		let at = i64::try_from( ends ).ok().and_then( |ends| Timestamp::from_second( ends ).ok() );
		let lasts = at.ok_or_else( wrong )?.duration_since( ( self.now )() );
		let lasts = Duration::try_from( lasts ).ok().filter( |lasts| *lasts <= LONGEST );
		let lasts = lasts.filter( |lasts| !lasts.is_zero() ).ok_or_else( wrong )?;
		let link = self.database.update( |tx| {
			check_person( tx , person )?;
			let statement = Statement::person_restore( person , id , &raw , ends );
			if !owner::is_by_owner( tx , &statement , &signature )? {
				return Err( Failure::bad_signature().into() );
			}
			let docs = Some( OpensDocs { id , sealed: sealed.clone() } );
			let restores = Some( signature.clone() );
			let who = For {
				person: Some( person ) ,
				made_by: Some( signed_in.session ) ,
				docs ,
				site: None ,
				restores ,
				helper: None ,
				icon: None ,
			};
			self.write_link( tx , who , lasts )
		})?;
		Ok( link.1.into() )
	}
}

/// The owner has the recovery key and `host start-over` instead.
fn check_person( tx: &Tx , id: Uuid ) -> Result<()> {
	let unknown = || Failure::not_found( "There is no such person." );
	let person = tx.get::<super::Person>( crate::store::PEOPLE , id.as_bytes() )?;
	Ok( person.filter( |person| !person.owner ).map( drop ).ok_or_else( unknown )? )
}

/// Signs a person out everywhere, because whoever has one of the old devices is not to be trusted.
pub( super ) fn end_all_of( tx: &WriteTx , person: Uuid , way: Way ) -> Result<()> {
	for ( id , _ ) in devices_of( tx , person )? {
		end_session( tx , id , way )?;
	}
	Ok( () )
}
