use std::collections::BTreeSet;

use anyhow::Result;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

use super::adding::without_keys;
use super::device::Device;
use super::leaving::{ Gone , any_account , has_place };
use super::links::{ OpensDocs , bad_link , end_links_with_docs };
use super::second::count_passkey;
use super::sessions::{ Entry , Session , Way , end_session , still_signed_in };
use super::{ Account , People , Person , SignedText , find_owner , read_person , start_over };
use crate::carry;
use crate::carry::went::Ways;
use crate::docs::check::Signers;
use crate::encryption::{ Statement , Uuid };
use crate::json::Json;
use crate::lists;
use crate::owner::{
	self , AccountKeys , Change , LONGEST_KEY , ListKeys , SignIn , Whose , read_id , read_sealed ,
};
use crate::pick;
use crate::store::{ ACCOUNT_PUBLIC , ACCOUNTS , GONE_ACCOUNTS , PEOPLE , SESSIONS , Tx , WriteTx };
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
			let id = match owner::lets_in( tx , &sign_in )?.ok_or_else( bad_link )? {
				Whose::Owner => {
					let owner = find_owner( tx )?.filter( |( _ , person )| person.setup_done );
					owner.ok_or_else( bad_link )?.0
				}
				Whose::Person( id ) => id ,
			};
			// Whoever was removed from everywhere has no way in.
			if !has_place( tx , id , &read_person( tx , id )? )? {
				return Err( bad_link().into() );
			}
			// The recovery key is on no such list, and nothing changes then.
			count_passkey( tx , id , holder )?;
			if let Ok( old ) = call.signed_in() {
				end_session( tx , old.session , Way::Leaves )?;
			}
			let ( device , holder ) = ( Some( device.clone() ) , Some( holder ) );
			self.new_session( tx , Entry { device , holder , ..Entry::new( id , call ) } )
		})?;
		call.set_cookie = Some( cookie.1 );
		Ok( Json::object( [ ( "next" , "/".into() ) ] ) )
	}

	/// Gives what this browser needs to open the secret of the person who is signed in.
	pub( super ) fn read_owner( &self , call: &Call , from: Option<u64> ) -> Result<Json> {
		let signed_in = call.signed_in()?;
		let pick = self.show_pick()?;
		self.database.view( |tx| {
			let person = read_person( tx , signed_in.person )?;
			let whose = person.whose( signed_in.person );
			// There it follows who the person is, and that is all.
			if call.site.app.is_some() {
				return owner::read_list( tx , whose , from );
			}
			let is_due = person.put_out > 0 && person.put_out >= owner::key_number( tx , whose )?;
			let session: Option<Session> = tx.get( SESSIONS , signed_in.session.as_bytes() )?;
			let holder = session.and_then( |session| session.holder );
			let is_signed_in =
				|id: Uuid| Ok( tx.get::<Session>( SESSIONS , id.as_bytes() )?.is_some() );
			let answer =
				owner::read( tx , whose , signed_in.session , holder , from , is_due , is_signed_in )?;
			let Json::Object( mut fields ) = answer else { return Ok( answer ) };
			fields.insert( "owner_texts".to_owned() , owner::owner_texts( tx )? );
			fields.insert( "pick".to_owned() , pick.clone() );
			fields.insert( "without_keys".to_owned() , without_keys( tx , signed_in.person )? );
			if person.owner {
				fields.insert( "wraps".to_owned() , owner::read_wraps( tx )? );
			} else {
				fields.insert( "person".to_owned() , signed_in.person.into() );
				let accounts = start_over::accounts_of( tx , signed_in.person )?;
				let instances = accounts.into_iter().map( |( _ , own )| own.instance.into() );
				fields.insert( "instances".to_owned() , Json::List( instances.collect() ) );
				let wrap = owner::wrap_of( tx , signed_in.person )?;
				fields.insert( "wrap".to_owned() , wrap.map( |wrap| wrap.to_json() ).into() );
				fields.insert( "public_texts".to_owned() , owner::texts_of( tx , whose )? );
				fields.insert( "returned".to_owned() , carry::returned_to( tx , signed_in.person )? );
			}
			Ok( Json::Object( fields ) )
		})
	}

	/// Saves what the owner says about their key, for everybody else to follow.
	pub( super ) fn publish_owner( &self , signed_in: SignedIn , input: &Input ) -> Result<()> {
		self.database.update( |tx| {
			still_signed_in( tx , signed_in.session )?;
			owner::save_owner_text( tx , input )
		})
	}

	/// Saves a new version of one's own list. Setup and joining make the first one.
	pub( super ) fn change_list( &self , signed_in: SignedIn , input: &Input ) -> Result<()> {
		self.change_list_with( signed_in , input , |_| Ok( () ) , |_| Ok( () ) )
	}

	/// The same with something that is done first and something at the end, all in one write.
	pub( crate ) fn change_list_with(
		&self ,
		signed_in: SignedIn ,
		input: &Input ,
		first: impl FnOnce( &WriteTx ) -> Result<()> ,
		last: impl FnOnce( &WriteTx ) -> Result<()> ,
	) -> Result<()> {
		let person = self.database.view( |tx| read_person( tx , signed_in.person ) )?;
		let change = Change::read( input , person.whose( signed_in.person ) )?;
		let part = |name| -> Result<Option<Input> , Failure> {
			let is_there = input.value( name ).is_some();
			is_there.then( || Ok( Input::from( input.object( name )?.clone() ) ) ).transpose()
		};
		let ( owner_text , wrap ) = ( part( "owner_text" )? , part( "wrap" )? );
		let public_text = part( "public_text" )?;
		let pick = part( "pick" )?;
		let renewed = change.renewed();
		// Also before that, so that it is noted if the host stops in between.
		self.mark_renewed( signed_in.person , &renewed )?;
		self.database.update( |tx| {
			still_signed_in( tx , signed_in.session )?;
			first( tx )?;
			let own = Some( signed_in.session );
			if !person.owner {
				if !owner::has_list( tx , change.whose() )? {
					return Err( Failure::not_allowed( "You have no keys yet." ).into() );
				}
				save_list( tx , signed_in.person , own , change , None )?;
				if let Some( text ) = &public_text {
					owner::save_text( tx , signed_in.person , text )?;
				}
				if !owner::is_followed( tx , signed_in.person )? {
					let problem = "A new key comes with what others follow it by.";
					return Err( Failure::bad_input( "public_text" , problem ).into() );
				}
				// The owner does not want to be able to open their docs.
				let may_recover = self.may_recover( tx , signed_in.person )?;
				let wrap = wrap.as_ref().filter( |_| may_recover );
				owner::save_wrap( tx , signed_in.person , wrap )?;
				// A new key takes in what came back from a merge.
				if !renewed.is_empty() {
					carry::has_taken( tx , signed_in.person )?;
				}
				return last( tx );
			}
			let first_key = start_over::first_key( tx )?;
			if !owner::has_list( tx , Whose::Owner )? && first_key.is_none() {
				return Err( Failure::not_allowed( "This host has no owner key." ).into() );
			}
			save_list( tx , signed_in.person , own , change , first_key )?;
			if let Some( text ) = &owner_text {
				owner::save_owner_text( tx , text )?;
			}
			// An older pick would come back with an older key, so each new key signs it again.
			if let Some( pick ) = &pick {
				pick::save( tx , pick )?;
			}
			if !pick::is_current( tx )? {
				let problem = "A new key signs what the owner picked again.";
				return Err( Failure::bad_input( "pick" , problem ).into() );
			}
			if input.value( "wraps" ).is_some() {
				owner::save_wraps( tx , input )?;
			}
			if first_key.is_some() {
				// Without keys, an account could not open anything.
				let accounts = start_over::accounts_of( tx , signed_in.person )?;
				if accounts.iter().any( |( _ , account )| account.public.is_none() ) {
					let problem = "The first list needs keys for every account.";
					return Err( Failure::bad_input( "accounts" , problem ).into() );
				}
				start_over::has_begun( tx )?;
			}
			Ok( () )
		})?;
		self.mark_renewed( signed_in.person , &renewed )
	}

	/// Notes that the lists of somebody's accounts with new keys need new secrets.
	pub( crate ) fn mark_renewed( &self , person: Uuid , accounts: &BTreeSet<Uuid> ) -> Result<()> {
		for account in accounts {
			// One that was merged into another one is on lists for that one.
			let found = self.database.view( |tx| any_account( tx , *account ) )?;
			let found = found.filter( |one| one.person == person );
			let Some( instance ) = found.and_then( |one| self.instance( one.instance ) ) else {
				continue;
			};
			let now = ( self.now )();
			if !instance.database.view( |tx| lists::of_account( tx , *account ) )?.is_empty() {
				instance.database.update( |tx| lists::mark_renewed( tx , *account , now ) )?;
			}
		}
		Ok( () )
	}
}

/// Gives every public key that an account signs with. Whoever had the account then signed each, with
/// one of their `lists`. `person_of` gives who has it now, and the texts about merged people say who
/// had it before.
pub( crate ) fn signers(
	tx: &Tx ,
	lists: &ListKeys ,
	person_of: impl Fn( Uuid ) -> Result<Whose> ,
	mut wrong: impl FnMut( String ) ,
) -> Result<Signers> {
	let mut signers = Signers::new();
	let ways = Ways::read( tx )?;
	for ( place , public ) in tx.all::<SignedText>( ACCOUNT_PUBLIC )? {
		let ( account , number ) = owner::read_place( &place )?;
		let read = || -> Result<_> {
			let signature = URL_SAFE_NO_PAD.decode( &public.signature )?;
			let statement = Statement::account_public( &public.text );
			let before = ways.named( &ways.givers( account ) ).into_iter().map( Whose::Person );
			let mut own = std::iter::once( person_of( account )? ).chain( before );
			let is_signed = own.any( |whose| {
				let keys = lists.get( &whose ).map_or( &[] as &[ _ ] , Vec::as_slice );
				keys.iter().any( |key| key.check( &statement , &signature ).is_ok() )
			});
			anyhow::ensure!( is_signed , "whoever has it did not sign them" );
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

/// Who has an account, for `signers`. One that is not there any more was the owner's.
pub( crate ) fn person_of( tx: &Tx , account: Uuid ) -> Result<Whose> {
	let found = any_account( tx , account )?.map( |found| found.person );
	let found = if found.is_some() { found } else { carry::whose_new( tx , account )? };
	let Some( person ) = found else { return Ok( Whose::Owner ) };
	let found: Option<Person> = tx.get( PEOPLE , person.as_bytes() )?;
	Ok( found.map_or( Whose::Person( person ) , |found| found.whose( person ) ) )
}

pub( super ) fn not_the_owner() -> Failure {
	Failure::not_allowed( "Only the owner can do that." )
}

/// Saves a change of the list, together with whatever else the transaction does.
/// `own` is the session that asks, which may take itself off the list. `first` is the number of
/// the first key, if that is not 1.
pub( super ) fn save_list(
	tx: &WriteTx ,
	person: Uuid ,
	own: Option<Uuid> ,
	change: Change ,
	first: Option<u64> ,
) -> Result<()> {
	let is_device = |id: Uuid , seal: &str , sign: &str| {
		let session: Option<Session> = tx.get( SESSIONS , id.as_bytes() )?;
		Ok( session.is_some_and( |session| {
			session.person == person
				&& session.device.is_some_and( |device| device.has( seal , sign ) )
		}))
	};
	let is_own = |account: &Account| account.person == person;
	let put_public = |id: Uuid , text: &str , signature: &str| {
		let public = Some( SignedText { text: text.to_owned() , signature: signature.to_owned() } );
		if let Some( mut account ) = tx.get::<Account>( ACCOUNTS , id.as_bytes() )?.filter( is_own ) {
			account.public.clone_from( &public );
			tx.put( ACCOUNTS , id.as_bytes() , &account )?;
		} else {
			// One that was removed still has keys while docs wait for them, and a new secret has to
			// open those too.
			let gone: Option<Gone> = tx.get( GONE_ACCOUNTS , id.as_bytes() )?;
			if let Some( mut gone ) = gone.filter( |gone| is_own( &gone.account ) ) {
				gone.account.public.clone_from( &public );
				tx.put( GONE_ACCOUNTS , id.as_bytes() , &gone )?;
			} else {
				// One that they get once they have moved has keys already.
				let number = AccountKeys::read( text )?.number;
				let signed =
					SignedText { text: text.to_owned() , signature: signature.to_owned() };
				if !carry::renew_keys( tx , ( id , person ) , number , &signed )? {
					return Ok( false );
				}
			}
		}
		// Docs that were signed with older keys can still be checked with these.
		let number = AccountKeys::read( text )?.number;
		tx.put( ACCOUNT_PUBLIC , &owner::place_of( id , number ) , &public )?;
		Ok( true )
	};
	if change.save( tx , own , first.unwrap_or( 1 ) , is_device , put_public )? {
		end_links_with_docs( tx , person )?;
	}
	Ok( () )
}
