//! What the owner removed and can bring back, and how much room old things take.

use anyhow::Result;
use jiff::Timestamp;

use super::instances::docs_in;
use super::{ Manage , id_in };
use crate::docs::Docs;
use crate::json::Json;
use crate::wire::{ Call , Failure , Input };

/// The longest that something can be old, in seconds.
const LONGEST: u64 = 100 * 365 * 24 * 60 * 60;

impl Manage {
	/// Removed instances, collections, apps and repos.
	pub( super ) fn all_removed( &self , _: &Call , _: &Input ) -> Result<Json> {
		let mut items = Vec::new();
		for one in self.keeping.all()? {
			let docs = match &one.instance {
				Some( instance ) if one.kind == "instance" => Some( docs_in( instance )? ) ,
				Some( instance ) => Some( Docs::size_of( instance , one.id )?.docs ) ,
				None => None ,
			};
			items.push( Json::object( [
				( "kind" , one.kind.into() ) ,
				( "id" , one.id.into() ) ,
				( "name" , one.name.into() ) ,
				( "instance" , one.instance.map( |instance| instance.name() ).into() ) ,
				( "docs" , docs.into() ) ,
				( "at" , one.at.into() ) ,
				( "until" , one.until.into() ) ,
			] ) );
		}
		Ok( Json::object( [ ( "items" , Json::List( items ) ) ] ) )
	}

	pub( super ) fn restore_removed( &self , _: &Call , input: &Input ) -> Result<Json> {
		let done = self.keeping.restore( id_in( input , "id" )? )?;
		Ok( Json::object( [ ( "problem" , done.err().into() ) ] ) )
	}

	pub( super ) fn purge_removed( &self , _: &Call , input: &Input ) -> Result<Json> {
		self.keeping.purge( id_in( input , "id" )? )?;
		Ok( Json::object( [] ) )
	}

	/// Deletes old copies, or what is in the trash, or both, that are older than some seconds.
	pub( super ) fn shorten( &self , _: &Call , input: &Input ) -> Result<Json> {
		let ( copies , trash ) = ( input.flag( "copies" )? , input.flag( "trash" )? );
		if !copies && !trash {
			return Err( Failure::bad_input( "trash" , "Say whether copies or trash go." ).into() );
		}
		let age = input.optional_number( "older_than" )?.unwrap_or( 0 ).min( LONGEST );
		let end = Timestamp::now() - std::time::Duration::from_secs( age );
		self.keeping.shorten( copies , trash , end )?;
		Ok( Json::object( [] ) )
	}
}
