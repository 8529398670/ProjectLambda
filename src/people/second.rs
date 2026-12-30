//! The second thing that somebody shows to sign in: a code of an app, or an emergency code. A
//! passkey counts as one too, because the device asks for a face, a finger or a PIN by itself.

use std::time::Duration;

use anyhow::Result;
use jiff::Timestamp;
use serde::{ Deserialize , Serialize };

use super::passkeys::{ passkeys_of , simple_of };
use super::roles::Role;
use super::sessions::still_signed_in;
use super::{ Account , People , passwords , read_person };
use crate::config::NeedsSecond;
use crate::encryption::{ CodeSecret , Uuid , hash_text , is_equal , new_emergency_code };
use crate::json::Json;
use crate::store::{ ACCOUNTS , SECONDS , Tx , WriteTx };
use crate::wire::{ Call , Failure , Input , SignedIn };

/// How many emergency codes there are. Each works once.
const EMERGENCY: usize = 10;

/// What someone can still do who has to have a second way and has none: see that, get one, open
/// their docs, which a passkey needs, and leave.
const WITHOUT: [ &str; 12 ] = [
	"owner.read" ,
	"owner.save" ,
	"passkeys.add" ,
	"passkeys.remove" ,
	"second.begin" ,
	"second.end" ,
	"second.finish" ,
	"second.look" ,
	"second.new_codes" ,
	"session.me" ,
	"session.sign_out" ,
	"setup.finish" ,
];

/// The codes of one person.
#[ derive( Clone , Debug , Default , Serialize , Deserialize ) ]
#[ serde( default ) ]
pub( super ) struct Second {
	/// What the app makes codes from, once it has shown that it can.
	secret: Option<CodeSecret> ,
	/// The same before that.
	pending: Option<CodeSecret> ,
	/// The step of the last code that was used.
	last: Option<u64> ,
	/// The hashes of the emergency codes that are left.
	emergency: Vec<String> ,
	since: Option<Timestamp> ,
	/// How many wrong codes came since the last right one.
	wrong: u64 ,
	locked_until: Option<Timestamp> ,
	/// The passkeys that were there when an admin reset this. The person can have lost them, so
	/// each counts again only once it has signed in.
	not_counted: Vec<Uuid> ,
}

impl Second {
	pub fn read( tx: &Tx , person: Uuid ) -> Result<Self> {
		Ok( tx.get( SECONDS , person.as_bytes() )?.unwrap_or_default() )
	}

	fn write( &self , tx: &WriteTx , person: Uuid ) -> Result<()> {
		tx.put( SECONDS , person.as_bytes() , self )
	}

	pub fn has_codes( &self ) -> bool {
		self.secret.is_some()
	}

	/// How long no code counts, if there were too many wrong ones.
	pub fn waits( &self , now: Timestamp ) -> Option<Duration> {
		let left = self.locked_until?.duration_since( now );
		Duration::try_from( left ).ok().filter( |left| !left.is_zero() )
	}

	/// Ends that.
	fn unlock( &mut self ) {
		( self.wrong , self.locked_until ) = ( 0 , None );
	}

	/// Uses up a code, and counts one that is wrong.
	fn take(
		&mut self ,
		code: &str ,
		now: Timestamp ,
		( most , wait ): ( u64 , Duration ) ,
	) -> Result<() , Failure> {
		if let Some( wait ) = self.waits( now ) {
			return Err( Failure::codes_locked( wait ) );
		}
		if self.locked_until.is_some() {
			self.unlock();
		}
		let seconds = u64::try_from( now.as_second() ).unwrap_or_default();
		let step = self
			.secret
			.as_ref()
			.and_then( |secret| secret.find( &without_spaces( code ) , seconds , self.last ) );
		if step.is_some() {
			self.last = step;
			self.unlock();
			return Ok( () );
		}
		let given = hash_code( code );
		let at =
			self.emergency.iter().position( |kept| is_equal( kept.as_bytes() , given.as_bytes() ) );
		if let Some( at ) = at.filter( |_| self.secret.is_some() ) {
			self.emergency.remove( at );
			self.unlock();
			return Ok( () );
		}
		self.wrong += 1;
		if self.wrong >= most {
			self.locked_until = Some( now + wait );
		}
		Err( Failure::bad_code() )
	}

	/// Makes new emergency codes and gives them, to be shown once.
	fn renew( &mut self ) -> Json {
		let codes: Vec<_> = ( 0..EMERGENCY ).map( |_| new_emergency_code() ).collect();
		self.emergency = codes.iter().map( |code| hash_code( code ) ).collect();
		Json::List( codes.into_iter().map( Json::from ).collect() )
	}
}

/// People copy codes with spaces in them.
fn without_spaces( code: &str ) -> String {
	code.chars().filter( |letter| !letter.is_whitespace() ).collect()
}

/// What is kept of an emergency code, however it is typed.
fn hash_code( code: &str ) -> String {
	hash_text( &without_spaces( code ).replace( '-' , "" ).to_lowercase() )
}

/// What somebody has besides a link: whether they have codes, and whether a passkey that counts.
fn shows( tx: &Tx , person: Uuid ) -> Result<( bool , bool )> {
	let second = Second::read( tx , person )?;
	let passkeys = passkeys_of( tx , person )?;
	Ok( ( second.has_codes() , passkeys.iter().any( |id| !second.not_counted.contains( id ) ) ) )
}

/// A passkey counts again as soon as it has signed in.
pub( super ) fn count_passkey( tx: &WriteTx , person: Uuid , passkey: Uuid ) -> Result<()> {
	let mut second = Second::read( tx , person )?;
	let before = second.not_counted.len();
	second.not_counted.retain( |id| *id != passkey );
	if second.not_counted.len() == before { Ok( () ) } else { second.write( tx , person ) }
}

/// Takes the codes of a person away, and has the passkeys that they have not count until used.
fn reset( tx: &WriteTx , person: Uuid ) -> Result<()> {
	let not_counted = passkeys_of( tx , person )?;
	let second = Second { not_counted , ..Second::default() };
	tx.replace( SECONDS , person.as_bytes() , &second )
}

impl People {
	/// Whether the settings say that somebody has to have a second way.
	fn must_have_second( &self , tx: &Tx , person: Uuid ) -> Result<bool> {
		if self.settings.signing_in.second == NeedsSecond::Nobody {
			return Ok( false );
		}
		let found = read_person( tx , person )?;
		// Whoever sets the host up does that first.
		if !found.setup_done
			|| found.owner
			|| self.settings.signing_in.second == NeedsSecond::Everyone
		{
			return Ok( found.setup_done );
		}
		let now = ( self.now )();
		Ok( tx.all::<Account>( ACCOUNTS )?.iter().any( |( _ , account )| {
			account.person == person
				&& Role::read( &account.role ) >= Role::Admin
				&& !account.is_over( &found.time_zone , now )
		}))
	}

	/// Whether they have to and have none.
	pub( super ) fn lacks_second( &self , tx: &Tx , person: Uuid ) -> Result<bool> {
		Ok( self.must_have_second( tx , person )? && shows( tx , person )? == ( false , false ) )
	}

	/// Refuses what someone cannot do before they have a second way.
	pub( super ) fn check_second( &self , signed_in: &SignedIn , verb: &str ) -> Result<()> {
		if self.settings.signing_in.second == NeedsSecond::Nobody || WITHOUT.contains( &verb ) {
			return Ok( () );
		}
		if self.database.view( |tx| self.lacks_second( tx , signed_in.person ) )? {
			return Err( Failure::no_second().into() );
		}
		Ok( () )
	}

	/// Asks for the second thing once the first one is right. A wrong code is counted at once,
	/// although the sign-in it belongs to leaves nothing behind.
	pub( super ) fn ask_second( &self , person: Uuid , input: &Input ) -> Result<()> {
		self.ask_second_of( person , input , true )
	}

	/// The same for a link that brings somebody back. It ends their passkeys, which can be what they
	/// lost, so it does not wait for one.
	pub( super ) fn ask_codes( &self , person: Uuid , input: &Input ) -> Result<()> {
		self.ask_second_of( person , input , false )
	}

	fn ask_second_of( &self , person: Uuid , input: &Input , takes_passkeys: bool ) -> Result<()> {
		let ( ( has_codes , has_passkey ) , must ) = self
			.database
			.view( |tx| Ok( ( shows( tx , person )? , self.must_have_second( tx , person )? ) ) )?;
		let has_passkey = has_passkey && takes_passkeys;
		if !has_codes {
			// Whoever has a passkey does not need codes, and then the passkey is what signs in.
			let is_missing = must && has_passkey;
			return if is_missing {
				Err( Failure::second_needed( false , true ).into() )
			} else {
				Ok( () )
			};
		}
		match input.optional_text( "code" )? {
			None => Err( Failure::second_needed( true , has_passkey ).into() ) ,
			Some( code ) => self.take_code( person , code ) ,
		}
	}

	fn take_code( &self , person: Uuid , code: &str ) -> Result<()> {
		let limits = ( self.settings.signing_in.wrong_codes , self.settings.signing_in.codes_wait );
		let taken = self.database.update( |tx| {
			let mut second = Second::read( tx , person )?;
			let taken = second.take( code , ( self.now )() , limits );
			second.write( tx , person )?;
			Ok( taken )
		})?;
		Ok( taken? )
	}

	/// Everything besides links that signs the caller in, and what of it they have.
	pub( super ) fn look_at_second( &self , call: &Call ) -> Result<Json> {
		let from = call.signed_in()?.person;
		let locked = self.tries_wait( from )?;
		self.database.view( |tx| {
			let second = Second::read( tx , from )?;
			let codes = second.has_codes().then( || {
				Json::object( [
					( "since" , second.since.into() ) ,
					( "left" , ( second.emergency.len() as u64 ).into() ) ,
				])
			});
			let wait = second.waits( ( self.now )() ).or( locked );
			let mut shown = vec![
				( "codes" , codes.into() ) ,
				(
					"passkeys" ,
					Json::List( simple_of( tx , from )?.iter().map( |one| one.to_json() ).collect() ) ,
				) ,
				( "is_required" , self.must_have_second( tx , from )?.into() ) ,
				( "is_missing" , self.lacks_second( tx , from )?.into() ) ,
				( "waits" , wait.map( |wait| wait.as_secs().max( 1 ) ).into() ) ,
			];
			shown.extend( self.show_passwords( tx , from )? );
			Ok( Json::object( shown ) )
		})
	}

	/// Whoever has codes needs one to change that. A browser that somebody left open is not enough.
	fn check_code( &self , person: Uuid , input: &Input ) -> Result<()> {
		if self.database.view( |tx| Ok( Second::read( tx , person )?.has_codes() ) )? {
			let missing = || Failure::second_needed( true , false );
			return self.take_code( person , input.optional_text( "code" )?.ok_or_else( missing )? );
		}
		Ok( () )
	}

	fn change_second(
		&self ,
		from: SignedIn ,
		change: impl FnOnce( &mut Second ) -> Result<Json , Failure> ,
	) -> Result<Json> {
		self.database.update( |tx| {
			still_signed_in( tx , from.session )?;
			let mut second = Second::read( tx , from.person )?;
			let had_codes = second.has_codes();
			let answer = change( &mut second )?;
			if second.has_codes() && !had_codes {
				self.tell_of_new_way( tx , from )?;
			}
			second.write( tx , from.person )?;
			Ok( answer )
		})
	}

	/// Makes a secret for an app. It counts once a code of the app has shown that it arrived.
	pub( super ) fn begin_codes( &self , call: &Call , input: &Input ) -> Result<Json> {
		let from = call.signed_in()?;
		self.check_code( from.person , input )?;
		self.change_second( from , |second| {
			let secret = CodeSecret::random();
			let shown = secret.to_base32();
			second.pending = Some( secret );
			Ok( Json::object( [ ( "secret" , shown.into() ) ] ) )
		})
	}

	/// Switches codes on, with the first code of the app. It gives the emergency codes.
	pub( super ) fn finish_codes( &self , call: &Call , input: &Input ) -> Result<Json> {
		let ( from , now ) = ( call.signed_in()? , ( self.now )() );
		let code = without_spaces( input.text( "code" )? );
		self.change_second( from , |second| {
			let seconds = u64::try_from( now.as_second() ).unwrap_or_default();
			let secret = second.pending.take().ok_or_else( Failure::bad_code )?;
			let step = secret.find( &code , seconds , None ).ok_or_else( Failure::bad_code )?;
			( second.secret , second.last , second.since ) = ( Some( secret ) , Some( step ) , Some( now ) );
			second.unlock();
			Ok( Json::object( [ ( "codes" , second.renew() ) ] ) )
		})
	}

	/// Makes new emergency codes. The ones from before end.
	pub( super ) fn new_codes( &self , call: &Call , input: &Input ) -> Result<Json> {
		let from = call.signed_in()?;
		self.check_code( from.person , input )?;
		self.change_second( from , |second| {
			if !second.has_codes() {
				return Err( Failure::not_possible( "Your codes are not on." ) );
			}
			Ok( Json::object( [ ( "codes" , second.renew() ) ] ) )
		})
	}

	/// Switches codes off.
	pub( super ) fn end_codes( &self , call: &Call , input: &Input ) -> Result<Json> {
		let from = call.signed_in()?;
		self.check_code( from.person , input )?;
		self.change_second( from , |second| {
			*second = Second {
				not_counted: std::mem::take( &mut second.not_counted ) ,
				..Second::default()
			};
			Ok( Json::Null )
		})
	}

	/// What an admin sees of it, who can also help with it.
	pub( super ) fn show_second_of( &self , tx: &Tx , person: Uuid ) -> Result<Json> {
		let second = Second::read( tx , person )?;
		let is_locked =
			second.waits( ( self.now )() ).is_some() || passwords::is_locked( self , tx , person )?;
		Ok( Json::object( [
			( "codes" , second.has_codes().into() ) ,
			( "passkeys" , ( passkeys_of( tx , person )?.len() as u64 ).into() ) ,
			( "is_locked" , is_locked.into() ) ,
		]))
	}

	/// Takes somebody's codes away, so that they can set them up again. They are told who did it.
	pub( super ) fn reset_second( &self , call: &Call , input: &Input ) -> Result<()> {
		let from = call.signed_in()?;
		self.database.update( |tx| {
			still_signed_in( tx , from.session )?;
			let person = self.member_to_help( tx , from.person , input )?;
			reset( tx , person )?;
			self.tell_help( tx , person , from.person , "reset" )
		})
	}

	/// Ends the wait after too many wrong codes, passwords or PINs of somebody.
	pub( super ) fn unlock( &self , call: &Call , input: &Input ) -> Result<()> {
		let from = call.signed_in()?;
		let person = self.database.update( |tx| {
			still_signed_in( tx , from.session )?;
			let person = self.member_to_help( tx , from.person , input )?;
			let mut second = Second::read( tx , person )?;
			second.unlock();
			second.write( tx , person )?;
			self.tell_help( tx , person , from.person , "unlock" )?;
			Ok( person )
		})?;
		self.end_tries( person )
	}

	/// The same as a reset for the owner, from the machine of the host.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn reset_owner_second( &self ) -> Result<()> {
		let owner = self.database.update( |tx| {
			let Some( ( owner , _ ) ) = super::find_owner( tx )? else { return Ok( None ) };
			reset( tx , owner )?;
			Ok( Some( owner ) )
		})?;
		owner.map_or( Ok( () ) , |owner| self.end_tries( owner ) )
	}
}
