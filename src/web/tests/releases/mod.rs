//! Releases of real Git repos, with a whole host around them.

mod by_hand;
mod crashes;
mod limits;
mod sets;

use std::collections::{ BTreeMap , HashSet };
use std::fs::{ self , Permissions };
use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;
use std::process::Command;
use std::sync::{ Arc , Mutex };

use anyhow::Result;
use jiff::ZonedDateTime;
use serde_json::Value;
use tempfile::TempDir;

use super::{ Host , Setup , settings };
use crate::config::{ self , Hidden , Source };
use crate::encryption::{ Key , Uuid };
use crate::pieces::{ Piece , PieceKind };
use crate::releases::Engine;
use crate::runner::{ Build , Built , Kept , ProcessRunner , Runner , Sandbox , Start , Usage };
use crate::store::DOC_META;

const HOUR: std::time::Duration = std::time::Duration::from_secs( 60 * 60 );

/// A repo that a test makes.
pub( super ) struct Repo {
	folder: TempDir ,
}

impl Repo {
	pub( super ) fn new() -> Self {
		let repo = Self { folder: TempDir::new().unwrap() };
		repo.git( &[ "init" , "--quiet" , "--initial-branch=main" ] );
		repo
	}

	fn git( &self , words: &[ &str ] ) -> String {
		let mut command = Command::new( "git" );
		command.env_clear().env( "PATH" , std::env::var_os( "PATH" ).unwrap() );
		for ( name , value ) in [
			( "GIT_CONFIG_NOSYSTEM" , "1" ) ,
			( "GIT_CONFIG_GLOBAL" , "/dev/null" ) ,
			( "GIT_AUTHOR_NAME" , "Test" ) ,
			( "GIT_AUTHOR_EMAIL" , "test@example.com" ) ,
			( "GIT_COMMITTER_NAME" , "Test" ) ,
			( "GIT_COMMITTER_EMAIL" , "test@example.com" ) ,
		] {
			command.env( name , value );
		}
		let output = command.arg( "-C" ).arg( self.folder.path() ).args( words ).output().unwrap();
		assert!(
			output.status.success() ,
			"{words:?}: {}" ,
			String::from_utf8_lossy( &output.stderr )
		);
		String::from_utf8( output.stdout ).unwrap().trim().to_owned()
	}

	fn write( &self , path: &str , text: &str ) {
		let path = self.folder.path().join( path );
		fs::create_dir_all( path.parent().unwrap() ).unwrap();
		fs::write( &path , text ).unwrap();
		if path.ends_with( "main" ) {
			fs::set_permissions( path , Permissions::from_mode( 0o755 ) ).unwrap();
		}
	}

	/// Writes a lambda that answers with this text.
	pub( super ) fn lambda( &self , name: &str , says: &str ) {
		let main = format!( "#!/bin/sh\ncat >/dev/null\necho '{{\"result\": \"{says}\"}}'\n" );
		self.write( &format!( "lambdas/{name}/main" ) , &main );
		self.write( &format!( "lambdas/{name}/config.yaml" ) , "timeout: 20s\nhealth: {}\n" );
	}

	/// Writes one that fails.
	pub( super ) fn broken( &self , name: &str ) {
		self.lambda( name , "" );
		self.write( &format!( "lambdas/{name}/main" ) , "#!/bin/sh\necho no luck >&2\nexit 7\n" );
	}

	fn page( &self , name: &str , text: &str , lambdas: &str ) {
		self.write( &format!( "pages/{name}/index.html" ) , text );
		self.write( &format!( "pages/{name}/config.yaml" ) , &format!( "lambdas: [{lambdas}]\n" ) );
	}

	pub( super ) fn commit( &self ) -> String {
		self.git( &[ "add" , "--all" ] );
		self.git( &[ "commit" , "--quiet" , "--allow-empty" , "--message=test" ] );
		self.git( &[ "rev-parse" , "HEAD" ] )
	}

	pub( super ) fn address( &self ) -> String {
		format!( "file://{}" , self.folder.path().display() )
	}
}

type Moment = Box<dyn FnMut( &str ) + Send>;

/// Runs lambdas as processes, and only says that it builds images.
#[ derive( Default ) ]
struct Hooked {
	inner: ProcessRunner ,
	seen: Arc<Seen> ,
}

#[ derive( Default ) ]
struct Seen {
	images: Mutex<HashSet<Uuid>> ,
	/// What the next builds give, the last one first. Otherwise they work.
	outcomes: Mutex<Vec<Built>> ,
	/// Is told whatever the host asks of the runner.
	moment: Mutex<Option<Moment>> ,
}

impl Seen {
	fn tell( &self , what: &str ) {
		if let Some( moment ) = &mut *self.moment.lock().unwrap() {
			moment( what );
		}
	}
}

impl Runner for Hooked {
	fn start( &self , what: &Start ) -> Result<Box<dyn Sandbox>> {
		self.seen.tell( "start" );
		self.inner.start( what )
	}

	fn usage( &self ) -> Usage {
		self.inner.usage()
	}

	fn keep( &self , kept: Kept ) {
		self.seen.tell( "keep" );
		self.inner.keep( kept );
	}

	fn has_image( &self , image: Uuid ) -> bool {
		self.seen.images.lock().unwrap().contains( &image )
	}

	fn build(
		&self ,
		what: &Build ,
		log: &mut dyn FnMut( &[ u8 ] ) ,
		_: &mut dyn FnMut() -> bool ,
	) -> Result<Built> {
		self.seen.tell( "build" );
		log( b"building\nerror: it is only a test\n" );
		let outcome = self.seen.outcomes.lock().unwrap().pop();
		let outcome = outcome.unwrap_or_else( || Built::Done( BTreeMap::new() ) );
		if matches!( outcome , Built::Done( _ ) ) {
			self.seen.images.lock().unwrap().insert( what.image );
			self.seen.tell( "built" );
		}
		Ok( outcome )
	}

	fn stop( &self ) {
		self.inner.stop();
	}
}

/// A host with a repo called `apps`.
pub( super ) struct Releasing {
	pub( super ) host: Host ,
	seen: Arc<Seen> ,
}

impl Releasing {
	pub( super ) fn new( repo: &Repo ) -> Self {
		let folder = Arc::new( TempDir::new().unwrap() );
		Self::start_in( folder , &repo.address() , Key::random() , Arc::default() )
	}

	fn start_in( folder: Arc<TempDir> , address: &str , key: Key , seen: Arc<Seen> ) -> Self {
		let mut settings = settings( &folder );
		settings.backups.to = "drive".to_owned();
		settings.repos = vec![ config::Repo {
			name: "apps".to_owned() ,
			source: Source::Git { address: address.to_owned() , token: None } ,
			check_every: HOUR ,
			webhook_secret: Some( Hidden::new( "It's a Secret to Everybody".to_owned() ) ) ,
		} ];
		let runner = Hooked { inner: ProcessRunner::default() , seen: Arc::clone( &seen ) };
		let none = Path::new( "" );
		let host =
			Host::start_on( folder , settings , key , Setup::New , none , Some( Arc::new( runner ) ) );
		Self { host , seen }
	}

	fn engine( &self ) -> &Engine {
		&self.host.engine
	}

	/// Looks at the repo now and does everything that is to do.
	pub( super ) fn turn( &self ) {
		self.engine().ask();
		self.finish( "2026-01-01T12:00:00+00:00[UTC]" );
	}

	/// Does everything that is to do at this time.
	fn finish( &self , time: &str ) {
		let now: ZonedDateTime = time.parse().unwrap();
		while self.engine().turn( &now ).unwrap().is_zero() {}
	}

	/// How far everything in the repo is, with the reasons.
	fn states( &self ) -> BTreeMap<String , ( String , String )> {
		let status = self.status();
		let parts = status[ "parts" ].as_array().unwrap().iter();
		let text = |value: &Value| value.as_str().unwrap_or_default().to_owned();
		parts.map( |one| {
			let name = text( &one[ "name" ] ).replacen( "apps/" , "" , 1 );
			( name , ( text( &one[ "state" ] ) , text( &one[ "reason" ] ) ) )
		} )
		.collect()
	}

	fn status( &self ) -> Value {
		let status: Value =
			serde_json::from_str( &self.engine().status( 0 ).unwrap().to_string() ).unwrap();
		status[ "repos" ][ 0 ].clone()
	}

	/// The state of one, with the reason after it.
	fn state( &self , name: &str ) -> String {
		let ( state , reason ) = self.states().remove( name ).unwrap_or_default();
		format!( "{state} {reason}" ).trim().to_owned()
	}

	fn live( &self , name: &str ) -> Option<Arc<Piece>> {
		let kind = if name.starts_with( "pages/" ) { PieceKind::Page } else { PieceKind::Lambda };
		self.host.apps.pieces().find( &format!( "apps/{name}" ) , kind ).ok()
	}

	/// The commit that something is live from.
	fn commit( &self , name: &str ) -> String {
		self.live( name ).map( |piece| piece.commit.clone() ).unwrap_or_default()
	}

	/// How many docs are in the instance for checks.
	fn left_docs( &self ) -> usize {
		let instance = self.host.people.test_user().unwrap().0;
		instance.database.view( |tx| tx.all::<Value>( DOC_META ) ).unwrap().len()
	}
}
