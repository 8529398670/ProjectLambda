//! Who a person is in an instance, and what they can be given there.

use anyhow::{ Context as _ , Result };
use jiff::Timestamp;
use jiff::tz::TimeZone;

use super::sessions::Session;
use super::{ Account , People , ROLE_OWNER , read_person };
use crate::encryption::{ Uuid , page_file_secret , read_page_file_secret };
use crate::json::Json;
use crate::keys::CallKey;
use crate::owner::AccountKeys;
use crate::store::{ ACCOUNTS , PEOPLE , SESSIONS };
use crate::wire::{ Call , Failure , Reach , Site };

/// A person as an instance sees them.
#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub struct Member {
	/// The account, and not the person.
	pub id: Uuid ,
	pub name: String ,
	pub role: String ,
	/// By its IANA name, or empty if no browser has said it yet.
	pub time_zone: String ,
}

impl Member {
	/// Whether it is the owner of the host. No limits are for them.
	pub( crate ) fn is_owner( &self ) -> bool {
		self.role == ROLE_OWNER
	}

	/// How every caller sees them.
	pub( crate ) fn fields( self ) -> [ ( &'static str , Json ); 4 ] {
		[
			( "id" , self.id.into() ) ,
			( "name" , self.name.into() ) ,
			( "role" , self.role.into() ) ,
			( "time_zone" , Some( self.time_zone ).filter( |zone| !zone.is_empty() ).into() ) ,
		]
	}
}

impl People {
	/// Finds the account of a person in an instance.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn member( &self , person: Uuid , instance: Uuid ) -> Result<Option<Member>> {
		self.database.view( |tx| {
			for ( place , account ) in tx.all::<Account>( ACCOUNTS )? {
				if account.person == person && account.instance == instance {
					let time_zone = read_person( tx , person )?.time_zone;
					let Account { name , role , .. } = account;
					let id = Uuid::from_slice( &place )?;
					return Ok( Some( Member { id , name , role , time_zone } ) );
				}
			}
			Ok( None )
		} )
	}

	/// Whether a person is the owner of the host.
	///
	/// # Errors
	///
	/// Those of the disk, or that there is no such person.
	pub fn is_owner( &self , person: Uuid ) -> Result<bool> {
		self.database.view( |tx| Ok( read_person( tx , person )?.owner ) )
	}

	/// Finds the account that a key acts for.
	///
	/// # Errors
	///
	/// Those of the disk, or that there is no such account.
	pub fn member_of( &self , reach: &Reach ) -> Result<Member> {
		self.database.view( |tx| {
			let account: Account = tx
				.get( ACCOUNTS , reach.account.as_bytes() )?
				.context( "a key is for an account that does not exist" )?;
			let time_zone = read_person( tx , account.person )?.time_zone;
			Ok( Member { id: reach.account , name: account.name , role: account.role , time_zone } )
		} )
	}

	/// Gives the public halves of an account's newest key. There are none if its owner
	/// has no owner key.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn account_keys( &self , account: Uuid ) -> Result<Option<AccountKeys>> {
		let found: Option<Account> =
			self.database.view( |tx| tx.get( ACCOUNTS , account.as_bytes() ) )?;
		let public = found.and_then( |account| account.public );
		public.map( |public| AccountKeys::read( &public.text ) ).transpose()
	}

	/// Answers `people.me` for the account that a key acts for.
	pub( super ) fn me_in_instance( &self , call: &Call ) -> Result<Json> {
		let reach = call.reach()?;
		let instance = self.instance( reach.instance ).ok_or_else( Failure::key_expired )?;
		let [ id , name , role , time_zone ] = self.member_of( reach )?.fields();
		Ok( Json::object( [ id , name , role , time_zone , ( "instance" , instance.to_json() ) ] ) )
	}

	/// Saves the time zone that a browser says it has, and gives it as the list of
	/// time zones writes it. A wrong one is ignored.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn save_time_zone( &self , person: Uuid , name: &str ) -> Result<Option<String>> {
		let zone = TimeZone::get( name ).ok();
		let Some( name ) = zone.as_ref().and_then( TimeZone::iana_name ) else { return Ok( None ) };
		if self.database.view( |tx| read_person( tx , person ) )?.time_zone != name {
			self.database.update( |tx| {
				let mut found = read_person( tx , person )?;
				name.clone_into( &mut found.time_zone );
				tx.put( PEOPLE , person.as_bytes() , &found )
			} )?;
		}
		Ok( Some( name.to_owned() ) )
	}

	/// Whose session it is, if it has not ended and is for this address.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn person_at( &self , session: Uuid , site: &Site ) -> Result<Option<Uuid>> {
		let found: Option<Session> =
			self.database.view( |tx| tx.get( SESSIONS , session.as_bytes() ) )?;
		Ok( found.filter( |session| session.is_at( site ) ).map( |session| session.person ) )
	}

	/// Whose session it is, if it has not ended.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub( super ) fn person_of( &self , session: Uuid ) -> Result<Option<Uuid>> {
		let found: Option<Session> =
			self.database.view( |tx| tx.get( SESSIONS , session.as_bytes() ) )?;
		Ok( found.map( |session| session.person ) )
	}

	/// Makes a key for one page in one session, and says when it ends.
	#[ must_use ]
	pub fn new_page_key( &self , session: Uuid , reach: Reach ) -> ( String , Timestamp ) {
		self.page_keys.add( session , reach , ( self.now )() )
	}

	/// Makes a key for one call of a lambda.
	#[ must_use ]
	pub fn new_call_key( &self , sandbox: Uuid , reach: Reach ) -> CallKey {
		self.call_keys.add( sandbox , reach )
	}

	/// The part of an address that opens the files of one version of a page in one session.
	#[ must_use ]
	pub fn page_file_secret( &self , session: Uuid , page: Uuid , version: Uuid ) -> String {
		page_file_secret( &self.keys.page_files , session , page , version )
	}

	/// Gives the session, the page and the version of such a secret, if the host made it. The
	/// session can have ended.
	#[ must_use ]
	pub fn read_page_file_secret( &self , secret: &str ) -> Option<[ Uuid; 3 ]> {
		read_page_file_secret( &self.keys.page_files , secret )
	}
}
