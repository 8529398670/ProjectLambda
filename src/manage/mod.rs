//! What the settings screens of the owner ask for. Each verb here is for the shell only, and
//! one place decides that its person is the owner.

mod apps;
mod attention;
mod backups;
mod collections;
mod draft;
mod logs;
mod releases;
mod repos;
mod trash;
mod undo;
mod usage;

use std::collections::BTreeMap;
use std::sync::Arc;

use anyhow::Result;

use crate::apps::Apps;
use crate::backup::Backups;
use crate::encryption::Uuid;
use crate::jobs::Jobs;
use crate::json::Json;
use crate::keeping::Keeping;
use crate::people::{ Instance , People };
use crate::pieces::PieceKind;
use crate::releases::Engine;
use crate::wire::{ Call , Failure , Input , Kind , Registry , Verb };

/// Adds and answers those verbs.
pub struct Manage {
	engine: Arc<Engine> ,
	jobs: Arc<Jobs> ,
	keeping: Arc<Keeping> ,
	backups: Arc<Backups> ,
}

type Do = fn( &Manage , &Call , &Input ) -> Result<Json>;

/// Every verb with whether it changes something.
const VERBS: [ ( &str , bool , Do ); 38 ] = [
	( "apps.all" , false , Manage::all_apps ) ,
	( "apps.go_back" , true , Manage::go_back_app ) ,
	( "apps.look" , false , Manage::look_at_app ) ,
	( "apps.remove" , true , Manage::remove_app ) ,
	( "apps.save" , true , Manage::save_app ) ,
	( "attention.list" , false , Manage::attention ) ,
	( "backups.list" , false , Manage::all_backups ) ,
	( "backups.start" , true , Manage::start_backup ) ,
	( "collections.all" , false , Manage::all_collections ) ,
	( "collections.count" , false , Manage::count_collection ) ,
	( "collections.look" , false , Manage::look_at_collection ) ,
	( "collections.remove" , true , Manage::remove_collection ) ,
	( "collections.save" , true , Manage::save_collection ) ,
	( "collections.set_mode" , true , Manage::set_mode ) ,
	( "host.usage" , false , Manage::usage ) ,
	( "keys.confirm" , true , Manage::confirm_keys ) ,
	( "logs.dismiss" , true , Manage::dismiss ) ,
	( "logs.read" , false , Manage::read_logs ) ,
	( "logs.sources" , false , Manage::log_sources ) ,
	( "logs.times" , false , Manage::times ) ,
	( "releases.build" , true , Manage::build ) ,
	( "releases.follow" , true , Manage::follow ) ,
	( "releases.go_back" , true , Manage::go_back ) ,
	( "releases.list" , false , Manage::all_releases ) ,
	( "releases.log" , false , Manage::build_log ) ,
	( "repos.add" , true , Manage::add_repo ) ,
	( "repos.all" , false , Manage::all_repos ) ,
	( "repos.change" , true , Manage::change_repo ) ,
	( "repos.is_done" , false , Manage::is_look_done ) ,
	( "repos.look" , true , Manage::look_at_repos ) ,
	( "repos.remove" , true , Manage::remove_repo ) ,
	// It changes nothing, but it gives a secret.
	( "repos.show" , true , Manage::show_secret ) ,
	( "settings.changes" , false , Manage::setting_changes ) ,
	( "settings.undo" , true , Manage::take_back ) ,
	( "trash.list" , false , Manage::all_removed ) ,
	( "trash.purge" , true , Manage::purge_removed ) ,
	( "trash.restore" , true , Manage::restore_removed ) ,
	( "trash.shorten" , true , Manage::shorten ) ,
];

/// The name of every verb, for tests.
#[ cfg( test ) ]
pub( crate ) fn verb_names() -> impl Iterator<Item = &'static str> {
	VERBS.iter().map( |( name , .. )| *name )
}

impl Manage {
	#[ must_use ]
	pub fn new(
		engine: Arc<Engine> ,
		jobs: Arc<Jobs> ,
		keeping: Arc<Keeping> ,
		backups: Arc<Backups> ,
	) -> Arc<Self> {
		Arc::new( Self { engine , jobs , keeping , backups } )
	}

	/// Adds the verbs of this module.
	pub fn register( self: &Arc<Self> , registry: &mut Registry ) {
		for ( name , changes , run ) in VERBS {
			let manage = Arc::clone( self );
			let verb = Verb { name , callers: &[ Kind::Session ] , changes , before_setup: false };
			registry.add( verb , move |call , input| {
				if !manage.people().is_owner( call.signed_in()?.person )? {
					return Err( Failure::not_allowed( "Only the owner can do this." ).into() );
				}
				let watched = manage.watch( name , input )?;
				let answer = run( &manage , call , input )?;
				if let Some( watched ) = watched {
					manage.note( call , watched , input , &answer )?;
				}
				Ok( answer )
			} );
		}
	}

	fn people( &self ) -> &Arc<People> {
		&self.engine.host().people
	}

	fn apps( &self ) -> &Arc<Apps> {
		&self.engine.host().apps
	}

	/// The instance that an input names.
	fn instance( &self , input: &Input ) -> Result<Arc<Instance> , Failure> {
		let found = self.people().instance( id_in( input , "instance" )? );
		found.ok_or_else( || Failure::not_found( "There is no such instance." ) )
	}

	/// The name of the folder of each page and lambda, also of those that are gone.
	fn names( &self ) -> Result<BTreeMap<Uuid , ( String , PieceKind )>> {
		let records = self.apps().pieces().records( self.people().database() )?;
		Ok( records.into_iter().map( |( id , one )| ( id , ( one.folder() , one.kind ) ) ).collect() )
	}
}

/// Reads an ID that has to be there.
fn id_in( input: &Input , name: &str ) -> Result<Uuid , Failure> {
	optional_id( input , name )?
		.ok_or_else( || Failure::bad_input( name , &format!( "{name} is missing." ) ) )
}

fn optional_id( input: &Input , name: &str ) -> Result<Option<Uuid> , Failure> {
	let wrong = |_| Failure::bad_input( name , &format!( "{name} must be an ID." ) );
	input.optional_text( name )?.map( str::parse ).transpose().map_err( wrong )
}

fn count( number: usize ) -> Json {
	( number as u64 ).into()
}
