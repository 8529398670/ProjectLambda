//! Builds the image of a lambda: one at a time, only when no call needs the memory, and with
//! limits on everything that it uses.

use std::path::PathBuf;
use std::sync::{ Arc , Mutex , PoisonError , TryLockError };
use std::thread::sleep;
use std::time::{ Duration , Instant };

use anyhow::Result;

use crate::config::Builds;
use crate::config::units::{ GB , size_text , time_text };
use crate::docs::space;
use crate::encryption::Uuid;
use crate::json::Json;
use crate::log;
use crate::outside::{ Meter , Whose };
use crate::pieces::Piece;
use crate::runner::{ Build , Built , Runner };
use crate::sandboxes::Sandboxes;

/// What the virtual machine of a build gets.
const MEMORY: u64 = GB;

/// How much of what a build says is kept, in bytes. It is the end, which says what went wrong.
const LOG: usize = 1_000_000;

/// The longest that a build waits for memory, also after it had to end for a call.
const LONGEST_WAIT: Duration = Duration::from_secs( 60 * 60 );

/// How long it waits after that before it starts again.
const AFTER_CALLS: Duration = Duration::from_secs( 30 );

/// How much longer than its time the runner lets it live, in case the host does not end it.
const SPARE_TIME: Duration = Duration::from_secs( 60 );

/// What this module needs to know from the settings.
#[ derive( Clone , Debug ) ]
pub struct Settings {
	pub builds: Builds ,
	pub data_dir: PathBuf ,
	/// The most that the data may take, in bytes.
	pub disk: u64 ,
}

/// Builds images.
pub struct Builder {
	settings: Settings ,
	runner: Arc<dyn Runner> ,
	sandboxes: Arc<Sandboxes> ,
	/// Held during a build.
	turn: Mutex<()> ,
}

/// What came out of a build.
#[ derive( Clone , Debug , Default , PartialEq , Eq ) ]
pub struct Report {
	/// What the image is called, if there is one.
	pub image: Option<Uuid> ,
	/// Why there is none.
	pub problem: Option<String> ,
	/// What it said.
	pub log: String ,
	/// The sites that it was refused.
	pub refused: Vec<String> ,
	pub took: Duration ,
}

/// Why the host ends a build before it is done.
#[ derive( Clone , Copy , Debug , PartialEq , Eq ) ]
enum Why {
	TooLong ,
	TooMuch ,
	/// A call needs its memory.
	Needed ,
}

impl Builder {
	#[ must_use ]
	pub fn new( settings: Settings , runner: Arc<dyn Runner> , sandboxes: Arc<Sandboxes> ) -> Self {
		Self { settings , runner , sandboxes , turn: Mutex::default() }
	}

	/// Builds the image of a lambda, and gives what came out of it. A fresh one downloads
	/// everything again.
	pub fn build( &self , lambda: &Piece , is_fresh: bool ) -> Report {
		let _turn = match self.turn.try_lock() {
			Ok( turn ) => turn ,
			Err( TryLockError::Poisoned( broken ) ) => broken.into_inner() ,
			Err( TryLockError::WouldBlock ) => {
				let problem = Some( "another build is running. Try again after it".to_owned() );
				return Report { problem , ..Report::default() };
			}
		};
		let started = Instant::now();
		let ( mut log , refused ) = ( Log::default() , Arc::new( Mutex::new( Vec::new() ) ) );
		let image = Uuid::random();
		let done = self.run( ( lambda , image ) , is_fresh , &mut log , &refused );
		let problem = done.unwrap_or_else( |error| Some( format!( "{error:#}" ) ) );
		let name = &lambda.name;
		match &problem {
			None => log!( "[build] {name} is built, after {} s" , started.elapsed().as_secs() ) ,
			Some( problem ) => log!( "[build] {name} is not built: {problem}" ) ,
		}
		let refused = refused.lock().unwrap_or_else( PoisonError::into_inner ).clone();
		let image = problem.is_none().then_some( image );
		Report { image , problem , log: log.text() , refused , took: started.elapsed() }
	}

	/// Builds until there is an image, or a reason why there is none.
	fn run(
		&self ,
		( lambda , image ): ( &Piece , Uuid ) ,
		mut is_fresh: bool ,
		log: &mut Log ,
		refused: &Arc<Mutex<Vec<String>>> ,
	) -> Result<Option<String>> {
		if !lambda.has_dockerfile {
			return Ok( Some( "it has no Dockerfile, so there is nothing to build".to_owned() ) );
		}
		let Builds { hosts , time , download , disk , .. } = &self.settings.builds;
		let used = space::used( &self.settings.data_dir )? + self.runner.usage().disk;
		// The last tenth is for docs.
		if used + disk > self.settings.disk / 10 * 9 {
			return Ok( Some( format!(
				"there is no room for it: {} of the {} that the setting disk allows are used, and a \
				 build can take {}" ,
				size_text( used / GB * GB ) ,
				size_text( self.settings.disk ) ,
				size_text( *disk )
			) ) );
		}
		let ends = Instant::now() + LONGEST_WAIT;
		let mut had_bad_cache = false;
		loop {
			let Some( room ) = self.sandboxes.room_for_build( MEMORY , ends ) else {
				let problem = format!( "there was no {} of memory for it" , size_text( MEMORY ) );
				return Ok( Some( problem ) );
			};
			log.clear();
			refused.lock().unwrap_or_else( PoisonError::into_inner ).clear();
			let id = Uuid::random();
			let whose = Arc::new( Whose {
				name: format!( "the build of {}" , lambda.name ) ,
				list: "builds.hosts".to_owned() ,
				hosts: hosts.clone() ,
				meter: Some( Meter::new( *download ) ) ,
			} );
			let _exit = self.sandboxes.exits().add( id , Arc::clone( &whose ) );
			let told = Arc::clone( refused );
			let _telling = self.sandboxes.exits().tell(
				id ,
				Arc::new( move |text| {
					told.lock().unwrap_or_else( PoisonError::into_inner ).push( text.to_owned() );
				} ) ,
			);
			let ( began , mut why ) = ( Instant::now() , None );
			let what = Build {
				id ,
				package: &lambda.package ,
				image ,
				repo: &lambda.repo ,
				is_fresh ,
				memory: MEMORY ,
				disk: *disk ,
				longest: *time + SPARE_TIME ,
			};
			let is_over = || whose.meter.as_ref().is_some_and( Meter::is_over );
			let built = self.runner.build( &what , &mut |bytes| log.add( bytes ) , &mut || {
				why = if is_over() {
					Some( Why::TooMuch )
				} else if began.elapsed() > *time {
					Some( Why::TooLong )
				} else if room.is_needed() {
					Some( Why::Needed )
				} else {
					None
				};
				why.is_none()
			} )?;
			let problem = match ( built , why ) {
				( Built::Done( _ ) , _ ) => return Ok( None ) ,
				( Built::BadCache , _ ) if !had_bad_cache => {
					// It starts again without one.
					had_bad_cache = true;
					is_fresh = true;
					continue;
				}
				( Built::Stopped , Some( Why::Needed ) ) => {
					log!( "[build] {} waits, because calls need its memory" , lambda.name );
					drop( room );
					sleep( AFTER_CALLS );
					continue;
				}
				( Built::Stopped , Some( Why::TooLong ) ) => {
					format!( "it took longer than {}, which builds.time sets" , time_text( *time ) )
				}
				// It can also have ended by itself, when it got nothing more.
				( Built::Failed( _ ) | Built::Stopped , _ ) if is_over() => format!(
					"it downloaded more than {}, which builds.download sets" ,
					size_text( *download )
				) ,
				( Built::Failed( problem ) , _ ) => problem ,
				( Built::Stopped | Built::BadCache , _ ) => "it was ended".to_owned() ,
			};
			return Ok( Some( problem ) );
		}
	}
}

/// The end of what a build says.
#[ derive( Default ) ]
struct Log {
	bytes: Vec<u8> ,
	is_cut: bool ,
}

impl Log {
	fn add( &mut self , bytes: &[ u8 ] ) {
		self.bytes.extend_from_slice( bytes );
		if self.bytes.len() > 2 * LOG {
			self.cut();
		}
	}

	fn cut( &mut self ) {
		let more = self.bytes.len().saturating_sub( LOG );
		self.is_cut |= more > 0;
		self.bytes.drain( ..more );
	}

	fn clear( &mut self ) {
		*self = Self::default();
	}

	/// Leaves out what a terminal would take for a command.
	fn text( mut self ) -> String {
		self.cut();
		let text = String::from_utf8_lossy( &self.bytes );
		let kept = text.chars().filter( |sign| !sign.is_control() || matches!( sign , '\n' | '\t' ) );
		let start = if self.is_cut { "(the start is left out)\n" } else { "" };
		start.chars().chain( kept ).collect()
	}
}

impl From<Report> for Json {
	fn from( report: Report ) -> Self {
		let took = u64::try_from( report.took.as_millis() ).unwrap_or( u64::MAX );
		Self::object( [
			( "problem" , report.problem.into() ) ,
			( "log" , report.log.into() ) ,
			( "refused" , report.refused.into() ) ,
			( "took" , took.into() ) ,
		] )
	}
}
