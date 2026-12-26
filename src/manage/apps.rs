//! The Apps screen.

use anyhow::Result;
use jiff::Timestamp;

use super::draft::{ Draft , show };
use super::{ Manage , id_in , optional_id };
use crate::apps::{ Added , Goal };
use crate::json::Json;
use crate::pieces::PieceKind;
use crate::wire::{ Call , Input };
use crate::yaml::Problem;

fn answer( saved: Result<Added , Vec<Problem>> ) -> Json {
	let ( app , problems ) = match saved {
		Ok( added ) => ( added.into() , Vec::new() ) ,
		Err( problems ) => ( Json::Null , problems ) ,
	};
	Json::object( [ ( "app" , app ) , ( "problems" , show( &problems ) ) ] )
}

impl Manage {
	/// Every app, and what a form offers to choose from.
	pub( super ) fn all_apps( &self , _: &Call , _: &Input ) -> Result<Json> {
		let instances: Vec<_> = self.people().instance_names().into_values().collect();
		let has = |instance: &crate::encryption::Uuid , app| {
			self.apps().in_instance( *instance ).iter().any( |( id , .. )| *id == app )
		};
		let apps = self.apps().shown()?.into_iter().map( |app| {
			let own = instances.iter().filter( |id| has( id , app.id ) );
			Json::object( [
				( "instances" , Json::List( own.map( |id| Json::from( *id ) ).collect() ) ) ,
				( "id" , app.id.into() ) ,
				( "name" , app.name.into() ) ,
				( "slug" , app.slug.into() ) ,
				( "text" , app.text.into() ) ,
				( "problem" , app.problem.into() ) ,
				( "has_before" , app.has_before.into() ) ,
			] )
		} );
		let pieces = self.apps().pieces().all();
		let names = |kind| {
			let own = pieces.iter().filter( |piece| piece.kind == kind );
			let mut names: Vec<_> = own.map( |piece| piece.name.clone() ).collect();
			names.sort();
			Json::from( names )
		};
		let instances = self
			.people()
			.instance_names()
			.into_values()
			.filter_map( |id| self.people().instance( id ).map( |instance| instance.to_json() ) );
		Ok( Json::object( [
			( "items" , Json::List( apps.collect() ) ) ,
			( "pages" , names( PieceKind::Page ) ) ,
			( "lambdas" , names( PieceKind::Lambda ) ) ,
			( "instances" , Json::List( instances.collect() ) ) ,
		] ) )
	}

	/// Says what a text and the changes of a form are together, and saves nothing.
	pub( super ) fn look_at_app( &self , _: &Call , input: &Input ) -> Result<Json> {
		let draft = Draft::read( input )?;
		let found = self.apps().look( &draft.text , optional_id( input , "id" )? );
		Ok( draft.show( found ) )
	}

	pub( super ) fn save_app( &self , _: &Call , input: &Input ) -> Result<Json> {
		let draft = Draft::read( input )?;
		if let Some( problem ) = draft.problem {
			return Ok( answer( Err( vec![ problem ] ) ) );
		}
		let goal = match optional_id( input , "id" )? {
			None => Goal::New ,
			Some( id ) => Goal::Change { id , was: input.text( "base" )? } ,
		};
		self.apps().save( &draft.text , goal ).map( answer )
	}

	pub( super ) fn go_back_app( &self , _: &Call , input: &Input ) -> Result<Json> {
		self.apps().go_back( id_in( input , "id" )? , input.text( "base" )? ).map( answer )
	}

	pub( super ) fn remove_app( &self , _: &Call , input: &Input ) -> Result<Json> {
		self.apps().remove( id_in( input , "id" )? , Timestamp::now() )?;
		Ok( Json::object( [] ) )
	}
}
