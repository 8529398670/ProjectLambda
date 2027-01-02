//! What admins do with the people of an instance: see who is there, give them another role, and
//! help somebody who cannot sign in.

use std::cmp::Reverse;
use std::time::Duration;

use anyhow::{ Context as _ , Result };
use jiff::Timestamp;
use serde::{ Deserialize , Serialize };

use super::invites::read_role;
use super::joining::read_uuid;
use super::leaving::{ any_account , rank_of };
use super::links::For;
use super::roles::Role;
use super::service::check_can_sign_in;
use super::sessions::{ Way , devices_of , end_session , is_by_help , read_help_in , still_signed_in };
use super::{ Account , People , read_person };
use crate::encryption::Uuid;
use crate::json::Json;
use crate::notices::{ self , Notice };
use crate::owner::read_id;
use crate::store::{ ACCOUNTS , LAST_OPENED , PEOPLE , Tx , WriteTx };
use crate::wire::{ Call , Failure , Input , SignedIn };

/// How long a sign-in link works that an admin makes for somebody.
const LINK_LASTS: Duration = Duration::from_secs( 24 * 60 * 60 );

/// How many of these a person is told of at most.
const MOST_HELP: usize = 20;

/// How old the note of the last opening of an app gets before it is written again.
const NOTE_AFTER: jiff::SignedDuration = jiff::SignedDuration::from_mins( 15 );

/// That somebody helped a person to sign in. They see it until they have read it.
#[ derive( Clone , Debug , Serialize , Deserialize ) ]
pub( super ) struct Help {
	by: String ,
	at: Timestamp ,
	/// What it was, if not a link: `reset` for their codes, `unlock` for the wait after wrong ones,
	/// or `added` if a browser that came with such a link got another way in.
	#[ serde( default ) ]
	what: Option<String> ,
}

impl Help {
	pub fn is_after( &self , read: Option<Timestamp> ) -> bool {
		read.is_none_or( |read| self.at > read )
	}

	pub fn to_json( &self ) -> Json {
		Json::object( [
			( "by" , self.by.as_str().into() ) ,
			( "at" , self.at.into() ) ,
			( "what" , self.what.as_deref().unwrap_or( "link" ).into() ) ,
		])
	}
}

/// Somebody who is managed.
pub( super ) struct Found {
	pub id: Uuid ,
	pub account: Account ,
	/// The role of the one who asks.
	pub own: Role ,
}

fn no_member() -> Failure {
	Failure::not_found( "There is no such person here." )
}

impl People {
	/// Finds an account of an instance where the caller manages people.
	pub( super ) fn member_to_see( &self , tx: &Tx , from: Uuid , input: &Input ) -> Result<Found> {
		let id = read_uuid( input , "account" )?;
		let account: Option<Account> = tx.get( ACCOUNTS , id.as_bytes() )?;
		let account = account.ok_or_else( no_member )?;
		if self.role_in( tx , from , account.instance )?.is_none() {
			return Err( no_member().into() );
		}
		let own = self.managing( tx , from , account.instance )?;
		Ok( Found { id , account , own } )
	}

	/// The same for one that the caller may change. Nobody changes themselves.
	pub( super ) fn member_to_change( &self , tx: &Tx , from: Uuid , input: &Input ) -> Result<Found> {
		let found = self.member_to_see( tx , from , input )?;
		if found.account.person == from || !found.own.may_manage( rank_of( tx , &found.account )? ) {
			return Err( Failure::role_too_low().into() );
		}
		if found.account.is_guest() {
			let problem =
				"This is the place of a guest, and goes by the link between the instances.";
			return Err( Failure::not_possible( problem ).into() );
		}
		Ok( found )
	}

	/// The account that an admin asks about, with its instance and what the admin is there.
	pub( crate ) fn whom_to_explain(
		&self ,
		call: &Call ,
		input: &Input ,
	) -> Result<( Uuid , std::sync::Arc<super::Instance> , Role )> {
		let from = call.signed_in()?.person;
		let found = self.database.view( |tx| self.member_to_see( tx , from , input ) )?;
		let instance = self.instance( found.account.instance ).ok_or_else( no_member )?;
		Ok( ( found.id , instance , found.own ) )
	}

	pub( super ) fn change_member(
		&self ,
		call: &Call ,
		input: &Input ,
		change: impl FnOnce( &Tx , Role , &mut Account ) -> Result<()> ,
	) -> Result<()> {
		let from = call.signed_in()?;
		self.database.update( |tx| {
			still_signed_in( tx , from.session )?;
			let Found { id , mut account , own } =
				self.member_to_change( tx , from.person , input )?;
			change( tx , own , &mut account )?;
			tx.put( ACCOUNTS , id.as_bytes() , &account )
		})
	}

	/// Gives somebody another role.
	pub( super ) fn set_role( &self , call: &Call , input: &Input ) -> Result<Json> {
		let role = read_role( Some( input.text( "role" )? ) )?;
		let mut instance = None;
		self.change_member( call , input , |_ , own , account| {
			if !own.may_give( role ) {
				return Err( Failure::role_too_low().into() );
			}
			role.as_str().clone_into( &mut account.role );
			instance = Some( account.instance );
			Ok( () )
		})?;
		// Whoever is no admin any more can open fewer apps.
		instance.map_or( Ok( () ) , |instance| self.end_lost( instance ) )?;
		Ok( Json::Null )
	}

	/// The instances where the caller manages people, with their role there.
	pub( super ) fn managed( &self , call: &Call ) -> Result<Json> {
		let from = call.signed_in()?.person;
		let mut items = Vec::new();
		for id in self.instance_names().into_values() {
			let role = self.database.view( |tx| self.role_in( tx , from , id ) )?;
			let ( Some( instance ) , Some( role ) ) = ( self.instance( id ) , role ) else { continue };
			if role >= Role::Admin {
				let Json::Object( mut shown ) = instance.to_json() else { continue };
				shown.insert( "role".to_owned() , role.as_str().into() );
				items.push( Json::Object( shown ) );
			}
		}
		Ok( Json::object( [ ( "items" , Json::List( items ) ) ] ) )
	}

	/// The same for the host itself.
	pub( crate ) fn managed_by( &self , call: &Call ) -> Result<Vec<( Uuid , Role )>> {
		let from = call.signed_in()?.person;
		self.database.view( |tx| {
			let mut found = Vec::new();
			for id in self.instance_names().into_values() {
				let role = self.role_in( tx , from , id )?.filter( |role| *role >= Role::Admin );
				found.extend( role.map( |role| ( id , role ) ) );
			}
			Ok( found )
		})
	}

	/// Checks that the caller is at least this in an instance.
	pub( crate ) fn check_rank( &self , call: &Call , instance: Uuid , least: Role ) -> Result<()> {
		let from = call.signed_in()?.person;
		let role = self.database.view( |tx| self.managing( tx , from , instance ) )?;
		if role < least { Err( Failure::role_too_low().into() ) } else { Ok( () ) }
	}

	/// The accounts of an instance, with their names.
	pub( crate ) fn accounts_of_instance( &self , instance: Uuid ) -> Result<Vec<( Uuid , String )>> {
		let all = self.database.view( |tx| tx.all::<Account>( ACCOUNTS ) )?.into_iter();
		all.filter( |( _ , account )| account.instance == instance )
			.map( |( place , account )| Ok( ( Uuid::from_slice( &place )? , account.name ) ) )
			.collect()
	}

	/// Lists the people of an instance by their names.
	pub( super ) fn list_members( &self , call: &Call , input: &Input ) -> Result<Json> {
		let ( from , instance ) = ( call.signed_in()?.person , read_uuid( input , "instance" )? );
		self.database.view( |tx| {
			let own = self.managing( tx , from , instance )?;
			let mut all = tx.all::<Account>( ACCOUNTS )?;
			all.retain( |( _ , account )| account.instance == instance );
			all.sort_by_key( |( _ , account )| account.name.to_lowercase() );
			let mut items = Vec::new();
			for ( place , account ) in all {
				let id = Uuid::from_slice( &place )?;
				items.push( Json::Object( self.show_member( tx , id , &account , from , own )? ) );
			}
			Ok( Json::object( [ ( "items" , Json::List( items ) ) , ( "role" , own.as_str().into() ) ] ) )
		})
	}

	fn show_member(
		&self ,
		tx: &Tx ,
		id: Uuid ,
		account: &Account ,
		from: Uuid ,
		own: Role ,
	) -> Result<crate::json::Object> {
		let ( now , person ) = ( ( self.now )() , read_person( tx , account.person )? );
		let used = devices_of( tx , account.person )?.into_iter().map( |( _ , one )| one.used() );
		let is_self = account.person == from;
		let is_guest = account.is_guest();
		let may_change = !is_self && !is_guest && own.may_manage( rank_of( tx , account )? );
		let shown = [
			( "id" , id.into() ) ,
			( "person" , account.person.into() ) ,
			( "name" , account.name.as_str().into() ) ,
			( "role" , account.role.as_str().into() ) ,
			( "ends" , account.ends.map( |day| day.to_string() ).into() ) ,
			( "ends_soon" , account.ends_soon( &person.time_zone , now ).is_some().into() ) ,
			( "is_over" , account.is_over( &person.time_zone , now ).into() ) ,
			( "used_at" , used.max().into() ) ,
			( "is_self" , is_self.into() ) ,
			( "is_owner" , person.owner.into() ) ,
			( "is_service" , person.service.into() ) ,
			( "is_guest" , is_guest.into() ) ,
			( "mirrors" , ( own == Role::Owner ).then_some( person.mirrors ).into() ) ,
			( "may_change" , may_change.into() ) ,
		];
		Ok( shown.into_iter().map( |( name , value )| ( name.to_owned() , value ) ).collect() )
	}

	/// What the page of one person shows, without what the apps know. It gives the instance too, and
	/// the other accounts of the person if it is the owner who looks.
	pub( crate ) fn look_at_member(
		&self ,
		call: &Call ,
		input: &Input ,
	) -> Result<( Uuid , Uuid , Vec<Uuid> , crate::json::Object )> {
		let from = call.signed_in()?.person;
		self.database.view( |tx| {
			let Found { id , account , own } = self.member_to_see( tx , from , input )?;
			let mut shown = self.show_member( tx , id , &account , from , own )?;
			let mut devices = devices_of( tx , account.person )?;
			// Those are for the admins of the place that is theirs.
			devices.retain( |_| !account.is_guest() || own == Role::Owner );
			devices.sort_by_key( |( _ , session )| Reverse( session.used() ) );
			let devices = devices.iter().map( |( id , session )| {
				Json::object( [
					( "id" , ( *id ).into() ) ,
					( "name" , session.name().into() ) ,
					( "used_at" , session.used().into() ) ,
				])
			});
			let maker = match account.invited_by {
				Some( by ) => any_account( tx , by )?.map( |by| by.name ) ,
				None => None ,
			};
			// Admins do not get to know about other instances.
			let mut others = Vec::new();
			if own == Role::Owner {
				let mut all = super::start_over::accounts_of( tx , account.person )?;
				all.sort_by_key( |( other , one )| ( one.made , *other ) );
				let there =
					all.into_iter().filter( |( _ , one )| self.instance( one.instance ).is_some() );
				others.extend( there.map( |( other , _ )| other ).filter( |other| *other != id ) );
			}
			let pick = if own == Role::Owner && !read_person( tx , account.person )?.service {
				self.show_counts( account.instance , account.person )
			} else {
				Json::Null
			};
			let may_help = self.may_help( tx , from , account.person )?;
			let second =
				if may_help { self.show_second_of( tx , account.person )? } else { Json::Null };
			let more = [
				( "second" , second ) ,
				( "joined_at" , account.made.into() ) ,
				( "invited_by" , maker.into() ) ,
				( "devices" , Json::List( devices.collect() ) ) ,
				( "pick" , pick ) ,
				( "may_help" , may_help.into() ) ,
				( "own_role" , own.as_str().into() ) ,
			];
			shown.extend( more.into_iter().map( |( name , value )| ( name.to_owned() , value ) ) );
			Ok( ( account.instance , id , others , shown ) )
		})
	}

	/// What is only in one instance: what somebody is there, their keys for scripts and what runs for
	/// them. It has names and times, and nothing of what is in their docs.
	pub( crate ) fn show_place( &self , id: Uuid ) -> Result<crate::json::Object> {
		let now = ( self.now )();
		let ( account , zone , keys ) = self.database.view( |tx| {
			let account: Account = tx.get( ACCOUNTS , id.as_bytes() )?.ok_or_else( no_member )?;
			let zone = read_person( tx , account.person )?.time_zone;
			Ok( ( account , zone , crate::api_keys::show_for( tx , id , now )? ) )
		})?;
		let instance = self.instance( account.instance ).ok_or_else( no_member )?;
		let ( groups , runs , always ) = instance.database.view( |tx| {
			let groups = crate::lists::groups_with_members( tx )?;
			Ok( ( groups , crate::schedules::show_for( tx , id )? , crate::always::show_for( tx , id )? ) )
		})?;
		let groups = groups.into_iter().filter( |( .. , members )| members.contains( &id ) );
		let groups = groups
			.map( |( group , name , _ )| Json::object( [ ( "id" , group.into() ) , ( "name" , name.into() ) ] ) );
		let shown = [
			( "account" , id.into() ) ,
			( "instance" , instance.to_json() ) ,
			( "role" , account.role.as_str().into() ) ,
			( "ends" , account.ends.map( |day| day.to_string() ).into() ) ,
			( "is_over" , account.is_over( &zone , now ).into() ) ,
			( "groups" , Json::List( groups.collect() ) ) ,
			( "keys" , keys ) ,
			( "schedules" , runs ) ,
			( "always" , always ) ,
			( "use" , self.show_use( &instance , id )? ) ,
		];
		Ok( shown.into_iter().map( |( name , value )| ( name.to_owned() , value ) ).collect() )
	}

	/// Whether somebody may help another one to sign in. That gets into every instance where the
	/// other one is, so they have to manage them in each.
	pub( super ) fn may_help( &self , tx: &Tx , from: Uuid , person: Uuid ) -> Result<bool> {
		if from == person || read_person( tx , person )?.owner {
			return Ok( false );
		}
		let mut is_anywhere = false;
		for ( _ , account ) in tx.all::<Account>( ACCOUNTS )? {
			if account.person != person || account.is_guest() {
				continue;
			}
			is_anywhere = true;
			let own = self.role_in( tx , from , account.instance )?;
			if !own.is_some_and( |own| own.may_manage( Role::read( &account.role ) ) ) {
				return Ok( false );
			}
		}
		Ok( is_anywhere )
	}

	pub( super ) fn member_to_help( &self , tx: &Tx , from: Uuid , input: &Input ) -> Result<Uuid> {
		let person = self.member_to_change( tx , from , input )?.account.person;
		check_can_sign_in( &read_person( tx , person )? )?;
		if !self.may_help( tx , from , person )? {
			let problem =
				"This person is in another instance too, so only the owner can do that.";
			return Err( Failure::not_allowed( problem ).into() );
		}
		Ok( person )
	}

	/// Makes a link that signs somebody in and opens no docs. They are told who made it.
	pub( super ) fn help_link( &self , call: &Call , input: &Input ) -> Result<Json> {
		let from = call.signed_in()?;
		let link = self.database.update( |tx| {
			let id = self.member_to_help( tx , from.person , input )?;
			self.tell_help( tx , id , from.person , "link" )?;
			let who = For {
				person: Some( id ) ,
				made_by: Some( from.session ) ,
				docs: None ,
				site: None ,
				restores: None ,
				helper: Some( from.person ) ,
				icon: None ,
			};
			self.write_link( tx , who , LINK_LASTS )
		})?;
		Ok( link.1.into() )
	}

	/// Notes for a person that somebody helped them, and with what.
	pub( super ) fn tell_help( &self , tx: &WriteTx , id: Uuid , by: Uuid , what: &str ) -> Result<()> {
		let ( by , mut person ) = ( read_person( tx , by )?.name , read_person( tx , id )? );
		let notice = Notice::of_host(
			&format!( "told.{what}" ) ,
			&[ ( "name" , &by ) ] ,
			"/_host/account" ,
			( self.now )() ,
		);
		notices::leave(
			tx ,
			id ,
			&notice.urgent().tagged( format!( "help {what}" ) ) ,
			notices::Way::default() ,
		)?;
		let what = Some( what.to_owned() ).filter( |what| what != "link" );
		// One line is enough for new ways in. Many would push out who made the link.
		person.helped.retain( |help| what.as_deref() != Some( "added" ) || help.what != what );
		person.helped.push( Help { by , at: ( self.now )() , what } );
		let old = person.helped.len().saturating_sub( MOST_HELP );
		person.helped.drain( ..old );
		tx.put( PEOPLE , id.as_bytes() , &person )
	}

	/// Tells a person that a browser got another way in, if it came with the link of somebody else,
	/// and says whether it did. It could be that one, who would so keep a way in.
	pub( super ) fn tell_of_new_way( &self , tx: &WriteTx , from: SignedIn ) -> Result<bool> {
		let is_by_help = is_by_help( tx , from.session )?;
		if is_by_help {
			self.tell_help( tx , from.person , from.person , "added" )?;
		}
		Ok( is_by_help )
	}

	/// The caller has read who made links for them. In a browser that came with such a link it is
	/// only read there, because whoever made the link can be the one who used it.
	pub( super ) fn read_help( &self , call: &Call ) -> Result<()> {
		let from = call.signed_in()?;
		self.database.update( |tx| {
			still_signed_in( tx , from.session )?;
			if read_help_in( tx , from.session , ( self.now )() )? {
				return Ok( () );
			}
			let mut person = read_person( tx , from.person )?;
			person.helped.clear();
			tx.put( PEOPLE , from.person.as_bytes() , &person )
		})
	}

	/// Signs out a device of somebody.
	pub( super ) fn end_device_of( &self , call: &Call , input: &Input ) -> Result<()> {
		let ( from , id ) = ( call.signed_in()? , read_id( input )? );
		self.database.update( |tx| {
			still_signed_in( tx , from.session )?;
			let person = self.member_to_help( tx , from.person , input )?;
			if !devices_of( tx , person )?.iter().any( |( one , _ )| *one == id ) {
				return Err( Failure::not_found( "This device is not signed in any more." ).into() );
			}
			end_session( tx , id , Way::Removed )
		})?;
		self.end_page_keys()
	}

	/// What the account in an input is called, for the activity log.
	pub( crate ) fn name_of_account( &self , input: &Input ) -> Result<String> {
		let Ok( id ) = read_uuid( input , "account" ) else { return Ok( String::new() ) };
		let found = self.database.view( |tx| any_account( tx , id ) )?;
		Ok( found.map( |account| account.name ).unwrap_or_default() )
	}

	/// Notes that an account opened an app.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn note_opened( &self , account: Uuid , app: Uuid ) -> Result<()> {
		let ( now , place ) = ( ( self.now )() , [ account.as_bytes() , app.as_bytes() ].concat() );
		let is_new = |last: Option<Timestamp>| {
			last.is_some_and( |last| now.duration_since( last ) < NOTE_AFTER )
		};
		if is_new( self.database.view( |tx| tx.get( LAST_OPENED , &place ) )? ) {
			return Ok( () );
		}
		self.database.update( |tx: &WriteTx| tx.put( LAST_OPENED , &place , &now ) )
	}

	/// When an account opened each app last.
	pub( crate ) fn opened_by( &self , account: Uuid ) -> Result<Vec<( Uuid , Timestamp )>> {
		let found = self.database.view( |tx| {
			tx.list::<Timestamp>( LAST_OPENED , account.as_bytes() , None , usize::MAX )
		})?;
		let read = |( place , at ): ( Vec<u8> , Timestamp )| {
			let app = place.get( 16.. ).context( "the place of an app" )?;
			Ok( ( Uuid::from_slice( app )? , at ) )
		};
		found.into_iter().map( read ).collect()
	}
}
