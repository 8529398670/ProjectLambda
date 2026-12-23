use anyhow::Result;
use jiff::Timestamp;
use serde::{ Deserialize , Serialize };

use super::device::Device;
use super::sessions::end_session;
use super::{ People , Person , find_owner , read_person };
use crate::encryption::{ SecretHash , Uuid };
use crate::json::Json;
use crate::keys::{ Credential , HOST_SCOPE };
use crate::store::{ LINKS , PEOPLE , Tx , WriteTx };
use crate::wire::{ Call , Failure };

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
	/// The owner secret, sealed with a key that only the link has. It is gone once the
	/// link is used.
	owner_key: Option<String> ,
}

/// What a browser that can open docs gives along, so that the link does too.
#[ derive( Clone , Debug ) ]
pub( super ) struct OpensDocs {
	/// The link's ID. The secret is sealed for it, so the browser chooses it.
	pub id: Uuid ,
	pub owner_key: String ,
}

/// A new link, as it is shown to the person.
#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub struct Link {
	pub address: String ,
	pub ends: Timestamp ,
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

	pub( super ) fn new_link(
		&self ,
		person: Option<Uuid> ,
		made_by: Option<Uuid> ,
		docs: Option<OpensDocs> ,
	) -> Result<Link> {
		let credential = match &docs {
			Some( docs ) => Credential::with_id( HOST_SCOPE , docs.id ) ,
			None => Credential::new( HOST_SCOPE ) ,
		};
		let owner_key = docs.map( |docs| docs.owner_key );
		let now = ( self.now )();
		let ends = Timestamp::from_second( ( now + self.settings.link_lasts ).as_second() )?;
		let record =
			Record { person , made_by , hash: credential.hash() , ends , used: false , owner_key };
		self.database.update( |tx| {
			// Links that are over are of no use to anyone, so they go now.
			for ( place , found ) in tx.all::<Record>( LINKS )? {
				let replaced = person.is_none() && found.person.is_none() && !found.used;
				if found.ends <= now || replaced {
					tx.delete( LINKS , &place )?;
				}
			}
			if tx.get::<Record>( LINKS , credential.id.as_bytes() )?.is_some() {
				return Err(
					Failure::bad_input( "id" , "There is already a link with this ID." ).into()
				);
			}
			tx.put( LINKS , credential.id.as_bytes() , &record )
		} )?;
		// Whoever opens it can check with the fingerprint that they talk to this host and
		// not to someone in between. Browsers send nothing that is after the #.
		let address = format!(
			"{}/_host/sign-in#link={}&host={}" ,
			self.settings.address ,
			credential.reveal() ,
			self.keys.connections.public().fingerprint()
		);
		Ok( Link { address , ends } )
	}

	/// Gives the record of a link that works now, and `bad_link` otherwise.
	fn find_link( &self , tx: &Tx , credential: &Credential ) -> Result<Record> {
		let found: Option<Record> = tx.get( LINKS , credential.id.as_bytes() )?;
		let works = |found: &Record| {
			credential.matches( &found.hash ) && !found.used && ( self.now )() < found.ends
		};
		Ok( found.filter( works ).ok_or_else( bad_link )? )
	}

	/// Says what a link would do, and uses nothing up.
	pub( super ) fn look( &self , text: &str , call: &Call ) -> Result<Json> {
		let credential = Credential::parse_host( text ).ok_or_else( bad_link )?;
		self.database.view( |tx| {
			let found = self.find_link( tx , &credential )?;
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
			if found.owner_key.is_some() {
				fields.push( ( "opens_docs" , true.into() ) );
			}
			Ok( Json::object( fields ) )
		} )
	}

	/// Signs in with a link. If there is no owner yet, a link from
	/// `host owner-link` makes one. The session that this browser had ends.
	///
	/// All of it is one transaction, and only one of those runs at a time. So of two
	/// presses one wins, and there is never a second owner.
	pub( super ) fn use_link(
		&self ,
		text: &str ,
		device: Option<&Device> ,
		call: &mut Call ,
	) -> Result<Json> {
		let credential = Credential::parse_host( text ).ok_or_else( bad_link )?;
		let ( next , owner_key , cookie ) = self.database.update( |tx| {
			let mut found = self.find_link( tx , &credential )?;
			let ( id , person ) = match target( tx , &found )? {
				Some( target ) => target ,
				None => {
					let made = ( Uuid::random() , Person { owner: true , ..Person::default() } );
					tx.put( PEOPLE , made.0.as_bytes() , &made.1 )?;
					made
				}
			};
			found.used = true;
			let owner_key = found.owner_key.take();
			tx.put( LINKS , credential.id.as_bytes() , &found )?;
			if let Ok( old ) = call.signed_in() {
				end_session( tx , old.session )?;
			}
			let cookie = self.new_session( tx , id , &call.browser , device.cloned() , None )?;
			Ok( ( if person.setup_done { "/" } else { "/_host/setup" } , owner_key , cookie ) )
		} )?;
		call.set_cookie = Some( cookie );
		let mut fields = vec![ ( "next" , next.into() ) ];
		if let Some( key ) = owner_key {
			fields.push( ( "owner_key" , key.into() ) );
		}
		Ok( Json::object( fields ) )
	}
}

/// Ends the links that a session made. Whoever ends a stolen device must not have it
/// come back with one.
pub( super ) fn end_links_of( tx: &WriteTx , session: Uuid ) -> Result<()> {
	end_links( tx , |link| link.made_by == Some( session ) )
}

/// Ends the links that open docs, because the owner secret in them is not the one any
/// more.
pub( super ) fn end_links_with_docs( tx: &WriteTx ) -> Result<()> {
	end_links( tx , |link| link.owner_key.is_some() )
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
