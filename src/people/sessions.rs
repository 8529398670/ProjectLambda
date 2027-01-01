use std::cmp::Reverse;
use std::collections::{ BTreeMap , BTreeSet };

use anyhow::Result;
use jiff::{ SignedDuration , Timestamp };
use serde::{ Deserialize , Serialize };

use super::device::Device;
use super::links::{ end_links_of , end_links_to , has_links_to };
use super::service::check_can_sign_in;
use super::{ People , ROLE_OWNER , ROLE_USER , read_person , start_over };
use crate::activity::{ self , By };
use crate::backup::{ FromBackup , keys , restored };
use crate::encryption::{ SecretHash , Uuid , csrf_token };
use crate::json::Json;
use crate::keys::{ Credential , HOST_SCOPE };
use crate::owner;
use crate::store::{ APP_KEYS , PEOPLE , PUSH_DEVICES , REMOVED_DEVICES , SESSIONS , Tx , WriteTx };
use crate::wire::{ Call , Cookie , Failure , Input , SignedIn , Site };

/// One browser that is signed in. It has no end of its own.
#[ derive( Clone , Debug , Serialize , Deserialize ) ]
pub( super ) struct Session {
	pub person: Uuid ,
	pub hash: SecretHash ,
	pub made: Timestamp ,
	/// When it was last used, give or take `NOTE_AFTER` and the life of a page's key.
	used: Timestamp ,
	/// When the browser was last sent the cookie.
	sent: Timestamp ,
	browser: String ,
	pub device: Option<Device> ,
	/// The passkey or recovery key that made it. With that one's sealed secret, the
	/// browser puts itself on the person's list.
	pub holder: Option<Uuid> ,
	/// The app's own address that it is for. There is none at the host's own.
	pub site: Option<Site> ,
	/// The session that it was made from, and ends with.
	parent: Option<Uuid> ,
	#[ serde( default ) ]
	pub last: Last ,
	/// Whether it came with a link that somebody else made, or from a session that did.
	#[ serde( default ) ]
	by_help: bool ,
	/// Until when such a session has read who made links for the person.
	#[ serde( default ) ]
	help_read: Option<Timestamp> ,
}

/// The accounts that a browser used last, for whoever has several.
#[ derive( Clone , Debug , Default , PartialEq , Eq , Serialize , Deserialize ) ]
#[ serde( default ) ]
pub( super ) struct Last {
	account: Option<Uuid> ,
	/// By the UUID of the app that it was in.
	apps: BTreeMap<String , Uuid> ,
}

impl Last {
	fn add( &mut self , app: Option<Uuid> , account: Uuid ) {
		self.account = Some( account );
		if let Some( app ) = app {
			self.apps.insert( app.to_string() , account );
		}
	}
}

impl Session {
	/// Whether its cookie is good at an address. One that an app had before is not, also
	/// if another app has it now.
	pub fn is_at( &self , site: &Site ) -> bool {
		self.site.as_ref() == site.of_app()
	}

	/// When it was used last, give or take a quarter of an hour.
	pub fn used( &self ) -> Timestamp {
		self.used
	}

	/// What its device calls itself, or else its browser.
	pub fn name( &self ) -> &str {
		self.device.as_ref().map_or( &self.browser , |device| device.name() )
	}

	/// Whether other people use the same browser, so that nothing may stay in it.
	pub fn is_shared( &self ) -> bool {
		self.device.as_ref().is_some_and( Device::is_shared )
	}

	/// Whether it was made from another one for the address of an app.
	fn is_inside( &self , session: Uuid , app: Option<Uuid> ) -> bool {
		let own = self.site.as_ref().and_then( |site| site.app );
		self.parent == Some( session ) && own.is_some() && own == app
	}

	fn by( &self ) -> By {
		By::Person { id: self.person , device: self.name().to_owned() }
	}
}

/// Who signs in, and from where.
pub( super ) struct Entry<'a> {
	pub person: Uuid ,
	pub browser: &'a str ,
	/// As in [`Session`].
	pub site: Option<Site> ,
	pub device: Option<Device> ,
	/// As in [`Session`].
	pub holder: Option<Uuid> ,
	/// As in [`Session`].
	pub parent: Option<Uuid> ,
	pub last: Last ,
	/// As in [`Session`].
	pub by_help: bool ,
}

impl<'a> Entry<'a> {
	/// Signs a person in at the address that the call was sent to.
	pub fn new( person: Uuid , call: &'a Call ) -> Self {
		let site = call.site.of_app().cloned();
		let ( browser , last ) = ( call.browser.as_str() , Last::default() );
		let ( device , holder , parent , by_help ) = ( None , None , None , false );
		Self { person , browser , site , device , holder , parent , last , by_help }
	}
}

/// How a session ends.
#[ derive( Clone , Copy , Debug , PartialEq , Eq ) ]
pub( super ) enum Way {
	/// The browser itself does it, and it wipes what it has.
	Leaves ,
	/// Somebody else does it, so the browser may keep what it has seen.
	PutOut ,
	/// The same, and nobody trusts that browser any more. It hears of that when it comes again,
	/// and wipes what it has.
	Removed ,
}

/// A browser that somebody removed, so that it can be told.
#[ derive( Debug , Serialize , Deserialize ) ]
pub( super ) struct Removed {
	pub hash: SecretHash ,
	/// As in [`Session`].
	pub site: Option<Site> ,
	pub device: Device ,
	at: Timestamp ,
}

/// How long that is kept. No browser has its cookie for longer.
const REMOVED_LASTS: SignedDuration = SignedDuration::from_hours( 400 * 24 );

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

/// Whether a session came with a link that somebody else made.
pub( super ) fn is_by_help( tx: &Tx , id: Uuid ) -> Result<bool> {
	let session: Option<Session> = tx.get( SESSIONS , id.as_bytes() )?;
	Ok( session.is_some_and( |session| session.by_help ) )
}

/// Until when a session has read on its own who made links for the person.
pub( super ) fn help_read_in( tx: &Tx , id: Uuid ) -> Result<Option<Timestamp>> {
	let session: Option<Session> = tx.get( SESSIONS , id.as_bytes() )?;
	Ok( session.and_then( |session| session.help_read ) )
}

/// Notes that in a session that came with such a link, and says whether it is one.
pub( super ) fn read_help_in( tx: &WriteTx , id: Uuid , now: Timestamp ) -> Result<bool> {
	let session: Option<Session> = tx.get( SESSIONS , id.as_bytes() )?;
	let Some( session ) = session.filter( |session| session.by_help ) else { return Ok( false ) };
	tx.put( SESSIONS , id.as_bytes() , &Session { help_read: Some( now ) , ..session } )?;
	Ok( true )
}

impl People {
	/// Gives the session and its cookie.
	pub( super ) fn new_session( &self , tx: &WriteTx , entry: Entry<'_> ) -> Result<( Uuid , Cookie )> {
		self.new_session_as( tx , Uuid::random() , entry )
	}

	/// The same with an ID that the browser has chosen, and that no session has.
	pub( super ) fn new_session_as(
		&self ,
		tx: &WriteTx ,
		id: Uuid ,
		entry: Entry<'_> ,
	) -> Result<( Uuid , Cookie )> {
		let Entry { person , browser , site , device , holder , parent , last , by_help } = entry;
		check_can_sign_in( &read_person( tx , person )? )?;
		let by_help = by_help || parent.map_or( Ok( false ) , |parent| is_by_help( tx , parent ) )?;
		// What goes on from a shared computer is on the same one.
		let from =
			parent.map( |parent| tx.get::<Session>( SESSIONS , parent.as_bytes() ) ).transpose()?;
		let is_shared = from.flatten().is_some_and( |from| from.is_shared() );
		let device = device.map( |device| device.shared_too( is_shared ) );
		let credential = Credential::with_id( HOST_SCOPE , id );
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
			site ,
			parent ,
			last ,
			by_help ,
			help_read: None ,
		};
		tx.put( SESSIONS , credential.id.as_bytes() , &session )?;
		let about = session.site.as_ref().map_or( "" , |site| &site.address );
		activity::note( tx , now , session.by() , "signed_in" , about )?;
		let cookie = Cookie { value: credential.reveal() , stays: !session.is_shared() };
		Ok( ( credential.id , cookie ) )
	}

	/// The accounts that a session used last: first the one in an app, then the one in any.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn last_accounts( &self , session: Uuid , app: Option<Uuid> ) -> Result<Vec<Uuid>> {
		let session: Option<Session> =
			self.database.view( |tx| tx.get( SESSIONS , session.as_bytes() ) )?;
		let last = session.map( |session| session.last ).unwrap_or_default();
		let in_app = app.and_then( |app| last.apps.get( &app.to_string() ).copied() );
		Ok( in_app.into_iter().chain( last.account ).collect() )
	}

	/// Notes which account a session uses now. A session that went on from it to the app's own
	/// address uses the same one there.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn use_account( &self , session: Uuid , app: Option<Uuid> , account: Uuid ) -> Result<()> {
		if self.last_accounts( session , app )?.first() == Some( &account )
			&& !self.has_other_inside( session , app , account )?
		{
			return Ok( () );
		}
		self.database.update( |tx| {
			for ( place , mut one ) in tx.all::<Session>( SESSIONS )? {
				let is_own = place == session.as_bytes();
				if is_own || one.is_inside( session , app ) {
					one.last.add( app , account );
					tx.put( SESSIONS , &place , &one )?;
				}
			}
			Ok( () )
		})
	}

	/// Whether a session at the app's own address used another account last.
	fn has_other_inside( &self , session: Uuid , app: Option<Uuid> , account: Uuid ) -> Result<bool> {
		let all = self.database.view( |tx| tx.all::<Session>( SESSIONS ) )?;
		let mut inside = all.iter().filter( |( _ , one )| one.is_inside( session , app ) );
		Ok( inside.any( |( _ , one )| one.last.account != Some( account ) ) )
	}

	/// Notes the account that the shell says is used now, which has to be one's own.
	pub( super ) fn note_account( &self , call: &Call , input: &Input ) -> Result<()> {
		let from = call.signed_in()?;
		let wrong = || Failure::not_found( "You have no such account." );
		let account: Uuid = input.text( "account" )?.parse().map_err( |_| wrong() )?;
		let app = input.optional_text( "app" )?.map( str::parse::<Uuid> ).transpose();
		let app = app.map_err( |_| Failure::bad_input( "app" , "app must be the ID of an app." ) )?;
		if !self.accounts_of( from.person )?.iter().any( |one| one.id == account ) {
			return Err( wrong().into() );
		}
		self.use_account( from.session , app , account )
	}

	/// Writes in the activity log what a call did.
	///
	/// # Errors
	///
	/// Those of the disk, and if nobody is signed in.
	pub fn note( &self , call: &Call , what: &str , about: &str ) -> Result<()> {
		let signed_in = call.signed_in()?;
		self.database.update( |tx| {
			let session: Option<Session> = tx.get( SESSIONS , signed_in.session.as_bytes() )?;
			// It can have ended itself.
			let by = session.map_or_else(
				|| By::Person { id: signed_in.person , device: call.about.browser.clone() } ,
				|session| session.by() ,
			);
			activity::note( tx , ( self.now )() , by , what , about )
		})
	}

	/// The same for what a command or the host itself did.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn note_as( &self , by: By , what: &str , about: &str ) -> Result<()> {
		self.database.update( |tx| activity::note( tx , ( self.now )() , by , what , about ) )
	}

	/// What a person is called, or nothing if there is no such person.
	pub( super ) fn name_of_person( &self , id: &str ) -> Result<String> {
		let Ok( id ) = id.parse::<Uuid>() else { return Ok( String::new() ) };
		let found: Option<super::Person> =
			self.database.view( |tx| tx.get( PEOPLE , id.as_bytes() ) )?;
		Ok( found.map( |person| person.name ).unwrap_or_default() )
	}

	/// The same by the ID itself.
	pub( crate ) fn name_of( &self , id: Uuid ) -> Result<String> {
		self.name_of_person( &id.to_string() )
	}

	/// What a device of the one who calls is called.
	pub( super ) fn name_of_device( &self , id: Uuid ) -> Result<String> {
		let found: Option<Session> = self.database.view( |tx| tx.get( SESSIONS , id.as_bytes() ) )?;
		Ok( found.map_or_else( String::new , |session| session.name().to_owned() ) )
	}

	/// The lines of the activity log before a mark.
	///
	/// # Errors
	///
	/// Those of the disk, and `bad_input` for another mark.
	pub fn activity( &self , before: Option<&str> , most: usize ) -> Result<Json> {
		let wrong = || Failure::bad_input( "cursor" , "That cursor is not good." );
		let before =
			before.map( |mark| activity::read_mark( mark ).ok_or_else( wrong ) ).transpose()?;
		self.database.view( |tx| {
			let name_of = |id| read_person( tx , id ).ok().map( |person| person.name );
			let ( lines , next ) = activity::read( tx , before.as_ref() , most , name_of )?;
			let next = next.map( activity::write_mark ).unwrap_or_default();
			Ok( Json::object( [ ( "items" , Json::List( lines ) ) , ( "next" , next.into() ) ] ) )
		})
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
			let Some( mut session ) = self.old_session( tx , id )? else { return Ok( None ) };
			session.used = ( self.now )();
			let sends = session.used.duration_since( session.sent ) >= RENEW_AFTER;
			if sends {
				session.sent = session.used;
			}
			tx.put( SESSIONS , id.as_bytes() , &session )?;
			Ok( sends.then( || Cookie { value: call.cookie.clone() , stays: !session.is_shared() } ) )
		})?;
		if sends.is_some() {
			call.set_cookie = sends;
		}
		Ok( () )
	}

	pub( super ) fn sign_out( &self , call: &mut Call ) -> Result<Json> {
		let id = call.signed_in()?.session;
		self.database.update( |tx| end_session( tx , id , Way::Leaves ) )?;
		self.end_page_keys()?;
		call.set_cookie = Some( Cookie::default() );
		Ok( Json::Null )
	}

	/// Lists the browsers in which a person is signed in: the one that asks first, and
	/// then the one that was used last.
	pub( super ) fn devices( &self , signed_in: SignedIn ) -> Result<Json> {
		let ( mut devices , inside ) = self.database.view( |tx| {
			let mut found = Vec::new();
			let whose = read_person( tx , signed_in.person )?.whose( signed_in.person );
			for ( id , session ) in devices_of( tx , signed_in.person )? {
				found.push( ( id , session , owner::is_holder( tx , whose , id )? ) );
			}
			Ok( ( found , sites_by_parent( tx )? ) )
		})?;
		devices.sort_by_key( |( id , session , _ )| ( *id != signed_in.session , Reverse( session.used ) ) );
		let shown = devices.into_iter().map( |( id , session , opens_docs )| {
			let mut device = vec![
				( "id" , id.into() ) ,
				( "name" , session.device.map( |device| device.name().to_owned() ).into() ) ,
				( "signed_in_at" , session.made.into() ) ,
				( "used_at" , session.used.into() ) ,
				( "opens_docs" , opens_docs.into() ) ,
				( "is_this" , ( id == signed_in.session ).into() ) ,
			];
			// The one app that it is signed in to, or those that it went on to.
			device.extend( session.site.map( |site| ( "site" , site.address.into() ) ) );
			device.extend( inside.get( &id ).map( |sites| ( "sites" , sites.clone().into() ) ) );
			Json::object( device )
		});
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
					end_session( tx , id , Way::Removed )?;
					found = true;
				}
			}
			if !found && matches!( ends , Ends::One( _ ) ) {
				return Err( Failure::not_found( "This device is not signed in any more." ).into() );
			}
			Ok( () )
		})?;
		self.end_page_keys()
	}

	/// Signs out every browser there is.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn end_all_sessions( &self ) -> Result<()> {
		self.database.update( |tx| {
			for place in tx.places( SESSIONS , &[] , None , usize::MAX )? {
				end_session( tx , Uuid::from_slice( &place )? , Way::PutOut )?;
			}
			#[ cfg( feature = "portal" ) ]
			crate::portal::end( tx , None )?;
			Ok( () )
		})?;
		self.end_page_keys()
	}

	/// Ends the page keys of sessions that are gone, and with them what was asked before and
	/// still waits for its turn to write.
	pub( crate ) fn end_page_keys( &self ) -> Result<()> {
		let sessions = self.database.view( |tx| tx.all::<Session>( SESSIONS ) )?;
		let left: BTreeSet<_> = sessions.into_iter().map( |( place , _ )| place ).collect();
		// Those of a link belong to nobody who could sign out.
		self.page_keys
			.keep( |session , reach| reach.visit.is_some() || left.contains( session.as_bytes() ) );
		Ok( () )
	}

	/// Ends whatever leads into an app at another address than `now`, because the app had
	/// that one before: sign-ins, links and passes.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn move_app( &self , app: Uuid , now: Option<&str> ) -> Result<()> {
		let was_before = |site: Option<&Site>| {
			site.is_some_and( |site| site.app == Some( app ) && Some( site.address.as_str() ) != now )
		};
		self.passes.end( |site| was_before( Some( site ) ) );
		let ending = self.database.view( |tx| {
			let mut found = Vec::new();
			for ( place , session ) in tx.all::<Session>( SESSIONS )? {
				if was_before( session.site.as_ref() ) {
					found.push( Uuid::from_slice( &place )? );
				}
			}
			Ok( ( found , has_links_to( tx , was_before )? ) )
		})?;
		if ending == ( Vec::new() , false ) {
			return Ok( () );
		}
		self.database.update( |tx| {
			for id in ending.0 {
				end_session( tx , id , Way::PutOut )?;
			}
			end_links_to( tx , was_before )
		})?;
		self.end_page_keys()
	}

	pub( super ) fn me( &self , call: &mut Call ) -> Result<Json> {
		let signed_in = call.signed_in()?;
		let ( person , needs_keys , starts_over , from_backup , needs_second ) =
			self.database.view( |tx| {
				let person = read_person( tx , signed_in.person )?;
				// Nothing makes backups of a packed app that these keys would open.
				let needs_keys = person.owner
					&& self.settings.has_backups
					&& self.pack().is_none()
					&& keys::is_asked( tx )?;
				let starts_over = if person.owner { start_over::show( tx )? } else { Json::Null };
				let needs_second = self.lacks_second( tx , signed_in.person )?;
				Ok( ( person , needs_keys , starts_over , restored( tx )? , needs_second ) )
			})?;
		self.renew( call )?;
		let [ notes , maintenance ] = self.notes_for( signed_in.person )?;
		Ok( Json::object( [
			( "person" , signed_in.person.into() ) ,
			( "name" , person.name.into() ) ,
			( "role" , if person.owner { ROLE_OWNER } else { ROLE_USER }.into() ) ,
			( "setup_done" , person.setup_done.into() ) ,
			( "needs_second" , needs_second.into() ) ,
			( "needs_keys" , needs_keys.into() ) ,
			( "starts_over" , starts_over ) ,
			( "restored" , from_backup.map( FromBackup::to_json ).into() ) ,
			( "csrf" , csrf_token( &self.keys.csrf , signed_in.session ).into() ) ,
			( "only_app" , self.pack().map( |pack| pack.slug().to_owned() ).into() ) ,
			( "look" , self.own_look( signed_in.person )? ) ,
			notes ,
			maintenance ,
		]))
	}
}

/// The sessions that a person signed in to, without those made from one of them.
pub( super ) fn devices_of( tx: &Tx , person: Uuid ) -> Result<Vec<( Uuid , Session )>> {
	let mut found = Vec::new();
	for ( place , session ) in tx.all::<Session>( SESSIONS )? {
		if session.person == person && session.parent.is_none() {
			found.push( ( Uuid::from_slice( &place )? , session ) );
		}
	}
	Ok( found )
}

/// What notifications have to know of a browser.
#[ derive( Clone , Debug ) ]
pub( crate ) struct Browser {
	pub name: Option<String> ,
	/// The session at the host's own address that one at an app's came from.
	pub parent: Option<Uuid> ,
	/// Whether others use it too.
	pub is_shared: bool ,
}

impl People {
	/// The browser of a session, unless that has ended.
	pub( crate ) fn browser_of( &self , tx: &Tx , session: Uuid ) -> Result<Option<Browser>> {
		let found: Option<Session> = tx.get( SESSIONS , session.as_bytes() )?;
		Ok( found.map( |session| Browser {
			is_shared: session.is_shared() ,
			name: session.device.map( |device| device.name().to_owned() ) ,
			parent: session.parent ,
		}))
	}
}

/// The apps' own addresses where browsers are signed in, by the session they came from.
fn sites_by_parent( tx: &Tx ) -> Result<BTreeMap<Uuid , Vec<String>>> {
	let mut found: BTreeMap<Uuid , Vec<String>> = BTreeMap::new();
	for ( _ , session ) in tx.all::<Session>( SESSIONS )? {
		if let ( Some( parent ) , Some( site ) ) = ( session.parent , session.site ) {
			let sites = found.entry( parent ).or_default();
			if !sites.contains( &site.address ) {
				sites.push( site.address );
				sites.sort_unstable();
			}
		}
	}
	Ok( found )
}

/// Looks again at who asks, now that nobody else writes. A session can end while a request
/// of it waits, and then the request may leave nothing behind.
pub( super ) fn still_signed_in( tx: &Tx , session: Uuid ) -> Result<()> {
	let found: Option<Session> = tx.get( SESSIONS , session.as_bytes() )?;
	Ok( found.map( |_| () ).ok_or_else( Failure::not_signed_in )? )
}

/// Notes that somebody removed a browser. One without keys has nothing that it could wipe.
fn note_removed( tx: &WriteTx , id: Uuid , session: &Session ) -> Result<()> {
	let Some( device ) = session.device.clone() else { return Ok( () ) };
	let at = Timestamp::now();
	for ( place , old ) in tx.all::<Removed>( REMOVED_DEVICES )? {
		if at.duration_since( old.at ) > REMOVED_LASTS {
			tx.delete( REMOVED_DEVICES , &place )?;
		}
	}
	let ( hash , site ) = ( session.hash.clone() , session.site.clone() );
	tx.put( REMOVED_DEVICES , id.as_bytes() , &Removed { hash , site , device , at } )
}

/// Ends a session, with everything that came from it: the sessions made from it, the app
/// keys it had, and the links it made that nobody has used.
pub( super ) fn end_session( tx: &WriteTx , id: Uuid , way: Way ) -> Result<()> {
	let all = tx.all::<Session>( SESSIONS )?;
	let mut ending = vec![ id ];
	while let Some( id ) = ending.pop() {
		let session: Option<Session> = tx.get( SESSIONS , id.as_bytes() )?;
		if way != Way::Leaves
			&& let Some( session ) = session
		{
			if way == Way::Removed {
				note_removed( tx , id , &session )?;
			}
			let mut person = read_person( tx , session.person )?;
			person.put_out = owner::key_number( tx , person.whose( session.person ) )?;
			tx.put( PEOPLE , session.person.as_bytes() , &person )?;
		}
		tx.delete( SESSIONS , id.as_bytes() )?;
		tx.delete( APP_KEYS , id.as_bytes() )?;
		tx.delete( PUSH_DEVICES , id.as_bytes() )?;
		end_links_of( tx , id )?;
		for ( place , session ) in &all {
			if session.parent == Some( id ) {
				ending.push( Uuid::from_slice( place )? );
			}
		}
	}
	Ok( () )
}
