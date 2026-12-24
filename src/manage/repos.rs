//! The part of the Repos and releases screen that is about the repos themselves.

use anyhow::Result;

use super::Manage;
use crate::config::edit::New;
use crate::config::{ self , Hidden , Repo , Source , write };
use crate::json::Json;
use crate::wire::{ Call , Failure , Input };

/// What of a repo is a secret.
const SECRETS: [ &str; 2 ] = [ "token" , "webhook_secret" ];

fn answer( problem: Option<String> ) -> Json {
	Json::object( [ ( "problem" , problem.into() ) ] )
}

/// Everything of an address up to the repo, which says whose server it is.
fn server_of( address: &str ) -> Option<String> {
	Some( address.strip_prefix( "https://" )?.split( '/' ).next()?.to_ascii_lowercase() )
}

fn secret<'a>( repo: &'a Repo , name: &str ) -> Option<&'a Hidden> {
	match ( name , &repo.source ) {
		( "token" , Source::Git { token , .. } ) => token.as_ref() ,
		( "webhook_secret" , _ ) => repo.webhook_secret.as_ref() ,
		_ => None ,
	}
}

/// What the settings have of a repo: each key, its value, and whether that is a text.
pub( super ) fn settings_of( repo: &Repo ) -> Vec<( String , String , bool )> {
	let mut settings = Vec::new();
	let mut add = |key: &str , value: &str , is_text| {
		settings.push( ( key.to_owned() , value.to_owned() , is_text ) );
	};
	match &repo.source {
		Source::Git { address , .. } => add( "address" , address , true ) ,
		Source::Folder( folder ) => add( "folder" , &folder.display().to_string() , true ) ,
	}
	for name in SECRETS {
		if let Some( secret ) = secret( repo , name ) {
			add( name , secret.reveal() , true );
		}
	}
	add( "check_every" , &format!( "{}s" , repo.check_every.as_secs() ) , false );
	settings
}

impl Manage {
	/// The repos as the file has them now.
	pub( super ) fn repos( &self ) -> Result<Vec<Repo>> {
		Ok( config::load_file( &self.engine.host().config_file )?.0.repos )
	}

	fn repo( &self , input: &Input ) -> Result<Repo> {
		let name = input.text( "name" )?;
		let found = self.repos()?.into_iter().find( |repo| repo.name == name );
		Ok( found.ok_or_else( || Failure::not_found( "There is no such repo." ) )? )
	}

	/// Every repo. A secret only says whether it is there.
	pub( super ) fn all_repos( &self , _: &Call , _: &Input ) -> Result<Json> {
		let problems = self.engine.problems();
		let repos = self.repos()?.into_iter().map( |repo| {
			let ( address , folder ) = match &repo.source {
				Source::Git { address , .. } => ( Some( address.clone() ) , None ) ,
				Source::Folder( folder ) => ( None , Some( folder.display().to_string() ) ) ,
			};
			let hook = format!( "{}/_host/hooks/repo/{}" , self.people().address() , repo.name );
			Json::object( [
				( "name" , repo.name.as_str().into() ) ,
				( "address" , address.into() ) ,
				( "folder" , folder.into() ) ,
				( "has_token" , secret( &repo , "token" ).is_some().into() ) ,
				( "has_webhook_secret" , repo.webhook_secret.is_some().into() ) ,
				( "check_every" , repo.check_every.as_secs().into() ) ,
				( "hook" , hook.into() ) ,
				( "problem" , problems.get( &repo.name ).cloned().flatten().into() ) ,
			] )
		} );
		let is_replaced = write::is_replaced( &self.engine.host().config_file );
		Ok( Json::object( [
			( "items" , Json::List( repos.collect() ) ) ,
			( "is_replaced" , is_replaced.into() ) ,
		] ) )
	}

	pub( super ) fn add_repo( &self , _: &Call , input: &Input ) -> Result<Json> {
		let token = input.optional_text( "token" )?.filter( |token| !token.is_empty() );
		let token = token.map( |token| Hidden::new( token.to_owned() ) );
		let done = self.engine.add_repo( input.text( "name" )? , input.text( "address" )? , token )?;
		Ok( answer( done.err() ) )
	}

	/// Changes what the input names, and leaves the rest. An empty text takes a secret away.
	pub( super ) fn change_repo( &self , _: &Call , input: &Input ) -> Result<Json> {
		let repo = self.repo( input )?;
		if matches!( repo.source , Source::Folder( _ ) ) {
			let message = "A folder of the machine is changed in config.yaml.";
			return Err( Failure::not_supported( message ).into() );
		}
		let address = input.optional_text( "address" )?.map( |text| New::Text( text.to_owned() ) );
		let every = input.optional_number( "check_every" )?;
		let every = every.map( |seconds| New::Plain( format!( "{seconds}s" ) ) );
		let mut changes = vec![ ( "address" , address ) , ( "check_every" , every ) ];
		changes.retain( |( _ , new )| new.is_some() );
		for name in SECRETS {
			if let Some( text ) = input.optional_text( name )? {
				let new = Some( text ).filter( |text| !text.is_empty() );
				changes.push( ( name , new.map( |text| New::Text( text.to_owned() ) ) ) );
			}
		}
		// A token is for the server that it was made on.
		let is_elsewhere = |new: &str| match &repo.source {
			Source::Git { address , .. } => server_of( new ) != server_of( address ) ,
			Source::Folder( _ ) => false ,
		};
		if input.optional_text( "address" )?.is_some_and( is_elsewhere )
			&& changes.iter().all( |( key , _ )| *key != "token" )
		{
			changes.push( ( "token" , None ) );
		}
		let paths: Vec<_> = changes.iter().map( |( key , _ )| [ "repos" , &repo.name , key ] ).collect();
		let changes =
			paths.iter().zip( &changes ).map( |( path , ( _ , new ) )| ( &path[ .. ] , new.as_ref() ) );
		Ok( answer( self.engine.change_repos( &changes.collect::<Vec<_>>() )?.err() ) )
	}

	/// Takes one out of the settings. Its pages and lambdas end, and their data stays. It can
	/// come back.
	pub( super ) fn remove_repo( &self , _: &Call , input: &Input ) -> Result<Json> {
		let repo = self.repo( input )?;
		// First, so that a stop in between loses nothing.
		let noted = self.keeping.note_repo( &repo.name , settings_of( &repo ) )?;
		let problem = self.engine.change_repos( &[ ( &[ "repos" , &repo.name ] , None ) ] )?.err();
		if problem.is_some() {
			self.keeping.forget( noted )?;
		}
		Ok( answer( problem ) )
	}

	/// The one verb that gives a token or a secret as it is.
	pub( super ) fn show_secret( &self , _: &Call , input: &Input ) -> Result<Json> {
		let ( repo , name ) = ( self.repo( input )? , input.text( "secret" )? );
		if !SECRETS.contains( &name ) {
			let message = "secret must be token or webhook_secret.";
			return Err( Failure::bad_input( "secret" , message ).into() );
		}
		Ok( Json::object( [ ( "value" , secret( &repo , name ).map( Hidden::reveal ).into() ) ] ) )
	}

	/// Has the repos looked at now.
	pub( super ) fn look_at_repos( &self , _: &Call , _: &Input ) -> Result<Json> {
		Ok( Json::object( [ ( "look" , self.engine.ask().into() ) ] ) )
	}

	/// Whether everything is done that such a look found.
	pub( super ) fn is_look_done( &self , _: &Call , input: &Input ) -> Result<Json> {
		let look = input.optional_number( "look" )?.unwrap_or( 0 );
		Ok( Json::object( [ ( "is_done" , self.engine.is_done( look ).into() ) ] ) )
	}
}
