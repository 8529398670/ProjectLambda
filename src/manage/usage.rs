//! The Host screen.

use std::path::Path;

use anyhow::Result;

use super::{ Manage , count };
use crate::COMMIT;
use crate::attached;
use crate::disk::{ Stage , used };
use crate::docs::Docs;
use crate::json::Json;
use crate::wire::{ Call , Input };

/// What a folder or a file takes. One that is not there takes nothing.
fn size_of( path: &Path ) -> Result<u64> {
	if path.is_dir() {
		return Ok( used( path )? );
	}
	Ok( path.metadata().map_or( 0 , |about| about.len() ) )
}

impl Manage {
	/// What takes up the disk and the memory, and what runs now.
	pub( super ) fn usage( &self , _: &Call , _: &Input ) -> Result<Json> {
		let ( host , settings ) = ( self.engine.host() , self.engine.settings() );
		let ( data , space ) = ( &settings.data_dir , &settings.space );
		let mut parts = Vec::new();
		let mut add = |kind: &str , name: Option<String> , bytes: u64| {
			parts.push( Json::object( [
				( "kind" , kind.into() ) ,
				( "name" , name.into() ) ,
				( "bytes" , bytes.into() ) ,
			] ) );
			bytes
		};
		let mut sum = 0;
		for instance in self.people().instances() {
			let folder = data.join( "instances" ).join( instance.id.to_string() );
			let name = ( !instance.is_test ).then( || instance.name.clone() );
			let kind = if instance.is_test { "tests" } else { "instance" };
			sum += add( kind , name , size_of( &folder )? );
		}
		sum += add( "logs" , None , size_of( &data.join( "logs.db" ) )? );
		sum += add( "repos" , None , size_of( &data.join( "repos" ) )? );
		sum += add( "versions" , None , size_of( &data.join( "versions" ) )? );
		let images = host.runner.usage().disk;
		add( "images" , None , images );
		add( "rest" , None , used( data )?.saturating_sub( sum ) );

		let stage = match space.stage()? {
			Stage::Good => "good" ,
			Stage::Low => "low" ,
			Stage::OnlyDocs => "only_docs" ,
			Stage::Full => "full" ,
		};
		let mut collections = Vec::new();
		for id in self.people().instance_names().into_values() {
			let Some( instance ) = self.people().instance( id ) else { continue };
			let files = instance.database.view( attached::sizes )?;
			for one in instance.collections.all() {
				let ( _ , bytes ) = Docs::size_of( &instance , one.id )?;
				let files = files.get( &one.id ).copied().unwrap_or_default();
				let ( copies , trash ) = Docs::size_of_old( &instance , one.id )?;
				collections.push( Json::object( [
					( "name" , one.name.as_str().into() ) ,
					( "instance" , instance.name.as_str().into() ) ,
					( "bytes" , bytes.into() ) ,
					( "file_bytes" , files.bytes.into() ) ,
					( "copy_bytes" , copies.into() ) ,
					( "trash_bytes" , ( trash + files.trash ).into() ) ,
				] ) );
			}
		}
		let names = self.names()?;
		let running = host.sandboxes.running().into_iter().map( |( lambda , since )| {
			Json::object( [
				( "name" , names.get( &lambda ).map( |( name , _ )| name.clone() ).into() ) ,
				( "since" , since.into() ) ,
			] )
		} );
		let ( memory , most_memory , idle ) = host.sandboxes.memory();
		let ( jobs_running , jobs_waiting ) = self.jobs.counts();
		Ok( Json::object( [
			( "commit" , COMMIT.into() ) ,
			(
				"disk" ,
				Json::object( [
					( "most" , space.most().into() ) ,
					( "left" , space.left()?.into() ) ,
					( "stage" , stage.into() ) ,
					( "parts" , Json::List( parts ) ) ,
					// These are in the parts of the instances.
					( "collections" , Json::List( collections ) ) ,
				] ) ,
			) ,
			(
				"memory" ,
				Json::object( [
					( "used" , memory.into() ) ,
					( "most" , most_memory.into() ) ,
					( "idle" , count( idle ) ) ,
				] ) ,
			) ,
			( "running" , Json::List( running.collect() ) ) ,
			( "jobs_running" , count( jobs_running ) ) ,
			( "jobs_waiting" , count( jobs_waiting ) ) ,
			( "has_machines" , host.sandboxes.has_machines().into() ) ,
		] ) )
	}
}
