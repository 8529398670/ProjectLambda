//! What needs the owner. Each entry says of what kind it is, and the shell knows the screen for
//! it.

use anyhow::Result;
use jiff::{ SignedDuration , Timestamp };

use super::{ Manage , count };
use crate::alerts::{ Alerts , Entry };
use crate::backup::{ Needs , TestNeeds };
use crate::config::write;
use crate::disk::Stage;
use crate::json::Json;
use crate::lambdas::failing;
use crate::pieces::PieceKind;
use crate::releases::record::{ self , State };
use crate::update;
use crate::wire::{ Call , Failure , Input };

const DAY: SignedDuration = SignedDuration::from_hours( 24 );

/// How many lines of the activity log one answer has if the caller does not say, and at most.
const USUAL: u64 = 50;
const MOST: u64 = 500;

fn entry( kind: &'static str , name: &str , reason: Option<String> ) -> Entry {
	Entry { kind , name: name.to_owned() , reason , level: 0 }
}

impl Manage {
	pub( super ) fn attention( &self , _: &Call , _: &Input ) -> Result<Json> {
		let all = self.entries()?;
		let ( left , later ) = self
			.people()
			.database()
			.view( |tx| Alerts::without_later( tx , all , Timestamp::now() ) )?;
		let shown = left.into_iter().map( |one| {
			Json::object( [
				( "kind" , one.kind.into() ) ,
				( "name" , one.name.into() ) ,
				( "reason" , one.reason.into() ) ,
			])
		});
		Ok( Json::object( [ ( "items" , Json::List( shown.collect() ) ) , ( "later" , count( later ) ) ] ) )
	}

	/// Leaves something out for a day or a week, unless it gets worse.
	pub( super ) fn put_off( &self , _: &Call , input: &Input ) -> Result<Json> {
		let time = match input.text( "for" )? {
			"day" => DAY ,
			"week" => DAY * 7 ,
			_ => return Err( Failure::bad_input( "for" , "for must be day or week." ).into() ) ,
		};
		let ( kind , name ) = ( input.text( "kind" )? , input.text( "name" )? );
		let found = self.entries()?.into_iter().find( |one| one.kind == kind && one.name == name );
		// It is over already.
		if let Some( one ) = found {
			self.alerts.put_off( &one , time , Timestamp::now() )?;
		}
		Ok( Json::Null )
	}

	pub( super ) fn activity( &self , _: &Call , input: &Input ) -> Result<Json> {
		let limit = input.optional_number( "limit" )?.unwrap_or( USUAL );
		if !( 1..=MOST ).contains( &limit ) {
			let message = format!( "limit can be 1 to {MOST}." );
			return Err( Failure::bad_input( "limit" , &message ).into() );
		}
		let before = input.optional_text( "cursor" )?.filter( |text| !text.is_empty() );
		self.people().activity( before , usize::try_from( limit )? )
	}

	/// Everything that needs the owner now.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn entries( &self ) -> Result<Vec<Entry>> {
		let ( host , mut items ) = ( self.engine.host() , Vec::new() );
		if write::is_replaced( &host.config_file ) {
			items.push( entry( "config" , "config.yaml" , None ) );
		}
		if let Some( level ) = self.asked_level() {
			items.push( entry( "pick" , level.as_str() , None ) );
		}
		let stage = self.engine.settings().space.stage()?;
		if stage < Stage::Good {
			let level = match stage {
				Stage::Good | Stage::Low => 0 ,
				Stage::OnlyDocs => 1 ,
				Stage::Full => 2 ,
			};
			items.push( Entry { level , ..entry( "disk" , "" , None ) } );
		}
		// Nothing there makes backups of a packed app. Whoever runs it has its folder.
		let is_packed = self.people().pack().is_some();
		match self.backups.needs()? {
			// Without a place the owner wants none.
			Needs::Nothing | Needs::Place => {}
			_ if is_packed => {}
			Needs::Keys => items.push( entry( "keys" , "" , None ) ) ,
			Needs::Late( problem ) => items.push( entry( "backup_late" , "" , problem ) ) ,
		}
		match self.backups.test_needs()? {
			TestNeeds::Nothing => {}
			_ if is_packed => {}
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
		let sites = self.apps().public_sites()?;
		for site in sites.iter().filter( |one| one.allowed.as_ref() != Some( &one.in_file ) ) {
			let name = format!( "{} ({})" , site.name , site.app_name );
			items.push( entry( "site_waits" , &name , Some( site.in_file.address.clone() ) ) );
		}
		for ( app , name , problem ) in self.people().database().view( crate::sites::problems )? {
			if let Some( site ) = sites.iter().find( |one| one.app == app && one.name == name ) {
				let name = format!( "{name} ({})" , site.app_name );
				items.push( entry( "site_problem" , &name , Some( problem ) ) );
			}
		}
		// A lambda without a secret that it lists fails once it asks for it.
		let places = self.apps().places();
		for piece in self.apps().pieces().all().iter().filter( |one| one.kind == PieceKind::Lambda )
		{
			for id in places.get( &piece.id ).into_iter().flatten() {
				let Some( instance ) = self.people().instance( *id ) else { continue };
				for secret in piece.secrets.iter().filter( |name| !instance.secrets.has( name ) ) {
					let place = format!( "{secret} ({})" , instance.name() );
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
		for ( lambda , version ) in self.people().database().view( failing )? {
			// Another version may be good.
			let is_live =
				self.apps().pieces().by_id( lambda ).is_some_and( |one| one.version == version );
			if let Some( ( name , _ ) ) = names.get( &lambda ).filter( |_| is_live ) {
				items.push( entry( "lambda" , name , None ) );
			}
		}
		items.extend( self.alerts.needs() );
		Ok( items )
	}
}
