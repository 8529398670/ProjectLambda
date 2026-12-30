//! The `my_schedules.*` verbs of the host's own screen: those of one person in all their accounts,
//! and for admins those of everybody in an instance.

use std::collections::BTreeMap;
use std::sync::Arc;

use anyhow::Result;
use jiff::Timestamp;

use super::record::{ self , Does , Maker , Schedule };
use super::verbs::{ Asked , no_schedule , read_collections , read_id , show };
use super::{ Cron , Schedules };
use crate::apps::Reached;
use crate::docs::show_right;
use crate::encryption::Uuid;
use crate::json::{ Json , Object };
use crate::lambdas::Found;
use crate::people::{ Instance , Member };
use crate::wire::{ Access , Call , Failure , Input , Kind , Registry , Verb };

/// How many of the next times the picker shows.
const SHOWN: usize = 3;

/// What somebody chose of what they can have a lambda do by itself.
pub( crate ) struct Chosen {
	pub instance: Arc<Instance> ,
	pub account: Uuid ,
	pub app: Uuid ,
	pub lambda: Found ,
	pub collections: BTreeMap<String , Does> ,
}

/// The same with everything that they can choose: the instance, the account, the app and the lambda,
/// and the collections in reach.
type AskedBy = ( Arc<Instance> , Uuid , Uuid , Found , BTreeMap<String , Access> );

impl Schedules {
	pub( super ) fn register_own( self: &Arc<Self> , registry: &mut Registry ) {
		type Run = fn( &Schedules , &Call , &Input ) -> Result<Json>;
		let verbs: [ ( _ , _ , Run ); 8 ] = [
			( "my_schedules.choices" , false , |all , call , input| all.choices( call , input ) ) ,
			( "my_schedules.delete" , true , |all , call , input| {
				let ( instance , id , one , _ ) = all.find_own( call , input )?;
				all.change( &instance , ( id , &one ) , call , false , |_| Ok( None ) )?;
				Ok( Json::Null )
			}) ,
			( "my_schedules.list" , false , |all , call , input| all.list_own( call , input ) ) ,
			( "my_schedules.pause" , true , |all , call , input| {
				let ( instance , id , one , is_own ) = all.find_own( call , input )?;
				all.set_paused( &instance , ( id , &one ) , call , false )?;
				all.show_one( &instance , id , &one , is_own )
			}) ,
			( "my_schedules.resume" , true , |all , call , input| {
				let ( instance , id , one ) = all.find_mine( call , input )?;
				all.go_on( &instance , ( id , &one ) , call , false )
			}) ,
			( "my_schedules.run" , true , |all , call , input| {
				let ( instance , id , one ) = all.find_mine( call , input )?;
				all.run_now( &instance , id , &one )
			}) ,
			( "my_schedules.save" , true , |all , call , input| all.save_own( call , input ) ) ,
			( "my_schedules.times" , false , |_ , call , input| {
				call.signed_in()?;
				times( input )
			}) ,
		];
		for ( name , changes , run ) in verbs {
			let all = Arc::clone( self );
			let verb = Verb { name , callers: &[ Kind::Session ] , changes , before_setup: false };
			registry.add( verb , move |call , input| run( &all , call , input ) );
		}
	}

	/// The accounts of whoever is signed in.
	fn members( &self , call: &Call ) -> Result<Vec<( Arc<Instance> , Member )>> {
		let people = &self.parts.people;
		let all = people.accounts_of( call.signed_in()?.person )?.into_iter();
		Ok( all.filter_map( |one| Some( ( people.instance( one.instance )? , one ) ) ).collect() )
	}

	fn member( &self , call: &Call , input: &Input ) -> Result<( Arc<Instance> , Member )> {
		let id = input.text( "account" )?;
		let found = self.members( call )?.into_iter().find( |( _ , one )| one.id.to_string() == id );
		Ok( found.ok_or_else( || Failure::not_found( "You have no such account." ) )? )
	}

	/// What a schedule can be made of: the apps of an account with their lambdas, and the
	/// collections that each of them lists.
	fn choices( &self , call: &Call , input: &Input ) -> Result<Json> {
		let ( _ , member ) = self.member( call , input )?;
		let show = |collections: &BTreeMap<String , Access>| {
			let all = collections
				.iter()
				.map( |( name , access )| ( name.clone() , Does::from( *access ).name().into() ) );
			Json::Object( all.collect::<Object>() )
		};
		let apps = self.parts.apps.reached_by( &member )?.into_iter().map( |app| {
			let lambdas = app.lambdas.iter().filter_map( |name| {
				let found = self.parts.jobs.find_live( name ).ok()?;
				Some( Json::object( [
					( "name" , name.as_str().into() ) ,
					( "collections" , show( &found.lambda.collections ) ) ,
				]))
			});
			Json::object( [
				( "id" , app.id.into() ) ,
				( "name" , app.name.as_str().into() ) ,
				( "collections" , show( &app.collections ) ) ,
				( "lambdas" , Json::List( lambdas.collect() ) ) ,
			])
		});
		Ok( Json::object( [
			( "apps" , Json::List( apps.collect() ) ) ,
			( "zone" , Some( member.time_zone ).filter( |zone| !zone.is_empty() ).into() ) ,
		]))
	}

	/// What somebody chose on the host's own screen: which lambda runs, for which of their
	/// accounts and in which app, and what it can do there.
	pub( crate ) fn chosen_by( &self , call: &Call , input: &Input ) -> Result<Chosen> {
		let ( instance , account , app , lambda , most ) = self.asked_by( call , input )?;
		let collections = read_collections( &most , &lambda , input )?;
		Ok( Chosen { instance , account , app , lambda , collections } )
	}

	fn asked_by( &self , call: &Call , input: &Input ) -> Result<AskedBy> {
		let ( instance , member ) = self.member( call , input )?;
		if member.is_over {
			return Err( Failure::place_ended().into() );
		}
		let ( wanted , name ) = ( input.text( "app" )? , input.text( "lambda" )? );
		let all = self.parts.apps.reached_by( &member )?;
		let app = all.into_iter().find( |app| app.id.to_string() == wanted );
		let app = app.filter( |app| app.lambdas.contains( name ) );
		let Reached { id , collections: mut most , .. } =
			app.ok_or_else( || Failure::not_listed( name ) )?;
		let lambda = self.parts.jobs.find_live( name )?;
		for ( name , access ) in &lambda.lambda.collections {
			let had = most.entry( name.clone() ).or_insert( *access );
			*had = ( *had ).max( *access );
		}
		Ok( ( instance , member.id , id , lambda , most ) )
	}

	fn save_own( &self , call: &Call , input: &Input ) -> Result<Json> {
		let ( instance , account , app , lambda , most ) = self.asked_by( call , input )?;
		let asked = Asked {
			instance: &instance ,
			account ,
			app ,
			maker: Maker::Person ,
			key: None ,
			page: Uuid( [ 0; 16 ] ) ,
			repo: lambda.lambda.repo.clone() ,
			lambda ,
			most ,
		};
		let one = self.read( &asked , input , input.text( "name" )? )?;
		let ( id , one ) = self.put( &asked , one , call , false )?;
		self.show_one( &instance , id , &one , true )
	}

	fn show_one(
		&self ,
		instance: &Instance ,
		id: Uuid ,
		one: &Schedule ,
		is_own: bool ,
	) -> Result<Json> {
		let people = &self.parts.people;
		let Json::Object( mut shown ) = show( instance , id , one , is_own ) else {
			return Ok( Json::Null );
		};
		shown.extend( [
			( "account".to_owned() , one.account.into() ) ,
			( "instance".to_owned() , instance.to_json() ) ,
			( "app".to_owned() , self.parts.apps.name_of( one.app ).into() ) ,
			( "app_id".to_owned() , one.app.into() ) ,
			( "is_own".to_owned() , is_own.into() ) ,
			( "by_person".to_owned() , ( one.maker == Maker::Person ).into() ) ,
		]);
		if is_own && let Some( wanted ) = one.wanted( instance ) {
			let right =
				instance.database.view( |tx| show_right( tx , instance , one.account , &wanted ) )?;
			shown.insert( "right".to_owned() , right );
		}
		if !is_own {
			let person = people.member_in( one.account ).map( |member| member.name );
			shown.insert( "person".to_owned() , person.unwrap_or_default().into() );
		}
		Ok( Json::Object( shown ) )
	}

	/// All of one's own, or with an instance those of everybody there.
	fn list_own( &self , call: &Call , input: &Input ) -> Result<Json> {
		let own = self.members( call )?;
		let mut items = Vec::new();
		if input.value( "instance" ).is_some() {
			let instance = self.managed( call , input.text( "instance" )? )?;
			for ( id , one ) in instance.database.view( |tx| record::all( tx , None ) )? {
				let is_own = own.iter().any( |( _ , member )| member.id == one.account );
				items.push( ( one.next , self.show_one( &instance , id , &one , is_own )? ) );
			}
		} else {
			for ( instance , member ) in &own {
				let all = instance.database.view( |tx| record::all( tx , Some( member.id ) ) )?;
				for ( id , one ) in all {
					items.push( ( one.next , self.show_one( instance , id , &one , true )? ) );
				}
			}
		}
		// What comes next is first, and triggers are last.
		items.sort_by_key( |( next , _ )| next.unwrap_or( Timestamp::MAX ) );
		let items = items.into_iter().map( |( _ , shown )| shown ).collect();
		Ok( Json::object( [ ( "items" , Json::List( items ) ) ] ) )
	}

	/// An instance that whoever is signed in is an admin of.
	fn managed( &self , call: &Call , id: &str ) -> Result<Arc<Instance>> {
		let none = || Failure::not_found( "There is no such instance." );
		let id = id.parse().map_err( |_| none() )?;
		self.parts.people.check_manages( call.signed_in()?.person , id )?;
		Ok( self.parts.people.instance( id ).ok_or_else( none )? )
	}

	fn find_mine( &self , call: &Call , input: &Input ) -> Result<( Arc<Instance> , Uuid , Schedule )> {
		let id = read_id( input )?;
		for ( instance , member ) in self.members( call )? {
			if let Some( one ) = instance.database.view( |tx| record::find( tx , member.id , id ) )? {
				return Ok( ( instance , id , one ) );
			}
		}
		Err( no_schedule().into() )
	}

	/// The same, or one of somebody in an instance that they are an admin of. It says whether it is
	/// their own.
	fn find_own(
		&self ,
		call: &Call ,
		input: &Input ,
	) -> Result<( Arc<Instance> , Uuid , Schedule , bool )> {
		if input.value( "instance" ).is_none() {
			let ( instance , id , one ) = self.find_mine( call , input )?;
			return Ok( ( instance , id , one , true ) );
		}
		let ( instance , id ) = ( self.managed( call , input.text( "instance" )? )? , read_id( input )? );
		let all = instance.database.view( |tx| record::all( tx , None ) )?;
		let ( _ , one ) = all.into_iter().find( |( other , _ )| *other == id ).ok_or_else( no_schedule )?;
		let is_own = self.members( call )?.iter().any( |( _ , member )| member.id == one.account );
		Ok( ( instance , id , one , is_own ) )
	}
}

/// The next times of what somebody chose, so that the picker shows them as the host sees them.
fn times( input: &Input ) -> Result<Json> {
	let wrong = |wrong: String| Failure::bad_input( "cron" , &wrong );
	let cron = Cron::read( input.text( "cron" )? ).map_err( wrong )?;
	let unknown = |_| Failure::bad_input( "zone" , "There is no such time zone." );
	let zone = jiff::tz::TimeZone::get( input.text( "zone" )? ).map_err( unknown )?;
	let mut at = Timestamp::now();
	let mut found = Vec::new();
	while found.len() < SHOWN {
		let Some( next ) = cron.next( at , &zone ) else { break };
		found.push( next.into() );
		at = next;
	}
	Ok( Json::object( [ ( "times" , Json::List( found ) ) ] ) )
}
