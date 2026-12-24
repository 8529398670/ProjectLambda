//! The part of the Repos and releases screen that is about what is live and what came before.

use std::time::Duration;

use anyhow::Result;

use super::{ Manage , id_in };
use crate::encryption::Uuid;
use crate::json::Json;
use crate::logs::Line;
use crate::pieces::records::versions;
use crate::releases::{ Order , record };
use crate::wire::{ Call , Failure , Input };

/// How long a request waits for the end of a build. After that the screen looks by itself.
const LONGEST_WAIT: Duration = Duration::from_secs( 20 );

impl Manage {
	/// The releases of each repo, the newest first, and every page and lambda with its versions.
	pub( super ) fn all_releases( &self , _: &Call , _: &Input ) -> Result<Json> {
		let database = self.people().database();
		let mut repos = Vec::new();
		for ( name , problem ) in self.engine.problems() {
			let releases = database.view( |tx| record::all( tx , &name ) )?;
			let releases = releases.iter().rev().map( |release| {
				let parts = release.parts.iter().map( |part| {
					Json::object( [
						( "id" , part.id.into() ) ,
						( "name" , part.name.as_str().into() ) ,
						( "version" , part.version.into() ) ,
						( "state" , part.state.as_str().into() ) ,
						( "reason" , part.reason.clone().into() ) ,
						( "set" , part.set.into() ) ,
					] )
				} );
				Json::object( [
					( "commit" , release.commit.as_str().into() ) ,
					( "began" , release.began.into() ) ,
					( "ended" , release.ended.into() ) ,
					( "parts" , Json::List( parts.collect() ) ) ,
				] )
			} );
			repos.push( Json::object( [
				( "name" , name.into() ) ,
				( "problem" , problem.into() ) ,
				( "releases" , Json::List( releases.collect() ) ) ,
			] ) );
		}
		let mut pieces = Vec::new();
		for ( id , record ) in self.apps().pieces().records( database )? {
			let mut all = database.view( |tx| versions( tx , id ) )?;
			all.sort_by_key( |( _ , version )| version.found );
			let has_dockerfile =
				self.apps().pieces().by_id( id ).is_some_and( |one| one.has_dockerfile );
			let all = all.iter().rev().map( |( id , version )| {
				Json::object( [
					( "id" , ( *id ).into() ) ,
					( "commit" , version.commit.as_str().into() ) ,
					( "found" , version.found.into() ) ,
					( "built" , version.built.into() ) ,
					( "lived" , version.lived.into() ) ,
					( "size" , version.size.into() ) ,
					(
						"failed" ,
						version.failed.as_ref().map( |failed| failed.reason.clone() ).into() ,
					) ,
				] )
			} );
			pieces.push( Json::object( [
				( "id" , id.into() ) ,
				( "name" , record.folder().into() ) ,
				( "repo" , record.repo.into() ) ,
				( "kind" , record.kind.as_str().into() ) ,
				( "live" , record.live.into() ) ,
				( "previous" , record.previous.into() ) ,
				( "stays" , record.stays.into() ) ,
				( "has_image" , has_dockerfile.into() ) ,
				( "versions" , Json::List( all.collect() ) ) ,
			] ) );
		}
		Ok( Json::object( [ ( "repos" , Json::List( repos ) ) , ( "pieces" , Json::List( pieces ) ) ] ) )
	}

	/// What the build of a version said, with what was refused at its end.
	pub( super ) fn build_log( &self , _: &Call , input: &Input ) -> Result<Json> {
		let ( piece , version ) = ( id_in( input , "id" )? , id_in( input , "version" )? );
		let ( is_cut , lines ) = self.engine.build_log( piece , version )?;
		let lines: Vec<_> = lines.iter().map( Line::for_job ).collect();
		Ok( Json::object( [ ( "lines" , lines.into() ) , ( "is_cut" , is_cut.into() ) ] ) )
	}

	pub( super ) fn build( &self , _: &Call , input: &Input ) -> Result<Json> {
		let is_fresh = input.flag( "is_fresh" )?;
		self.order( input , |name| Order::Build { name , is_fresh } )
	}

	pub( super ) fn go_back( &self , _: &Call , input: &Input ) -> Result<Json> {
		let commit = input.optional_text( "commit" )?.map( str::to_owned );
		self.order( input , |name| Order::GoBack { name , commit } )
	}

	pub( super ) fn follow( &self , _: &Call , input: &Input ) -> Result<Json> {
		self.order( input , |name| Order::Follow { name } )
	}

	/// Gives an order for one page or lambda. `is_working` says that it is not done yet.
	fn order( &self , input: &Input , order: impl FnOnce( String ) -> Order ) -> Result<Json> {
		let id: Uuid = id_in( input , "id" )?;
		let ( name , _ ) = self
			.names()?
			.remove( &id )
			.ok_or_else( || Failure::not_found( "There is no such page or lambda." ) )?;
		let answer = self.engine.order_within( order( name ) , LONGEST_WAIT )?;
		let is_working = answer.is_none();
		let field = |name: &str| match &answer {
			Some( Json::Object( fields ) ) => fields.get( name ).cloned().unwrap_or( Json::Null ) ,
			_ => Json::Null ,
		};
		Ok( Json::object( [
			( "is_working" , is_working.into() ) ,
			( "problem" , field( "problem" ) ) ,
			( "commit" , field( "commit" ) ) ,
			// What went live together with the version it had.
			( "others" , field( "others" ) ) ,
		] ) )
	}
}
