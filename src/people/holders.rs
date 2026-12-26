use anyhow::Result;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

use super::device::Device;
use super::links::{ OpensDocs , bad_link , end_links_with_docs };
use super::sessions::{ Entry , Session , Way , end_session , still_signed_in };
use super::{ Account , People , SignedText , find_owner , read_person , start_over };
use crate::docs::check::Signers;
use crate::encryption::{ SignPublicKey , Statement , Uuid };
use crate::json::Json;
use crate::owner::{ self , AccountKeys , Change , LONGEST_KEY , SignIn , read_id , read_sealed };
use crate::store::{ ACCOUNT_PUBLIC , ACCOUNTS , SESSIONS , Tx , WriteTx };
use crate::wire::{ Call , Failure , Input , SignedIn };

impl OpensDocs {
	/// Reads what makes a link open docs, if the browser gave that.
	pub fn read( input: &Input ) -> Result<Option<Self> , Failure> {
		if input.value( "id" ).is_none() && input.value( "owner_key" ).is_none() {
			return Ok( None );
		}
		let sealed = read_sealed( input , "owner_key" , LONGEST_KEY )?;
		Ok( Some( Self { id: read_id( input )? , sealed } ) )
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
				end_session( tx , old.session , Way::Leaves )?;
			}
			let ( device , holder ) = ( Some( device.clone() ) , Some( holder ) );
			self.new_session( tx , Entry { device , holder , ..Entry::new( id , call ) } )
		} )?;
		call.set_cookie = Some( cookie.1 );
		Ok( Json::object( [ ( "next" , "/".into() ) ] ) )
	}

	/// Gives what this browser needs to open the owner secret.
	pub( super ) fn read_owner( &self , call: &Call , from: Option<u64> ) -> Result<Json> {
		let signed_in = call.signed_in()?;
		self.database.view( |tx| {
			let person = read_person( tx , signed_in.person )?;
			if !person.owner {
				return Err( not_the_owner().into() );
			}
			// There it follows who the owner is, and that is all.
			if call.site.app.is_some() {
				return owner::read_list( tx , from );
			}
			let is_due = person.put_out > 0 && person.put_out >= owner::key_number( tx )?;
			let session: Option<Session> = tx.get( SESSIONS , signed_in.session.as_bytes() )?;
			let holder = session.and_then( |session| session.holder );
			let is_signed_in =
				|id: Uuid| Ok( tx.get::<Session>( SESSIONS , id.as_bytes() )?.is_some() );
			owner::read( tx , signed_in.session , holder , from , is_due , is_signed_in )
		} )
	}

	/// Saves a new version of the owner's list. Setup makes the first one.
	pub( super ) fn change_owner( &self , signed_in: SignedIn , change: Change ) -> Result<()> {
		self.database.update( |tx| {
			still_signed_in( tx , signed_in.session )?;
			if !read_person( tx , signed_in.person )?.owner {
				return Err( not_the_owner().into() );
			}
			let first = start_over::first_key( tx )?;
			if !owner::has_list( tx )? && first.is_none() {
				return Err( Failure::not_allowed( "This host has no owner key." ).into() );
			}
			save_owner( tx , signed_in.person , Some( signed_in.session ) , change , first )?;
			if first.is_some() {
				// Without keys, an account could not open anything.
				let accounts = start_over::accounts_of( tx , signed_in.person )?;
				if accounts.iter().any( |( _ , account )| account.public.is_none() ) {
					let problem = "The first list needs keys for every account.";
					return Err( Failure::bad_input( "accounts" , problem ).into() );
				}
				start_over::has_begun( tx )?;
			}
			Ok( () )
		} )
	}
}

/// Gives every public key that an account signs with. The owner signed each, with one of `owners`.
pub( crate ) fn signers(
	tx: &Tx ,
	owners: &[ SignPublicKey ] ,
	mut wrong: impl FnMut( String ) ,
) -> Result<Signers> {
	let mut signers = Signers::new();
	for ( place , public ) in tx.all::<SignedText>( ACCOUNT_PUBLIC )? {
		let ( account , number ) = owner::read_place( &place )?;
		let read = || -> Result<_> {
			let signature = URL_SAFE_NO_PAD.decode( &public.signature )?;
			let statement = Statement::account_public( &public.text );
			let is_signed =
				owners.iter().any( |owner| owner.check( &statement , &signature ).is_ok() );
			anyhow::ensure!( is_signed , "the owner did not sign them" );
			Ok( AccountKeys::read( &public.text )?.sign )
		};
		match read() {
			Ok( signer ) => drop( signers.insert( ( account , number ) , signer ) ) ,
			Err( error ) => {
				wrong( format!( "the keys {number} of the account {account}: {error:#}" ) )
			}
		}
	}
	Ok( signers )
}

pub( super ) fn not_the_owner() -> Failure {
	Failure::not_allowed( "Only the owner can do that." )
}

/// Saves a change of the list, together with whatever else the transaction does.
/// `own` is the session that asks, which may take itself off the list. `first` is the number of
/// the first key, if that is not 1.
pub( super ) fn save_owner(
	tx: &WriteTx ,
	owner: Uuid ,
	own: Option<Uuid> ,
	change: Change ,
	first: Option<u64> ,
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
		// Docs that were signed with older keys can still be checked with these.
		let number = AccountKeys::read( text )?.number;
		tx.put( ACCOUNT_PUBLIC , &owner::place_of( id , number ) , &account.public )?;
		Ok( true )
	};
	if change.save( tx , own , first.unwrap_or( 1 ) , is_device , put_public )? {
		end_links_with_docs( tx )?;
	}
	Ok( () )
}
