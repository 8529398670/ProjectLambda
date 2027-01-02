//! What the settings screens of the owner ask for. Each verb here is for the shell only, and
//! one place decides that its person is the owner.

mod apps;
mod attention;
mod backups;
mod collections;
mod draft;
mod instances;
mod logs;
mod moving;
mod people;
mod releases;
mod repos;
mod security;
mod trash;
mod undo;
mod usage;
mod why;

use std::collections::BTreeMap;
use std::sync::Arc;

use anyhow::Result;

use crate::alerts::Alerts;
use crate::apps::Apps;
use crate::backup::Backups;
use crate::encryption::Uuid;
use crate::export::Moving;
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
	alerts: Arc<Alerts> ,
	moving: Arc<Moving> ,
}

type Do = fn( &Manage , &Call , &Input ) -> Result<Json>;

/// Every verb with whether it changes something.
const VERBS: [ ( &str , bool , Do ); 70 ] = [
	( "activity.list" , false , Manage::activity ) ,
	( "alerts.show" , false , |manage , _ , _| Ok( manage.alerts.show() ) ) ,
	( "alerts.test" , true , |manage , _ , _| Ok( manage.alerts.test() ) ) ,
	( "apps.all" , false , Manage::all_apps ) ,
	( "apps.go_back" , true , Manage::go_back_app ) ,
	( "apps.look" , false , Manage::look_at_app ) ,
	( "apps.remove" , true , Manage::remove_app ) ,
	( "apps.save" , true , Manage::save_app ) ,
	( "attention.list" , false , Manage::attention ) ,
	( "attention.put_off" , true , Manage::put_off ) ,
	( "backups.list" , false , Manage::all_backups ) ,
	( "backups.start" , true , Manage::start_backup ) ,
	( "collections.all" , false , Manage::all_collections ) ,
	( "collections.count" , false , Manage::count_collection ) ,
	( "collections.look" , false , Manage::look_at_collection ) ,
	( "collections.remove" , true , Manage::remove_collection ) ,
	( "collections.restore" , true , Manage::restore_written ) ,
	( "collections.save" , true , Manage::save_collection ) ,
	( "collections.set_mode" , true , Manage::set_mode ) ,
	( "collections.trash" , false , Manage::written_trash ) ,
	( "data.key" , false , Manage::data_key ) ,
	( "everyone.add" , true , |manage , call , input| manage.people().add_to_instance( call , input ) ) ,
	( "exports.all" , false , Manage::all_exports ) ,
	( "exports.make" , true , Manage::make_export ) ,
	( "exports.remove" , true , Manage::remove_export ) ,
	( "host.usage" , false , Manage::usage ) ,
	( "imports.all" , false , Manage::all_imports ) ,
	( "imports.begin" , true , Manage::begin_import ) ,
	( "imports.done" , true , Manage::waiting_done ) ,
	( "imports.open" , true , Manage::open_import ) ,
	( "imports.remove" , true , Manage::remove_import ) ,
	( "imports.show" , false , Manage::show_import ) ,
	( "imports.take" , true , Manage::take_import ) ,
	( "imports.take_over" , true , Manage::take_over ) ,
	( "imports.waiting" , false , Manage::waiting_docs ) ,
	( "instances.all" , false , Manage::all_instances ) ,
	( "instances.make" , true , Manage::make_instance ) ,
	( "instances.bring_apps" , true , Manage::bring_apps ) ,
	( "instances.remove" , true , Manage::remove_instance ) ,
	( "instances.rename" , true , Manage::rename_instance ) ,
	( "keys.confirm" , true , Manage::confirm_keys ) ,
	( "links_between.end" , true , |manage , call , input| manage.people().end_link( call , input ) ) ,
	( "links_between.list" , false , |manage , _ , _| manage.people().list_links() ) ,
	( "links_between.preview" , false , Manage::preview_link ) ,
	( "links_between.save" , true , |manage , call , input| manage.people().save_link( call , input ) ) ,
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
	( "security.preview" , false , Manage::preview_security ) ,
	( "security.read" , false , Manage::read_security ) ,
	( "security.save" , true , Manage::save_security ) ,
	( "settings.changes" , false , Manage::setting_changes ) ,
	( "settings.undo" , true , Manage::take_back ) ,
	( "trash.list" , false , Manage::all_removed ) ,
	( "trash.purge" , true , Manage::purge_removed ) ,
	( "trash.restore" , true , Manage::restore_removed ) ,
	( "trash.shorten" , true , Manage::shorten ) ,
];

/// Those for everybody who manages people. Each asks for itself where the caller does.
const FOR_MANAGERS: [ ( &str , bool , Do ); 15 ] = [
	( "app_rights.list" , false , Manage::app_rights ) ,
	( "app_rights.save" , true , Manage::save_app_rights ) ,
	( "attention.mine" , false , Manage::own_attention ) ,
	( "everyone.do" , true , Manage::do_many ) ,
	( "everyone.list" , false , Manage::everyone ) ,
	( "everyone.look" , false , Manage::look_at_member ) ,
	( "everyone.preview" , false , Manage::preview_many ) ,
	( "everyone.rename" , true , |manage , call , input| manage.people().rename_person( call , input ) ) ,
	( "everyone.undo" , true , |manage , call , input| manage.people().undo_many( call , input ) ) ,
	( "exports.mine" , false , Manage::own_exports ) ,
	( "exports.person" , true , Manage::export_person ) ,
	( "members.hand_over" , true , Manage::hand_over ) ,
	( "members.left" , false , Manage::left_behind ) ,
	( "members.remove" , true , Manage::remove_member ) ,
	( "why.look" , false , Manage::why ) ,
];

/// Those that have bytes beside them. They change nothing that has to be told.
type DoBeside = fn( &Manage , &mut Call , &Input ) -> Result<Json>;
const VERBS_BESIDE: [ ( &str , bool , DoBeside ); 2 ] =
	[ ( "imports.read" , false , Manage::read_import ) , ( "imports.send" , true , Manage::send_import ) ];

/// The setup of an app is for everybody who runs an instance that has it.
const SETUP: &str = "exports.code";

/// What a host can do before it has an owner, so that an export can bring one.
const BEFORE_SETUP: [ &str; 7 ] = [
	"imports.all" ,
	"imports.begin" ,
	"imports.open" ,
	"imports.remove" ,
	"imports.send" ,
	"imports.show" ,
	"imports.take_over" ,
];

/// What a host cannot do that has only the app that it came with.
const NOT_IN_PACK: [ &str; 15 ] = [
	"apps.go_back" ,
	"apps.remove" ,
	"apps.save" ,
	"instances.make" ,
	"instances.remove" ,
	"instances.rename" ,
	"links_between.save" ,
	"releases.build" ,
	"releases.follow" ,
	"releases.go_back" ,
	"repos.add" ,
	"repos.change" ,
	"repos.look" ,
	"repos.remove" ,
	"repos.show" ,
];

/// What changes nothing that anyone would look for later.
const NOT_TOLD: [ &str; 11 ] = [
	"alerts.test" ,
	"attention.put_off" ,
	"exports.remove" ,
	"imports.begin" ,
	"imports.done" ,
	"imports.open" ,
	"imports.remove" ,
	// It has no session after that. The sign-in that follows is told.
	"imports.take_over" ,
	"logs.dismiss" ,
	"repos.look" ,
	"imports.send" ,
];

/// Whether a verb did what it was asked to. Some say in their answer what is wrong.
fn works( answer: &Json ) -> bool {
	let Json::Object( answer ) = answer else { return true };
	let nothing = |name| match answer.get( name ) {
		None | Some( Json::Null ) => true ,
		Some( Json::List( problems ) ) => problems.is_empty() ,
		_ => false ,
	};
	nothing( "problem" ) && nothing( "problems" )
}

/// The name of something new, which only the answer has.
fn name_in( answer: &Json ) -> Option<String> {
	let Json::Object( answer ) = answer else { return None };
	match ( answer.get( "name" ) , answer.get( "app" ) ) {
		( Some( Json::Text( name ) ) , _ ) => Some( name.clone() ) ,
		( _ , Some( app ) ) => name_in( app ) ,
		_ => None ,
	}
}

/// The name of every verb, for tests.
#[ cfg( test ) ]
pub( crate ) fn verb_names() -> impl Iterator<Item = &'static str> {
	VERBS.iter().map( |( name , .. )| *name ).chain( VERBS_BESIDE.iter().map( |( name , .. )| *name ) )
}

/// The same for what goes in the activity log.
#[ cfg( test ) ]
pub( crate ) fn told_verbs() -> impl Iterator<Item = &'static str> {
	let told = VERBS
		.iter()
		.chain( &FOR_MANAGERS )
		.filter( |( name , changes , _ )| *changes && !NOT_TOLD.contains( name ) );
	told.map( |( name , .. )| *name )
}

impl Manage {
	#[ must_use ]
	pub fn new(
		engine: Arc<Engine> ,
		jobs: Arc<Jobs> ,
		keeping: Arc<Keeping> ,
		backups: Arc<Backups> ,
		alerts: Arc<Alerts> ,
		moving: Arc<Moving> ,
	) -> Arc<Self> {
		Arc::new( Self { engine , jobs , keeping , backups , alerts , moving } )
	}

	/// Adds the verbs of this module.
	pub fn register( self: &Arc<Self> , registry: &mut Registry ) {
		let verb = |name , changes| Verb {
			name ,
			callers: &[ Kind::Session ] ,
			changes ,
			before_setup: BEFORE_SETUP.contains( &name ) ,
		};
		for ( name , changes , run ) in VERBS_BESIDE {
			let manage = Arc::clone( self );
			registry.add( verb( name , changes ) , move |call , input| {
				manage.check_owner( call )?;
				run( &manage , call , input )
			});
		}
		let manage = Arc::clone( self );
		registry.add( verb( SETUP , false ) , move |call , input| manage.read_code( call , input ) );
		for ( name , changes , run ) in FOR_MANAGERS {
			let manage = Arc::clone( self );
			registry.add( verb( name , changes ) , move |call , input| {
				let about =
					if changes { manage.about_whom( name , input )? } else { String::new() };
				let answer = run( &manage , call , input )?;
				if changes {
					manage.people().note( call , name , &about )?;
				}
				Ok( answer )
			});
		}
		for ( name , changes , run ) in VERBS {
			let manage = Arc::clone( self );
			registry.add( verb( name , changes ) , move |call , input| {
				// The one that a key can use is only for a key of the owner.
				if call.caller.kind() != Kind::Key {
					manage.check_owner( call )?;
				}
				if manage.people().pack().is_some() && NOT_IN_PACK.contains( &name ) {
					let message = "This host has only the app that it came with.";
					return Err( Failure::not_possible( message ).into() );
				}
				let watched = manage.watch( name , input )?;
				let is_told = changes && !NOT_TOLD.contains( &name );
				let about =
					if is_told { manage.name_of( watched.as_ref() , input )? } else { None };
				let answer = run( &manage , call , input )?;
				if is_told && works( &answer ) {
					let about = about.or_else( || name_in( &answer ) ).unwrap_or_default();
					manage.people().note( call , name , &about )?;
				}
				if let Some( watched ) = watched {
					manage.note( call , watched , input , &answer )?;
				}
				Ok( answer )
			});
		}
	}

	fn check_owner( &self , call: &Call ) -> Result<()> {
		if self.people().is_owner( call.signed_in()?.person )? {
			return Ok( () );
		}
		Err( Failure::not_allowed( "Only the owner can do this." ).into() )
	}

	/// The person or the app that something is done with, before it is done.
	fn about_whom( &self , name: &str , input: &Input ) -> Result<String> {
		if name.starts_with( "members." ) || name == "everyone.rename" {
			return self.people().name_of_account( input );
		}
		let app = optional_id( input , "app" )?.and_then( |id| self.apps().name_of( id ) );
		Ok( app.unwrap_or_default() )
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
