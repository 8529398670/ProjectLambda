use std::time::Duration;

use anyhow::Result;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use jiff::Timestamp;
use serde::{ Deserialize , Serialize };

use super::device::Device;
use super::leaving::has_place;
use super::passwords::forget_ways;
use super::restoring::end_all_of;
use super::sessions::{ Entry , Way , end_session , is_by_help , still_signed_in };
use super::{ People , Person , find_owner , read_person };
use crate::encryption::{ SecretHash , Uuid };
use crate::json::Json;
use crate::keys::{ Credential , HOST_SCOPE };
use crate::store::{ LINKS , PEOPLE , Tx , WriteTx };
use crate::wire::{ Call , Failure , Input , SignedIn , Site };

/// A sign-in link. It works once.
#[ derive( Clone , Debug , Serialize , Deserialize ) ]
pub( super ) struct Record {
	/// Who it signs in. A link from `host owner-link` has nobody: it is for whoever
	/// is the owner when it is used, or becomes it.
	person: Option<Uuid> ,
	/// The session that made it, if one did. The link ends with it.
	made_by: Option<Uuid> ,
	hash: SecretHash ,
	ends: Timestamp ,
	used: bool ,
	/// The app's own address where it signs in. Without one it is the host's.
	site: Option<Site> ,
	/// The person's secret, or the keys of the one app, sealed with a key that only the link
	/// has. It is gone once the link is used.
	sealed: Option<String> ,
	/// The owner's signature, if it brings back somebody who has lost every way in.
	#[ serde( default ) ]
	restores: Option<String> ,
	/// The person who made it to help this one, if it is not their own.
	#[ serde( default ) ]
	helper: Option<Uuid> ,
	/// The picture of an icon on a home screen, as a PNG in base64. The icon starts with this
	/// link, and a browser gets both from its manifest, so whoever carries that sees the link.
	#[ serde( default ) ]
	icon: Option<String> ,
}

/// What a browser that can open docs gives along, so that the link does too.
#[ derive( Clone , Debug ) ]
pub( super ) struct OpensDocs {
	/// The link's ID. What is sealed is for it, so the browser chooses it.
	pub id: Uuid ,
	pub sealed: String ,
}

/// Who a new link is for, and what it does beside signing in.
pub( super ) struct For {
	pub person: Option<Uuid> ,
	pub made_by: Option<Uuid> ,
	pub docs: Option<OpensDocs> ,
	pub site: Option<Site> ,
	/// As in [`Record`].
	pub restores: Option<String> ,
	/// As in [`Record`].
	pub helper: Option<Uuid> ,
	/// As in [`Record`].
	pub icon: Option<String> ,
}

/// The largest picture of an icon, in characters of base64.
const LONGEST_ICON: usize = 200_000;

/// A new link, as it is shown to the person.
#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub struct Link {
	pub address: String ,
	pub ends: Timestamp ,
}

impl Link {
	/// What signs in, without the address around it.
	fn secret( &self ) -> &str {
		let ( _ , parts ) = self.address.split_once( "#link=" ).unwrap_or_default();
		parts.split( '&' ).next().unwrap_or_default()
	}
}

impl From<Link> for Json {
	fn from( link: Link ) -> Self {
		Self::object( [ ( "link" , link.address.into() ) , ( "expires_at" , link.ends.into() ) ] )
	}
}

/// The one answer for a link that is used, expired, unknown or wrong.
pub( super ) fn bad_link() -> Failure {
	Failure::not_found( "This link does not work any more. Ask for a new one." )
}

impl People {
	/// Makes a link for the owner, whoever that turns out to be. Every earlier one
	/// that is not used yet stops working.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn owner_link( &self ) -> Result<Link> {
		self.new_link( None , None , None )
	}

	/// Makes a link that signs a browser in at the own address of an app, and nowhere
	/// else. `sealed` is what it opens docs with, for the `id` that the browser chose.
	///
	/// # Errors
	///
	/// `bad_input` if there is a link with this ID, and those of the disk.
	pub fn new_app_link(
		&self ,
		from: SignedIn ,
		site: Site ,
		docs: Option<( Uuid , String )> ,
	) -> Result<Link> {
		let docs = docs.map( |( id , sealed )| OpensDocs { id , sealed } );
		self.new_link( Some( from ) , docs , Some( site ) )
	}

	/// `from` is who makes it, for themselves.
	pub( super ) fn new_link(
		&self ,
		from: Option<SignedIn> ,
		docs: Option<OpensDocs> ,
		site: Option<Site> ,
	) -> Result<Link> {
		let ( person , made_by ) = ( from.map( |from| from.person ) , from.map( |from| from.session ) );
		self.make_link( For {
			person ,
			made_by ,
			docs ,
			site ,
			restores: None ,
			helper: None ,
			icon: None ,
		})
	}

	/// A link that no session made, for someone who is only in a test.
	#[ cfg( test ) ]
	pub( super ) fn link_for( &self , person: Uuid ) -> Link {
		let who = For {
			person: Some( person ) ,
			made_by: None ,
			docs: None ,
			site: None ,
			restores: None ,
			helper: None ,
			icon: None ,
		};
		self.make_link( who ).unwrap()
	}

	/// Makes what an icon on a home screen starts with. The app that it opens can have cookies
	/// of its own, and no link that is pressed ever opens there.
	pub( super ) fn new_icon( &self , call: &Call , input: &Input ) -> Result<Json> {
		let from = call.signed_in()?;
		let picture = input.text( "picture" )?;
		let is_png = picture.len() <= LONGEST_ICON
			&& STANDARD
				.decode( picture )
				.is_ok_and( |bytes| bytes.starts_with( b"\x89PNG\r\n\x1a\n" ) );
		if !is_png {
			return Err( Failure::bad_input( "picture" , "It must be a small PNG." ).into() );
		}
		let ( _ , link ) = self.database.update( |tx| {
			let who = For {
				person: Some( from.person ) ,
				made_by: Some( from.session ) ,
				docs: None ,
				site: call.site.of_app().cloned() ,
				restores: None ,
				helper: None ,
				icon: Some( picture.to_owned() ) ,
			};
			self.write_link( tx , who , self.settings.link_lasts )
		})?;
		Ok( Json::object( [ ( "start" , link.secret().into() ) , ( "expires_at" , link.ends.into() ) ] ) )
	}

	/// The picture of the icon that starts with a link, if that still works at this address.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn icon_of( &self , start: &str , site: &Site ) -> Result<Option<Vec<u8>>> {
		let Some( credential ) = Credential::parse_host( start ) else { return Ok( None ) };
		let found: Option<Record> =
			self.database.view( |tx| tx.get( LINKS , credential.id.as_bytes() ) )?;
		Ok( found
			.filter( |found| {
				credential.matches( &found.hash )
					&& ( self.now )() < found.ends
					&& found.site.as_ref() == site.of_app()
			})
			.and_then( |found| STANDARD.decode( found.icon? ).ok() ) )
	}

	fn make_link( &self , who: For ) -> Result<Link> {
		let lasts = self.settings.link_lasts;
		self.database.update( |tx| self.write_link( tx , who , lasts ) ).map( |( _ , link )| link )
	}

	/// Gives its ID too.
	pub( super ) fn write_link(
		&self ,
		tx: &WriteTx ,
		who: For ,
		lasts: Duration ,
	) -> Result<( Uuid , Link )> {
		let For { person , made_by , docs , site , restores , helper , icon } = who;
		let credential = match &docs {
			Some( docs ) => Credential::with_id( HOST_SCOPE , docs.id ) ,
			None => Credential::new( HOST_SCOPE ) ,
		};
		let sealed = docs.map( |docs| docs.sealed );
		let now = ( self.now )();
		let ends = Timestamp::from_second( ( now + lasts ).as_second() )?;
		let start = site.as_ref().map_or( &self.settings.address , |site| &site.address ).clone();
		let hash = credential.hash();
		let used = false;
		let is_icon = icon.is_some();
		let record =
			Record { person , made_by , hash , ends , used , site , sealed , restores , helper , icon };
		if let Some( session ) = made_by {
			still_signed_in( tx , session )?;
		}
		// Links that are over are of no use to anyone, so they go now.
		for ( place , found ) in tx.all::<Record>( LINKS )? {
			let replaced = person.is_none() && found.person.is_none() && !found.used
				// A browser needs only the newest of these.
				|| is_icon && found.icon.is_some() && found.made_by == made_by;
			if found.ends <= now || replaced {
				tx.delete( LINKS , &place )?;
			}
		}
		if tx.get::<Record>( LINKS , credential.id.as_bytes() )?.is_some() {
			return Err( Failure::bad_input( "id" , "There is already a link with this ID." ).into() );
		}
		tx.put( LINKS , credential.id.as_bytes() , &record )?;
		// Whoever opens it can check with the fingerprint that they talk to this host and
		// not to someone in between. Browsers send nothing that is after the #.
		let address = format!(
			"{start}/_host/sign-in#link={}&host={}" ,
			credential.reveal() ,
			self.keys.connections.public().fingerprint()
		);
		Ok( ( credential.id , Link { address , ends } ) )
	}

	/// Gives the record of a link that works now, and `bad_link` otherwise.
	fn find_link( &self , tx: &Tx , credential: &Credential ) -> Result<Record> {
		let found: Option<Record> = tx.get( LINKS , credential.id.as_bytes() )?;
		let works = |found: &Record| {
			credential.matches( &found.hash ) && !found.used && ( self.now )() < found.ends
		};
		let found = found.filter( works ).ok_or_else( bad_link )?;
		if let Some( id ) = found.person {
			// Whoever made it can have lost the right to since then.
			let is_helped =
				found.helper.map( |helper| self.may_help( tx , helper , id ) ).transpose()?;
			if is_helped == Some( false ) || !has_place( tx , id , &read_person( tx , id )? )? {
				return Err( bad_link().into() );
			}
		}
		Ok( found )
	}

	/// Says what a link would do, and uses nothing up.
	pub( super ) fn look( &self , text: &str , call: &Call ) -> Result<Json> {
		let credential = Credential::parse_host( text ).ok_or_else( bad_link )?;
		self.database.view( |tx| {
			let found = self.find_link( tx , &credential )?;
			// Only the icon itself opens that one.
			if found.icon.is_some() {
				return Err( bad_link().into() );
			}
			// Whoever has a link can paste it at the host's own address, and gets to know
			// where it belongs. At the address of another app it is worth nothing.
			let goes_to = found.site.as_ref().filter( |site| **site != call.site );
			if call.site.app.is_some() && ( goes_to.is_some() || found.site.is_none() ) {
				return Err( bad_link().into() );
			}
			let target = target( tx , &found )?;
			let setup_done = target.as_ref().is_some_and( |( _ , person )| person.setup_done );
			// Nobody is switched if it is the same person.
			let same = target.as_ref().map( |( id , _ )| *id );
			let current = match call.signed_in() {
				Ok( current ) if Some( current.person ) != same => {
					name_of( &read_person( tx , current.person )? )
				}
				_ => None ,
			};
			let mut fields = vec![
				( "kind" , if setup_done { "sign_in" } else { "setup" }.into() ) ,
				( "name" , target.and_then( |( _ , person )| name_of( &person ) ).into() ) ,
				( "signed_in_as" , current.into() ) ,
			];
			if found.sealed.is_some() {
				fields.push( ( "opens_docs" , true.into() ) );
			}
			if found.restores.is_some() {
				fields.push( ( "restores" , true.into() ) );
			}
			if let Some( site ) = goes_to {
				fields.push( ( "address" , site.address.as_str().into() ) );
			}
			Ok( Json::object( fields ) )
		})
	}

	/// Signs in with a link. If there is no owner yet, a link from
	/// `host owner-link` makes one. The session that this browser had ends.
	///
	/// All of it is one transaction, and only one of those runs at a time. So of two
	/// presses one wins, and there is never a second owner.
	pub( super ) fn use_link( &self , text: &str , input: &Input , call: &mut Call ) -> Result<Json> {
		let device = Device::read( input )?;
		let credential = Credential::parse_host( text ).ok_or_else( bad_link )?;
		// Whoever has a device of their own to make a link on has shown more than a link already.
		let asked = self.database.view( |tx| {
			let found = self.find_link( tx , &credential )?;
			if found.site.as_ref() != call.site.of_app() {
				return Err( bad_link().into() );
			}
			// Nobody pressed anything, so somebody else's would change who is here.
			if found.icon.is_some() && call.signed_in().is_ok() {
				return Err( bad_link().into() );
			}
			let is_own = found.made_by.is_some()
				&& found.helper.is_none()
				&& found.restores.is_none()
				&& found.icon.is_none();
			Ok( target( tx , &found )?
				.filter( |_| !is_own )
				.map( |( id , _ )| ( id , found.restores.is_some() ) ) )
		})?;
		match asked {
			Some( ( person , true ) ) => self.ask_codes( person , input )? ,
			Some( ( person , false ) ) => self.ask_second( person , input )? ,
			None => {}
		}
		let ( next , sealed , restores , ( session , cookie ) ) = self.database.update( |tx| {
			let mut found = self.find_link( tx , &credential )?;
			if found.site.as_ref() != call.site.of_app() {
				return Err( bad_link().into() );
			}
			let ( id , person ) = match target( tx , &found )? {
				Some( target ) => target ,
				None => {
					let made = ( Uuid::random() , Person { owner: true , ..Person::default() } );
					tx.put( PEOPLE , made.0.as_bytes() , &made.1 )?;
					made
				}
			};
			found.used = true;
			let sealed = found.sealed.take();
			tx.put( LINKS , credential.id.as_bytes() , &found )?;
			if let Ok( old ) = call.signed_in() {
				end_session( tx , old.session , Way::Leaves )?;
			}
			let restores = found.restores.map( |signature| {
				let ends = u64::try_from( found.ends.as_second() ).unwrap_or_default();
				Json::object( [
					( "person" , id.into() ) ,
					( "signature" , signature.into() ) ,
					( "ends" , ends.into() ) ,
				])
			});
			if restores.is_some() {
				end_all_of( tx , id , Way::Removed )?;
				forget_ways( tx , id )?;
			}
			let by_help = found.helper.is_some()
				|| found.made_by.map_or( Ok( false ) , |session| is_by_help( tx , session ) )?;
			let entry = Entry { device: device.clone() , by_help , ..Entry::new( id , call ) };
			let made = self.new_session( tx , entry )?;
			#[ cfg( feature = "portal" ) ]
			crate::portal::signed_in( tx , credential.id , made.0 )?;
			Ok( ( if person.setup_done { "/" } else { "/_host/setup" } , sealed , restores , made ) )
		})?;
		call.set_cookie = Some( cookie );
		let mut fields = vec![ ( "next" , next.into() ) ];
		let name = if let Some( app ) = call.site.app {
			fields.extend( [ ( "app" , app.into() ) , ( "session" , session.into() ) ] );
			"app_keys"
		} else {
			"owner_key"
		};
		if let Some( sealed ) = sealed {
			fields.push( ( name , sealed.into() ) );
		}
		if let Some( restores ) = restores {
			self.end_page_keys()?;
			fields.push( ( "restores" , restores ) );
		}
		Ok( Json::object( fields ) )
	}
}

/// Ends the links that a session made. Whoever ends a stolen device must not have it
/// come back with one.
pub( super ) fn end_links_of( tx: &WriteTx , session: Uuid ) -> Result<()> {
	end_links( tx , |link| link.made_by == Some( session ) )
}

/// Ends the links of a person that open docs, because what is sealed in them is not the newest
/// any more.
pub( super ) fn end_links_with_docs( tx: &WriteTx , person: Uuid ) -> Result<()> {
	end_links( tx , |link| link.sealed.is_some() && link.person == Some( person ) )
}

/// Ends every link that signs a person in.
pub( super ) fn end_links_for( tx: &WriteTx , person: Uuid ) -> Result<()> {
	end_links( tx , |link| link.person == Some( person ) )
}

/// Ends the links for some addresses.
pub( super ) fn end_links_to( tx: &WriteTx , is_meant: impl Fn( Option<&Site> ) -> bool ) -> Result<()> {
	end_links( tx , |link| is_meant( link.site.as_ref() ) )
}

/// Whether there are any that `end_links_to` would end.
pub( super ) fn has_links_to( tx: &Tx , is_meant: impl Fn( Option<&Site> ) -> bool ) -> Result<bool> {
	Ok( tx.all::<Record>( LINKS )?.iter().any( |( _ , link )| is_meant( link.site.as_ref() ) ) )
}

fn end_links( tx: &WriteTx , is_meant: impl Fn( &Record ) -> bool ) -> Result<()> {
	for ( place , link ) in tx.all::<Record>( LINKS )? {
		if is_meant( &link ) {
			tx.delete( LINKS , &place )?;
		}
	}
	Ok( () )
}

/// Who a link signs in, if there is anyone yet.
fn target( tx: &Tx , link: &Record ) -> Result<Option<( Uuid , Person )>> {
	match link.person {
		Some( id ) => Ok( Some( ( id , read_person( tx , id )? ) ) ) ,
		None => find_owner( tx ) ,
	}
}

/// There is none until setup has asked for it.
fn name_of( person: &Person ) -> Option<String> {
	Some( person.name.clone() ).filter( |name| !name.is_empty() )
}
