//! How somebody new gets an account: with an invite. It is a link like a sign-in link, and
//! whoever opens it makes their own keys. If the invite was made on a screen, the link also has a
//! key that the host never sees, and with that the one who made it finds out later whether the
//! host passed on the right keys. What they sign then is the voucher.

use std::time::Duration;

use anyhow::Result;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use jiff::{ SignedDuration , Timestamp };
use serde::{ Deserialize , Serialize };

use super::device::Device;
use super::holders::save_list;
use super::links::{ Link , bad_link };
use super::roles::Role;
use super::sessions::{ Entry , Session , Way , end_session , still_signed_in };
use super::verbs::read_name;
use super::{ Account , People , Person , SignedText , read_person };
use crate::encryption::{ SecretHash , Statement , Uuid };
use crate::json::Json;
use crate::keys::{ Credential , HOST_SCOPE };
use crate::owner::{ self , AccountKeys , Change , LONGEST_KEY , Whose , read_id , read_sealed };
use crate::store::{ ACCOUNT_PUBLIC , ACCOUNTS , INVITES , PEOPLE , SESSIONS , Tx , VOUCHERS , WriteTx };
use crate::wire::{ Call , Failure , Input , SignedIn };

/// How long an invite works.
const LASTS: Duration = Duration::from_secs( 7 * 24 * 60 * 60 );

/// How long it is there after that, for the one who made it to vouch for whoever came with it.
const KEPT_FOR: SignedDuration = SignedDuration::from_hours( 365 * 24 );

#[ derive( Clone , Debug , Serialize , Deserialize ) ]
struct Invite {
	hash: SecretHash ,
	instance: Uuid ,
	role: String ,
	/// The account that made it. One from `host invite` has none.
	#[ serde( default ) ]
	by: Option<Uuid> ,
	made: Timestamp ,
	ends: Timestamp ,
	#[ serde( default ) ]
	used: bool ,
	/// The key in the link, sealed for the account that made it.
	#[ serde( default ) ]
	key: Option<SealedKey> ,
}

/// Something that only an account opens, with the number of its key.
#[ derive( Clone , Debug , Serialize , Deserialize ) ]
struct SealedKey {
	number: u64 ,
	key: String ,
}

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

/// What a new invite is about.
struct For {
	id: Uuid ,
	instance: Uuid ,
	role: Role ,
	by: Option<( SignedIn , Uuid )> ,
	key: Option<SealedKey> ,
}

/// Reads the word for a role that somebody can be given.
fn read_role( word: Option<&str> ) -> Result<Role , Failure> {
	let word = word.unwrap_or( Role::User.as_str() );
	let role = Role::read( word );
	if role.as_str() != word || !Role::Owner.may_give( role ) {
		return Err( Failure::bad_input( "role" , "There is no such role." ) );
	}
	Ok( role )
}

impl People {
	/// Makes an invite on the machine of the host. Nobody can vouch for whoever comes with it.
	///
	/// # Errors
	///
	/// `bad_input` or `not_found` if there is no such instance or role, `not_allowed` as long as the
	/// owner has no key, and those of the disk.
	pub fn invite( &self , instance: &str , role: Option<&str> ) -> Result<Link> {
		let found = self.find_instance( instance ).filter( |one| !one.is_test );
		let instance = found.ok_or_else( || Failure::not_found( "There is no such instance." ) )?.id;
		let role = read_role( role )?;
		self.write_invite( &For { id: Uuid::random() , instance , role , by: None , key: None } )
	}

	/// Makes one in a browser, for the instance of one of the caller's accounts.
	pub( super ) fn make_invite( &self , call: &Call , input: &Input ) -> Result<Json> {
		let from = call.signed_in()?;
		let by: Uuid = read_uuid( input , "account" )?;
		let own = self.accounts_of( from.person )?.into_iter().find( |one| one.id == by );
		let own = own.ok_or_else( || Failure::not_found( "You have no such account." ) )?;
		let role = read_role( input.optional_text( "role" )? )?;
		if !Role::read( &own.role ).may_give( role ) {
			return Err( Failure::not_allowed( "You cannot invite people with this role." ).into() );
		}
		let number = input.optional_number( "number" )?;
		let number = number.ok_or_else( || Failure::bad_input( "number" , "number is missing." ) )?;
		let key = Some( SealedKey { number , key: read_sealed( input , "key" , LONGEST_KEY )? } );
		let ( id , instance ) = ( read_id( input )? , own.instance );
		Ok( self.write_invite( &For { id , instance , role , by: Some( ( from , by ) ) , key } )?.into() )
	}

	fn write_invite( &self , what: &For ) -> Result<Link> {
		let credential = Credential::with_id( HOST_SCOPE , what.id );
		let now = ( self.now )();
		let ends = Timestamp::from_second( ( now + LASTS ).as_second() )?;
		let invite = Invite {
			hash: credential.hash() ,
			instance: what.instance ,
			role: what.role.as_str().to_owned() ,
			by: what.by.map( |( _ , account )| account ) ,
			made: now ,
			ends ,
			used: false ,
			key: what.key.clone() ,
		};
		self.database.update( |tx| {
			if let Some( ( from , _ ) ) = what.by {
				still_signed_in( tx , from.session )?;
			}
			let Some( owner ) = owner::owner_hash( tx )? else {
				let problem =
					"First open the host in a browser of the owner that can open docs. It makes a key \
					 that new people need.";
				return Err( Failure::not_allowed( problem ).into() );
			};
			for ( place , found ) in tx.all::<Invite>( INVITES )? {
				if found.ends + KEPT_FOR <= now {
					tx.delete( INVITES , &place )?;
				}
			}
			if tx.get::<Invite>( INVITES , what.id.as_bytes() )?.is_some() {
				let problem = "There is already an invite with this ID.";
				return Err( Failure::bad_input( "id" , problem ).into() );
			}
			tx.put( INVITES , what.id.as_bytes() , &invite )?;
			let address = format!(
				"{}/_host/join#invite={}&host={}&owner={owner}" ,
				self.settings.address ,
				credential.reveal() ,
				self.keys.connections.public().fingerprint()
			);
			Ok( Link { address , ends } )
		} )
	}

	/// Gives an invite that works now. Whatever is not right about it, the answer is that of a bad
	/// link.
	fn find_invite( &self , tx: &Tx , text: &str ) -> Result<( Uuid , Invite )> {
		let credential = Credential::parse_host( text ).ok_or_else( bad_link )?;
		let found: Option<Invite> = tx.get( INVITES , credential.id.as_bytes() )?;
		let works = |found: &Invite| {
			credential.matches( &found.hash )
				&& !found.used && ( self.now )() < found.ends
				&& self.instance( found.instance ).is_some()
		};
		Ok( ( credential.id , found.filter( works ).ok_or_else( bad_link )? ) )
	}

	/// Says where an invite leads, and uses nothing up.
	pub( super ) fn look_at_invite( &self , call: &Call , input: &Input ) -> Result<Json> {
		self.database.view( |tx| {
			let ( _ , found ) = self.find_invite( tx , input.text( "invite" )? )?;
			let maker = match found.by {
				Some( account ) => tx.get::<Account>( ACCOUNTS , account.as_bytes() )? ,
				None => None ,
			};
			let current = match call.signed_in() {
				Ok( current ) => Some( read_person( tx , current.person )?.name ) ,
				Err( _ ) => None ,
			};
			Ok( Json::object( [
				( "instance" , self.instance( found.instance ).map( |one| one.name() ).into() ) ,
				( "by" , maker.map( |account| account.name ).into() ) ,
				( "signed_in_as" , current.into() ) ,
				( "owner_texts" , owner::owner_texts( tx )? ) ,
			] ) )
		} )
	}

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
		let proof = match input.value( "proof" ) {
			None => None ,
			Some( _ ) => Some( read_sealed( input , "proof" , LONGEST_KEY )? ) ,
		};
		let cookie = self.database.update( |tx| {
			let ( id , mut invite ) = self.find_invite( tx , input.text( "invite" )? )?;
			let is_taken = tx.get::<Person>( PEOPLE , person.as_bytes() )?.is_some()
				|| tx.get::<Account>( ACCOUNTS , account.as_bytes() )?.is_some()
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
			let own = Account {
				person ,
				instance: invite.instance ,
				name: name.clone() ,
				role: invite.role.clone() ,
				public: None ,
				made: Some( now ) ,
			};
			tx.put( ACCOUNTS , account.as_bytes() , &own )?;
			if let Ok( old ) = call.signed_in() {
				end_session( tx , old.session , Way::Leaves )?;
			}
			let entry = Entry { device: Some( device.clone() ) , ..Entry::new( person , call ) };
			let ( _ , cookie ) = self.new_session_as( tx , session , entry )?;
			save_list( tx , person , Some( session ) , change , None )?;
			owner::save_wrap( tx , person , Some( &wrap ) )?;
			let proof = proof.filter( |_| invite.key.is_some() );
			tx.put(
				VOUCHERS ,
				person.as_bytes() ,
				&Voucher { at: now , invite: Some( id ) , proof , signed: None } ,
			)?;
			invite.used = true;
			tx.put( INVITES , id.as_bytes() , &invite )?;
			Ok( cookie )
		} )?;
		call.set_cookie = Some( cookie );
		Ok( Json::Null )
	}

	/// Lists who came with an invite of the caller, and is not vouched for yet.
	pub( super ) fn waiting( &self , signed_in: SignedIn ) -> Result<Json> {
		self.database.view( |tx| {
			let mut found = Vec::new();
			for ( place , voucher ) in tx.all::<Voucher>( VOUCHERS )? {
				let ( Some( id ) , Some( proof ) , None ) =
					( voucher.invite , voucher.proof , voucher.signed )
				else {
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
				let first = owner::first_hash( tx , Whose::Person( person ) )?;
				found.push( Json::object( [
					( "person" , person.into() ) ,
					( "name" , read_person( tx , person )?.name.into() ) ,
					( "first" , first.into() ) ,
					( "proof" , proof.into() ) ,
					( "invite" , id.into() ) ,
					( "account" , by.into() ) ,
					( "number" , key.number.into() ) ,
					( "key" , key.key.into() ) ,
				] ) );
			}
			Ok( Json::object( [ ( "items" , Json::List( found ) ) ] ) )
		} )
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
		} )
	}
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

/// After a restore nobody knows which invites were used since. Who came with one stays.
pub( crate ) fn end_invites( tx: &WriteTx ) -> Result<()> {
	for ( place , mut invite ) in tx.all::<Invite>( INVITES )? {
		if !invite.used {
			invite.used = true;
			tx.put( INVITES , &place , &invite )?;
		}
	}
	Ok( () )
}

pub( super ) fn read_uuid( input: &Input , name: &str ) -> Result<Uuid , Failure> {
	input.text( name )?
		.parse()
		.map_err( |_| Failure::bad_input( name , "An ID must be a UUID in lowercase." ) )
}
