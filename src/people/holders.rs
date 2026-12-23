use anyhow::Result;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

use super::device::Device;
use super::links::{ OpensDocs , bad_link , end_links_with_docs };
use super::sessions::{ Session , end_session };
use super::{ Account , People , SignedText , find_owner , read_person };
use crate::encryption::Uuid;
use crate::json::Json;
use crate::owner::{ self , Change , SignIn , read_id , read_sealed };
use crate::store::{ ACCOUNTS , SESSIONS , WriteTx };
use crate::wire::{ Call , Failure , Input , SignedIn };

impl OpensDocs {
	/// Reads what makes a link open docs, if the browser gave that.
	pub fn read( input: &Input ) -> Result<Option<Self> , Failure> {
		if input.value( "id" ).is_none() && input.value( "owner_key" ).is_none() {
			return Ok( None );
		}
		Ok( Some( Self { id: read_id( input )? , owner_key: read_sealed( input , "owner_key" )? } ) )
	}
}

impl People {
	/// Signs in a browser that has a passkey or the recovery key. The session that it
	/// had ends. Whatever is not right about it, the answer is that of a bad link.
	pub( super ) fn sign_in_with_holder( &self , input: &Input , call: &mut Call ) -> Result<Json> {
		let holder: Uuid = input.text( "holder" )?.parse().map_err( |_| bad_link() )?;
		let signature =
			URL_SAFE_NO_PAD.decode( input.text( "signature" )? ).map_err( |_| bad_link() )?;
		let missing = || Failure::bad_input( "device" , "device is missing." );
		let device = Device::read( input )?.ok_or_else( missing )?;
		// The signature is over the connection, so without one there is nothing to check.
		let handshake = call.handshake.ok_or_else( Failure::not_sealed )?;
		let sign_in = SignIn {
			holder ,
			handshake: &handshake ,
			device_box: &device.boxer()? ,
			device_sign: &device.signer()? ,
			signature: &signature ,
		};
		let cookie = self.database.update( |tx| {
			let owner = find_owner( tx )?.filter( |( _ , person )| person.setup_done );
			let Some( ( id , _ ) ) = owner else { return Err( bad_link().into() ) };
			if !owner::lets_in( tx , &sign_in )? {
				return Err( bad_link().into() );
			}
			if let Ok( old ) = call.signed_in() {
				end_session( tx , old.session )?;
			}
			self.new_session( tx , id , &call.browser , Some( device.clone() ) , Some( holder ) )
		} )?;
		call.set_cookie = Some( cookie );
		Ok( Json::object( [ ( "next" , "/".into() ) ] ) )
	}

	/// Gives what this browser needs to open the owner secret.
	pub( super ) fn read_owner( &self , signed_in: SignedIn , from: Option<u64> ) -> Result<Json> {
		self.database.view( |tx| {
			if !read_person( tx , signed_in.person )?.owner {
				return Err( not_the_owner().into() );
			}
			let session: Option<Session> = tx.get( SESSIONS , signed_in.session.as_bytes() )?;
			let holder = session.and_then( |session| session.holder );
			let is_signed_in =
				|id: Uuid| Ok( tx.get::<Session>( SESSIONS , id.as_bytes() )?.is_some() );
			owner::read( tx , signed_in.session , holder , from , is_signed_in )
		} )
	}

	/// Saves a new version of the owner's list. Setup makes the first one.
	pub( super ) fn change_owner( &self , signed_in: SignedIn , change: Change ) -> Result<()> {
		self.database.update( |tx| {
			if !read_person( tx , signed_in.person )?.owner {
				return Err( not_the_owner().into() );
			}
			if !owner::has_list( tx )? {
				return Err( Failure::not_allowed( "This host has no owner key." ).into() );
			}
			save_owner( tx , signed_in.person , Some( signed_in.session ) , change )
		} )
	}
}

fn not_the_owner() -> Failure {
	Failure::not_allowed( "Only the owner can do that." )
}

/// Saves a change of the list, together with whatever else the transaction does.
/// `own` is the session that asks, which may take itself off the list.
pub( super ) fn save_owner(
	tx: &WriteTx ,
	owner: Uuid ,
	own: Option<Uuid> ,
	change: Change ,
) -> Result<()> {
	let is_device = |id: Uuid , seal: &str , sign: &str| {
		let session: Option<Session> = tx.get( SESSIONS , id.as_bytes() )?;
		Ok( session.is_some_and( |session| {
			session.person == owner
				&& session.device.is_some_and( |device| device.has( seal , sign ) )
		} ) )
	};
	let put_public = |id: Uuid , text: &str , signature: &str| {
		let account: Option<Account> = tx.get( ACCOUNTS , id.as_bytes() )?;
		let Some( mut account ) = account.filter( |account| account.person == owner ) else {
			return Ok( false );
		};
		account.public =
			Some( SignedText { text: text.to_owned() , signature: signature.to_owned() } );
		tx.put( ACCOUNTS , id.as_bytes() , &account )?;
		Ok( true )
	};
	if change.save( tx , own , is_device , put_public )? {
		end_links_with_docs( tx )?;
	}
	Ok( () )
}
