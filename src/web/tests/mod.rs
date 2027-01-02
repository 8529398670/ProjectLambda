//! Everything here goes over a real connection, as a browser would.

mod access;
mod accounts;
mod always;
mod apart;
mod api_keys;
mod asking;
mod backups;
mod begun;
mod chains;
mod client;
mod clients;
mod contract;
mod copies;
mod crowded;
mod everyone;
mod exporting;
mod fetchers;
mod files;
mod going;
mod held_up;
mod hooks;
mod instances;
mod jobs;
mod lambdas;
mod line;
mod maintenance;
mod manage;
mod mcp;
mod meddled;
mod members;
mod mirrors;
mod moves;
mod notices;
mod packing;
mod page_files;
mod pages;
mod person_files;
#[ cfg( feature = "portal" ) ]
mod portal;
mod public;
mod releases;
mod reports;
mod reseal;
mod restoring;
mod rights;
mod schedules;
mod sealed;
mod services;
mod shares;
mod shell;
mod sign_in;
mod sites;
mod skill;
mod standing;
mod updating;
mod usage;

use std::collections::{ HashMap , HashSet };
use std::future::pending;
use std::path::{ Path , PathBuf };
use std::sync::Arc;
use std::sync::OnceLock;
use std::thread::sleep;
use std::time::{ Duration , Instant };

use anyhow::bail;
use link::Pass;
use serde_json::Value;
use tempfile::TempDir;
use tokio::net::TcpListener;
use tokio::runtime::Runtime;
use tokio::sync::{ Semaphore , SemaphorePermit , oneshot };
use tokio::task::JoinHandle;

use self::client::{ Answer , send_from , send_to };
use super::{ Files , ForLambdas , Server , own_texts , serve_lambdas };
use crate::alerts::Alerts;
use crate::alerts::tests::Phone;
use crate::always::{ self as always_parts , Always };
use crate::api_keys::ApiKeys;
use crate::apps::Apps;
use crate::asking::Asking;
use crate::attached::{ self , Attached };
use crate::backup::Backups;
use crate::carry::Carrying;
use crate::clients::Clients;
use crate::config::{ Settings , load_file };
use crate::disk::Space;
use crate::docs::{ self , Docs };
use crate::encryption::{ HostKeys , Key , SignPublicKey , Uuid };
use crate::export::Moving;
use crate::hooks::{ Incoming , Webhooks , for_tests };
use crate::jobs::{ Jobs , Settings as JobsSettings };
use crate::json::Json;
use crate::keeping::Keeping;
use crate::lambdas::{ self as lambda_calls , Lambdas };
use crate::links::Links;
use crate::live::Live;
use crate::locks::LockVerbs;
use crate::logs::Logs;
use crate::manage::Manage;
use crate::mcp::Mcp;
use crate::notices::tests::Postman;
use crate::notices::{ self as notice_parts , Notices , Told };
use crate::outside::tests::Web;
use crate::outside::{ Home , Outside };
use crate::people::{ self , People };
use crate::pieces::tests::import;
use crate::pieces::{ PieceKind , Pieces };
use crate::releases::{ self as engine , Engine , Images , kept };
use crate::reports::Reports;
use crate::retries::{ self , Retries };
use crate::runner::{ FirecrackerRunner , ProcessRunner , Runner };
use crate::sandboxes::Sandboxes;
use crate::schedules::{ self as schedule_parts , Schedules };
use crate::services::{ Services , Settings as ServicesSettings };
use crate::sites::{ Parts as SitesParts , Sites };
use crate::store::{
	COPIES , COPY_BODY , DOC_BODY , DOC_CHANGES , DOC_IDS , DOC_INDEX , DOC_META , Database , FILES ,
	FILES_OF_DOC , TO_DELETE , WriteTx ,
};
use crate::update::{ Door , Update };
use crate::usage::Usage;
use crate::wire::{
	Access , Caller , Callers , Came , Dispatcher , Failure , Kind , Limits , Reach , Registry , SignedIn ,
	Site , Verb ,
};

const HOME: &str = "https://lambda.example.com";

/// All tests share its threads.
fn runtime() -> &'static Runtime {
	static RUNTIME: OnceLock<Runtime> = OnceLock::new();
	RUNTIME.get_or_init( || Runtime::new().unwrap() )
}

fn settings( folder: &TempDir ) -> Settings {
	let file = folder.path().join( "config/config.yaml" );
	std::fs::create_dir_all( file.parent().unwrap() ).unwrap();
	std::fs::write( &file , format!( "address: {HOME}\n" ) ).unwrap();
	let mut settings = load_file( &file ).unwrap().0;
	// In the container's build this is a fixed path.
	settings.data_dir = folder.path().join( "data" );
	// Four lambdas can run at once.
	// The tests run in memory, where there is not much room.
	( settings.disk , settings.builds.disk ) = ( 1_000_000_000 , 100_000_000 );
	settings.sandboxes.nested_memory = 4 * settings.sandboxes.one_memory;
	settings.sandboxes.memory =
		4 * settings.sandboxes.one_memory + settings.sandboxes.nested_memory;
	settings
}

fn files() -> Files {
	let page = format!( "<!doctype html>{}" , "shell ".repeat( 200 ) );
	Files::read( &[
		( "shell/index.html" , page.as_bytes() ) ,
		( "shell/worker.js" , b"const VERSION = \"\";\nconst PAGES = [];\n" ) ,
		( "shell/js/a.js" , "let a = 1;".repeat( 200 ).as_bytes() ) ,
		( "shell/icon.png" , b"\x89PNG" ) ,
		( "shell/vendor/zxing_reader.wasm" , b"\0asm" ) ,
		( "lib/host.css" , b"@import url(\"vendor/b.css\");\na{}\n" ) ,
		( "lib/vendor/b.css" , b"b{src:url(\"fonts/b.woff2?1f\")}" ) ,
		( "config/language.yaml" , b"board:\n  add: Add\n" ) ,
	])
	.unwrap()
}

/// Real people with their real keys, and besides them two pages and a lambda. The other page is for
/// someone else.
struct TestCallers {
	people: Arc<People> ,
	pretends: bool ,
	instance: Uuid ,
}

impl TestCallers {
	fn reach( &self , account: u8 ) -> Arc<Reach> {
		let collections = [
			( "cards" , Access::Write ) ,
			( "reports" , Access::Read ) ,
			// Nobody has made this one.
			( "not-made" , Access::Write ) ,
		];
		let collections = collections.map( |( name , access )| ( name.to_owned() , access ) ).into();
		let ( instance , account ) = ( self.instance , Uuid( [ account; 16 ] ) );
		Arc::new( Reach {
			instance ,
			account ,
			collections ,
			name: "test/pages/board".to_owned() ,
			..Reach::nothing( instance , account )
		})
	}
}

impl Callers for TestCallers {
	fn by_key( &self , key: &str , came: Came ) -> Result<Caller , Failure> {
		match key {
			"page-key" => Ok( Caller::Page( self.reach( 1 ) ) ) ,
			"other-page-key" => Ok( Caller::Page( self.reach( 2 ) ) ) ,
			"lambda-key" => Ok( Caller::Lambda( self.reach( 1 ) ) ) ,
			_ => self.people.by_key( key , came ) ,
		}
	}

	fn by_cookie( &self , cookie: &str , site: &Site ) -> anyhow::Result<Option<SignedIn>> {
		self.people.by_cookie( cookie , site )
	}

	fn check_role( &self , reach: &Reach , verb: &str , changes: bool ) -> anyhow::Result<()> {
		// The accounts of its own keys are not saved.
		if self.pretends {
			Ok( () )
		} else {
			Callers::check_role( &*self.people , reach , verb , changes )
		}
	}

	fn take_request( &self , reach: &Reach ) -> anyhow::Result<Option<Duration>> {
		if self.pretends { Ok( None ) } else { self.people.take_request( reach ) }
	}

	fn take_visit( &self , link: Uuid , visitor: &str ) -> Option<Duration> {
		self.people.take_visit( link , visitor )
	}

	fn take_shell_request( &self , signed_in: &SignedIn ) -> Option<Duration> {
		if self.pretends { None } else { self.people.take_shell_request( signed_in ) }
	}

	fn ended( &self , id: Uuid , caller: &Caller , failure: Option<&Failure> ) {
		if !self.pretends {
			Callers::ended( &*self.people , id , caller , failure );
		}
	}

	fn check_maintenance( &self , caller: &Caller , verb: &Verb ) -> anyhow::Result<()> {
		// The accounts of its own keys are not saved.
		if self.pretends {
			Ok( () )
		} else {
			Callers::check_maintenance( &*self.people , caller , verb )
		}
	}

	fn check_second( &self , _: &SignedIn , _: &str ) -> anyhow::Result<()> {
		Ok( () )
	}

	fn good_csrf( &self , signed_in: &SignedIn , token: &str ) -> bool {
		self.people.good_csrf( signed_in , token )
	}

	fn device_of( &self , session: Uuid ) -> anyhow::Result<Option<SignPublicKey>> {
		self.people.device_of( session )
	}

	fn removed_device( &self , cookie: &str , site: &Site ) -> anyhow::Result<Option<SignPublicKey>> {
		self.people.removed_device( cookie , site )
	}

	fn is_set_up( &self ) -> bool {
		self.pretends || self.people.is_set_up()
	}
}

/// Makes an instance with the collections of the pages.
fn add_instance( people: &People ) -> Uuid {
	let instance = people.add_test_instance();
	for name in [ "cards" , "reports" ] {
		let text = format!( "name: {name}\nnew_docs: {{encryption: host-readable}}\n" );
		instance.collections.add( &text , &instance.database ).unwrap();
	}
	instance.id
}

/// A runner takes one host at a time.
static RUNNER: Semaphore = Semaphore::const_new( 1 );

/// Where a runner has its sockets, if the lambdas of these tests should run in sandboxes.
/// `tests/sandbox.sh` says it.
fn link_folder() -> Option<PathBuf> {
	std::env::var_os( "TEST_LINK" ).map( PathBuf::from )
}

/// A running host.
struct Host {
	port: u16 ,
	/// Where lambdas reach it.
	for_lambdas: String ,
	/// What the runner shows where lambdas reach the host.
	pass: Pass ,
	sandboxes: Arc<Sandboxes> ,
	schedules: Arc<Schedules> ,
	always: Arc<Always> ,
	sites: Arc<Sites> ,
	webhooks: Arc<Webhooks> ,
	clients: Arc<Clients> ,
	services: Arc<Services> ,
	home: Arc<Home> ,
	logs: Arc<Logs> ,
	dispatcher: Arc<Dispatcher> ,
	people: Arc<People> ,
	apps: Arc<Apps> ,
	/// The one of the pages.
	instance: Uuid ,
	stop: Option<oneshot::Sender<()>> ,
	ended: Option<JoinHandle<()>> ,
	/// It has the runner of `link_folder` until it is dropped.
	turn: Option<SemaphorePermit<'static>> ,
	serving: JoinHandle<()> ,
	jobs: Arc<Jobs> ,
	/// For a host with repos of its own. It does something only when a test says so.
	engine: Arc<Engine> ,
	carrying: Arc<Carrying> ,
	update: Arc<Update> ,
	door: Arc<Door> ,
	backups: Arc<Backups> ,
	moving: Arc<Moving> ,
	/// They do something only when a test says so.
	notices: Arc<Notices> ,
	told: Told ,
	live: Arc<Live> ,
	asking: Arc<Asking> ,
	reports: Arc<Reports> ,
	postman: Postman ,
	#[ cfg( feature = "portal" ) ]
	portal: Arc<crate::portal::Portal> ,
	folder: Arc<TempDir> ,
	settings: Settings ,
	key: Key ,
}

/// How far a host is.
#[ derive( Clone , Copy , PartialEq ) ]
enum Setup {
	/// Nobody has used a link.
	New ,
	/// As `New`, for a host whose lambdas will run.
	WithLambdas ,
	/// It says it is set up, though there is nobody. The pages and the lambda have
	/// their collections.
	Pretended ,
}

impl Host {
	fn start( setup: Setup ) -> Self {
		Self::start_with( setup , |_| {} )
	}

	fn start_with( setup: Setup , change: impl FnOnce( &mut Settings ) ) -> Self {
		let repo = Path::new( env!( "CARGO_MANIFEST_DIR" ) ).join( "tests/browser/repo" );
		Self::start_from( setup , &repo , change )
	}

	/// Starts one whose pages and lambdas are in this folder.
	fn start_from( setup: Setup , repo: &Path , change: impl FnOnce( &mut Settings ) ) -> Self {
		let folder = Arc::new( TempDir::new().unwrap() );
		let mut settings = settings( &folder );
		change( &mut settings );
		Self::start_in( folder , settings , Key::random() , setup , repo )
	}

	/// Stops it and starts it again with the same data.
	fn restart( mut self , repo: &Path ) -> Self {
		let ( folder , settings , key ) =
			( Arc::clone( &self.folder ) , self.settings.clone() , self.key.clone() );
		let setup = if self.turn.is_some() { Setup::WithLambdas } else { Setup::New };
		self.stop();
		let people = Arc::downgrade( &self.people );
		drop( self );
		let started = Instant::now();
		let keys = HostKeys::new( key.clone() );
		// A database can be open only once, and some thread can still have it for a moment.
		while people.strong_count() > 0
			|| Database::open_host( &settings.data_dir , &keys ).is_err()
			|| Database::open_logs( &settings.data_dir , &keys ).is_err()
		{
			assert!( started.elapsed() < Duration::from_secs( 20 ) , "something still has the data" );
			sleep( Duration::from_millis( 10 ) );
		}
		Self::start_in( folder , settings , key , setup , repo )
	}

	fn start_in(
		folder: Arc<TempDir> ,
		settings: Settings ,
		key: Key ,
		setup: Setup ,
		repo: &Path ,
	) -> Self {
		Self::start_on( folder , settings , key , setup , repo , None )
	}

	/// The same with this runner, if there is one.
	fn start_on(
		folder: Arc<TempDir> ,
		settings: Settings ,
		key: Key ,
		setup: Setup ,
		repo: &Path ,
		given: Option<Arc<dyn Runner>> ,
	) -> Self {
		let ( own_key , own_settings ) = ( key.clone() , settings.clone() );
		let keys = HostKeys::new( key );
		let database = Database::open_host( &settings.data_dir , &keys ).unwrap();
		// With repos of its own, only a release brings something to life.
		let pieces = if settings.repos.is_empty() {
			import( &settings.data_dir , &database , &[ ( "test" , repo ) ] )
		} else {
			Arc::new( Pieces::open( &settings.data_dir , &database ).unwrap() )
		};
		let files = Arc::new( files() );
		for page in pieces.all().iter().filter( |piece| piece.kind == PieceKind::Page ) {
			files.add( page ).unwrap();
		}
		let kept = kept( &pieces , &database , &[] , HashSet::from( [ "test".to_owned() ] ) ).unwrap();
		let connection_key = keys.connections.clone();
		let people_settings = people::Settings {
			address: settings.address.clone() ,
			data_dir: settings.data_dir.clone() ,
			link_lasts: settings.link_lasts ,
			signing_in: settings.signing_in.clone() ,
			invite_lasts: settings.invite_lasts ,
			links: settings.links ,
			limits: settings.people.clone() ,
			has_backups: !settings.backups.to.is_empty() ,
			pack: None ,
		};
		let logs_database = Database::open_logs( &settings.data_dir , &keys ).unwrap();
		let logs = Logs::open( logs_database , settings.logs , HashMap::new() ).unwrap();
		let people = Arc::new( People::open( people_settings , database , keys ).unwrap() );
		let link = link_folder().filter( |_| setup == Setup::WithLambdas );
		let turn = link.as_ref().map( |_| runtime().block_on( RUNNER.acquire() ).unwrap() );
		let pass = Pass::random().unwrap();
		let runner: Arc<dyn Runner> = match ( &link , given ) {
			( _ , Some( given ) ) => given ,
			( Some( link ) , None ) => {
				let images = Arc::new( Images::open( Arc::clone( &people ) , &kept.images ).unwrap() );
				let ( link , commit , most ) = ( link.clone() , crate::COMMIT , settings.images );
				Arc::new( FirecrackerRunner::new( link , commit , pass.clone() , kept , images , most ) )
			}
			( None , None ) => Arc::new( ProcessRunner::default() ) ,
		};
		let sandboxes = Sandboxes::open(
			settings.sandboxes.clone() ,
			settings.people.clone() ,
			Arc::clone( &runner ) ,
			Arc::clone( &people ) ,
			&pieces.all() ,
		)
		.unwrap();

		let apps = Apps::open( &settings.data_dir , Arc::clone( &people ) , pieces ).unwrap();
		let apps = Arc::new( apps );

		let pretends = setup == Setup::Pretended;
		let instance = if pretends { add_instance( &people ) } else { Uuid::random() };

		let mut registry = Registry::default();
		people.register( &mut registry );
		apps.register( &mut registry );
		let limits = Limits {
			doc: settings.doc_size ,
			call: settings.call_size ,
			batch: settings.batch_size ,
			piece: settings.piece_size ,
		};
		let space = Space::new( &settings.data_dir , settings.disk , Arc::clone( &runner ) );
		let docs_settings = docs::Settings {
			data_dir: settings.data_dir.clone() ,
			space: space.clone() ,
			limits ,
			time: docs::LONGEST ,
		};
		let docs = Docs::new( docs_settings , Arc::clone( &people ) );
		Arc::clone( &docs ).register( &mut registry );
		let attached_settings = attached::Settings {
			data_dir: settings.data_dir.clone() ,
			space: space.clone() ,
			piece: settings.piece_size ,
			uploads: settings.uploads ,
		};
		let attached = Attached::new( attached_settings , Arc::clone( &people ) ).unwrap();
		Arc::clone( &attached ).register( &mut registry );
		Links::new( Arc::clone( &people ) , space.clone() ).register( &mut registry );
		let verb =
			|name| Verb { name , callers: &[ Kind::Page ] , changes: false , before_setup: false };
		registry.add( verb( "test.panic" ) , |_ , _| panic!( "private details" ) );
		registry.add( verb( "test.fail" ) , |_ , _| bail!( "private details" ) );
		registry.add( verb( "test.slow" ) , |_ , _| {
			sleep( Duration::from_millis( 300 ) );
			Ok( Json::from( "done" ) )
		});
		let listener = runtime().block_on( TcpListener::bind( "127.0.0.1:0" ) ).unwrap();
		let home = Home::at( "93.184.216.99" );
		let for_lambdas = runtime().block_on( async {
			match &link {
				Some( link ) => {
					let exits = Arc::clone( sandboxes.exits() );
					let outside = Outside::with_ways(
						exits ,
						Vec::new() ,
						Arc::clone( &home ) ,
						Arc::new( Web::default() ) ,
					);
					ForLambdas::at_socket( link , pass.clone() , outside ).unwrap()
				}
				None => ForLambdas::at_port().await.unwrap() ,
			}
		});
		let address = for_lambdas.address( false ).unwrap();
		let lambda_settings =
			lambda_calls::Settings { address: address.clone() , call_size: settings.call_size };
		let ( some_people , some_apps ) = ( Arc::clone( &people ) , Arc::clone( &apps ) );
		let some_sandboxes = Arc::clone( &sandboxes );
		let calls = Lambdas::new(
			lambda_settings ,
			some_people ,
			some_apps ,
			some_sandboxes ,
			Arc::clone( &logs ) ,
			Arc::clone( &home ) ,
		);
		let calls = Arc::new( calls );
		docs.take_calls_back_with( Arc::<Lambdas>::clone( &calls ) );
		calls.register( &mut registry );
		let door = Arc::new( Door::default() );
		let jobs_settings = JobsSettings {
			door: Arc::clone( &door ) ,
			note_size: settings.note_size ,
			longest: settings.longest_job ,
			private_wait: settings.updating.private_jobs ,
			space: space.clone() ,
		};
		let jobs = Jobs::open(
			jobs_settings ,
			Arc::clone( &people ) ,
			Arc::clone( &calls ) ,
			Arc::clone( &logs ) ,
		)
		.unwrap();
		jobs.register( &mut registry );
		let ends = jobs.stopping();
		let live = Live::new( Arc::clone( &docs ) , Arc::clone( &people ) , settings.messages , ends );
		let own_live = Arc::clone( &live );
		live.register( &mut registry );
		let postman = Postman::default();
		let usage = Usage::new( Arc::clone( &people ) , Arc::clone( &apps ) , settings.usage );
		usage.register( &mut registry );
		let reports = Reports::new( Arc::clone( &people ) , Arc::clone( &apps ) , settings.reports );
		reports.register( &mut registry );
		let asking = Asking::new( Arc::clone( &people ) , Arc::clone( &apps ) , settings.asks_a_day );
		asking.register( &mut registry );
		let notices = Notices::new( notice_parts::Parts {
			people: Arc::clone( &people ) ,
			apps: Arc::clone( &apps ) ,
			docs: Arc::clone( &docs ) ,
			live ,
			settings: settings.notifications.clone() ,
			texts: own_texts().unwrap() ,
			carry: Box::new( postman.clone() ) ,
		});
		notices.register( &mut registry );
		let told_docs = Arc::clone( &docs );
		let schedules = Schedules::new( schedule_parts::Parts {
			people: Arc::clone( &people ) ,
			apps: Arc::clone( &apps ) ,
			docs: Arc::clone( &docs ) ,
			jobs: Arc::clone( &jobs ) ,
			sandboxes: Arc::clone( &sandboxes ) ,
		});
		schedules.register( &mut registry );
		let private = settings.sandboxes.private_addresses.clone();
		let webhooks = Webhooks::new( Arc::clone( &people ) , private , Box::new( for_tests() ) );
		webhooks.register( &mut registry );
		let incoming = Incoming::new( Arc::clone( &schedules ) , HOME.to_owned() );
		incoming.register( &mut registry );
		logs.register( Arc::clone( &people ) , &mut registry );
		LockVerbs { people: Arc::clone( &people ) , last: settings.locks_last }
			.register( &mut registry );
		let always = Always::new(
			always_parts::Parts {
				people: Arc::clone( &people ) ,
				apps: Arc::clone( &apps ) ,
				lambdas: Arc::clone( &calls ) ,
				sandboxes: Arc::clone( &sandboxes ) ,
			} ,
			settings.always ,
		);
		always.register( &mut registry );
		let host = engine::Host {
			people: Arc::clone( &people ) ,
			apps: Arc::clone( &apps ) ,
			lambdas: Arc::clone( &calls ) ,
			docs ,
			attached: Arc::clone( &attached ) ,
			sandboxes: Arc::clone( &sandboxes ) ,
			runner ,
			logs: Arc::clone( &logs ) ,
			files: Arc::clone( &files ) ,
			config_file: settings.file.clone() ,
		};
		let build_settings = engine::Settings {
			builds: settings.builds.clone() ,
			data_dir: settings.data_dir.clone() ,
			space: space.clone() ,
		};
		let engine = Engine::new( host , build_settings , settings.repos.clone() ).unwrap();
		let keeping = Keeping::new( Arc::clone( &engine ) , settings.removed ).unwrap();
		let moving = Moving::open(
			Arc::clone( &engine ) ,
			settings.data_dir.clone() ,
			space.clone() ,
			settings.exports ,
		)
		.unwrap();
		let backups = Backups::open(
			Arc::clone( &people ) ,
			settings.data_dir.clone() ,
			settings.file.clone() ,
			settings.backups.clone() ,
			settings.restore_test.clone() ,
		)
		.unwrap();
		let told = {
			let ( engine , jobs ) = ( Arc::clone( &engine ) , Arc::clone( &jobs ) );
			let moving = Arc::clone( &moving );
			let post = Box::new( Phone::default() );
			let texts = own_texts().unwrap();
			let alerts = Alerts::new( settings.alerts.clone() , Arc::clone( &people ) , texts , post );
			let manage = Manage::new(
				engine ,
				jobs ,
				Arc::clone( &keeping ) ,
				Arc::clone( &backups ) ,
				alerts ,
				moving ,
			);
			manage.register( &mut registry );
			Told { people: Arc::clone( &people ) , docs: told_docs , manage }
		};
		let carrying = Carrying::open(
			Arc::clone( &people ) ,
			Arc::clone( &told.docs ) ,
			Arc::clone( &apps ) ,
			settings.data_dir.clone() ,
			space.clone() ,
			Duration::from_secs( 30 * 24 * 60 * 60 ) ,
		)
		.unwrap();
		carrying.register( &mut registry );
		#[ cfg( feature = "portal" ) ]
		let portal = crate::portal::Portal::new( Arc::clone( &people ) );
		#[ cfg( feature = "portal" ) ]
		portal.register( &mut registry );
		let parts = SitesParts {
			people: Arc::clone( &people ) ,
			apps: Arc::clone( &apps ) ,
			attached: Arc::clone( &attached ) ,
			space: space.clone() ,
			data_dir: settings.data_dir.clone() ,
			settings: settings.sites.kept ,
		};
		let sites = Sites::open( parts ).unwrap();
		sites.register( &mut registry );
		let own_services = ServicesSettings {
			services: settings.services.clone() ,
			address: settings.address.clone() ,
		};
		let services = Services::new( own_services , Arc::clone( &people ) , Arc::clone( &apps ) );
		services.register( &mut registry );
		let clients = Clients::new( Arc::clone( &people ) , Arc::clone( &apps ) );
		clients.register( &mut registry );
		let api_keys = ApiKeys::new(
			Arc::clone( &people ) ,
			Arc::clone( &apps ) ,
			clients.clone() ,
			settings.api_keys ,
		);
		api_keys.register( &mut registry );
		let keys = Arc::clone( &api_keys );
		schedules.ask_keys( move |key , account , app , lambda| {
			keys.still_calls( key , account , app , lambda )
		});
		registry.add_describe( limits );
		let callers = TestCallers { people: Arc::clone( &people ) , pretends , instance };
		let retry_settings =
			retries::Settings { keep: settings.retry_keys , space: space.clone() };
		let retries = Arc::new( Retries::new( retry_settings , Arc::clone( &people ) ) );
		let dispatcher = Dispatcher::new( registry , Arc::new( callers ) )
			.with_retries( retries )
			.with_api_keys( api_keys.clone() );
		let dispatcher = Arc::new( dispatcher );
		let mcp = Mcp::new( Arc::clone( &dispatcher ) , api_keys );
		let call_size = settings.call_size;
		// It ends when this is dropped.
		let serving = serve_lambdas( for_lambdas , Arc::clone( &dispatcher ) , call_size , pending() );
		let serving = runtime().spawn( serving );
		let update = Update::new(
			settings.updating ,
			Arc::clone( &door ) ,
			Arc::clone( &jobs ) ,
			Arc::clone( &always ) ,
			Arc::clone( &engine ) ,
			Arc::clone( &dispatcher ) ,
			None ,
		);
		jobs.begin();

		let server = Server::new(
			settings ,
			Arc::clone( &dispatcher ) ,
			connection_key ,
			files ,
			Arc::clone( &apps ) ,
		);
		#[ cfg( feature = "portal" ) ]
		let server = server.with_portal( Arc::clone( &portal ) );
		let server = Arc::new(
			server
				.with_engine( Arc::clone( &engine ) )
				.with_mcp( mcp )
				.with_hooks( incoming )
				.with_backups( Arc::clone( &backups ) )
				.with_moving( Arc::clone( &moving ) )
				.with_door( Arc::clone( &door ) ) ,
		);
		let port = listener.local_addr().unwrap().port();
		let ( stop , stopped ) = oneshot::channel();
		let ended = runtime().spawn( server.serve( listener , async { drop( stopped.await ) } ) );
		let ( stop , ended ) = ( Some( stop ) , Some( ended ) );
		let for_lambdas = address;
		Self {
			port ,
			for_lambdas ,
			pass ,
			sandboxes ,
			schedules ,
			always ,
			sites ,
			webhooks ,
			clients ,
			services ,
			home ,
			logs ,
			dispatcher ,
			people ,
			apps ,
			instance ,
			stop ,
			ended ,
			turn ,
			serving ,
			jobs ,
			engine ,
			carrying ,
			update ,
			door ,
			backups ,
			moving ,
			notices ,
			told ,
			live: own_live ,
			asking ,
			reports ,
			postman ,
			#[ cfg( feature = "portal" ) ]
			portal ,
			folder ,
			settings: own_settings ,
			key: own_key ,
		}
	}

	/// Sends a request to where lambdas reach the host.
	fn send_as_lambda(
		&self ,
		method: &str ,
		path: &str ,
		headers: &[ ( &str , &str ) ] ,
		body: &[ u8 ] ,
	) -> Answer {
		if let ( Some( link ) , true ) = ( link_folder() , self.turn.is_some() ) {
			let socket = link.join( link::HOST_SOCKET );
			return send_from( Uuid::random() , &self.pass , &socket , method , path , headers , body );
		}
		let port = self.for_lambdas.split( [ ':' , '/' ] ).nth( 4 ).unwrap().parse().unwrap();
		send_to( port , method , path , headers , body )
	}

	/// Removes every doc, deleted ones too.
	fn remove_docs( &self ) {
		let instance = self.people.instance( self.instance ).unwrap();
		let docs = instance.database.view( |tx| tx.all::<Value>( DOC_META ) ).unwrap();
		if docs.is_empty() {
			return;
		}
		let remove = |tx: &WriteTx| {
			for ( place , _ ) in docs {
				tx.delete( DOC_META , &place )?;
				tx.delete( DOC_BODY , &place )?;
				tx.delete( DOC_INDEX , &place )?;
			}
			for ( place , _ ) in tx.all::<Value>( FILES )? {
				tx.delete( FILES , &place )?;
			}
			for ( place , _ ) in tx.all::<()>( FILES_OF_DOC )? {
				tx.delete( FILES_OF_DOC , &place )?;
			}
			for ( place , _ ) in tx.all::<Uuid>( DOC_IDS )? {
				tx.delete( DOC_IDS , &place )?;
			}
			for ( place , _ ) in tx.all::<Uuid>( DOC_CHANGES )? {
				tx.delete( DOC_CHANGES , &place )?;
			}
			let old = [ COPIES , COPY_BODY , TO_DELETE ];
			for bucket in old.into_iter().chain( crate::actions::BUCKETS ) {
				for place in tx.places( bucket , &[] , None , usize::MAX )? {
					tx.delete( bucket , &place )?;
				}
			}
			Ok( () )
		};
		instance.database.update( remove ).unwrap();
	}

	/// Stops it and waits until it has.
	fn stop( &mut self ) {
		if let ( Some( stop ) , Some( ended ) ) = ( self.stop.take() , self.ended.take() ) {
			self.jobs.stop();
			self.always.stop();
			let _ = stop.send( () );
			runtime().block_on( ended ).unwrap();
			self.jobs.wait();
			self.always.wait();
		}
	}
}

impl Drop for Host {
	fn drop( &mut self ) {
		// Without waiting, because a test that failed should say why at once.
		drop( self.stop.take() );
		self.sandboxes.stop();
		self.serving.abort();
	}
}
