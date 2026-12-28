//! The Security screen: what the owner picked, what another pick would change, and saving one. The
//! owner's browser signs it.

use std::collections::BTreeMap;

use anyhow::Result;

use super::{ Manage , count };
use crate::config;
use crate::config::edit::New;
use crate::docs::{ self , Moves };
use crate::json::Json;
use crate::people::{ Changed , Preview };
use crate::pick::{ Level , Pick };
use crate::pieces::PieceKind;
use crate::wire::{ Call , Failure , Input };

/// How many docs of a collection change, for one of the reasons.
fn moves_of( moves: &Moves ) -> [ ( &'static str , Json ); 3 ] {
	[ ( "closes" , moves.closes.into() ) , ( "opens" , moves.opens.into() ) , ( "shuts" , moves.shuts.into() ) ]
}

fn change_of( changed: &Changed ) -> Json {
	let pair = |from: &'static str , to: &'static str| {
		if from == to { Json::Null } else { Json::List( vec![ from.into() , to.into() ] ) }
	};
	let ( from , to ) = ( &changed.from , &changed.to );
	Json::object( [
		( "id" , changed.id.into() ) ,
		( "name" , changed.name.as_str().into() ) ,
		( "host_access" , pair( from.host_access.as_str() , to.host_access.as_str() ) ) ,
		( "key_access" , pair( from.key_access.as_str() , to.key_access.as_str() ) ) ,
		( "owner_recovery" , pair( from.owner_recovery.as_str() , to.owner_recovery.as_str() ) ) ,
		( "show_recovery" , pair( from.show_recovery.as_str() , to.show_recovery.as_str() ) ) ,
	])
}

impl Manage {
	/// The level that `config.yaml` names, if it is not the one that the owner picked. Somebody
	/// changed it there by hand, and nothing follows it before the owner's browser signs it.
	pub( super ) fn asked_level( &self ) -> Option<Level> {
		// A file that cannot be read says so elsewhere.
		let ( settings , _ ) = config::load_file( &self.engine.host().config_file ).ok()?;
		let picked = self.people().pick().and_then( |pick| pick.host().level ).unwrap_or_default();
		settings.level.filter( |level| *level != picked )
	}

	pub( super ) fn read_security( &self , _: &Call , _: &Input ) -> Result<Json> {
		let instances = self.people().instances();
		let instances = instances
			.iter()
			.filter( |one| !one.is_test )
			.map( |one| Json::object( [ ( "id" , one.id.into() ) , ( "name" , one.name().into() ) ] ) );
		Ok( Json::object( [
			( "pick" , self.people().show_pick()? ) ,
			( "asked" , self.asked_level().map( Level::as_str ).into() ) ,
			( "instances" , Json::List( instances.collect() ) ) ,
			( "people" , self.people().people_to_pick()? ) ,
		]))
	}

	/// What would become different with a pick that nobody signed yet.
	pub( super ) fn preview_security( &self , _: &Call , input: &Input ) -> Result<Json> {
		let pick = Pick::read( input.text( "text" )? ).map_err( Failure::from )?;
		let mut shown = Vec::new();
		for Preview { instance , old , new , people , keys } in self.people().preview_pick( &pick )? {
			let moves = docs::preview( &instance , &old , &new )?;
			let mut collections = Vec::new();
			let mut names = BTreeMap::new();
			for ( id , moves ) in moves.iter().filter( |( _ , moves )| !moves.is_nothing() ) {
				let Some( collection ) = instance.collections.by_id( *id ) else { continue };
				let name = [ ( "name" , collection.name.as_str().into() ) ];
				collections.push( Json::object( name.into_iter().chain( moves_of( moves ) ) ) );
				names.insert( collection.name.clone() , moves );
			}
			// They do not get these docs any more unless the page that calls them names them.
			let mut lambdas = Vec::new();
			let places = self.apps().places();
			for piece in
				self.apps().pieces().all().iter().filter( |one| one.kind == PieceKind::Lambda )
			{
				let is_here =
					places.get( &piece.id ).is_some_and( |places| places.contains( &instance.id ) );
				let loses = |name: &String| {
					names.get( name ).is_some_and( |moves| moves.closes + moves.shuts > 0 )
				};
				if is_here && piece.collections.keys().any( loses ) {
					lambdas.push( piece.name.as_str().into() );
				}
			}
			if people.is_empty() && collections.is_empty() {
				continue;
			}
			shown.push( Json::object( [
				( "id" , instance.id.into() ) ,
				( "name" , instance.name().into() ) ,
				( "people" , Json::List( people.iter().map( change_of ).collect() ) ) ,
				( "collections" , Json::List( collections ) ) ,
				( "lambdas" , Json::List( lambdas ) ) ,
				( "keys" , Json::List( keys.into_iter().map( Json::from ).collect() ) ) ,
			]));
		}
		Ok( Json::object( [ ( "count" , count( shown.len() ) ) , ( "instances" , Json::List( shown ) ) ] ) )
	}

	pub( super ) fn save_security( &self , _: &Call , input: &Input ) -> Result<Json> {
		let level = self.people().save_pick( input )?;
		// The file only shows it, so a file that cannot be changed stops nothing.
		let ( host , data ) = ( self.engine.host() , &self.engine.settings().data_dir );
		let level = New::Text( level.as_str().to_owned() );
		let changes: [ ( &[ &str ] , _ ); 1 ] = [ ( &[ "encryption" , "level" ] , Some( &level ) ) ];
		let is_shown = config::write::change_all( &host.config_file , data , &changes ).is_ok();
		Ok( Json::object( [ ( "is_shown" , is_shown.into() ) ] ) )
	}
}
