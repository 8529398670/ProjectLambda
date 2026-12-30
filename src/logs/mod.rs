//! What lambdas and pages write. It is collected in memory and saved a few times a second, in a
//! database of its own. Nothing of a call that has the keys of end-to-end docs gets here.

mod lines;
mod store;
#[ cfg( test ) ]
mod tests;

use std::collections::{ HashMap , VecDeque };
use std::mem::take;
use std::sync::mpsc::{ Receiver , RecvTimeoutError , SyncSender , sync_channel };
use std::sync::{ Arc , Mutex , MutexGuard , PoisonError , Weak };
use std::thread;
use std::time::{ Duration , Instant };

use anyhow::Result;
use jiff::Timestamp;
use serde::{ Deserialize , Serialize };

pub use self::lines::Lines;
use self::store::Store;
pub( crate ) use self::store::{ Found , Mark , Wanted };
use crate::config::LogLimits;
use crate::encryption::Uuid;
use crate::jobs::{ InJob , Live };
use crate::json::{ Json , write_object };
use crate::log;
use crate::log::caught;
use crate::people::{ Instance , People };
use crate::pieces::Piece;
use crate::store::Database;
use crate::wire::{ Call , Failure , Input , Kind , Registry , Verb };

/// How long lines wait at most before they are saved.
const EVERY: Duration = Duration::from_millis( 250 );

/// How often old lines are looked for.
const LOOK_FOR_OLD: Duration = Duration::from_secs( 60 * 60 );

/// How much one page or lambda, and all together, can have in memory. If more comes than can be
/// saved, the oldest go.
const MOST_OF_ONE: usize = 2 * 1024 * 1024;
const MOST_OF_ALL: usize = 32 * 1024 * 1024;

/// The longest text of a line, and the longest fields, in bytes.
const LONGEST: usize = 16 * 1024;

/// How many lines of a build are kept.
const MOST_OF_BUILD: usize = 2000;

const LEVELS: [ &str; 4 ] = [ "debug" , "info" , "warn" , "error" ];

/// Whose lines they are.
#[ derive( Clone , Copy , Debug , PartialEq , Eq , Hash ) ]
pub( crate ) struct Source {
	pub instance: Uuid ,
	pub piece: Uuid ,
}

#[ derive( Clone , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
pub struct Line {
	/// In milliseconds since 1970.
	pub at: i64 ,
	pub request: Uuid ,
	/// One of `LEVELS`, or `output` for stderr, or `host` for what the host says about a call.
	pub level: String ,
	pub text: String ,
	/// As JSON, if there are any.
	pub fields: Option<String> ,
}

impl Line {
	/// About what it takes in memory and on the disk, in bytes.
	fn size( &self ) -> usize {
		self.text.len() + self.fields.as_ref().map_or( 0 , String::len ) + 120
	}

	/// How a page sees it in the log of its job.
	pub( crate ) fn for_job( &self ) -> Json {
		let time = Timestamp::from_millisecond( self.at ).unwrap_or_default();
		let fields = self.fields.as_ref().and_then( |fields| Json::parse( fields.as_bytes() ).ok() );
		let line = [
			( "time" , time.into() ) ,
			( "level" , self.level.as_str().into() ) ,
			( "text" , self.text.as_str().into() ) ,
		];
		Json::object( line.into_iter().chain( fields.map( |fields| ( "fields" , fields ) ) ) )
	}
}

/// The logs of everything.
pub struct Logs {
	waiting: Mutex<Waiting> ,
	store: Mutex<Store> ,
	/// Tells the writer that a lot waits.
	wake: SyncSender<()> ,
}

#[ derive( Default ) ]
struct Waiting {
	lines: HashMap<Source , Few> ,
	size: usize ,
}

#[ derive( Default ) ]
struct Few {
	lines: VecDeque<Line> ,
	size: usize ,
}

impl Logs {
	/// Starts to save lines. `keep` says how long those of each page and lambda stay.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn open(
		database: Database ,
		limits: LogLimits ,
		keep: HashMap<Uuid , Duration> ,
	) -> Result<Arc<Self>> {
		let store = Mutex::new( Store::open( database , limits , keep )? );
		let ( wake , woken ) = sync_channel( 1 );
		let logs = Arc::new( Self { waiting: Mutex::default() , store , wake } );
		let weak = Arc::downgrade( &logs );
		thread::Builder::new().name( "logs".to_owned() ).spawn( move || write( &weak , &woken ) )?;
		Ok( logs )
	}

	/// Makes the database smaller if most of it is empty.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn shrink( &self , least: u64 ) -> Result<u64> {
		lock( &self.store ).shrink( least )
	}

	/// Says how long the lines of each page and lambda stay from now on.
	pub fn set_keep( &self , keep: HashMap<Uuid , Duration> ) {
		lock( &self.store ).set_keep( keep );
	}

	/// Adds the verb of this module.
	pub fn register( self: &Arc<Self> , people: Arc<People> , registry: &mut Registry ) {
		let logs = Arc::clone( self );
		let verb = Verb {
			name: "logs.write" ,
			callers: &[ Kind::Page , Kind::Lambda ] ,
			changes: true ,
			before_setup: false ,
		};
		registry.add( verb , move |call , input| logs.write( &people , call , input ) );
	}

	fn write( &self , people: &People , call: &Call , input: &Input ) -> Result<Json> {
		let reach = call.reach()?;
		let level = input.optional_text( "level" )?.unwrap_or( "info" );
		if !LEVELS.contains( &level ) {
			let message = "level must be debug, info, warn or error.";
			return Err( Failure::bad_input( "level" , message ).into() );
		}
		let text = input.text( "message" )?;
		let fields = match input.value( "fields" ) {
			None => None ,
			Some( _ ) => Some( write_object( input.object( "fields" )? ) ) ,
		};
		for size in [ text.len() , fields.as_ref().map_or( 0 , String::len ) ] {
			if size > LONGEST {
				return Err( Failure::too_big( LONGEST as u64 , size as u64 ).into() );
			}
		}
		let instance = people.instance( reach.instance ).ok_or_else( Failure::key_expired )?;
		let kept = !reach.is_keyed;
		if let Some( InJob { live , .. } ) = reach.run.as_ref().and_then( |run| run.job.as_ref() ) {
			let fields = fields.as_ref().map( |fields| instance.secrets.hide( fields ) );
			live.line( level , instance.secrets.hide( text ) , fields );
		}
		if kept {
			let source = Source { instance: reach.instance , piece: reach.piece };
			self.add(
				source ,
				Line {
					at: Timestamp::now().as_millisecond() ,
					request: reach.run.as_ref().map_or( call.request_id , |run| run.request_id ) ,
					level: level.to_owned() ,
					text: instance.secrets.hide( text ) ,
					fields: fields.map( |fields| instance.secrets.hide( &fields ) ) ,
				} ,
			);
		}
		Ok( Json::object( [ ( "kept" , kept.into() ) ] ) )
	}

	/// Collects what a call writes on stderr. The job that it is a part of gets it too. Without
	/// `is_kept` nobody else does.
	#[ must_use ]
	pub fn lines<'a>(
		&'a self ,
		instance: &'a Instance ,
		lambda: &Piece ,
		request: Uuid ,
		job: Option<&'a Live> ,
		is_kept: bool ,
	) -> Lines<'a> {
		let source = Source { instance: instance.id , piece: lambda.id };
		Lines { logs: self , instance , source , request , job , is_kept , open: Vec::new() }
	}

	/// Gives what one request wrote since this time, the oldest first and at most the last
	/// `most` lines. Whether some are left out is in front.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn of_request(
		&self ,
		( instance , lambda ): ( &Instance , Uuid ) ,
		request: Uuid ,
		since: Timestamp ,
		most: usize ,
	) -> Result<( bool , Vec<Line> )> {
		self.flush();
		let source = Source { instance: instance.id , piece: lambda };
		lock( &self.store ).of_request( source , request , since.as_millisecond() , most )
	}

	/// Gives the newest lines that fit, the newest first.
	pub( crate ) fn read( &self , wanted: &Wanted , most: usize ) -> Result<Found> {
		self.flush();
		lock( &self.store ).read( wanted , most )
	}

	/// How much all lines take, in bytes.
	#[ must_use ]
	pub fn size( &self ) -> u64 {
		lock( &self.store ).size()
	}

	/// Adds what the host has to say about a call.
	pub fn host_says( &self , instance: &Instance , lambda: &Piece , request: Uuid , text: &str ) {
		let source = Source { instance: instance.id , piece: lambda.id };
		self.add(
			source ,
			Line {
				at: Timestamp::now().as_millisecond() ,
				request ,
				level: "host".to_owned() ,
				text: instance.secrets.hide( text ) ,
				fields: None ,
			} ,
		);
	}

	/// Keeps what the build of an image said. Its version stands in the place of a request.
	pub fn build_says<'a>(
		&self ,
		instance: &Instance ,
		lambda: &Piece ,
		lines: impl Iterator<Item = &'a str> ,
	) {
		let source = Source { instance: instance.id , piece: lambda.id };
		let lines: Vec<_> = lines.filter( |line| !line.trim().is_empty() ).collect();
		// What went wrong is at the end.
		for line in &lines[ lines.len().saturating_sub( MOST_OF_BUILD ).. ] {
			let end = ( 0..=LONGEST.min( line.len() ) ).rev().find( |at| line.is_char_boundary( *at ) );
			self.add(
				source ,
				Line {
					at: Timestamp::now().as_millisecond() ,
					request: lambda.version ,
					level: "output".to_owned() ,
					text: line[ ..end.unwrap_or( 0 ) ].to_owned() ,
					fields: None ,
				} ,
			);
		}
	}

	fn add( &self , source: Source , line: Line ) {
		let is_much = {
			let mut waiting = lock( &self.waiting );
			let size = line.size();
			if waiting.size + size > MOST_OF_ALL {
				return;
			}
			let few = waiting.lines.entry( source ).or_default();
			few.size += size;
			few.lines.push_back( line );
			let mut gone = 0;
			while few.size - gone > MOST_OF_ONE {
				let Some( old ) = few.lines.pop_front() else { break };
				gone += old.size();
			}
			few.size -= gone;
			let is_much = few.size > MOST_OF_ONE / 2;
			waiting.size = waiting.size + size - gone;
			is_much
		};
		if is_much {
			// If it is told already, once is enough.
			let _ = self.wake.try_send( () );
		}
	}

	/// Saves everything that waits.
	pub fn flush( &self ) {
		let mut store = lock( &self.store );
		let Waiting { lines , .. } = take( &mut *lock( &self.waiting ) );
		if lines.is_empty() {
			return;
		}
		let lines = lines.into_iter().map( |( source , few )| ( source , few.lines.into() ) ).collect();
		if let Err( error ) = store.save( lines ) {
			log!( "[error] the logs are not saved: {error:#}" );
		}
	}

	fn drop_old( &self ) {
		if let Err( error ) = lock( &self.store ).drop_old( Timestamp::now() ) {
			log!( "[error] old lines stay in the logs: {error:#}" );
		}
	}
}

/// Saves lines until the logs are gone.
fn write( logs: &Weak<Logs> , woken: &Receiver<()> ) {
	let mut looked = None::<Instant>;
	while woken.recv_timeout( EVERY ) != Err( RecvTimeoutError::Disconnected ) {
		let Some( logs ) = logs.upgrade() else { return };
		let is_old = looked.is_none_or( |looked| looked.elapsed() > LOOK_FOR_OLD );
		let done = caught( || {
			logs.flush();
			if is_old {
				logs.drop_old();
			}
			Ok( () )
		});
		if let Err( error ) = done {
			log!( "[error] the logs: {error:#}" );
		}
		if is_old {
			looked = Some( Instant::now() );
		}
	}
}

fn lock<T>( what: &Mutex<T> ) -> MutexGuard<'_ , T> {
	// What is behind them is right after each step.
	what.lock().unwrap_or_else( PoisonError::into_inner )
}
