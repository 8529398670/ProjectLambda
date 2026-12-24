//! The Logs screen.

use anyhow::Result;
use jiff::Timestamp;

use super::{ Manage , id_in , optional_id };
use crate::json::Json;
use crate::logs::{ Mark , Wanted };
use crate::wire::{ Call , Failure , Input };

/// How many lines one answer has if the caller does not say, and at most.
const USUAL: u64 = 200;
const MOST: u64 = 1000;

fn time_in( input: &Input , name: &str ) -> Result<Option<i64> , Failure> {
	let wrong = |_| Failure::bad_input( name , &format!( "{name} must be a time." ) );
	let time = input.optional_text( name )?.map( str::parse::<Timestamp> ).transpose();
	Ok( time.map_err( wrong )?.map( Timestamp::as_millisecond ) )
}

impl Manage {
	/// Whose lines there can be.
	pub( super ) fn log_sources( &self , _: &Call , _: &Input ) -> Result<Json> {
		let pieces = self.names()?.into_iter().map( |( id , ( name , kind ) )| {
			Json::object( [
				( "id" , id.into() ) ,
				( "name" , name.into() ) ,
				( "kind" , kind.as_str().into() ) ,
			] )
		} );
		// Checks and builds are in the one for tests.
		let instances = self.people().instances().into_iter().map( |instance| instance.to_json() );
		Ok( Json::object( [
			( "pieces" , Json::List( pieces.collect() ) ) ,
			( "instances" , Json::List( instances.collect() ) ) ,
		] ) )
	}

	pub( super ) fn read_logs( &self , call: &Call , input: &Input ) -> Result<Json> {
		let limit = input.optional_number( "limit" )?.unwrap_or( USUAL );
		if !( 1..=MOST ).contains( &limit ) {
			let message = format!( "limit can be 1 to {MOST}." );
			return Err( Failure::bad_input( "limit" , &message ).into() );
		}
		let before = input.optional_text( "cursor" )?.filter( |text| !text.is_empty() );
		let before = before.map( str::parse::<Mark> ).transpose();
		let wanted = Wanted {
			instance: optional_id( input , "instance" )? ,
			piece: optional_id( input , "piece" )? ,
			request: optional_id( input , "request" )? ,
			level: input.optional_text( "level" )?.map( str::to_owned ) ,
			text: input.optional_text( "text" )?.map( str::to_lowercase ) ,
			since: time_in( input , "since" )?.unwrap_or( 0 ) ,
			until: time_in( input , "until" )?.unwrap_or( i64::MAX / 2 ) ,
			before: before
				.map_err( |_| Failure::bad_input( "cursor" , "That cursor is not good." ) )? ,
		};
		let found = self.engine.host().logs.read( &wanted , usize::try_from( limit )? )?;
		let names = self.names()?;
		let mut items = Vec::new();
		for ( _ , source , line ) in found.lines {
			let Json::Object( mut shown ) = line.for_job() else { continue };
			let ( name , kind ) = names.get( &source.piece ).cloned().unzip();
			let instance = self.people().instance( source.instance );
			shown.extend( [
				( "request".to_owned() , line.request.into() ) ,
				( "piece".to_owned() , source.piece.into() ) ,
				( "name".to_owned() , name.into() ) ,
				( "kind".to_owned() , kind.map( |kind| kind.as_str() ).into() ) ,
				( "instance".to_owned() , instance.map( |one| one.to_json() ).into() ) ,
			] );
			let shown = Json::Object( shown );
			call.hold( &shown , shown.texts() as u64 )?;
			items.push( shown );
		}
		let next = found.next.map( |mark| mark.to_string() ).unwrap_or_default();
		Ok( Json::object( [ ( "items" , Json::List( items ) ) , ( "next" , next.into() ) ] ) )
	}

	/// The times of each lambda, the slowest first.
	pub( super ) fn times( &self , _: &Call , _: &Input ) -> Result<Json> {
		let names = self.names()?;
		let name_of = |id| names.get( &id ).map( |( name , _ )| name.clone() ).into();
		let mut times = self.engine.host().sandboxes.times( Timestamp::now() );
		times.sort_by_key( |one| std::cmp::Reverse( one.usual ) );
		let items = times.iter().map( |one| one.to_json( name_of ) ).collect();
		Ok( Json::object( [ ( "items" , Json::List( items ) ) ] ) )
	}

	/// Does not show an advice for a lambda again.
	pub( super ) fn dismiss( &self , _: &Call , input: &Input ) -> Result<Json> {
		let ( id , advice ) = ( id_in( input , "id" )? , input.text( "advice" )? );
		if advice.len() > 20 || !self.engine.host().sandboxes.dismiss( id , advice ) {
			return Err( Failure::not_found( "There is no such lambda or advice." ).into() );
		}
		Ok( Json::object( [] ) )
	}
}
