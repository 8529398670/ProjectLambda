//! What admins do that needs more than the list of people: a person's page with their apps, what a
//! removed person leaves behind, who can open an app, and what needs an admin. Each verb asks who
//! manages the instance, and not whether it is the owner.

use std::collections::{ BTreeMap , BTreeSet };

use anyhow::Result;
use jiff::Timestamp;

use super::{ Manage , id_in , optional_id };
use crate::docs::{ Docs , Goes , LeftIn };
use crate::encryption::Uuid;
use crate::json::Json;
use crate::lists;
use crate::notices::{ Notice , Thing };
use crate::people::{ Instance , Member , Other , Rank };
use crate::wire::{ Call , Failure , Input };

/// From how full it is somebody's storage is worth a line, in percent.
const NEARLY_FULL: u64 = 90;

impl Manage {
	/// The table of everyone whom the caller manages.
	pub( super ) fn everyone( &self , call: &Call , input: &Input ) -> Result<Json> {
		self.people().list_everyone( call , input , &|member , app| self.opens( member , app ) )
	}

	fn opens( &self , member: &Member , app: Uuid ) -> Result<bool> {
		let is_there = !member.is_over && self.apps().is_in( app , member.instance );
		Ok( is_there && self.people().may_open( member , app )? )
	}

	/// Who one change for many would reach.
	pub( super ) fn preview_many( &self , call: &Call , input: &Input ) -> Result<Json> {
		let has_app = |app , instance| self.apps().is_in( app , instance );
		let opens = |member: &Member , app| self.opens( member , app );
		self.people().preview_many( call , input , &opens , &has_app )
	}

	/// Does it.
	pub( super ) fn do_many( &self , call: &Call , input: &Input ) -> Result<Json> {
		let has_app = |app , instance| self.apps().is_in( app , instance );
		let opens = |member: &Member , app| self.opens( member , app );
		let ( gone , answer ) = self.people().do_many( call , input , &opens , &has_app )?;
		let left = self.after_removing( gone )?;
		let Json::Object( mut answer ) = answer else { return Ok( answer ) };
		answer.insert( "left".to_owned() , left.into() );
		Ok( Json::Object( answer ) )
	}

	/// The page of one person. The owner gets every instance that the person is in.
	pub( super ) fn look_at_member( &self , call: &Call , input: &Input ) -> Result<Json> {
		let ( _ , account , others , mut shown ) = self.people().look_at_member( call , input )?;
		let mut places = Vec::new();
		for other in others {
			places.push( Json::Object( self.look_at_place( other )? ) );
		}
		shown.extend( self.look_at_place( account )? );
		shown.insert( "places".to_owned() , Json::List( places ) );
		Ok( Json::Object( shown ) )
	}

	fn look_at_place( &self , account: Uuid ) -> Result<crate::json::Object> {
		let mut shown = self.people().show_place( account )?;
		let opened: BTreeMap<_ , _> = self.people().opened_by( account )?.into_iter().collect();
		let member = self.people().member_in( account )?;
		let mut apps = Vec::new();
		for ( app , name , _ ) in self.apps().in_instance( member.instance ) {
			apps.push( Json::object( [
				( "id" , app.into() ) ,
				( "name" , name.into() ) ,
				( "opened_at" , opened.get( &app ).copied().into() ) ,
				( "may_open" , self.people().may_open( &member , app )?.into() ) ,
			]));
		}
		shown.insert( "apps".to_owned() , Json::List( apps ) );
		Ok( shown )
	}

	/// Removes somebody, and says what they leave behind.
	pub( super ) fn remove_member( &self , call: &Call , input: &Input ) -> Result<Json> {
		let gone = self.people().remove_member( call , input )?;
		Ok( Json::object( [ ( "left" , self.after_removing( gone )?.into() ) ] ) )
	}

	/// Takes removed accounts off the lists, and counts the docs that they leave.
	fn after_removing( &self , gone: Vec<( Uuid , Uuid )> ) -> Result<u64> {
		let mut sum = 0;
		for ( instance , account ) in gone {
			let Some( instance ) = self.people().instance( instance ) else { continue };
			let now = Timestamp::now();
			instance.database.update( |tx| lists::forget_account( tx , account , now ) )?;
			self.engine.host().docs.pass_on_shared( &instance , account )?;
			let left = self.engine.host().docs.count_left( &instance , account )?;
			sum += docs_of( &left );
			self.forget_if_done( &left , account )?;
		}
		Ok( sum )
	}

	/// Once nothing is left that they would open, the keys of a removed account go.
	fn forget_if_done( &self , left: &LeftIn , account: Uuid ) -> Result<()> {
		// What is in the trash can still be passed on, but only what the host can read.
		let is_done = left.iter().all( |( _ , one )| one.sealed == 0 );
		if is_done { self.people().forget_gone( account ) } else { Ok( () ) }
	}

	/// What the removed people of an instance left, with numbers for each app.
	pub( super ) fn left_behind( &self , call: &Call , input: &Input ) -> Result<Json> {
		let instance = self.managed_instance( call , input , Rank::Admin )?;
		let mut items = Vec::new();
		for ( account , name , at ) in self.people().gone_from( &instance )? {
			let left = self.engine.host().docs.count_left( &instance , account )?;
			if docs_of( &left ) == 0 {
				continue;
			}
			let sum = |of: fn( &crate::docs::Left ) -> u64| {
				left.iter().map( |( _ , one )| of( one ) ).sum::<u64>()
			};
			items.push( Json::object( [
				( "account" , account.into() ) ,
				( "name" , name.into() ) ,
				( "at" , at.into() ) ,
				( "docs" , sum( |one| one.docs ).into() ) ,
				( "sealed" , sum( |one| one.sealed ).into() ) ,
				( "apps" , self.by_app( &instance , &left ) ) ,
			]));
		}
		Ok( Json::object( [ ( "items" , Json::List( items ) ) ] ) )
	}

	/// How many docs each app would miss. One collection can be in several apps.
	fn by_app( &self , instance: &Instance , left: &LeftIn ) -> Json {
		let mut shown = Vec::new();
		for ( app , name , _ ) in self.apps().in_instance( instance.id ) {
			let names = self.apps().collections_of( app );
			let ids: BTreeSet<_> = names
				.iter()
				.filter_map( |name| Some( instance.collections.find( name )?.id ) )
				.collect();
			let own = left.iter().filter( |( id , _ )| ids.contains( id ) );
			let docs: u64 = own.map( |( _ , one )| one.docs + one.sealed ).sum();
			if docs > 0 {
				shown.push( Json::object( [ ( "name" , name.into() ) , ( "docs" , docs.into() ) ] ) );
			}
		}
		Json::List( shown )
	}

	/// Passes on what a removed person left, or puts it in the trash.
	pub( super ) fn hand_over( &self , call: &Call , input: &Input ) -> Result<Json> {
		let instance = self.managed_instance( call , input , Rank::Admin )?;
		let account = id_in( input , "account" )?;
		self.people().check_gone( call , instance.id , account )?;
		let goes = match optional_id( input , "to" )? {
			Some( to ) => {
				self.people().check_heir( instance.id , to )?;
				Goes::To( to )
			}
			None if input.flag( "trash" )? => Goes::Away ,
			None => {
				let problem = "Say who gets it, or that it goes to the trash.";
				return Err( Failure::bad_input( "to" , problem ).into() );
			}
		};
		let left = self.engine.host().docs.hand_over( &instance , account , goes )?;
		self.people().count_anew();
		self.forget_if_done( &left , account )?;
		Ok( Json::object( [ ( "left" , docs_of( &left ).into() ) ] ) )
	}

	/// Who can open each app of an instance.
	pub( super ) fn app_rights( &self , call: &Call , input: &Input ) -> Result<Json> {
		let instance = self.managed_instance( call , input , Rank::Admin )?;
		let mut items = Vec::new();
		for ( app , name , _ ) in self.apps().in_instance( instance.id ) {
			let shown = self.people().show_rights( call , app , instance.id )?;
			let Json::Object( mut shown ) = shown else { continue };
			shown.insert( "id".to_owned() , app.into() );
			shown.insert( "name".to_owned() , name.into() );
			items.push( Json::Object( shown ) );
		}
		let groups = self
			.people()
			.groups_in( instance.id )?
			.into_iter()
			.map( |( id , name )| Json::object( [ ( "id" , id.into() ) , ( "name" , name.into() ) ] ) );
		Ok( Json::object( [
			( "items" , Json::List( items ) ) ,
			// Also those that an invite can lead to.
			( "groups" , Json::List( groups.collect() ) ) ,
		]))
	}

	pub( super ) fn save_app_rights( &self , call: &Call , input: &Input ) -> Result<Json> {
		let instance = self.managed_instance( call , input , Rank::Admin )?;
		let app = id_in( input , "app" )?;
		if !self.apps().in_instance( instance.id ).iter().any( |( id , .. )| *id == app ) {
			return Err( Failure::not_found( "There is no such app here." ).into() );
		}
		self.people().save_rights( call , app , instance.id , input )?;
		Ok( Json::Null )
	}

	/// What needs the caller in the instances where they manage people, and what concerns only them.
	pub( super ) fn own_attention( &self , call: &Call , _: &Input ) -> Result<Json> {
		let ( helped , ending ) = self.people().own_notices( call )?;
		let managed = self.people().managed_by( call )?;
		let mut items = Vec::new();
		for ( id , rank ) in managed.iter().copied() {
			let Some( instance ) = self.people().instance( id ) else { continue };
			let shown = self.items_in( &instance , rank )?.into_iter().map( |item| {
				Json::object( [
					( "kind" , item.kind.into() ) ,
					( "name" , item.name.into() ) ,
					( "reason" , item.about ) ,
					( "account" , item.account.into() ) ,
					( "instance" , instance.to_json() ) ,
				])
			});
			items.extend( shown );
		}
		Ok( Json::object( [
			( "items" , Json::List( items ) ) ,
			( "manages" , ( !managed.is_empty() ).into() ) ,
			( "is_owner" , self.people().is_owner( call.signed_in()?.person )?.into() ) ,
			( "helped" , helped ) ,
			( "ending" , ending ) ,
		]))
	}

	/// What needs whoever manages the people of an instance.
	fn items_in( &self , instance: &Instance , rank: Rank ) -> Result<Vec<Item>> {
		let id = instance.id;
		let mut items = Vec::new();
		let mut add = |kind , name: String , about: Json , account| {
			items.push( Item { kind , name , about , account } );
		};
		for ( account , name , day , is_over ) in self.people().ending_in( id )? {
			let kind = if is_over { "place_ended" } else { "place_ends" };
			add( kind , name , day.into() , Some( account ) );
		}
		for ( account , name , _ ) in self.people().gone_from( instance )? {
			let left = match Docs::left_by( instance , account )? {
				Some( left ) => left ,
				// The host stopped before it could count.
				None => self.engine.host().docs.count_left( instance , account )? ,
			};
			if docs_of( &left ) > 0 {
				add( "left_behind" , name , docs_of( &left ).into() , Some( account ) );
			}
		}
		for name in self.people().invites_over( id , Timestamp::now() )? {
			add( "invite_over" , name , Json::Null , None );
		}
		if rank >= Rank::InstanceAdmin {
			for ( account , name ) in self.people().accounts_of_instance( id )? {
				let full = self.people().fullness( instance , account )?;
				if full >= NEARLY_FULL {
					add( "storage_nearly_full" , name , full.into() , Some( account ) );
				}
			}
		}
		Ok( items )
	}

	/// What the admins of each instance should know, and whose own storage is nearly full.
	pub( crate ) fn to_tell( &self , now: Timestamp ) -> Result<Vec<Thing>> {
		let mut found = Vec::new();
		for instance in self.people().instances() {
			let items = self.items_in( &instance , Rank::InstanceAdmin )?;
			for one in self.people().others_in( instance.id , false )? {
				let database = self.people().database();
				let Some( person ) = database.view( |tx| self.people().who_hears( tx , one.id ) )?
				else {
					continue;
				};
				let told = items.iter().filter_map( |item| item.told_to( &one , &instance , now ) );
				// The owner can have several accounts here, and is told once.
				found.extend( told.map( |( about , notice )| Thing { person , about , notice } ) );
			}
		}
		Ok( found )
	}

	pub( super ) fn managed_instance(
		&self ,
		call: &Call ,
		input: &Input ,
		least: Rank ,
	) -> Result<std::sync::Arc<Instance>> {
		let id = id_in( input , "instance" )?;
		self.people().check_rank( call , id , least )?;
		Ok( self.instance( input )? )
	}
}

/// Something that needs an admin.
struct Item {
	kind: &'static str ,
	name: String ,
	/// More about it: a day, or a number.
	about: Json ,
	/// Whom it is about.
	account: Option<Uuid> ,
}

impl Item {
	/// What somebody in the instance is told of it, if it is for them.
	fn told_to(
		&self ,
		one: &Other ,
		instance: &Instance ,
		now: Timestamp ,
	) -> Option<( String , Notice )> {
		let is_own = self.account == Some( one.id );
		let ( kind , least , link ) = match self.kind {
			"storage_nearly_full" if is_own => {
				( "own_storage_full" , Rank::Viewer , "/_host/account" )
			}
			"storage_nearly_full" => ( self.kind , Rank::InstanceAdmin , "/_host/attention" ) ,
			// Their own end date comes with the words for them.
			_ if is_own => return None ,
			_ => ( self.kind , Rank::Admin , "/_host/attention" ) ,
		};
		if one.role < least {
			return None;
		}
		let day = if let Json::Text( day ) = &self.about { day.as_str() } else { "" };
		let account = self.account.map( |id| id.to_string() ).unwrap_or_default();
		let names = [ ( "name" , self.name.as_str() ) , ( "instance" , &instance.name() ) , ( "day" , day ) ];
		let about = format!( "{} {} {account} {} {day}" , self.kind , instance.id , self.name );
		Some( ( about , Notice::of_host( &format!( "told.{kind}" ) , &names , link , now ) ) )
	}
}

/// How many docs still need somebody.
fn docs_of( left: &LeftIn ) -> u64 {
	left.iter().map( |( _ , one )| one.docs + one.sealed ).sum()
}
