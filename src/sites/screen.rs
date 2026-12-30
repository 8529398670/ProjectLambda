//! What the shell shows of public sites, and what the owner does there.

use std::collections::BTreeSet;
use std::process::Stdio;
use std::time::Duration;

use anyhow::Result;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use jiff::Timestamp;

use super::record::{ self , OfApp , Public , Version };
use super::{ Sites , lock };
use crate::curl;
use crate::encryption::{ Uuid , random };
use crate::json::Json;
use crate::wire::{ Call , Failure , Input };

/// Where the site server answers with what the host looks for.
const PROBE: &str = "/.well-known/projectlambda";
/// How often it is looked for, with a pause before each. The server reads its lists once a second.
const TRIES: u32 = 4;
const PAUSE: Duration = Duration::from_millis( 1500 );
/// How many paths of an older version the screen shows.
const MOST_SHOWN: usize = 200;

fn no_site() -> Failure {
	Failure::not_found( "There is no such site." )
}

impl Sites {
	fn read_app( input: &Input ) -> Result<Uuid , Failure> {
		input.text( "app" )?.parse().map_err( |_| no_site() )
	}

	/// The site that an input names, if the person manages it: the owner, or somebody who manages its
	/// instance.
	fn managed( &self , call: &Call , input: &Input ) -> Result<( OfApp , Public )> {
		let ( app , name ) = ( Self::read_app( input )? , input.text( "name" )? );
		let all = self.parts.apps.public_sites_of( app )?.into_iter();
		let found = all.filter( |one| one.name == name );
		let found = found.into_iter().find_map( |one| Some( ( one.allowed.clone()? , one ) ) );
		let ( allowed , one ) = found.ok_or_else( no_site )?;
		self.parts.people.check_manages( call.signed_in()?.person , allowed.instance )?;
		Ok( ( one , allowed ) )
	}

	fn show_public( &self , site: &Public ) -> Json {
		let instance = self.parts.people.instance( site.instance );
		let pieces = self.parts.apps.pieces();
		let by = site.published_by.iter();
		let by =
			by.map( |id| pieces.by_id( *id ).map_or_else( String::new , |piece| piece.name.clone() ) );
		let texts = |all: &BTreeSet<String>| all.iter().cloned().collect::<Vec<_>>();
		Json::object( [
			( "address" , site.address.as_str().into() ) ,
			( "instance" , instance.map( |instance| instance.name() ).into() ) ,
			( "published_by" , by.collect::<Vec<_>>().into() ) ,
			( "allowed_hosts" , texts( &site.allowed_hosts ).into() ) ,
			( "framed_by" , texts( &site.framed_by ).into() ) ,
		])
	}

	/// All sites that the person manages.
	pub( super ) fn settings( &self , call: &Call , _: &Input ) -> Result<Json> {
		let person = call.signed_in()?.person;
		let is_owner = self.parts.people.is_owner( person )?;
		let mut items = Vec::new();
		for one in self.parts.apps.public_sites()? {
			let counts = one.allowed.as_ref();
			let is_theirs = counts.is_some_and( |site| {
				self.parts.people.check_manages( person , site.instance ).is_ok()
			});
			if !is_owner && !is_theirs {
				continue;
			}
			let waits = counts != Some( &one.in_file );
			let found = self.database().view( |tx| {
				let Some( site ) = record::site_at( tx , &one.place() )? else { return Ok( None ) };
				let versions = record::versions( tx , site.id )?;
				let live = versions.into_iter().find( |( number , _ )| Some( *number ) == site.live );
				let of_site = record::updates( tx )?.into_iter();
				let times: Vec<_> = of_site
					.filter( |( _ , update )| update.site == site.id )
					.filter_map( |( _ , update )| update.at )
					.collect();
				let used = record::used( tx , site.id )?;
				Ok( Some( ( site , live , times , used ) ) )
			})?;
			let mut about = vec![
				( "app" , one.app.into() ) ,
				( "app_name" , one.app_name.as_str().into() ) ,
				( "name" , one.name.as_str().into() ) ,
				( "is_owner" , is_owner.into() ) ,
				( "allowed" , counts.map( |site| self.show_public( site ) ).into() ) ,
			];
			// What waits for a yes is for the owner.
			if waits && is_owner {
				about.push( ( "wanted" , self.show_public( &one.in_file ) ) );
				about.push( ( "sum" , one.in_file.sum().into() ) );
			}
			if let Some( ( site , live , times , used ) ) = found {
				let is_behind = lock( &self.behind ).contains( &one.place() );
				let behind = is_behind.then( || {
					"Visitors still see it as it was before, because the disk did not take the change. The host goes on trying.".to_owned()
				});
				about.push( ( "problem" , behind.or( site.problem ).into() ) );
				about.push( ( "used" , used.into() ) );
				about.push( ( "times" , Json::List( times.into_iter().map( Json::from ).collect() ) ) );
				if let Some( ( number , version ) ) = live {
					about.push( ( "live" , show_version( number , &version ) ) );
				}
			}
			items.push( Json::object( about ) );
		}
		Ok( Json::object( [ ( "items" , Json::List( items ) ) ] ) )
	}

	/// Has a site count as the screen showed it.
	pub( super ) fn allow( &self , call: &Call , input: &Input ) -> Result<Json> {
		self.parts.people.check_owner( call )?;
		let ( app , name ) = ( Self::read_app( input )? , input.text( "name" )? );
		if !self.parts.apps.allow_site( app , name , input.text( "sum" )? )? {
			return Err( Failure::changed( None ).into() );
		}
		self.put_live( Some( &record::place_of( app , name ) ) )?;
		self.parts.people.note( call , "sites.allow" , name )?;
		Ok( Json::Null )
	}

	/// The versions that are kept, each with what going back to it would bring back.
	pub( super ) fn versions( &self , call: &Call , input: &Input ) -> Result<Json> {
		let ( one , _ ) = self.managed( call , input )?;
		self.database().view( |tx| {
			let Some( site ) = record::site_at( tx , &one.place() )? else {
				return Ok( Json::object( [ ( "items" , Json::List( Vec::new() ) ) ] ) );
			};
			let live = record::live( tx , &site )?;
			let mut items = Vec::new();
			for ( number , version ) in record::versions( tx , site.id )?.into_iter().rev() {
				let Json::Object( mut item ) = show_version( number , &version ) else { continue };
				if site.live != Some( number ) {
					let old = record::manifest( tx , site.id , number )?.unwrap_or_default();
					let back = old.files.keys().filter( |path| !live.files.contains_key( *path ) );
					let back: Vec<_> = back.cloned().collect();
					item.insert( "returns".to_owned() , ( back.len() as u64 ).into() );
					let shown = back.into_iter().take( MOST_SHOWN ).collect::<Vec<_>>();
					item.insert( "paths".to_owned() , shown.into() );
				}
				item.insert( "is_live".to_owned() , ( site.live == Some( number ) ).into() );
				items.push( Json::Object( item ) );
			}
			Ok( Json::object( [ ( "items" , Json::List( items ) ) ] ) )
		})
	}

	/// Makes an older version the live one again.
	pub( super ) fn go_back( &self , call: &Call , input: &Input ) -> Result<Json> {
		let ( one , allowed ) = self.managed( call , input )?;
		let number = input.optional_number( "version" )?;
		let number =
			number.ok_or_else( || Failure::bad_input( "version" , "version is missing." ) )?;
		let changing = lock( &self.changing );
		let made = self.database().update( |tx| {
			let mut site = record::site_at( tx , &one.place() )?.ok_or_else( no_site )?;
			let old = record::manifest( tx , site.id , number )?;
			let old =
				old.ok_or_else( || Failure::not_found( "This version is not kept any more." ) )?;
			for hash in old.hashes() {
				let kept = record::kept( tx , site.id , hash )?;
				let is_there =
					kept.map( |kept| super::kept::is_there( &self.parts.data_dir , &kept ) );
				if !is_there.transpose()?.unwrap_or_default() {
					let message = "A file of this version is lost, so it cannot come back.";
					return Err( Failure::not_possible( message ).into() );
				}
			}
			let live = record::live( tx , &site )?;
			let changed =
				old.files.iter().filter( |( path , entry )| live.files.get( *path ) != Some( entry ) );
			let gone = live.files.keys().filter( |path| !old.files.contains_key( *path ) );
			let version = Version {
				made: Timestamp::now() ,
				lambda: None ,
				same_as: Some( number ) ,
				files: 0 ,
				changed: ( changed.count() + gone.count() ) as u64 ,
			};
			self.go_live( tx , &one.place() , &mut site , ( version , &old ) )
		})?;
		drop( changing );
		self.put_live( Some( &one.place() ) )?;
		self.parts.people.note( call , "sites.go_back" , allowed.host() )?;
		Ok( Json::object( [ ( "version" , made.into() ) ] ) )
	}

	/// Looks whether the address of a site leads to the site server.
	pub( super ) fn test( &self , call: &Call , input: &Input ) -> Result<Json> {
		self.parts.people.check_owner( call )?;
		let ( one , allowed ) = self.managed( call , input )?;
		let ( place , probe ) = ( one.place() , URL_SAFE_NO_PAD.encode( random::<16>() ) );
		lock( &self.probes ).insert( place.clone() , probe.clone() );
		call.seat.leave();
		let found = self.put_live( Some( &place ) ).map( |_| look_for( &allowed.address , &probe ) );
		lock( &self.probes ).remove( &place );
		self.put_live( Some( &place ) )?;
		Ok( Json::object( [ ( "found" , found?.into() ) ] ) )
	}
}

fn show_version( number: u64 , version: &Version ) -> Json {
	Json::object( [
		( "version" , number.into() ) ,
		( "made" , version.made.into() ) ,
		( "lambda" , version.lambda.clone().into() ) ,
		( "same_as" , version.same_as.into() ) ,
		( "files" , version.files.into() ) ,
		( "changed" , version.changed.into() ) ,
	])
}

/// Gives `yes`, `other` if something else answers there, or `nobody`.
fn look_for( address: &str , probe: &str ) -> &'static str {
	let mut found = "nobody";
	for _ in 0..TRIES {
		std::thread::sleep( PAUSE );
		let answer = curl::command( "5" )
			.args( [ "--max-filesize" , "4096" ] )
			.args( [ "--proto" , "=http,https" , "--url" , &format!( "{address}{PROBE}" ) ] )
			.stdin( Stdio::null() )
			.stderr( Stdio::null() )
			.output();
		let Ok( answer ) = answer.filter_success() else { continue };
		if answer == probe.as_bytes() {
			return "yes";
		}
		found = "other";
	}
	found
}

trait FilterSuccess {
	fn filter_success( self ) -> Result<Vec<u8> , ()>;
}

impl FilterSuccess for std::io::Result<std::process::Output> {
	fn filter_success( self ) -> Result<Vec<u8> , ()> {
		self.ok().filter( |out| out.status.success() ).map( |out| out.stdout ).ok_or( () )
	}
}
