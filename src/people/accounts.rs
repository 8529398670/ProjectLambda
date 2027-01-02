//! Who a person is in an instance, and what they can be given there.

use std::collections::BTreeSet;
use std::sync::Arc;

use anyhow::{ Context as _ , Result };
use jiff::Timestamp;
use jiff::tz::TimeZone;

use super::holders::not_the_owner;
use super::leaving::{ Gone , any_account , rank_of };
use super::roles::Role;
use super::sessions::{ Session , still_signed_in };
use super::verbs::read_name;
use super::{ Account , Instance , People , ROLE_OWNER , SignedText , read_person };
use crate::encryption::{ Uuid , page_file_secret , read_page_file_secret };
use crate::json::Json;
use crate::keys::CallKey;
use crate::lists;
use crate::owner::{ self , AccountKeys , Whose , read_id };
use crate::store::{ ACCOUNT_PUBLIC , ACCOUNTS , GONE_ACCOUNTS , PEOPLE , SESSIONS , Tx };
use crate::wire::{ Call , Failure , Input , Reach , Site };

/// Somebody else in an instance.
pub( crate ) struct Other {
	pub id: Uuid ,
	pub name: String ,
	/// Every account of the owner has the owner's.
	pub role: Role ,
	/// That of the newest key, if there is one.
	pub key_number: Option<u64> ,
	pub is_gone: bool ,
}

/// A person as an instance sees them.
#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub struct Member {
	/// The account, and not the person.
	pub id: Uuid ,
	pub instance: Uuid ,
	pub name: String ,
	pub role: String ,
	/// By its IANA name, or empty if no browser has said it yet.
	pub time_zone: String ,
	/// Whether their end date there has come.
	pub is_over: bool ,
	/// The account at home that it is for, if it is the place of a guest.
	pub stands_for: Option<Uuid> ,
}

impl Member {
	/// Somebody who came with a link. Nothing is known of them.
	pub( crate ) fn visitor( instance: Uuid , link: Uuid ) -> Self {
		let ( name , time_zone ) = ( String::new() , String::new() );
		Self {
			id: link ,
			instance ,
			name ,
			role: "visitor".to_owned() ,
			time_zone ,
			is_over: false ,
			stands_for: None ,
		}
	}

	/// Whoever sent something to a webhook. A lambda hears that it is one, and not who owns it.
	pub( crate ) fn hook( &self , hook: Uuid ) -> Self {
		let ( name , time_zone ) = ( String::new() , String::new() );
		let instance = self.instance;
		Self {
			id: hook ,
			instance ,
			name ,
			role: "webhook".to_owned() ,
			time_zone ,
			is_over: self.is_over ,
			stands_for: None ,
		}
	}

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
	/// Every account of a person, except in instances that were removed. They are by the name of
	/// the instance, and the oldest one comes first there.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn accounts_of( &self , person: Uuid ) -> Result<Vec<Member>> {
		let mut found = self.database.view( |tx| {
			let mut found = Vec::new();
			for ( place , account ) in tx.all::<Account>( ACCOUNTS )? {
				if account.person != person {
					continue;
				}
				let Some( instance ) = self.instance( account.instance ) else { continue };
				let time_zone = read_person( tx , person )?.time_zone;
				let is_over = account.is_over( &time_zone , ( self.now )() );
				let stands_for = account.guest_of();
				let Account { name , role , made , .. } = account;
				let id = Uuid::from_slice( &place )?;
				let instance_id = instance.id;
				let member = Member {
					id ,
					instance: instance_id ,
					name ,
					role ,
					time_zone ,
					is_over ,
					stands_for ,
				};
				found.push( ( ( instance.name().to_lowercase() , made , id.0 ) , member ) );
			}
			Ok( found )
		})?;
		found.sort_by( |( one , _ ) , ( other , _ )| one.cmp( other ) );
		Ok( found.into_iter().map( |( _ , member )| member ).collect() )
	}

	/// Finds the account of a person in an instance: the one that is asked for, or else the first.
	/// Only the owner can have several there.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn member(
		&self ,
		person: Uuid ,
		instance: Uuid ,
		account: Option<Uuid> ,
	) -> Result<Option<Member>> {
		let all = self.accounts_of( person )?.into_iter();
		Ok( all
			.filter( |member| member.instance == instance )
			.find( |member| account.is_none_or( |account| account == member.id ) ) )
	}

	/// Every account that somebody has now, with its name and its instance.
	pub( crate ) fn all_places( &self ) -> Result<Vec<( Uuid , String , Arc<Instance> )>> {
		let mut found = Vec::new();
		for ( place , one ) in self.database.view( |tx| tx.all::<Account>( ACCOUNTS ) )? {
			// Nothing is moved or merged by the place of a guest.
			if one.is_guest() {
				continue;
			}
			if let Some( instance ) = self.instance( one.instance ).filter( |one| !one.is_test ) {
				found.push( ( Uuid::from_slice( &place )? , one.name , instance ) );
			}
		}
		found.sort_by( |one , other| ( one.2.name() , &one.1 ).cmp( &( other.2.name() , &other.1 ) ) );
		Ok( found )
	}

	/// The first account that the owner has in an instance, if there are both.
	pub( crate ) fn first_of_owner( &self , instance: Uuid ) -> Result<Option<Uuid>> {
		let owner = self.database.view( super::find_owner )?;
		let member = owner.map( |( owner , _ )| self.member( owner , instance , None ) );
		Ok( member.transpose()?.flatten().map( |member| member.id ) )
	}

	/// What the shell shows of one's own accounts.
	pub( crate ) fn show_account( &self , member: &Member ) -> Json {
		Json::object( [
			( "id" , member.id.into() ) ,
			( "name" , member.name.as_str().into() ) ,
			( "role" , member.role.as_str().into() ) ,
			( "is_over" , member.is_over.into() ) ,
			( "stands_for" , member.stands_for.into() ) ,
			( "instance" , self.instance( member.instance ).map( |one| one.to_json() ).into() ) ,
		])
	}

	/// Makes another account of the owner, with the keys that their browser made for it.
	pub( super ) fn make_account( &self , call: &Call , input: &Input ) -> Result<Json> {
		let person = call.signed_in()?.person;
		if !self.is_owner( person )? {
			return Err( not_the_owner().into() );
		}
		let name = read_name( input , "name" )?;
		let id = read_id( input )?;
		let wrong = || Failure::not_found( "There is no such instance." );
		let instance: Uuid = input.text( "instance" )?.parse().map_err( |_| wrong() )?;
		let instance = self.instance( instance ).filter( |one| !one.is_test ).ok_or_else( wrong )?;
		let role = match input.optional_text( "role" )? {
			None => Role::Owner ,
			Some( word ) => {
				let role = Role::read( word );
				if role.as_str() != word {
					return Err( Failure::bad_input( "role" , "There is no such role." ).into() );
				}
				role
			}
		};
		self.database.update( |tx| {
			still_signed_in( tx , call.signed_in()?.session )?;
			if any_account( tx , id )?.is_some() {
				return Err(
					Failure::bad_input( "id" , "There is an account with this ID." ).into()
				);
			}
			let public = owner::add_account( tx , Whose::Owner , input )?;
			let role = role.as_str().to_owned();
			let public = public
				.map( |( number , text , signature )| ( number , SignedText { text , signature } ) );
			if let Some( ( number , public ) ) = &public {
				tx.put( ACCOUNT_PUBLIC , &owner::place_of( id , *number ) , public )?;
			}
			let public = public.map( |( _ , public )| public );
			let made = Some( ( self.now )() );
			let own = Account::new( person , instance.id , name , role );
			let account = Account { public , made , ..own };
			tx.put( ACCOUNTS , id.as_bytes() , &account )
		})?;
		Ok( Json::object( [ ( "id" , id.into() ) ] ) )
	}

	/// Lists one's own accounts, and which was used last in this browser.
	pub( super ) fn list_accounts( &self , call: &Call ) -> Result<Json> {
		let from = call.signed_in()?;
		let all = self.accounts_of( from.person )?;
		let last = self.last_accounts( from.session , None )?;
		let last = last.into_iter().find( |id| all.iter().any( |one| one.id == *id ) );
		let items = all.iter().map( |one| self.show_account( one ) ).collect();
		Ok( Json::object( [ ( "items" , Json::List( items ) ) , ( "last" , last.into() ) ] ) )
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
		if reach.visit.is_some() {
			return Ok( Member::visitor( reach.instance , reach.account ) );
		}
		let member = self.member_in( reach.account )?;
		Ok( match reach.alone {
			Some( alone ) if alone.is_hook => member.hook( alone.id ) ,
			_ => member ,
		})
	}

	/// Whether something is the ID of an account, also of one that was removed.
	pub( crate ) fn is_account( &self , id: Uuid ) -> Result<bool> {
		self.database.view( |tx| Ok( any_account( tx , id )?.is_some() ) )
	}

	/// The same by the account.
	pub( crate ) fn member_in( &self , id: Uuid ) -> Result<Member> {
		self.database.view( |tx| {
			let account: Account = tx
				.get( ACCOUNTS , id.as_bytes() )?
				.context( "a key is for an account that does not exist" )?;
			let time_zone = read_person( tx , account.person )?.time_zone;
			let is_over = account.is_over( &time_zone , ( self.now )() );
			let stands_for = account.guest_of();
			let Account { name , role , instance , .. } = account;
			Ok( Member { id , instance , name , role , time_zone , is_over , stands_for } )
		})
	}

	/// The person who hears what an account is told. There is none for one that is gone, one whose
	/// end date has come, and a service account.
	pub( crate ) fn who_hears( &self , tx: &Tx , account: Uuid ) -> Result<Option<Uuid>> {
		let Some( account ) = tx.get::<Account>( ACCOUNTS , account.as_bytes() )? else {
			return Ok( None );
		};
		let person = read_person( tx , account.person )?;
		let is_over = account.is_over( &person.time_zone , ( self.now )() );
		Ok( ( !is_over && !person.service ).then_some( account.person ) )
	}

	/// Everybody who is at least this in an instance and can hear of it. The owner always is.
	pub( crate ) fn who_manages(
		&self ,
		tx: &Tx ,
		instance: Uuid ,
		least: Role ,
	) -> Result<BTreeSet<Uuid>> {
		let mut found = BTreeSet::new();
		for ( place , person ) in tx.all::<super::Person>( PEOPLE )? {
			if person.owner {
				found.insert( Uuid::from_slice( &place )? );
			}
		}
		for ( place , account ) in tx.all::<Account>( ACCOUNTS )? {
			if account.instance == instance && rank_of( tx , &account )? >= least {
				found.extend( self.who_hears( tx , Uuid::from_slice( &place )? )? );
			}
		}
		Ok( found )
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

	/// Everybody who has an account in an instance, and with `gone` also those who were removed. An
	/// account that was merged into another one is called what that one is.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub( crate ) fn others_in( &self , instance: Uuid , gone: bool ) -> Result<Vec<Other>> {
		let mut found = self.database.view( |tx| {
			let read = |place: &[ u8 ] , account: Account , is_gone| {
				let role = rank_of( tx , &account )?;
				let keys = account.public.map( |public| AccountKeys::read( &public.text ) );
				anyhow::Ok( Other {
					id: Uuid::from_slice( place )? ,
					name: account.name ,
					role ,
					key_number: keys.transpose()?.map( |keys| keys.number ) ,
					is_gone ,
				})
			};
			let mut found = Vec::new();
			for ( place , account ) in tx.all::<Account>( ACCOUNTS )? {
				if account.instance == instance {
					found.push( read( &place , account , false )? );
				}
			}
			if gone {
				for ( place , one ) in tx.all::<Gone>( GONE_ACCOUNTS )? {
					if one.account.instance == instance {
						found.push( read( &place , one.account , true )? );
					}
				}
			}
			anyhow::Ok( found )
		})?;
		if let Some( there ) = self.instance( instance ).filter( |_| gone ) {
			for ( id , into ) in there.database.view( lists::merged )? {
				let name = found.iter().find( |one| one.id == into ).map( |one| one.name.clone() );
				if let ( Some( name ) , Some( one ) ) =
					( name , found.iter_mut().find( |one| one.id == id ) )
				{
					( one.name , one.is_gone ) = ( name , false );
				}
			}
		}
		Ok( found )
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
			})?;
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

	/// Lets the key of an always-on lambda work until then.
	pub( crate ) fn renew_call_key( &self , id: Uuid , ends: Timestamp ) {
		self.call_keys.renew( id , ends );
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
