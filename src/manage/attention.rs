//! What needs the owner. Each entry says of what kind it is, and the shell knows the screen for
//! it.

use anyhow::Result;
use jiff::Timestamp;

use super::Manage;
use crate::backup::{ Needs , TestNeeds };
use crate::config::write;
use crate::disk::Stage;
use crate::json::Json;
use crate::pieces::PieceKind;
use crate::releases::record::{ self , State };
use crate::update;
use crate::wire::{ Call , Input };

fn entry( kind: &str , name: &str , reason: Option<String> ) -> Json {
	Json::object( [ ( "kind" , kind.into() ) , ( "name" , name.into() ) , ( "reason" , reason.into() ) ] )
}

impl Manage {
	pub( super ) fn attention( &self , _: &Call , _: &Input ) -> Result<Json> {
		let ( host , mut items ) = ( self.engine.host() , Vec::new() );
		if write::is_replaced( &host.config_file ) {
			items.push( entry( "config" , "config.yaml" , None ) );
		}
		let stage = self.engine.settings().space.stage()?;
		if stage < Stage::Good {
			items.push( entry( "disk" , "" , None ) );
		}
		match self.backups.needs()? {
			Needs::Nothing => {}
			Needs::Keys => items.push( entry( "keys" , "" , None ) ) ,
			Needs::Place => items.push( entry( "backup_place" , "" , None ) ) ,
			Needs::Late( problem ) => items.push( entry( "backup_late" , "" , problem ) ) ,
		}
		match self.backups.test_needs()? {
			TestNeeds::Nothing => {}
			TestNeeds::Machine => items.push( entry( "restore_test_machine" , "" , None ) ) ,
			TestNeeds::Failed( problem ) => {
				items.push( entry( "restore_test_failed" , "" , Some( problem ) ) );
			}
			TestNeeds::Slow => items.push( entry( "restore_test_slow" , "" , None ) ) ,
			TestNeeds::Late => items.push( entry( "restore_test_late" , "" , None ) ) ,
		}
		if let Some( back ) = self.people().database().view( update::went_back )? {
			items.push( entry( "update_failed" , "" , Some( back.reason ) ) );
		}
		for ( name , problem ) in self.engine.problems() {
			if let Some( problem ) = problem {
				items.push( entry( "repo" , &name , Some( problem ) ) );
			}
			let newest =
				self.people().database().view( |tx| Ok( record::all( tx , &name )?.pop() ) )?;
			for part in newest.into_iter().flat_map( |release| release.parts ) {
				if part.state == State::Failed {
					items.push( entry( "release" , &part.name , part.reason ) );
				}
			}
		}
		for app in self.apps().shown()? {
			if let Some( problem ) = app.problem {
				items.push( entry( "app" , &app.slug , Some( problem ) ) );
			}
		}
		// A lambda without a secret that it lists fails once it asks for it.
		let places = self.apps().places();
		for piece in self.apps().pieces().all().iter().filter( |one| one.kind == PieceKind::Lambda )
		{
			for id in places.get( &piece.id ).into_iter().flatten() {
				let Some( instance ) = self.people().instance( *id ) else { continue };
				for secret in piece.secrets.iter().filter( |name| !instance.secrets.has( name ) ) {
					let place = format!( "{secret} ({})" , instance.name );
					items.push( entry( "secret" , &piece.name , Some( place ) ) );
				}
			}
		}
		let names = self.names()?;
		for times in host.sandboxes.times( Timestamp::now() ) {
			if let Some( ( name , _ ) ) =
				names.get( &times.lambda ).filter( |_| !times.advice.is_empty() )
			{
				items.push( entry( "slow" , name , None ) );
			}
		}
		Ok( Json::object( [ ( "items" , Json::List( items ) ) ] ) )
	}
}
