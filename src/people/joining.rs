//! How somebody new gets an account: with an invite. It is a link like a sign-in link, and
//! whoever opens it makes their own keys. If the invite was made on a screen, the link also has a
//! key that the host never sees, and with that the one who made it finds out later whether the
//! host passed on the right keys. What they sign then is the voucher.

use anyhow::Result;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use jiff::{ SignedDuration , Timestamp };
use serde::{ Deserialize , Serialize };

use super::device::Device;
use super::holders::save_list;
use super::invites::Invite;
use super::leaving::any_account;
use super::sessions::{ Entry , Session , Way , end_session , still_signed_in };
use super::trust::is_missing;
use super::verbs::read_name;
use super::{ Account , People , Person , SignedText , read_person };
use crate::encryption::{ Statement , Uuid };
use crate::json::Json;
use crate::keys::{ Credential , HOST_SCOPE };
use crate::owner::{ self , AccountKeys , Change , LONGEST_KEY , Whose , read_id , read_sealed };
use crate::store::{ ACCOUNT_PUBLIC , ACCOUNTS , INVITES , PEOPLE , SESSIONS , Tx , VOUCHERS , WriteTx };
use crate::wire::{ Call , Cookie , Failure , Input , SignedIn };

/// How long a browser can send the same request to join again, if it did not get the answer.
const AGAIN: SignedDuration = SignedDuration::from_hours( 1 );

/// How a person came, and who says that their keys are theirs.
#[ derive( Clone , Debug , Serialize , Deserialize ) ]
struct Voucher {
	at: Timestamp ,
	#[ serde( default ) ]
	invite: Option<Uuid> ,
	/// What their browser made with the key in the link, over their first list.
	#[ serde( default ) ]
	proof: Option<String> ,
	#[ serde( default ) ]
	signed: Option<Signed> ,
}

/// The signature of a voucher, and the key that made it.
#[ derive( Clone , Debug , Serialize , Deserialize ) ]
struct Signed {
	account: Uuid ,
	number: u64 ,
	signature: String ,
}

impl People {
	/// Makes a person with an account, their first list and a session, all at once. The browser has
	/// chosen the IDs, because it has sealed and signed for them.
	pub( super ) fn join( &self , call: &mut Call , input: &Input ) -> Result<Json> {
		let name = read_name( input , "name" )?;
		let ( person , session ) = ( read_uuid( input , "person" )? , read_uuid( input , "session" )? );
		let missing = |name| Failure::bad_input( name , "It is missing." );
		let device = Device::read( input )?.ok_or_else( || missing( "device" ) )?;
		let change = Change::read( input , Whose::Person( person ) )?;
		let account = change.first_account()?;
		let wrap = Input::from( input.object( "wrap" )?.clone() );
		let public_text = input.value( "public_text" ).map( |_| input.object( "public_text" ) );
		let public_text = public_text.transpose()?.map( |text| Input::from( text.clone() ) );
		let proof = match input.value( "proof" ) {
			None => None ,
			Some( _ ) => Some( read_sealed( input , "proof" , LONGEST_KEY )? ) ,
		};
		let again =
			|tx: &WriteTx| self.join_again( tx , input , ( person , account , session ) , &device );
		if let Some( cookie ) = self.database.update( again )? {
			call.set_cookie = Some( cookie );
			return Ok( Json::Null );
		}
		let ( id , invite ) =
			self.database.view( |tx| self.find_invite( tx , input.text( "invite" )? ) )?;
		if input.value( "pin" ).is_some() && !invite.is_group() {
			let problem = "A PIN is only for a group link.";
			return Err( Failure::bad_input( "pin" , problem ).into() );
		}
		let pin = self.new_pin( input , id )?;
		let cookie = self.database.update( |tx| {
			let ( id , mut invite ) = self.find_invite( tx , input.text( "invite" )? )?;
			let is_taken = tx.get::<Person>( PEOPLE , person.as_bytes() )?.is_some()
				|| any_account( tx , account )?.is_some()
				|| tx.get::<Session>( SESSIONS , session.as_bytes() )?.is_some();
			if is_taken {
				return Err( Failure::bad_input( "person" , "One of these IDs is taken." ).into() );
			}
			if change.known_owner().map( |( _ , hash )| hash.to_owned() ) != owner::owner_hash( tx )? {
				return Err( Failure::list_changed().into() );
			}
			let now = ( self.now )();
			let made = Person { name: name.clone() , setup_done: true , ..Person::default() };
			tx.put( PEOPLE , person.as_bytes() , &made )?;
			let mut own = Account {
				made: Some( now ) ,
				invited_by: invite.by ,
				..Account::new( person , invite.instance , name.clone() , invite.role.clone() )
			};
			self.make_like( tx , &invite , ( account , &mut own ) )?;
			tx.put( ACCOUNTS , account.as_bytes() , &own )?;
			if let Ok( old ) = call.signed_in() {
				end_session( tx , old.session , Way::Leaves )?;
			}
			let entry = Entry { device: Some( device.clone() ) , ..Entry::new( person , call ) };
			let ( _ , cookie ) = self.new_session_as( tx , session , entry )?;
			save_list( tx , person , Some( session ) , change , None )?;
			owner::save_wrap( tx , person , Some( &wrap ) )?;
			if let Some( text ) = &public_text {
				owner::save_text( tx , person , text )?;
			}
			let proof = proof.filter( |_| invite.key.is_some() );
			tx.put(
				VOUCHERS ,
				person.as_bytes() ,
				&Voucher { at: now , invite: Some( id ) , proof , signed: None } ,
			)?;
			invite.take_place( account );
			tx.put( INVITES , id.as_bytes() , &invite )?;
			if let Some( pin ) = &pin {
				self.save_pin( tx , person , pin.clone() )?;
			}
			Ok( cookie )
		})?;
		call.set_cookie = Some( cookie );
		Ok( Json::Null )
	}

	/// Gives a browser its session once more, if it has joined with the same invite, IDs and keys and
	/// did not get the answer. Without the private keys nobody can use the session.
	fn join_again(
		&self ,
		tx: &WriteTx ,
		input: &Input ,
		( person , account , session ): ( Uuid , Uuid , Uuid ) ,
		device: &Device ,
	) -> Result<Option<Cookie>> {
		let Some( credential ) = Credential::parse_host( input.text( "invite" )? ) else {
			return Ok( None );
		};
		let invite: Option<Invite> = tx.get( INVITES , credential.id.as_bytes() )?;
		let has_joined = invite.is_some_and( |invite| {
			credential.matches( &invite.hash ) && invite.joined.contains( &account )
		});
		let found: Option<Session> = tx.get( SESSIONS , session.as_bytes() )?;
		let is_same = |found: &Session| {
			found.person == person
				&& found.device.as_ref().is_some_and( |own| own.is( device ) )
				&& ( self.now )().duration_since( found.made ) < AGAIN
		};
		let Some( mut found ) = found.filter( |found| has_joined && is_same( found ) ) else {
			return Ok( None );
		};
		let credential = Credential::with_id( HOST_SCOPE , session );
		found.hash = credential.hash();
		tx.put( SESSIONS , session.as_bytes() , &found )?;
		Ok( Some( Cookie { value: credential.reveal() , stays: !found.is_shared() } ) )
	}

	/// Gives whoever is signed in an account in the instance of an invite. Their keys and their
	/// name stay as they are.
	pub( super ) fn accept( &self , call: &Call , input: &Input ) -> Result<Json> {
		let ( from , account ) = ( call.signed_in()? , read_id( input )? );
		self.database.update( |tx| {
			still_signed_in( tx , from.session )?;
			let ( id , mut invite ) = self.find_invite( tx , input.text( "invite" )? )?;
			let person = read_person( tx , from.person )?;
			let all = tx.all::<Account>( ACCOUNTS )?;
			let is_there = person.owner
				|| all.iter().any( |( _ , one )| {
					one.person == from.person
						&& one.instance == invite.instance
						&& !one.is_guest()
				});
			if is_there {
				let problem = "You already have an account there.";
				return Err( Failure::not_possible( problem ).into() );
			}
			if any_account( tx , account )?.is_some() {
				let problem = "There is an account with this ID.";
				return Err( Failure::bad_input( "id" , problem ).into() );
			}
			let public = owner::add_account( tx , person.whose( from.person ) , input )?;
			let mut own = Account {
				made: Some( ( self.now )() ) ,
				invited_by: invite.by ,
				..Account::new( from.person , invite.instance , person.name , invite.role.clone() )
			};
			if let Some( ( number , text , signature ) ) = public {
				let public = SignedText { text , signature };
				tx.put( ACCOUNT_PUBLIC , &owner::place_of( account , number ) , &public )?;
				own.public = Some( public );
			}
			self.make_like( tx , &invite , ( account , &mut own ) )?;
			tx.put( ACCOUNTS , account.as_bytes() , &own )?;
			invite.take_place( account );
			tx.put( INVITES , id.as_bytes() , &invite )?;
			Ok( Json::object( [ ( "id" , account.into() ) ] ) )
		})
	}

	/// Lists who came with an invite of the caller, and is not vouched for yet, or not by what
	/// they say about their key.
	pub( super ) fn waiting( &self , signed_in: SignedIn ) -> Result<Json> {
		self.database.view( |tx| {
			let mut found = Vec::new();
			for ( place , voucher ) in tx.all::<Voucher>( VOUCHERS )? {
				let ( Some( id ) , Some( proof ) ) = ( voucher.invite , voucher.proof ) else {
					continue;
				};
				let invite: Option<Invite> = tx.get( INVITES , id.as_bytes() )?;
				let Some( Invite { by: Some( by ) , key: Some( key ) , .. } ) = invite else {
					continue;
				};
				if !is_of( tx , by , signed_in.person )? {
					continue;
				}
				let person = Uuid::from_slice( &place )?;
				if voucher.signed.is_some() && !is_missing( tx , person , by )? {
					continue;
				}
				let whose = Whose::Person( person );
				let first_text = owner::first_text( tx , whose )?;
				let first = owner::first_hash( tx , Whose::Person( person ) )?;
				found.push( Json::object( [
					( "person" , person.into() ) ,
					( "name" , read_person( tx , person )?.name.into() ) ,
					( "first" , first.into() ) ,
					( "first_list" , first_text.into() ) ,
					( "public_texts" , owner::texts_of( tx , whose )? ) ,
					( "proof" , proof.into() ) ,
					( "invite" , id.into() ) ,
					( "account" , by.into() ) ,
					( "number" , key.number.into() ) ,
					( "key" , key.key.into() ) ,
				]));
			}
			Ok( Json::object( [ ( "items" , Json::List( found ) ) ] ) )
		})
	}

	/// Saves that whoever made the invite vouches for the person who came with it.
	pub( super ) fn vouch( &self , signed_in: SignedIn , input: &Input ) -> Result<()> {
		let ( person , account ) = ( read_uuid( input , "person" )? , read_uuid( input , "account" )? );
		let number = input.optional_number( "number" )?;
		let number = number.ok_or_else( || Failure::bad_input( "number" , "number is missing." ) )?;
		let signature = input.text( "signature" )?.to_owned();
		let unknown = || Failure::not_found( "Nobody waits for that." );
		self.database.update( |tx| {
			still_signed_in( tx , signed_in.session )?;
			let voucher: Option<Voucher> = tx.get( VOUCHERS , person.as_bytes() )?;
			let mut voucher = voucher.ok_or_else( unknown )?;
			let invite = match voucher.invite {
				Some( id ) => tx.get::<Invite>( INVITES , id.as_bytes() )? ,
				None => None ,
			};
			let is_maker = invite.is_some_and( |invite| invite.by == Some( account ) );
			if !is_maker || !is_of( tx , account , signed_in.person )? {
				return Err( unknown().into() );
			}
			let public: Option<SignedText> =
				tx.get( ACCOUNT_PUBLIC , &owner::place_of( account , number ) )?;
			let first = owner::first_hash( tx , Whose::Person( person ) )?.ok_or_else( unknown )?;
			let key = AccountKeys::read( &public.ok_or_else( unknown )?.text )?.sign;
			let statement = statement( person , &first )?;
			let raw =
				URL_SAFE_NO_PAD.decode( &signature ).map_err( |_| Failure::bad_signature() )?;
			key.check( &statement , &raw ).map_err( |_| Failure::bad_signature() )?;
			voucher.signed = Some( Signed { account , number , signature: signature.clone() } );
			tx.put( VOUCHERS , person.as_bytes() , &voucher )
		})
	}
}

/// The invite that somebody came with.
pub( super ) fn invite_of( tx: &Tx , person: Uuid ) -> Result<Option<Uuid>> {
	let voucher: Option<Voucher> = tx.get( VOUCHERS , person.as_bytes() )?;
	Ok( voucher.and_then( |voucher| voucher.invite ) )
}

/// What is signed about a person with this first list.
fn statement( person: Uuid , first: &str ) -> Result<Statement> {
	let hash: [ u8; 32 ] = URL_SAFE_NO_PAD
		.decode( first )?
		.try_into()
		.map_err( |_| anyhow::anyhow!( "a hash has another size" ) )?;
	Ok( Statement::person_voucher( person , &hash ) )
}

/// Whether an account belongs to a person.
fn is_of( tx: &Tx , account: Uuid , person: Uuid ) -> Result<bool> {
	let found: Option<Account> = tx.get( ACCOUNTS , account.as_bytes() )?;
	Ok( found.is_some_and( |account| account.person == person ) )
}

pub( super ) fn read_uuid( input: &Input , name: &str ) -> Result<Uuid , Failure> {
	input.text( name )?
		.parse()
		.map_err( |_| Failure::bad_input( name , "An ID must be a UUID in lowercase." ) )
}
