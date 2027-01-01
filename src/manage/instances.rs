//! The Instances screen: making, renaming and removing them.

use std::sync::Arc;

use anyhow::Result;
use jiff::Timestamp;

use super::{ Manage , count , id_in , optional_id };
use crate::collections;
use crate::docs::Docs;
use crate::encryption::Uuid;
use crate::json::Json;
use crate::lists;
use crate::names;
use crate::people::Instance;
use crate::wire::{ Call , Failure , Input };

fn read_name( input: &Input ) -> Result<String , Failure> {
	let wrong = || Failure::bad_input( "name" , "Write a name of at most 80 characters." );
	names::clean( input.text( "name" )? ).ok_or_else( wrong )
}

/// How many docs there are in all collections of an instance.
pub( super ) fn docs_in( instance: &Instance ) -> Result<u64> {
	let mut sum = 0;
	for one in instance.collections.all() {
		sum += Docs::size_of( instance , one.id )?.docs;
	}
	Ok( sum )
}

impl Manage {
	/// Every instance, with its people, its apps and its collections.
	pub( super ) fn all_instances( &self , _: &Call , _: &Input ) -> Result<Json> {
		let mut items = Vec::new();
		for id in self.people().instance_names().into_values() {
			let Some( instance ) = self.people().instance( id ) else { continue };
			let apps =
				self.apps().in_instance( id ).into_iter().map( |( id , name , is_elsewhere )| {
					Json::object( [
						( "id" , id.into() ) ,
						( "name" , name.into() ) ,
						( "is_elsewhere" , is_elsewhere.into() ) ,
					])
				});
			let mut collections: Vec<_> =
				instance.collections.all().iter().map( |one| one.name.clone() ).collect();
			collections.sort();
			let Json::Object( mut shown ) = instance.to_json() else { continue };
			shown.insert( "people".to_owned() , count( self.people().people_in( id )? ) );
			shown.insert( "docs".to_owned() , docs_in( &instance )?.into() );
			shown.insert( "apps".to_owned() , Json::List( apps.collect() ) );
			shown.insert( "collections".to_owned() , collections.into() );
			items.push( Json::Object( shown ) );
		}
		Ok( Json::object( [ ( "items" , Json::List( items ) ) ] ) )
	}

	/// Says whom a link between two instances would cover, before it is saved, and how many docs are of
	/// everyone in each of them. Those open for the other side too if its people count as everyone.
	pub( super ) fn preview_link( &self , _: &Call , input: &Input ) -> Result<Json> {
		let ( instances , people , both ) = self.people().preview_link( input )?;
		let mut sides = Vec::new();
		for ( id , people ) in instances.into_iter().zip( people ) {
			let Some( instance ) = self.people().instance( id ) else { continue };
			let docs = instance.database.view( lists::docs_of_everyone )?;
			sides.push( Json::object( [
				( "instance" , instance.to_json() ) ,
				( "people" , people.into() ) ,
				( "docs" , count( docs.len() ) ) ,
			]));
		}
		Ok( Json::object( [ ( "sides" , Json::List( sides ) ) , ( "both" , both.into() ) ] ) )
	}

	/// Makes one. From another one come the settings of the collections and the apps that are
	/// named, and nothing that anyone saved there. An app that is limited starts with admins only.
	pub( super ) fn make_instance( &self , _: &Call , input: &Input ) -> Result<Json> {
		let name = read_name( input )?;
		let mut texts = Vec::new();
		let mut source = None;
		if optional_id( input , "from" )?.is_some() {
			let from = self.living( input , "from" )?;
			source = Some( from.id );
			for name in input.optional_texts( "collections" )?.unwrap_or_default() {
				let found = from.collections.find( &name );
				let found =
					found.ok_or_else( || Failure::not_found( "There is no such collection." ) )?;
				texts.push( from.collections.text( found.id )? );
			}
		}
		let wrong = |_| Failure::bad_input( "apps" , "apps must be a list of IDs." );
		let apps = input.optional_texts( "apps" )?.unwrap_or_default();
		let apps = apps.iter().map( |id| id.parse() ).collect::<Result<Vec<Uuid> , _>>();
		let apps = apps.map_err( wrong )?;

		let made = self.people().new_instance( &name )?;
		for text in texts {
			// One that was saved a while ago can have something that is wrong by now.
			if collections::check( &text ).is_ok() {
				made.collections.add( &text , &made.database )?;
			}
		}
		let mut problems = Vec::new();
		for id in apps {
			// Before anybody can open it there.
			if let Some( from ) = source {
				self.people().limit_like( id , from , made.id )?;
			}
			problems.extend( self.apps().change_instances( id , &made , true )?.err() );
		}
		// It is made all the same, and the owner can go on from there.
		Ok( Json::object( [ ( "instance" , made.to_json() ) , ( "left_out" , problems.into() ) ] ) )
	}

	/// Has the apps of one instance be in another one too, for the same people, before one goes into
	/// the other. It says what is wrong with those that cannot.
	pub( super ) fn bring_apps( &self , _: &Call , input: &Input ) -> Result<Json> {
		let ( from , to ) = ( self.living( input , "from" )? , self.living( input , "to" )? );
		let there: Vec<_> =
			self.apps().in_instance( to.id ).into_iter().map( |( id , .. )| id ).collect();
		let mut problems = Vec::new();
		for ( id , .. ) in self.apps().in_instance( from.id ) {
			if there.contains( &id ) {
				continue;
			}
			// Before anybody can open it there.
			self.people().limit_like( id , from.id , to.id )?;
			problems.extend( self.apps().change_instances( id , &to , true )?.err() );
		}
		Ok( Json::object( [ ( "left_out" , problems.into() ) ] ) )
	}

	pub( super ) fn rename_instance( &self , _: &Call , input: &Input ) -> Result<Json> {
		let instance = self.living( input , "id" )?;
		self.people().rename_instance( &instance , &read_name( input )? )?;
		Ok( Json::object( [ ( "instance" , instance.to_json() ) ] ) )
	}

	/// Puts one out of reach with all that is in it. It can come back.
	pub( super ) fn remove_instance( &self , _: &Call , input: &Input ) -> Result<Json> {
		let instance = self.living( input , "id" )?;
		self.people().put_away( &instance , Timestamp::now() )?;
		self.jobs.cancel_all_in( &instance )?;
		Ok( Json::object( [] ) )
	}

	/// One that people can be in.
	fn living( &self , input: &Input , name: &str ) -> Result<Arc<Instance> , Failure> {
		let found = self.people().instance( id_in( input , name )? ).filter( |one| !one.is_test );
		found.ok_or_else( || Failure::not_found( "There is no such instance." ) )
	}
}
