//! How one version of the host takes the place of another. docker/run.sh swaps the containers, and
//! this is what the two hosts do for it: the old one lets everything end, and the new one lets
//! nobody in before it has shown that it works.

mod door;

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::{ Arc , Mutex , PoisonError };
use std::thread;
use std::time::Duration;

use anyhow::{ Context as _ , Result , bail , ensure };
use jiff::Timestamp;
use rustix::process::{ Signal , getpid , kill_process };
use serde::{ Deserialize , Serialize };

pub use self::door::{ Door , Inside };
use crate::COMMIT;
use crate::activity::{ self , By };
use crate::always::{ Always , STOP_WAIT };
use crate::config::Updating as Settings;
use crate::control::Step;
use crate::disk::{ write_new , write_over };
use crate::encryption::Uuid;
use crate::jobs::Jobs;
use crate::json::Json;
use crate::log;
use crate::pieces::{ Piece , PieceKind , Trial };
use crate::releases::{ Engine , Running };
use crate::store::{ COLLECTIONS , Tx , UPDATES };
use crate::wire::{ Access , Dispatcher , Reach };

/// The collection of the test instance that is only for this.
const COLLECTION: &str = "host-check";
const COLLECTION_FILE: &str = "name: host-check\nnew_docs: {encryption: host-readable}\n";

/// How long a host stays closed that was told to end and then was not stopped. The script has
/// ended in the middle then.
const LEFT_ALONE: Duration = Duration::from_secs( 120 );

/// How many letters are kept of why a version did not work.
const LONGEST_REASON: usize = 2000;

/// The place in `UPDATES` of the last one that went back.
const FAILED: &[ u8 ] = b"failed";

/// An update that went back.
#[ derive( Clone , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
pub struct WentBack {
	pub at: Timestamp ,
	pub reason: String ,
}

/// The last one that went back, unless a later one worked.
///
/// # Errors
///
/// Those of the disk.
pub fn went_back( tx: &Tx ) -> Result<Option<WentBack>> {
	tx.get( UPDATES , FAILED )
}

/// Runs the host's part of an update.
pub struct Update {
	settings: Settings ,
	door: Arc<Door> ,
	jobs: Arc<Jobs> ,
	always: Arc<Always> ,
	engine: Arc<Engine> ,
	dispatcher: Arc<Dispatcher> ,
	/// Which start of the host was the last to be let in, by the name that the script gave it.
	/// One that starts again, such as after a power cut, is not checked again.
	file: PathBuf ,
	name: Option<String> ,
	running: Mutex<Option<Running>> ,
}

impl Update {
	#[ must_use ]
	pub fn new(
		settings: Settings ,
		door: Arc<Door> ,
		jobs: Arc<Jobs> ,
		always: Arc<Always> ,
		engine: Arc<Engine> ,
		dispatcher: Arc<Dispatcher> ,
		name: Option<String> ,
	) -> Arc<Self> {
		let file = engine.settings().data_dir.join( "opened" );
		Arc::new( Self {
			settings ,
			door ,
			jobs ,
			always ,
			engine ,
			dispatcher ,
			file ,
			name ,
			running: Mutex::default() ,
		})
	}

	/// Lets everyone in, unless the script has to do it because this start was not checked yet.
	///
	/// # Errors
	///
	/// Those of the disk, or if there can be no thread.
	pub fn start( &self ) -> Result<()> {
		if let Some( name ) = &self.name
			&& fs::read_to_string( &self.file ).ok().as_ref() != Some( name )
		{
			self.door.close();
			log!( "[start] closed until docker/run.sh has checked this version" );
			return Ok( () );
		}
		self.begin()
	}

	/// Does what a command of the script wants, and gives what to say about it.
	///
	/// # Errors
	///
	/// With what does not work.
	pub fn run( self: &Arc<Self> , step: Step ) -> Result<String> {
		Ok( match step {
			Step::StopSoon => match self.stop_soon() {
				0 => "No private job is left".to_owned() ,
				left => format!( "{left} private jobs still run, and will fail" ) ,
			} ,
			Step::Close => {
				self.close();
				"Closed".to_owned()
			}
			Step::TryLive => format!( "Tried {}" , self.try_live()? ) ,
			Step::Open => {
				self.open()?;
				"Open".to_owned()
			}
			Step::WentBack( why ) => {
				self.went_back( &why )?;
				"Noted".to_owned()
			}
		})
	}

	fn begin( &self ) -> Result<()> {
		let mut running = self.running.lock().unwrap_or_else( PoisonError::into_inner );
		if running.is_none() {
			*running = Some( self.engine.start()? );
			self.jobs.begin();
		}
		Ok( () )
	}

	/// Lets everyone in from now on, also after the next start.
	///
	/// # Errors
	///
	/// If the host is about to stop, and those of the disk.
	pub fn open( &self ) -> Result<()> {
		ensure!( !self.jobs.is_stopping() , "this host is stopping" );
		// One that was only told to stop soon has shown nothing.
		if self.door.is_closed() {
			self.engine.host().people.database().update( |tx| {
				tx.delete( UPDATES , FAILED )?;
				activity::note( tx , Timestamp::now() , By::Host , "updated" , COMMIT )
			})?;
		}
		self.begin()?;
		if let Some( name ) = &self.name {
			write_over( &self.file , name.as_bytes() )?;
		}
		self.door.open();
		log!( "[start] open" );
		Ok( () )
	}

	/// Takes no new private jobs, and waits for those that are there. Gives how many are left.
	#[ must_use ]
	pub fn stop_soon( &self ) -> usize {
		// If the script ends in the middle, they come again after that.
		self.door.no_private( self.settings.private_jobs + LEFT_ALONE );
		self.jobs.wait_for_private( self.settings.private_jobs )
	}

	/// Lets nobody in any more and waits until everything has ended or saved its place. After
	/// that the script stops the host. If it does not, the host ends by itself, and Docker starts
	/// it again.
	pub fn close( &self ) {
		self.door.close();
		log!( "[stop] closed for an update" );
		self.engine.stop();
		self.jobs.stop_within( self.settings.jobs );
		self.always.stop_within( STOP_WAIT );
		if !self.door.wait_until_empty( self.settings.calls ) {
			log!( "[stop] some calls still ran" );
		}
		self.jobs.wait();
		self.always.wait();
		if cfg!( test ) {
			// It would end all tests.
			return;
		}
		thread::spawn( move || {
			thread::sleep( LEFT_ALONE );
			log!( "[stop] nobody has stopped this host, so it starts again" );
			// As Docker does it. Then everything ends as it should.
			let _ = kill_process( getpid() , Signal::TERM );
		});
	}

	/// Remembers that an update went back.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn went_back( &self , reason: &str ) -> Result<()> {
		let reason = reason.trim();
		// The end says what went wrong.
		let from = reason.chars().count().saturating_sub( LONGEST_REASON );
		let reason = reason.chars().skip( from ).collect();
		log!( "[error] an update went back to this version" );
		let record = WentBack { at: Timestamp::now() , reason };
		self.engine.host().people.database().update( |tx| {
			activity::note( tx , record.at , By::Host , "went_back" , COMMIT )?;
			tx.put( UPDATES , FAILED , &record )
		})
	}

	/// Sees whether this version works with the data and on this machine, before anyone gets in.
	/// Gives what was tried.
	///
	/// # Errors
	///
	/// With what does not work.
	pub fn try_live( &self ) -> Result<String> {
		ensure!( self.door.is_closed() , "the host is open, so it is not checked any more" );
		let host = self.engine.host();
		for instance in host.people.instances() {
			let read = instance.database.view( |tx| tx.all::<serde_json::Value>( COLLECTIONS ) );
			read.with_context( || format!( "the database of {}" , instance.id ) )?;
		}
		self.try_doc().context( "saving a doc" )?;
		self.try_file().context( "saving a file" )?;
		let Some( lambda ) = self.lambda() else {
			return Ok( "a doc and a file. There is no lambda".to_owned() );
		};
		let tester = self.engine.tester();
		let trial = Arc::new( Trial::new( &[ Arc::clone( &lambda ) ] ) );
		let tried = self.undone( || {
			Ok( if is_alone( &lambda ) {
				host.lambdas.check( &lambda , &trial , tester ).map( drop )
			} else {
				host.lambdas.check_start( &lambda , tester )
			})
		})?;
		match tried {
			Ok( () ) => Ok( format!( "a doc, a file and {}" , lambda.name ) ) ,
			Err( problem ) => bail!( "{}: {problem}" , lambda.name ) ,
		}
	}

	/// Does something in the test instance, and leaves nothing of it there.
	fn undone<T>( &self , work: impl FnOnce() -> Result<T> ) -> Result<T> {
		let instance = &self.engine.tester().instance;
		instance.database.remember()?;
		let done = work();
		instance.database.undo()?;
		self.engine.host().docs.forget( instance );
		done
	}

	fn try_file( &self ) -> Result<()> {
		let file = self.engine.settings().data_dir.join( format!( ".try-{}" , Uuid::random() ) );
		let text = Uuid::random().to_string();
		write_new( &file , text.as_bytes() )?;
		let read = fs::read_to_string( &file );
		fs::remove_file( &file )?;
		ensure!( read? == text , "it is not as it was saved" );
		Ok( () )
	}

	/// The user of the test instance saves a doc and reads it.
	fn try_doc( &self ) -> Result<()> {
		let tester = self.engine.tester();
		let instance = &tester.instance;
		if instance.collections.find( COLLECTION ).is_none() {
			instance.collections.add( COLLECTION_FILE , &instance.database )?;
		}
		let reach = Arc::new( Reach {
			collections: BTreeMap::from( [ ( COLLECTION.to_owned() , Access::Write ) ] ) ,
			..Reach::of_host( instance.id , tester.account )
		});
		let id = Uuid::random().to_string();
		let run = |verb: &str , data: Option<Json>| {
			let input = Json::object( [
				( "collection" , COLLECTION.into() ) ,
				( "id" , id.as_str().into() ) ,
				( "data" , data.unwrap_or( Json::Null ) ) ,
			]);
			let Json::Object( input ) = input else { bail!( "it is an object" ) };
			self.dispatcher.run_by_host( &reach , verb , input ).with_context( || verb.to_owned() )
		};
		let read = self.undone( || {
			run( "docs.create" , Some( Json::object( [ ( "text" , "saved".into() ) ] ) ) )?;
			run( "docs.get" , None )
		})?;
		ensure!( read.to_string().contains( r#""text":"saved""# ) , "it is not as it was saved" );
		Ok( () )
	}

	/// The lambda to try: a small one, and one that needs nothing from elsewhere if there is one.
	/// After a restore, some have no image yet.
	fn lambda( &self ) -> Option<Arc<Piece>> {
		let host = self.engine.host();
		let is_ready = |one: &Piece| {
			!one.has_dockerfile || one.image.is_some_and( |image| host.runner.has_image( image ) )
		};
		let pieces = host.apps.pieces().all().into_iter();
		let lambdas = pieces.filter( |one| one.kind == PieceKind::Lambda && is_ready( one ) );
		lambdas.min_by_key( |one| ( !is_alone( one ) , one.timeout , one.name.clone() ) )
	}

	/// For the end of the host.
	pub fn end( &self ) {
		self.engine.stop();
		drop( self.running.lock().unwrap_or_else( PoisonError::into_inner ).take() );
	}
}

/// Whether it has a sample to call it with, and only the host can be the reason if that fails.
fn is_alone( lambda: &Piece ) -> bool {
	lambda.health.is_some()
		&& lambda.secrets.is_empty()
		&& lambda.accounts.is_empty()
		&& lambda.allowed_hosts.is_empty()
}
