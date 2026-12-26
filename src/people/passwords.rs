//! Passwords, which only the owner can switch on, and PINs. Someone who joined with a group link
//! can have a PIN, with which the same link signs them in again. Neither opens docs.

use std::collections::HashMap;
use std::sync::atomic::{ AtomicUsize , Ordering };
use std::sync::{ Mutex , PoisonError };
use std::time::Duration;

use anyhow::Result;
use jiff::Timestamp;
use serde::{ Deserialize , Serialize };
use unicode_normalization::UnicodeNormalization as _;

use super::device::Device;
use super::invites::Invite;
use super::joining::invite_of;
use super::leaving::{ has_place , rank_of };
use super::roles::Role;
use super::sessions::still_signed_in;
use super::verbs::read_name;
use super::{ Account , People , Person , read_person };
use crate::encryption::{ PasswordHash , Uuid , short_hash };
use crate::json::Json;
use crate::store::{ ACCOUNTS , INVITES , PASSKEYS , PASSWORDS , SECONDS , Tx , WriteTx };
use crate::wire::{ Call , Failure , Input };

const SHORTEST: usize = 12;
const LONGEST: usize = 200;
const PIN_SIZE: usize = 6;

/// How many can wait for their password to be looked at. Each look takes 256 MB and a good part of
/// a second, so there is only one at a time.
const MOST_WAITING: usize = 8;

/// How many names are remembered that somebody tried.
const MOST_NAMES: usize = 100_000;

/// What a person has of both.
#[ derive( Clone , Debug , Default , Serialize , Deserialize ) ]
#[ serde( default ) ]
pub( super ) struct Known {
	password: Option<Password> ,
	pin: Option<Pin> ,
}

#[ derive( Clone , Debug , Serialize , Deserialize ) ]
struct Password {
	/// The name to sign in with. Nobody else has it.
	name: String ,
	hash: PasswordHash ,
	at: Timestamp ,
	/// Whether it was made in a browser that came with the link of somebody else. Whoever signs in
	/// with it then counts as that one too.
	#[ serde( default ) ]
	by_help: bool ,
}

#[ derive( Clone , Debug , Serialize , Deserialize ) ]
pub( super ) struct Pin {
	/// The group link that it goes with.
	invite: Uuid ,
	hash: PasswordHash ,
	at: Timestamp ,
	/// Whether it was made in a browser that came with the link of somebody else. Whoever signs in
	/// with it then counts as that one too.
	#[ serde( default ) ]
	by_help: bool ,
}

/// Counts the wrong tries of each name, whether somebody has it or not, so that the answers say
/// nothing about that. A restart forgets them.
#[ derive( Default ) ]
pub( super ) struct Tries {
	names: Mutex<HashMap<Uuid , Wrong>> ,
	turn: Mutex<()> ,
	pub( super ) waiting: AtomicUsize ,
}

struct Wrong {
	count: u64 ,
	/// When it is forgotten. Until then nothing counts if there were too many.
	ends: Timestamp ,
}

impl Tries {
	fn all<T>( &self , work: impl FnOnce( &mut HashMap<Uuid , Wrong> ) -> T ) -> T {
		work( &mut self.names.lock().unwrap_or_else( PoisonError::into_inner ) )
	}

	fn waits( &self , name: Uuid , now: Timestamp , most: u64 ) -> Option<Duration> {
		self.all( |names| {
			let found = names.get( &name ).filter( |found| found.count >= most )?;
			Duration::try_from( found.ends.duration_since( now ) )
				.ok()
				.filter( |left| !left.is_zero() )
		} )
	}

	/// Counts a try before it is looked at, so that many at once are no way around it.
	fn count( &self , name: Uuid , now: Timestamp , lasts: Duration ) {
		self.all( |names| {
			if names.len() >= MOST_NAMES {
				names.retain( |_ , found| found.ends > now );
			}
			let found = names.entry( name ).or_insert( Wrong { count: 0 , ends: now } );
			if found.ends <= now {
				found.count = 0;
			}
			found.count += 1;
			found.ends = now + lasts;
		} );
	}

	fn end( &self , name: Uuid ) {
		self.all( |names| names.remove( &name ) );
	}

	/// Runs what takes much memory, one after the other.
	pub( super ) fn in_turn<T>( &self , work: impl FnOnce() -> T ) -> Result<T , Failure> {
		struct Leaves<'a>( &'a AtomicUsize );
		impl Drop for Leaves<'_> {
			fn drop( &mut self ) {
				self.0.fetch_sub( 1 , Ordering::AcqRel );
			}
		}
		let before = self.waiting.fetch_add( 1 , Ordering::AcqRel );
		let _leaves = Leaves( &self.waiting );
		if before >= MOST_WAITING {
			return Err( Failure::no_room() );
		}
		let _turn = self.turn.lock().unwrap_or_else( PoisonError::into_inner );
		Ok( work() )
	}
}

/// How a name is compared: however it is written, and in any case.
fn same_name( name: &str ) -> String {
	name.trim().nfkc().collect::<String>().to_lowercase().nfkc().collect()
}

/// What the tries of a name are counted under. Those with a PIN are apart for each link.
fn tried( invite: Option<Uuid> , name: &str ) -> Uuid {
	let invite = invite.map( |id| id.to_string() ).unwrap_or_default();
	short_hash( &format!( "{invite}\n{}" , same_name( name ) ) )
}

fn read_known( tx: &Tx , person: Uuid ) -> Result<Known> {
	Ok( tx.get( PASSWORDS , person.as_bytes() )?.unwrap_or_default() )
}

fn write_known( tx: &WriteTx , person: Uuid , known: &Known ) -> Result<()> {
	if known.password.is_none() && known.pin.is_none() {
		return tx.delete( PASSWORDS , person.as_bytes() );
	}
	tx.put( PASSWORDS , person.as_bytes() , known )
}

/// The names that somebody's tries are counted under.
fn names_of( tx: &Tx , person: Uuid ) -> Result<Vec<Uuid>> {
	let known = read_known( tx , person )?;
	let name = read_person( tx , person )?.name;
	let password = known.password.map( |password| tried( None , &password.name ) );
	Ok( password.into_iter().chain( known.pin.map( |pin| tried( Some( pin.invite ) , &name ) ) ).collect() )
}

/// Whether a password or a PIN of somebody has to wait.
pub( super ) fn is_locked( people: &People , tx: &Tx , person: Uuid ) -> Result<bool> {
	let ( now , most ) = ( ( people.now )() , people.settings.signing_in.wrong_codes );
	Ok( names_of( tx , person )?.iter().any( |name| people.tries.waits( *name , now , most ).is_some() ) )
}

/// Reads a PIN, if the browser gave one.
fn read_pin( input: &Input ) -> Result<Option<&str> , Failure> {
	let Some( pin ) = input.optional_text( "pin" )? else { return Ok( None ) };
	if pin.len() != PIN_SIZE || !pin.bytes().all( |digit| digit.is_ascii_digit() ) {
		return Err( Failure::bad_input( "pin" , "A PIN has 6 digits." ) );
	}
	Ok( Some( pin ) )
}

/// PINs are for people who can do little.
fn may_have_pin( tx: &Tx , id: Uuid , person: &Person ) -> Result<bool> {
	for ( _ , account ) in tx.all::<Account>( ACCOUNTS )? {
		if account.person == id && rank_of( tx , &account )? > Role::User {
			return Ok( false );
		}
	}
	Ok( !person.owner )
}

/// Deletes the passkeys, the password and the PIN of somebody who has lost everything. The codes
/// stay, because they are what still tells them from whoever has the rest.
pub( super ) fn forget_ways( tx: &WriteTx , person: Uuid ) -> Result<()> {
	tx.delete_all( PASSKEYS , person.as_bytes() )?;
	tx.delete( PASSWORDS , person.as_bytes() )
}

/// The same for somebody who has no place any more.
pub( super ) fn forget_all_ways( tx: &WriteTx , person: Uuid ) -> Result<()> {
	tx.delete( SECONDS , person.as_bytes() )?;
	forget_ways( tx , person )
}

impl People {
	/// Which ways to sign in there are for somebody who is signed out.
	pub( super ) fn ways( &self ) -> Json {
		Json::object( [ ( "passwords" , self.settings.signing_in.passwords.into() ) ] )
	}

	/// How long somebody's password or PIN has to wait.
	pub( super ) fn tries_wait( &self , person: Uuid ) -> Result<Option<Duration>> {
		let ( now , most ) = ( ( self.now )() , self.settings.signing_in.wrong_codes );
		let names = self.database.view( |tx| names_of( tx , person ) )?;
		Ok( names.iter().filter_map( |name| self.tries.waits( *name , now , most ) ).max() )
	}

	pub( super ) fn end_tries( &self , person: Uuid ) -> Result<()> {
		let names = self.database.view( |tx| names_of( tx , person ) )?;
		names.iter().for_each( |name| self.tries.end( *name ) );
		Ok( () )
	}

	/// What `second.look` says of the two.
	pub( super ) fn show_passwords(
		&self ,
		tx: &Tx ,
		person: Uuid ,
	) -> Result<Vec<( &'static str , Json )>> {
		let known = read_known( tx , person )?;
		let password = known.password.map( |password| {
			Json::object( [ ( "name" , password.name.into() ) , ( "at" , password.at.into() ) ] )
		} );
		let can_have = self.link_of( tx , person )?.is_some();
		Ok( vec![
			( "passwords" , self.settings.signing_in.passwords.into() ) ,
			( "password" , password.into() ) ,
			( "pin" , known.pin.map( |pin| Json::object( [ ( "at" , pin.at.into() ) ] ) ).into() ) ,
			( "can_have_pin" , can_have.into() ) ,
		] )
	}

	/// The group link that somebody came with, if a PIN is any good there.
	fn link_of( &self , tx: &Tx , person: Uuid ) -> Result<Option<Uuid>> {
		if !may_have_pin( tx , person , &read_person( tx , person )? )? {
			return Ok( None );
		}
		let Some( id ) = invite_of( tx , person )? else { return Ok( None ) };
		let invite: Option<Invite> = tx.get( INVITES , id.as_bytes() )?;
		let Some( invite ) = invite else { return Ok( None ) };
		Ok( self.lets_back( tx , &invite )?.then_some( id ) )
	}

	/// Saves a name and a password.
	pub( super ) fn set_password( &self , call: &Call , input: &Input ) -> Result<()> {
		let from = call.signed_in()?;
		self.check_passwords()?;
		let name = read_name( input , "name" )?;
		let password = input.text( "password" )?;
		if !( SHORTEST..=LONGEST ).contains( &password.chars().count() ) {
			let problem = "A password has from 12 to 200 characters.";
			return Err( Failure::bad_input( "password" , problem ).into() );
		}
		let hash = self.tries.in_turn( || PasswordHash::of( password ) )?;
		self.database.update( |tx| {
			still_signed_in( tx , from.session )?;
			for ( place , other ) in tx.all::<Known>( PASSWORDS )? {
				let is_same =
					other.password.is_some_and( |one| same_name( &one.name ) == same_name( &name ) );
				if is_same && place != from.person.as_bytes() {
					let problem =
						"Somebody signs in with that name already. Write another one.";
					return Err( Failure::bad_input( "name" , problem ).into() );
				}
			}
			let by_help = self.tell_of_new_way( tx , from )?;
			let ( name , hash , at ) = ( name.clone() , hash.clone() , ( self.now )() );
			let password = Password { name , hash , at , by_help };
			let known = read_known( tx , from.person )?;
			write_known( tx , from.person , &Known { password: Some( password ) , ..known } )
		} )
	}

	pub( super ) fn remove_password( &self , call: &Call ) -> Result<()> {
		let from = call.signed_in()?;
		self.database.update( |tx| {
			still_signed_in( tx , from.session )?;
			let known = read_known( tx , from.person )?;
			write_known( tx , from.person , &Known { password: None , ..known } )
		} )
	}

	fn check_passwords( &self ) -> Result<() , Failure> {
		if self.settings.signing_in.passwords {
			return Ok( () );
		}
		Err( Failure::not_possible( "The owner has not switched passwords on." ) )
	}

	/// Looks whether a password or PIN is right. It says the same and takes as long if nobody has
	/// that name, because it makes the hash either way.
	fn try_one(
		&self ,
		name: Uuid ,
		found: Option<( Uuid , PasswordHash )> ,
		given: &str ,
	) -> Result<( Uuid , PasswordHash ) , Failure> {
		let settings = &self.settings.signing_in;
		let now = ( self.now )();
		if let Some( wait ) = self.tries.waits( name , now , settings.wrong_codes ) {
			return Err( Failure::codes_locked( wait ) );
		}
		let is_right = self.tries.in_turn( || {
			// Again, because others can have been counted while this one waited.
			if let Some( wait ) = self.tries.waits( name , now , settings.wrong_codes ) {
				return Err( Failure::codes_locked( wait ) );
			}
			self.tries.count( name , now , settings.codes_wait );
			Ok( PasswordHash::matches( found.as_ref().map( |( _ , hash )| hash ) , given ) )
		} )??;
		let found = found.filter( |_| is_right ).ok_or_else( Failure::bad_password )?;
		self.tries.end( name );
		Ok( found )
	}

	/// Signs in with a name and a password. It opens no docs.
	pub( super ) fn sign_in_with_password( &self , input: &Input , call: &mut Call ) -> Result<Json> {
		self.check_passwords()?;
		let ( name , password ) = ( input.text( "name" )? , input.text( "password" )? );
		// Longer ones can be neither, and nobody should make the host read them.
		if name.len() > 4 * LONGEST || password.len() > 4 * LONGEST {
			return Err( Failure::bad_password().into() );
		}
		let device = read_device( input )?;
		let own = same_name( name );
		let found = self.database.view( |tx| {
			for ( place , known ) in tx.all::<Known>( PASSWORDS )? {
				let Some( one ) = known.password.filter( |one| same_name( &one.name ) == own ) else {
					continue;
				};
				let id = Uuid::from_slice( &place )?;
				if has_place( tx , id , &read_person( tx , id )? )? {
					return Ok( Some( ( id , one.hash ) ) );
				}
			}
			Ok( None )
		} )?;
		let found = self.try_one( tried( None , name ) , found , password )?;
		let still = |_: &Tx , known: Known| {
			Ok( known.password.map( |password| ( password.hash , password.by_help ) ) )
		};
		self.enter_with_code( found , still , device , input , call )
	}

	/// Goes on once the name and what belongs to it are right. That took a while, so `still` looks
	/// again at what the person has now, and whether it came with the link of somebody else.
	fn enter_with_code(
		&self ,
		( person , tested ): ( Uuid , PasswordHash ) ,
		still: impl Fn( &Tx , Known ) -> Result<Option<( PasswordHash , bool )>> ,
		device: Device ,
		input: &Input ,
		call: &mut Call ,
	) -> Result<Json> {
		self.ask_second( person , input )?;
		let cookie = self.database.update( |tx| {
			let known = still( tx , read_known( tx , person )? )?;
			let ( _ , by_help ) =
				known.filter( |( hash , _ )| *hash == tested ).ok_or_else( Failure::bad_password )?;
			if !has_place( tx , person , &read_person( tx , person )? )? {
				return Err( Failure::bad_password().into() );
			}
			self.enter( tx , person , device.clone() , by_help , call )
		} )?;
		call.set_cookie = Some( cookie );
		Ok( Json::object( [ ( "next" , "/".into() ) ] ) )
	}

	/// Signs somebody in again with the group link that they came with, their name and their PIN.
	pub( super ) fn return_with_pin( &self , input: &Input , call: &mut Call ) -> Result<Json> {
		let ( name , device ) = ( input.text( "name" )? , read_device( input )? );
		let pin = read_pin( input )?.ok_or_else( || Failure::bad_input( "pin" , "pin is missing." ) )?;
		if name.len() > 4 * LONGEST {
			return Err( Failure::bad_password().into() );
		}
		let own = same_name( name );
		let ( invite , found ) = self.database.view( |tx| {
			let ( invite , _ ) = self.find_group_link( tx , input.text( "invite" )? )?;
			let mut found = None;
			for ( place , known ) in tx.all::<Known>( PASSWORDS )? {
				let Some( pin ) = known.pin.filter( |pin| pin.invite == invite ) else { continue };
				let id = Uuid::from_slice( &place )?;
				let person = read_person( tx , id )?;
				if same_name( &person.name ) == own
					&& has_place( tx , id , &person )?
					&& may_have_pin( tx , id , &person )?
				{
					found = Some( ( id , pin.hash ) );
				}
			}
			Ok( ( invite , found ) )
		} )?;
		let found = self.try_one( tried( Some( invite ) , name ) , found , pin )?;
		let still = |tx: &Tx , known: Known| {
			self.find_group_link( tx , input.text( "invite" )? )?;
			Ok( known.pin.map( |pin| ( pin.hash , pin.by_help ) ) )
		};
		self.enter_with_code( found , still , device , input , call )
	}

	/// Makes the PIN of somebody who joins, before anything is saved.
	pub( super ) fn new_pin( &self , input: &Input , invite: Uuid ) -> Result<Option<Pin>> {
		let Some( pin ) = read_pin( input )? else { return Ok( None ) };
		let hash = self.tries.in_turn( || PasswordHash::of( pin ) )?;
		Ok( Some( Pin { invite , hash , at: ( self.now )() , by_help: false } ) )
	}

	/// Saves a PIN. Two people with one name could not be told apart, so the second needs another.
	pub( super ) fn save_pin( &self , tx: &WriteTx , id: Uuid , pin: Pin ) -> Result<()> {
		let own = same_name( &read_person( tx , id )?.name );
		for ( place , other ) in tx.all::<Known>( PASSWORDS )? {
			let other_id = Uuid::from_slice( &place )?;
			if other_id != id
				&& other.pin.is_some_and( |one| one.invite == pin.invite )
				&& same_name( &read_person( tx , other_id )?.name ) == own
			{
				let problem = "Somebody with this name has a PIN for this link already.";
				return Err( Failure::bad_input( "name" , problem ).into() );
			}
		}
		let known = read_known( tx , id )?;
		write_known( tx , id , &Known { pin: Some( pin ) , ..known } )
	}

	/// Gives the caller a PIN, or another one.
	pub( super ) fn set_pin( &self , call: &Call , input: &Input ) -> Result<()> {
		let from = call.signed_in()?;
		let none = || {
			Failure::not_possible( "A PIN is only for the group link that somebody came with." )
		};
		let invite = self.database.view( |tx| self.link_of( tx , from.person ) )?.ok_or_else( none )?;
		let missing = || Failure::bad_input( "pin" , "pin is missing." );
		let pin = self.new_pin( input , invite )?.ok_or_else( missing )?;
		self.database.update( |tx| {
			still_signed_in( tx , from.session )?;
			let by_help = self.tell_of_new_way( tx , from )?;
			self.save_pin( tx , from.person , Pin { by_help , ..pin.clone() } )
		} )
	}

	pub( super ) fn remove_pin( &self , call: &Call ) -> Result<()> {
		let from = call.signed_in()?;
		self.database.update( |tx| {
			still_signed_in( tx , from.session )?;
			let known = read_known( tx , from.person )?;
			write_known( tx , from.person , &Known { pin: None , ..known } )
		} )
	}
}

fn read_device( input: &Input ) -> Result<Device , Failure> {
	Device::read( input )?.ok_or_else( || Failure::bad_input( "device" , "device is missing." ) )
}
