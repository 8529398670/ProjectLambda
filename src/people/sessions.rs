use std::cmp::Reverse;

use anyhow::Result;
use jiff::{ SignedDuration , Timestamp };
use serde::{ Deserialize , Serialize };

use super::device::Device;
use super::links::end_links_of;
use super::{ People , ROLE_OWNER , read_person };
use crate::encryption::{ SecretHash , Uuid , csrf_token };
use crate::json::Json;
use crate::keys::{ Credential , HOST_SCOPE };
use crate::owner;
use crate::store::{ SESSIONS , Tx , WriteTx };
use crate::wire::{ Call , Failure , SignedIn };

/// One browser that is signed in. It has no end of its own.
#[ derive( Clone , Debug , Serialize , Deserialize ) ]
pub( super ) struct Session {
	pub person: Uuid ,
	pub hash: SecretHash ,
	made: Timestamp ,
	/// When it was last used, give or take `NOTE_AFTER` and the life of a page's key.
	used: Timestamp ,
	/// When the browser was last sent the cookie.
	sent: Timestamp ,
	browser: String ,
	pub device: Option<Device> ,
	/// The passkey or recovery key that made it. With that one's sealed secret, the
	/// browser puts itself on the owner's list.
	pub holder: Option<Uuid> ,
	/// The app whose own address it is for. It is empty at the main address.
	app: String ,
	/// The session that it was made from, and ends with.
	parent: Option<Uuid> ,
}

/// Which devices of a person end.
#[ derive( Clone , Copy , Debug ) ]
pub( super ) enum Ends {
	One( Uuid ) ,
	/// All but the one that asks.
	Others ,
}

/// How many characters are kept of what a browser calls itself.
const LONGEST_BROWSER: usize = 300;

/// How old the note of the last use gets before it is written again. An open page
/// asks for a new key every 10 minutes, so with this it is never off by more than 15.
const NOTE_AFTER: SignedDuration = SignedDuration::from_mins( 5 );

/// How old a cookie gets before the browser is sent it again. Browsers drop one
/// after 400 days.
const RENEW_AFTER: SignedDuration = SignedDuration::from_hours( 24 );

impl People {
	/// Gives the cookie.
	pub( super ) fn new_session(
		&self ,
		tx: &WriteTx ,
		person: Uuid ,
		browser: &str ,
		device: Option<Device> ,
		holder: Option<Uuid> ,
	) -> Result<String> {
		let credential = Credential::new( HOST_SCOPE );
		let now = ( self.now )();
		let session = Session {
			person ,
			hash: credential.hash() ,
			made: now ,
			used: now ,
			sent: now ,
			browser: browser.chars().take( LONGEST_BROWSER ).collect() ,
			device ,
			holder ,
			app: String::new() ,
			parent: None ,
		};
		tx.put( SESSIONS , credential.id.as_bytes() , &session )?;
		Ok( credential.reveal() )
	}

	/// Finds a session whose last use was noted too long ago.
	fn old_session( &self , tx: &Tx , id: Uuid ) -> Result<Option<Session>> {
		let session: Option<Session> = tx.get( SESSIONS , id.as_bytes() )?;
		Ok( session.filter( |session| ( self.now )().duration_since( session.used ) >= NOTE_AFTER ) )
	}

	/// Notes that a session is in use, and sends its cookie again once a day.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn renew( &self , call: &mut Call ) -> Result<()> {
		let id = call.signed_in()?.session;
		if self.database.view( |tx| self.old_session( tx , id ) )?.is_none() {
			return Ok( () );
		}
		let sends = self.database.update( |tx| {
			// Read again, because it may have ended in between.
			let Some( mut session ) = self.old_session( tx , id )? else { return Ok( false ) };
			session.used = ( self.now )();
			let sends = session.used.duration_since( session.sent ) >= RENEW_AFTER;
			if sends {
				session.sent = session.used;
			}
			tx.put( SESSIONS , id.as_bytes() , &session )?;
			Ok( sends )
		} )?;
		if sends {
			call.set_cookie = Some( call.cookie.clone() );
		}
		Ok( () )
	}

	pub( super ) fn sign_out( &self , call: &mut Call ) -> Result<Json> {
		let id = call.signed_in()?.session;
		self.database.update( |tx| end_session( tx , id ) )?;
		call.set_cookie = Some( String::new() );
		Ok( Json::Null )
	}

	/// Lists the browsers in which a person is signed in: the one that asks first, and
	/// then the one that was used last.
	pub( super ) fn devices( &self , signed_in: SignedIn ) -> Result<Json> {
		let mut devices = self.database.view( |tx| {
			let mut found = Vec::new();
			for ( id , session ) in devices_of( tx , signed_in.person )? {
				found.push( ( id , session , owner::is_holder( tx , id )? ) );
			}
			Ok( found )
		} )?;
		devices.sort_by_key( |( id , session , _ )| ( *id != signed_in.session , Reverse( session.used ) ) );
		let shown = devices.into_iter().map( |( id , session , opens_docs )| {
			Json::object( [
				( "id" , id.into() ) ,
				( "name" , session.device.map( |device| device.name().to_owned() ).into() ) ,
				( "signed_in_at" , session.made.into() ) ,
				( "used_at" , session.used.into() ) ,
				( "opens_docs" , opens_docs.into() ) ,
				( "is_this" , ( id == signed_in.session ).into() ) ,
			] )
		} );
		Ok( Json::object( [ ( "devices" , Json::List( shown.collect() ) ) ] ) )
	}

	/// Ends the sessions of other browsers of the same person. Their connections and
	/// page keys look for the session each time, so they end with it.
	pub( super ) fn end_devices( &self , signed_in: SignedIn , ends: Ends ) -> Result<()> {
		if matches!( ends , Ends::One( id ) if id == signed_in.session ) {
			return Err( Failure::bad_input( "id" , "This device signs itself out." ).into() );
		}
		self.database.update( |tx| {
			let mut found = false;
			for ( id , _ ) in devices_of( tx , signed_in.person )? {
				let is_meant = match ends {
					Ends::One( one ) => id == one ,
					Ends::Others => id != signed_in.session ,
				};
				if is_meant {
					end_session( tx , id )?;
					found = true;
				}
			}
			if !found && matches!( ends , Ends::One( _ ) ) {
				return Err( Failure::not_found( "This device is not signed in any more." ).into() );
			}
			Ok( () )
		} )
	}

	pub( super ) fn me( &self , call: &mut Call ) -> Result<Json> {
		let signed_in = call.signed_in()?;
		let person = self.database.view( |tx| read_person( tx , signed_in.person ) )?;
		self.renew( call )?;
		Ok( Json::object( [
			( "name" , person.name.into() ) ,
			( "role" , ROLE_OWNER.into() ) ,
			( "setup_done" , person.setup_done.into() ) ,
			( "csrf" , csrf_token( &self.keys.csrf , signed_in.session ).into() ) ,
		] ) )
	}
}

/// The sessions that a person signed in to, without those made from one of them.
fn devices_of( tx: &Tx , person: Uuid ) -> Result<Vec<( Uuid , Session )>> {
	let mut found = Vec::new();
	for ( place , session ) in tx.all::<Session>( SESSIONS )? {
		if session.person == person && session.parent.is_none() {
			found.push( ( Uuid::from_slice( &place )? , session ) );
		}
	}
	Ok( found )
}

/// Ends a session, with everything that came from it: the sessions made from it and
/// the links it made that nobody has used.
pub( super ) fn end_session( tx: &WriteTx , id: Uuid ) -> Result<()> {
	let all = tx.all::<Session>( SESSIONS )?;
	let mut ending = vec![ id ];
	while let Some( id ) = ending.pop() {
		tx.delete( SESSIONS , id.as_bytes() )?;
		end_links_of( tx , id )?;
		for ( place , session ) in &all {
			if session.parent == Some( id ) {
				ending.push( Uuid::from_slice( place )? );
			}
		}
	}
	Ok( () )
}
