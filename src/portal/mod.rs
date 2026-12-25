//! ProjectPortal's contract, version 4, for an app that is packed with it. The portal has one
//! account of its own here with one key, which the owner makes and ends. The key says what this
//! host is and who is in it, and signs the owner in if the owner allows that. It opens no docs.
//!
//! Only the feature `portal` compiles any of this, and the main host is never built with it.

mod contract;

use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use jiff::{ SignedDuration , Timestamp };
use serde::{ Deserialize , Serialize };

pub use self::contract::Asked;
pub( crate ) use self::contract::refused;
use crate::encryption::{ SecretHash , Uuid };
use crate::json::Json;
use crate::keys::Credential;
use crate::people::{ People , portal as their };
use crate::store::{ PORTAL , Tx , WriteTx };
use crate::wire::{ Call , Failure , Input , Kind , Registry , Verb };

const SCOPE: &str = "portal";
/// The only record of its bucket.
const KEY: &[ u8 ] = b"key";
const MOST_DAYS: u64 = 365;
/// The contract lets a link for the owner work no longer than this.
const LINK_LASTS: Duration = Duration::from_mins( 15 );

/// What the owner does with it, for the activity log.
#[ cfg( test ) ]
pub( crate ) const NOTED: [ &str; 3 ] = [ "portal.connect" , "portal.disconnect" , "portal.let_in" ];

/// The key of the portal, and what came from it and ends with it.
#[ derive( Clone , Debug , Serialize , Deserialize ) ]
struct Record {
	id: Uuid ,
	hash: SecretHash ,
	made: Timestamp ,
	ends: Timestamp ,
	/// Whether it can sign the owner in.
	lets_in: bool ,
	/// The links it made that nobody has used.
	links: Vec<Uuid> ,
	/// The sessions that began with one of them.
	sessions: Vec<Uuid> ,
}

/// Answers the portal, and the owner's screen about it.
pub struct Portal {
	people: Arc<People> ,
}

impl Portal {
	#[ must_use ]
	pub fn new( people: Arc<People> ) -> Arc<Self> {
		Arc::new( Self { people } )
	}

	/// Adds the verbs of the owner's screen.
	pub fn register( self: &Arc<Self> , registry: &mut Registry ) {
		type Do = fn( &Portal , &Input , Uuid ) -> Result<Json>;
		let verbs: [ ( &str , bool , Do ); 4 ] = [
			( "portal.connect" , true , |portal , input , from| {
				let days = input.optional_number( "days" )?.unwrap_or( MOST_DAYS );
				let lets_in = is_on( input , "lets_in" )?;
				let wrong = |problem: &str| Failure::bad_input( "days" , problem );
				let key = portal.connect( days , lets_in , Some( from ) )?.map_err( wrong )?;
				Ok( Json::object( [ ( "key" , key.into() ) ] ) )
			} ) ,
			( "portal.disconnect" , true , |portal , _ , from| {
				portal.disconnect( from ).map( |()| Json::Null )
			} ) ,
			( "portal.let_in" , true , |portal , input , _| {
				portal.let_in( is_on( input , "on" )? ).map( |()| Json::Null )
			} ) ,
			( "portal.show" , false , |portal , _ , _| portal.show() ) ,
		];
		for ( name , changes , run ) in verbs {
			let portal = Arc::clone( self );
			let verb = Verb { name , callers: &[ Kind::Session ] , changes , before_setup: false };
			registry.add( verb , move |call: &mut Call , input: &Input| {
				let from = call.signed_in()?;
				if !portal.people.is_owner( from.person )? {
					return Err( Failure::not_allowed( "Only the owner can do this." ).into() );
				}
				let answer = run( &portal , input , from.session )?;
				if changes {
					portal.people.note( call , name , "" )?;
				}
				Ok( answer )
			} );
		}
	}

	/// Makes a new key for the portal, which takes the place of the one before, and gives it or
	/// says what is wrong. The session `from` goes on, also if it came from the old one.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn connect(
		&self ,
		days: u64 ,
		lets_in: bool ,
		from: Option<Uuid> ,
	) -> Result<Result<String , &'static str>> {
		if !( 1..=MOST_DAYS ).contains( &days ) {
			return Ok( Err( "A key works for 1 to 365 days." ) );
		}
		if self.people.owner_name()?.is_none() {
			return Ok( Err( "This host is not set up yet. Do that first." ) );
		}
		let ( credential , now ) = ( Credential::new( SCOPE ) , Timestamp::now() );
		let lasts = SignedDuration::from_hours( 24 * i64::try_from( days )? );
		let record = Record {
			id: credential.id ,
			hash: credential.hash() ,
			made: now ,
			ends: Timestamp::from_second( ( now + lasts ).as_second() )? ,
			lets_in ,
			links: Vec::new() ,
			sessions: Vec::new() ,
		};
		self.people.database().update( |tx| {
			end( tx , from )?;
			tx.put( PORTAL , KEY , &record )
		} )?;
		self.people.end_page_keys()?;
		Ok( Ok( credential.reveal() ) )
	}

	fn disconnect( &self , from: Uuid ) -> Result<()> {
		self.people.database().update( |tx| end( tx , Some( from ) ) )?;
		self.people.end_page_keys()
	}

	fn let_in( &self , is_on: bool ) -> Result<()> {
		self.people.database().update( |tx| {
			let gone = || Failure::not_found( "The portal is not connected any more." );
			let mut record = read( tx )?.ok_or_else( gone )?;
			record.lets_in = is_on;
			if !is_on {
				their::end_all_of( tx , &record.links , &[] )?;
				record.links.clear();
			}
			tx.put( PORTAL , KEY , &record )
		} )
	}

	fn show( &self ) -> Result<Json> {
		let record = self.people.database().view( read )?;
		Ok( Json::object( [
			( "made" , record.as_ref().map( |record| record.made ).into() ) ,
			( "ends" , record.as_ref().map( |record| record.ends ).into() ) ,
			( "lets_in" , record.is_some_and( |record| record.lets_in ).into() ) ,
		] ) )
	}

	/// Finds what a key belongs to, if it still works.
	fn find( tx: &Tx , key: &str ) -> Result<Option<Record>> {
		let Some( credential ) = Credential::parse( key ) else { return Ok( None ) };
		Ok( read( tx )?.filter( |record| {
			credential.scope == SCOPE
				&& credential.id == record.id
				&& credential.matches( &record.hash )
				&& Timestamp::now() < record.ends
		} ) )
	}
}

fn is_on( input: &Input , name: &str ) -> Result<bool , Failure> {
	match input.value( name ) {
		None => Ok( false ) ,
		Some( Json::Bool( is_on ) ) => Ok( *is_on ) ,
		Some( _ ) => Err( Failure::bad_input( name , &format!( "{name} must be true or false." ) ) ) ,
	}
}

fn read( tx: &Tx ) -> Result<Option<Record>> {
	tx.get( PORTAL , KEY )
}

/// Ends the key and everything that came from it. The session `but` goes on: it is the one that
/// asks for this.
pub( crate ) fn end( tx: &WriteTx , but: Option<Uuid> ) -> Result<()> {
	let Some( mut record ) = read( tx )? else { return Ok( () ) };
	tx.delete( PORTAL , KEY )?;
	record.sessions.retain( |session| Some( *session ) != but );
	their::end_all_of( tx , &record.links , &record.sessions )
}

/// Remembers a session that began with a link of the portal.
pub( crate ) fn signed_in( tx: &WriteTx , link: Uuid , session: Uuid ) -> Result<()> {
	let Some( mut record ) = read( tx )? else { return Ok( () ) };
	let Some( at ) = record.links.iter().position( |one| *one == link ) else { return Ok( () ) };
	record.links.remove( at );
	record.sessions.push( session );
	tx.put( PORTAL , KEY , &record )
}
