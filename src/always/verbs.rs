//! The `always.*` verbs: those of the host's own screen for admins, and the one of the lambdas.

use std::collections::BTreeMap;
use std::sync::Arc;

use anyhow::Result;
use jiff::Timestamp;

use super::record::{ self , Record };
use super::{ Always , State };
use crate::encryption::Uuid;
use crate::json::{ Json , Object };
use crate::people::Instance;
use crate::pieces::Piece;
use crate::schedules::Does;
use crate::wire::{ Access , Call , Failure , Input , Kind , Registry , Verb };

impl Always {
	/// Adds the verbs of this module.
	pub fn register( self: &Arc<Self> , registry: &mut Registry ) {
		type Run = fn( &Always , &Call , &Input ) -> Result<Json>;
		let verbs: [ ( _ , _ , _ , Run ); 3 ] = [
			( "always.alive" , Kind::Lambda , false , |_ , call , _| alive( call ) ) ,
			( "always.list" , Kind::Session , false , Self::list ) ,
			( "always.save" , Kind::Session , true , Self::save ) ,
		];
		for ( name , caller , changes , run ) in verbs {
			let all = Arc::clone( self );
			let callers: &[ Kind ] = match caller {
				Kind::Lambda => &[ Kind::Lambda ] ,
				_ => &[ Kind::Session ] ,
			};
			let verb = Verb { name , callers , changes , before_setup: false };
			registry.add( verb , move |call , input| run( &all , call , input ) );
		}
	}

	/// An instance that whoever is signed in is an instance admin of.
	fn managed( &self , call: &Call , input: &Input ) -> Result<Arc<Instance>> {
		let none = || Failure::not_found( "There is no such instance." );
		let id = input.text( "instance" )?.parse().map_err( |_| none() )?;
		let people = &self.parts.people;
		people.check_runs( call.signed_in()?.person , id )?;
		Ok( people.instance( id ).ok_or_else( none )? )
	}

	/// Every lambda with `run: always`, and what is known of it in one instance.
	fn list( &self , call: &Call , input: &Input ) -> Result<Json> {
		let instance = self.managed( call , input )?;
		let records: BTreeMap<_ , _> = instance.database.view( record::all )?.into_iter().collect();
		let mut shown = Vec::new();
		let mut lambdas = self.lambdas();
		lambdas.sort_by( |one , other| one.name.cmp( &other.name ) );
		for lambda in lambdas {
			shown.push( self.show( &instance , &lambda , records.get( &lambda.id ) )? );
		}
		Ok( Json::object( [
			( "items" , Json::List( shown ) ) ,
			( "most" , ( self.settings.most as u64 ).into() ) ,
			( "memory" , self.settings.memory.into() ) ,
			( "held" , self.parts.sandboxes.held().into() ) ,
		]))
	}

	fn show( &self , instance: &Instance , lambda: &Piece , record: Option<&Record> ) -> Result<Json> {
		let state = self.state_of( instance.id , lambda.id );
		let can = lambda
			.collections
			.iter()
			.map( |( name , access )| ( name.clone() , Does::from( *access ).name().into() ) );
		let mut shown = vec![
			( "lambda" , lambda.name.as_str().into() ) ,
			( "description" , lambda.description.clone().into() ) ,
			( "memory" , self.parts.sandboxes.memory_of( lambda ).into() ) ,
			( "can" , Json::Object( can.collect::<Object>() ) ) ,
			( "state" , state.name().into() ) ,
		];
		if let Some( record ) = record {
			let person = self.parts.people.member_in( record.account ).map( |member| member.name );
			let chosen = record
				.collections
				.iter()
				.map( |( name , does )| ( name.clone() , does.name().into() ) );
			shown.extend( [
				( "is_on" , record.is_on.into() ) ,
				( "person" , person.ok().into() ) ,
				( "since" , record.since.into() ) ,
				( "collections" , Json::Object( chosen.collect::<Object>() ) ) ,
			]);
		}
		if let State::Waits { failed , reason , next } = state {
			shown.extend( [
				( "failures" , u64::from( failed ).into() ) ,
				( "reason" , reason.into() ) ,
				( "next_at" , next.into() ) ,
			]);
		}
		Ok( Json::object( shown ) )
	}

	/// Switches one on or off. On, it acts for whoever did that, with the collections that they
	/// picked. Its note stays, so it goes on from there.
	fn save( &self , call: &Call , input: &Input ) -> Result<Json> {
		let instance = self.managed( call , input )?;
		let name = input.text( "lambda" )?;
		let lambda = self.lambdas().into_iter().find( |one| one.name == name );
		let is_on = input.flag( "is_on" )?;
		let lambda = lambda.ok_or_else( || {
			Failure::not_found( &format!( "There is no always-on lambda {name}." ) )
		})?;
		if !is_on {
			instance.database.update( |tx| {
				let Some( known ) = record::find( tx , lambda.id )? else { return Ok( () ) };
				record::put( tx , lambda.id , &Record { is_on: false , ..known } )
			})?;
			self.look();
			return Ok( Json::object( [] ) );
		}
		let person = call.signed_in()?.person;
		let own = self.parts.people.accounts_of( person )?.into_iter();
		let account = own.into_iter().find( |one| one.instance == instance.id && !one.is_over );
		let account = account.ok_or_else( || {
			Failure::not_allowed(
				"It acts for whoever switches it on, and you have no account there." ,
			)
		})?;
		let collections = read_collections( &lambda , input )?;
		self.check_room( &lambda , ( instance.id , lambda.id ) )?;
		let found = collections.keys().filter_map( |name| instance.collections.find( name ) );
		let record = Record {
			lambda: lambda.name.clone() ,
			account: account.id ,
			since: Timestamp::now() ,
			is_on: true ,
			stamp: Uuid::random() ,
			known: found.map( |one| one.id ).collect() ,
			collections ,
		};
		instance.database.update( |tx| {
			record::find( tx , lambda.id )?;
			record::put( tx , lambda.id , &record )
		})?;
		self.begin_anew( instance.id , lambda.id );
		self.look();
		Ok( Json::object( [] ) )
	}
}

/// Hears from a lambda that it is alive, and says whether it has to stop.
fn alive( call: &Call ) -> Result<Json> {
	let run = call.reach()?.run.as_ref();
	let running = run.and_then( |run| run.always.as_ref() ).ok_or_else( only_always )?;
	let why = running.say_alive();
	Ok( Json::object( [
		( "stop" , why.is_some().into() ) ,
		( "reason" , why.map( super::Why::name ).into() ) ,
	]))
}

/// For what only an always-on lambda can use.
pub( crate ) fn only_always() -> Failure {
	Failure::not_allowed( "Only a lambda with run: always can use that." )
}

/// Reads what somebody picked of the collections that a lambda lists.
fn read_collections( lambda: &Piece , input: &Input ) -> Result<BTreeMap<String , Does>> {
	let Some( Json::Object( given ) ) = input.value( "collections" ) else {
		let message = "collections must be an object, by their names.";
		return Err( Failure::bad_input( "collections" , message ).into() );
	};
	let mut found = BTreeMap::new();
	for ( name , does ) in given {
		let most = lambda.collections.get( name ).ok_or_else( || Failure::not_listed( name ) )?;
		let does = if let Json::Text( text ) = does { Does::read( text ) } else { None };
		let does = does.filter( |does| does.is_within( *most ) ).ok_or_else( || {
			Failure::bad_input( "collections" , &format!( "{name} cannot be used like that." ) )
		})?;
		found.insert( name.clone() , does );
	}
	Ok( found )
}

/// What it reaches with that.
pub( super ) fn reached( collections: &BTreeMap<String , Does> ) -> BTreeMap<String , Access> {
	collections.iter().map( |( name , does )| ( name.clone() , ( *does ).into() ) ).collect()
}
