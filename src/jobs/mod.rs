//! Jobs: calls of a lambda that nobody waits for. A page starts one, can leave, and finds how
//! far it is and what came out later. This also has `lambdas.call`, because a lambda can say
//! that it only runs as a job.
//!
//! A job is saved before its ID is given, and starts again if the host stops in the middle of
//! it. One that has the keys of docs is only in memory, apart from what the host knows anyway.

mod alone;
mod live;
mod own;
mod record;

use std::collections::{ HashMap , VecDeque };
use std::sync::mpsc::{ Receiver , RecvTimeoutError , SyncSender , sync_channel };
use std::sync::{ Arc , Condvar , Mutex , MutexGuard , OnceLock , PoisonError , Weak };
use std::thread;
use std::time::{ Duration , Instant };

use anyhow::{ Context as _ , Result };
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use jiff::{ SignedDuration , Timestamp };
use tokio::sync::watch;

use self::alone::Next;
pub( crate ) use self::alone::Start;
use self::live::Why;
pub use self::live::{ Follower , InJob , Live , Part };
use self::record::{
	About , Callback , Data , Output , Place , drop_data , find_record , forget , read_outcome , save ,
	write_outcome ,
};
pub( crate ) use self::record::{ From , Record , State , end_all , size_of };
use crate::actions;
use crate::api_keys::Opener;
use crate::disk::{ Space , Stage };
use crate::docs::check_id;
use crate::encryption::{ Uuid , seal_job_result };
use crate::json::{ Json , Object , to_float };
use crate::lambdas::{ Found , JobRun , Keyed , Lambdas , check_input };
use crate::log;
use crate::logs::Logs;
use crate::people::{ Instance , People };
use crate::room::{ Held , Share };
use crate::store::JOBS;
use crate::update::Door;
use crate::wire::{ Beside , Call , Failure , Follows , Input , Kind , Reach , Registry , Verb , as_failure };

/// How long a job has to end after someone cancelled it.
const CANCEL_WAIT: Duration = Duration::from_secs( 5 );

/// How long all jobs together have when the host stops, and how much longer the host waits until
/// each has saved how it is.
pub const STOP_WAIT: Duration = Duration::from_secs( 30 );
const SAVE_WAIT: Duration = Duration::from_secs( 4 );

/// How many times the host can end in the middle of a job before that one is given up.
const MOST_CRASHES: u32 = 3;

/// How many jobs run at the same time. Each has a thread.
const MOST_RUNNING: usize = 64;

/// How many wait at most, whoever they belong to.
const MOST_WAITING: usize = 1000;

/// How long what happened in a job is kept after its end, and for how many jobs.
const RECENT: Duration = Duration::from_secs( 5 * 60 );
const MOST_RECENT: usize = 32;

/// How long the host knows that there was a job, after its end.
const KNOWN: SignedDuration = SignedDuration::from_hours( 30 * 24 );

/// How long the result is kept of a lambda that is not there any more.
const USUAL_KEEP: Duration = Duration::from_secs( 7 * 24 * 60 * 60 );

/// How often old jobs are looked for.
const LOOK_FOR_OLD: Duration = Duration::from_secs( 60 * 60 );

/// When someone can try again whose job had no place.
const AFTER_BUSY: Duration = Duration::from_secs( 5 );

/// The same for a private job, while the host waits for these to end.
const WHILE_UPDATING: Duration = Duration::from_secs( 30 );

/// The most of one chunk, in bytes.
const MOST_CHUNK: usize = 64 * 1024;

/// The longest text about how far a job is, in characters.
const LONGEST_TEXT: usize = 500;

/// How many docs a job can be about.
const MOST_ABOUT: usize = 100;

/// How many jobs one answer has if the caller does not say, and at most.
const USUAL_PART: u64 = 20;
const LARGEST_PART: u64 = 100;

/// How many records are read at once, and how many lines of its log a job shows.
const AT_ONCE: usize = 50;
const MOST_LINES: usize = 1000;

/// What this module needs to know from the settings.
#[ derive( Clone ) ]
pub struct Settings {
	/// The most of one note, in bytes.
	pub note_size: u64 ,
	/// The longest that any job can run.
	pub longest: Duration ,
	pub space: Space ,
	/// Says when there can be no private jobs.
	pub door: Arc<Door> ,
}

/// The verbs for jobs, and `lambdas.call`.
pub struct Jobs {
	settings: Settings ,
	people: Arc<People> ,
	lambdas: Arc<Lambdas> ,
	logs: Arc<Logs> ,
	queue: Mutex<Queue> ,
	/// Is told when one has ended.
	ended: Condvar ,
	stopping: watch::Sender<bool> ,
	when_closed: OnceLock<WhenClosed> ,
	/// Its thread ends when this goes.
	_going: SyncSender<()> ,
}

/// Hears of each job with nobody there that has ended.
type WhenClosed = Box<dyn Fn( &Arc<Instance> , &Record , Uuid ) + Send + Sync>;

#[ derive( Default ) ]
struct Queue {
	/// Whether jobs can run yet.
	is_open: bool ,
	/// When every job has to have ended, once the host stops.
	ends: Option<Instant> ,
	/// The next one first.
	waiting: Vec<Arc<Job>> ,
	running: Vec<Arc<Job>> ,
	/// Of those that wait, run, or ended a moment ago.
	lives: HashMap<Uuid , Arc<Live>> ,
	/// The oldest first.
	recent: VecDeque<( Instant , Uuid )> ,
}

/// A job that waits or runs.
struct Job {
	live: Arc<Live> ,
	instance: Arc<Instance> ,
	record: Mutex<Record> ,
	/// The two are only here if the job has something of end-to-end docs.
	keyed: Option<Arc<Keyed>> ,
	input: Option<( Json , Held )> ,
	/// What an API key brought that started it. After a restart of the host it is gone.
	opener: Option<Arc<Opener>> ,
	account: Uuid ,
	is_owner: bool ,
	/// How many calls of its person can run at once.
	most_running: usize ,
	/// What its sandbox needs, in bytes.
	memory: u64 ,
}

/// How a run of a job ended.
enum End {
	Is( Result<Json , Failure> ) ,
	Cancelled ,
	/// The host stops, so it runs once more after that.
	Again ,
}

impl Jobs {
	/// Finds the jobs that were there before the host started. None runs before `begin`.
	///
	/// # Errors
	///
	/// Those of the disk, or if there can be no thread.
	pub fn open(
		settings: Settings ,
		people: Arc<People> ,
		lambdas: Arc<Lambdas> ,
		logs: Arc<Logs> ,
	) -> Result<Arc<Self>> {
		let ( going , gone ) = sync_channel( 0 );
		let jobs = Arc::new( Self {
			settings ,
			people ,
			lambdas ,
			logs ,
			queue: Mutex::default() ,
			ended: Condvar::new() ,
			stopping: watch::Sender::new( false ) ,
			when_closed: OnceLock::new() ,
			_going: going ,
		});
		for instance in jobs.people.instances() {
			jobs.recover( &instance )?;
		}
		let weak = Arc::downgrade( &jobs );
		let ending = weak.clone();
		jobs.people.when_ended( move |is_meant| {
			ending.upgrade().map_or( Ok( () ) , |jobs| jobs.cancel_those( is_meant ) )
		});
		thread::Builder::new()
			.name( "old jobs".to_owned() )
			.spawn( move || sweep_often( &weak , &gone ) )?;
		Ok( jobs )
	}

	/// Adds the verbs of this module.
	pub fn register( self: &Arc<Self> , registry: &mut Registry ) {
		const BOTH: &[ Kind ] = &[ Kind::Page , Kind::Lambda ];
		const PAGE: &[ Kind ] = &[ Kind::Page ];
		const ALL: &[ Kind ] = &[ Kind::Page , Kind::Lambda , Kind::Visitor ];
		const LAMBDA: &[ Kind ] = &[ Kind::Lambda ];
		type Run = fn( &Arc<Jobs> , &mut Call , &Input ) -> Result<Json>;
		let verbs: [ ( _ , _ , _ , Run ); 12 ] = [
			( "lambdas.call" , ALL , true , Self::call ) ,
			( "lambdas.start" , BOTH , true , Self::start ) ,
			( "lambdas.status" , BOTH , false , Self::status ) ,
			( "lambdas.result" , BOTH , false , Self::result ) ,
			( "lambdas.cancel" , BOTH , true , Self::cancel ) ,
			( "lambdas.jobs" , BOTH , false , Self::list ) ,
			( "lambdas.log" , BOTH , false , Self::log ) ,
			// A lambda has no connection on which more could follow.
			( "lambdas.follow" , PAGE , false , Self::follow ) ,
			( "run.progress" , LAMBDA , true , Self::progress ) ,
			( "run.save" , LAMBDA , true , Self::save_note ) ,
			( "run.send" , LAMBDA , true , Self::send ) ,
			( "run.cancelled" , LAMBDA , false , Self::cancelled ) ,
		];
		for ( name , callers , changes , run ) in verbs {
			let jobs = Arc::clone( self );
			let verb = Verb { name , callers , changes , before_setup: false };
			registry.add( verb , move |call , input| run( &jobs , call , input ) );
		}
		self.register_own( registry );
	}

	/// Lets jobs run, now that their lambdas can use the host.
	pub fn begin( self: &Arc<Self> ) {
		self.lock().is_open = true;
		self.run_next();
	}

	/// Tells every job that the host stops, and ends all streams. It does not wait.
	pub fn stop( &self ) {
		self.stop_within( STOP_WAIT );
	}

	/// The same with another time that they have.
	pub fn stop_within( &self , time: Duration ) {
		let mut queue = self.lock();
		if queue.ends.is_some() {
			return;
		}
		queue.ends = Some( Instant::now() + time + SAVE_WAIT );
		for job in &queue.running {
			job.live.ask_to_stop( Why::HostStops , time );
		}
		drop( queue );
		self.stopping.send_replace( true );
	}

	/// Hears when `stop` is there.
	#[ must_use ]
	pub fn stopping( &self ) -> watch::Receiver<bool> {
		self.stopping.subscribe()
	}

	/// Whether `stop` was there.
	#[ must_use ]
	pub fn is_stopping( &self ) -> bool {
		self.lock().ends.is_some()
	}

	/// Waits until no private job is left, and gives how many still are. They cannot go on after
	/// a stop, because nobody but their sandboxes can read what they work on.
	#[ must_use ]
	pub fn wait_for_private( &self , time: Duration ) -> usize {
		let ends = Instant::now() + time;
		let mut queue = self.lock();
		loop {
			let all = queue.waiting.iter().chain( &queue.running );
			let count = all.filter( |job| job.lock().is_keyed ).count();
			let left = ends.saturating_duration_since( Instant::now() );
			if count == 0 || left.is_zero() {
				return count;
			}
			// Not every way in which one leaves the queue tells it.
			let wait = left.min( Duration::from_secs( 1 ) );
			queue =
				self.ended.wait_timeout( queue , wait ).unwrap_or_else( PoisonError::into_inner ).0;
		}
	}

	/// Waits until every job has ended or is saved to run again. `stop` comes first.
	pub fn wait( self: &Arc<Self> ) {
		let mut queue = self.lock();
		let ends = queue.ends.unwrap_or_else( Instant::now );
		while !queue.running.is_empty() {
			let left = ends.saturating_duration_since( Instant::now() );
			if left.is_zero() {
				log!( "[job] {} did not end in time" , queue.running.len() );
				break;
			}
			queue =
				self.ended.wait_timeout( queue , left ).unwrap_or_else( PoisonError::into_inner ).0;
		}
		let waiting = std::mem::take( &mut queue.waiting );
		drop( queue );
		// The others are saved, and go on after the start.
		for job in waiting.iter().filter( |job| job.lock().is_keyed ) {
			self.close( job , End::Is( Err( Failure::keys_lost() ) ) , None );
		}
	}

	// The verbs.

	fn call( self: &Arc<Self> , call: &mut Call , input: &Input ) -> Result<Json> {
		let found = self.lambdas.find( call.reach()? , input )?;
		check_input( &found.lambda , input )?;
		// A job waits for it as it does for any other. A page or a script would wait too long.
		if found.lambda.jobs_only && !call.reach()?.is_in_job() {
			self.make( call , input , &found )
		} else {
			self.lambdas.call( call , input , &found )
		}
	}

	fn start( self: &Arc<Self> , call: &mut Call , input: &Input ) -> Result<Json> {
		let found = self.lambdas.find( call.reach()? , input )?;
		check_input( &found.lambda , input )?;
		self.make( call , input , &found )
	}

	/// Makes a job of a call, saves it, and gives its ID.
	fn make( self: &Arc<Self> , call: &mut Call , input: &Input , found: &Found ) -> Result<Json> {
		let reach = call.reach()?;
		if reach.trial.is_some() {
			return Err( Failure::not_supported( "A check cannot start jobs." ).into() );
		}
		if reach.visit.is_some() {
			return Err( Failure::not_allowed( "A link cannot start jobs." ).into() );
		}
		let run = reach.run.as_ref();
		let above = run.and_then( |run| run.job.as_ref() );
		let depth = above.map_or( 0 , |above| above.live.depth + 1 );
		let most = self.lambdas.depth();
		if depth >= most {
			return Err( Failure::too_deep( most ).into() );
		}
		let about = read_about( reach , input )?;
		let instance = self.people.instance( reach.instance ).ok_or_else( Failure::key_expired )?;
		let callback = self.read_callback( reach , &instance , input )?;
		let limits = self.people.limits_of( reach.account )?;
		let ( is_owner , limits ) = ( limits.is_none() , limits.unwrap_or_default() );
		self.check_queue( reach.account , is_owner , limits.queue )?;

		let action = run.map_or( call.action_id , |run| run.action_id );
		// The permit is only good now, and every run of the job has what it gave.
		let whose = ( &*found.lambda , &*found.called );
		let keyed = self.lambdas.read_docs( action , reach , whose , &instance , input )?;
		let is_keyed = reach.is_keyed || input.value( "docs" ).is_some();
		let into = self.lambdas.check_into( reach , &found.lambda , &instance , input )?;
		// One that runs already has to be able to end.
		if is_keyed && above.is_none() && !self.settings.door.takes_private() {
			return Err( Failure::updating( WHILE_UPDATING ).into() );
		}
		let sent = input.value( "input" ).cloned().unwrap_or( Json::Object( Object::new() ) );
		let text = sent.to_string();
		let id = Uuid::random();
		let record = Record {
			lambda: found.called.clone() ,
			lambda_id: found.lambda.id ,
			account: reach.account ,
			from: From::of( reach.piece , ( &reach.name , &reach.repo ) , &reach.collections ) ,
			page: run.map_or( reach.piece , |run| run.page ) ,
			action ,
			app: reach.app ,
			within: actions::About::below( call , reach ) ,
			depth ,
			about ,
			is_keyed ,
			state: State::Waiting ,
			created_at: Timestamp::now() ,
			started_at: None ,
			ended_at: None ,
			tries: 0 ,
			crashes: 0 ,
			is_first: false ,
			kept_until: None ,
			size: if is_keyed { 0 } else { text.len() as u64 } ,
			code: None ,
			key: reach.key ,
			alone: reach.alone ,
			is_tight: reach.is_tight ,
			is_quiet: false ,
			into ,
			callback ,
		};
		let held = if is_keyed {
			let mut held = Held::of( Share::Answers );
			if !held.grow( text.len() + sent.takes() ) {
				return Err( Failure::no_room().into() );
			}
			Some( ( sent , held ) )
		} else {
			None
		};
		if record.size > self.settings.space.left_in( Stage::Low )? {
			return Err( Failure::out_of_space().into() );
		}
		let mut going = None;
		instance.database.update( |tx| {
			// Whoever was signed out in between starts nothing.
			going = Some( reach.ending.hold().ok_or_else( Failure::key_expired )? );
			self.people.take_storage( tx , reach.account , record.size )?;
			save( tx , id , &record )?;
			if !is_keyed {
				Data::Input.save( tx , id , &text )?;
			}
			if let Some( retry ) = &call.retry {
				retry.save_job( tx , id )?;
			}
			Ok( () )
		})?;
		drop( going );
		log!( "[job] {id} {} is asked for by {}" , record.lambda , record.from.name );
		let job = Job {
			live: Live::new( id , depth , 0 , Json::Null ) ,
			instance ,
			account: record.account ,
			record: Mutex::new( record ) ,
			keyed: keyed.map( Arc::new ) ,
			input: held ,
			opener: reach.opener.clone().filter( |_| above.is_none() ) ,
			is_owner ,
			most_running: limits.running ,
			memory: self.lambdas.memory_of( &found.lambda ) ,
		};
		if !self.add( Arc::new( job ) ) {
			// The host began to stop in between.
			return Err( Failure::too_busy( AFTER_BUSY ).into() );
		}
		self.run_next();
		call.is_job = true;
		Ok( id.into() )
	}

	/// What a caller wants to be called once the job has ended.
	fn read_callback(
		&self ,
		reach: &Reach ,
		instance: &Instance ,
		input: &Input ,
	) -> Result<Option<Callback>> {
		if input.value( "callback" ).is_none() {
			return Ok( None );
		}
		let given = Input::from( input.object( "callback" )?.clone() );
		match ( given.optional_text( "lambda" )? , given.optional_text( "webhook" )? ) {
			( Some( _ ) , None ) => {
				Ok( Some( Callback::Lambda( self.lambdas.find( reach , &given )?.called ) ) )
			}
			( None , Some( name ) ) if instance.webhooks().contains_key( name ) => {
				Ok( Some( Callback::Webhook( name.to_owned() ) ) )
			}
			( None , Some( name ) ) => {
				let message = format!( "There is no outgoing webhook {name} in this instance." );
				Err( Failure::not_found( &message ).into() )
			}
			_ => {
				let message = "callback must have either lambda or webhook, with its name.";
				Err( Failure::bad_input( "callback" , message ).into() )
			}
		}
	}

	/// Whether an account can have one more that waits.
	fn check_queue( &self , account: Uuid , is_owner: bool , most: usize ) -> Result<() , Failure> {
		let queue = self.lock();
		let own = queue.waiting.iter().filter( |job| job.account == account ).count();
		let has_room = queue.waiting.len() < MOST_WAITING
			&& ( is_owner || own < most )
			&& queue.ends.is_none();
		if has_room { Ok( () ) } else { Err( Failure::too_busy( AFTER_BUSY ) ) }
	}

	fn status( self: &Arc<Self> , call: &mut Call , input: &Input ) -> Result<Json> {
		let ( _ , id , record ) = self.find( call.reach()? , input )?;
		Ok( self.describe( id , &record ) )
	}

	fn result( self: &Arc<Self> , call: &mut Call , input: &Input ) -> Result<Json> {
		let ( instance , id , record ) = self.find( call.reach()? , input )?;
		self.result_of( call , &instance , id , &record )
	}

	fn result_of(
		&self ,
		call: &mut Call ,
		instance: &Instance ,
		id: Uuid ,
		record: &Record ,
	) -> Result<Json> {
		if !record.state.is_end() {
			return Err( Failure::job_still_runs().into() );
		}
		match instance.database.view( |tx| Data::Output.read( tx , id ) )? {
			Some( Output::Open( text ) ) => {
				let ( read , held ) =
					Json::parse_request( text.as_bytes() , Held::of( Share::Answers ) )
						.map_err( |_| Failure::no_room() )?;
				call.keep( held , text.len() )?;
				// A page has to know this from a private one, whatever the lambda gave.
				Ok( Json::object( [ ( "value" , read_outcome( read )?? ) ] ) )
			}
			Some( Output::Sealed { key_number , sealed } ) => {
				if matches!( call.caller.kind() , Kind::Lambda | Kind::Key ) {
					let message = "Only a page can open the result of a private job.";
					return Err( Failure::not_allowed( message ).into() );
				}
				Ok( Json::object( [ ( "sealed" , sealed.into() ) , ( "key_number" , key_number.into() ) ] ) )
			}
			None => Err( record.host_failure().unwrap_or_else( Failure::result_gone ).into() ) ,
		}
	}

	fn cancel( self: &Arc<Self> , call: &mut Call , input: &Input ) -> Result<Json> {
		let ( instance , id , _ ) = self.find( call.reach()? , input )?;
		self.cancel_job( &instance , id )
	}

	fn cancel_job( self: &Arc<Self> , instance: &Instance , id: Uuid ) -> Result<Json> {
		let mut queue = self.lock();
		if let Some( at ) = queue.waiting.iter().position( |job| job.live.id == id ) {
			let job = queue.waiting.remove( at );
			drop( queue );
			job.live.ask_to_stop( Why::Cancel , CANCEL_WAIT );
			self.close( &job , End::Cancelled , None );
		} else {
			if let Some( job ) = queue.running.iter().find( |job| job.live.id == id ) {
				job.live.ask_to_stop( Why::Cancel , CANCEL_WAIT );
			}
			drop( queue );
		}
		let record = instance.database.view( |tx| find_record( tx , id ) )?;
		Ok( self.describe( id , &record.ok_or_else( Failure::no_job )? ) )
	}

	/// Cancels every job of an instance that has not ended.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn cancel_all_in( self: &Arc<Self> , instance: &Instance ) -> Result<()> {
		self.cancel_those( |one , _ , _ , _| one == instance.id )
	}

	/// Cancels the jobs of some instances, accounts and apps that have not ended.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub( crate ) fn cancel_those(
		self: &Arc<Self> ,
		is_meant: impl Fn( Uuid , Uuid , Uuid , Option<Uuid> ) -> bool ,
	) -> Result<()> {
		let all: Vec<_> = {
			let queue = self.lock();
			queue.waiting.iter().chain( &queue.running ).cloned().collect()
		};
		for job in all {
			let ( app , key ) = {
				let record = job.lock();
				( record.app , record.key )
			};
			if is_meant( job.instance.id , job.account , app , key ) {
				self.cancel_job( &job.instance , job.live.id )?;
			}
		}
		Ok( () )
	}

	fn list( self: &Arc<Self> , call: &mut Call , input: &Input ) -> Result<Json> {
		let reach = call.reach()?;
		let instance = self.people.instance( reach.instance ).ok_or_else( Failure::key_expired )?;
		let limit = input.optional_number( "limit" )?.unwrap_or( USUAL_PART );
		if !( 1..=LARGEST_PART ).contains( &limit ) {
			let message = format!( "limit can be 1 to {LARGEST_PART}." );
			return Err( Failure::bad_input( "limit" , &message ).into() );
		}
		let doc = match input.value( "doc" ) {
			None => None ,
			Some( Json::Object( doc ) ) => Some( read_doc( &Input::from( doc.clone() ) , "doc" )? ) ,
			Some( _ ) => return Err( Failure::bad_input( "doc" , "doc must be an object." ).into() ) ,
		};
		let cursor = match input.optional_text( "cursor" )? {
			None | Some( "" ) => None ,
			Some( text ) => {
				let wrong = || Failure::bad_input( "cursor" , "That cursor is not good." );
				Some( text.parse::<Uuid>().map_err( |_| wrong() )? )
			}
		};
		let limit = usize::try_from( limit )?;
		let mut found = instance.database.view( |tx| {
			let mut after = match cursor {
				None => None ,
				Some( id ) => find_record( tx , id )?
					.filter( |record| record.account == reach.account )
					.map( |record| Place::new( id , &record ).bytes() ) ,
			};
			let mut found = Vec::new();
			loop {
				let part = tx.list::<Record>(
					JOBS ,
					reach.account.as_bytes() ,
					after.as_deref() ,
					AT_ONCE ,
				)?;
				let is_end = part.len() < AT_ONCE;
				for ( place , record ) in part {
					let fits = doc.as_ref().is_none_or( |doc| record.about.contains( doc ) );
					if fits && record.is_for( reach ) {
						found.push( ( Place::job_in( &place )? , record ) );
					}
					after = Some( place );
				}
				// One more than asked for says that there are more.
				if is_end || found.len() > limit {
					return Ok( found );
				}
			}
		})?;
		let has_more = found.len() > limit;
		found.truncate( limit );
		let next = found.last().filter( |_| has_more ).map( |( id , _ )| id.to_string() );
		let items: Vec<_> = found.iter().map( |( id , record )| self.describe( *id , record ) ).collect();
		Ok( Json::object( [ ( "items" , items.into() ) , ( "next" , next.unwrap_or_default().into() ) ] ) )
	}

	fn log( self: &Arc<Self> , call: &mut Call , input: &Input ) -> Result<Json> {
		let ( instance , id , record ) = self.find( call.reach()? , input )?;
		self.log_of( &instance , id , &record )
	}

	fn log_of( &self , instance: &Instance , id: Uuid , record: &Record ) -> Result<Json> {
		let live = self.live( id );
		let ( is_cut , lines ) = if record.is_private() {
			// They are nowhere else.
			live.map_or( ( true , Vec::new() ) , |live| live.lines() )
		} else {
			let whose = ( instance , record.lambda_id );
			let ( is_cut , lines ) =
				self.logs.of_request( whose , id , record.created_at , MOST_LINES )?;
			( is_cut , lines.iter().map( crate::logs::Line::for_job ).collect() )
		};
		Ok( Json::object( [ ( "lines" , lines.into() ) , ( "is_cut" , is_cut.into() ) ] ) )
	}

	fn follow( self: &Arc<Self> , call: &mut Call , input: &Input ) -> Result<Json> {
		let after = input.optional_text( "after" )?;
		let reach = call.reach()?;
		let ( _ , id , record ) = self.find( reach , input )?;
		if !call.can_follow {
			let message = "A job can only be followed through /_host/sealed-stream.";
			return Err( Failure::not_supported( message ).into() );
		}
		let ( ending , stopping ) = ( reach.ending.clone() , self.stopping.subscribe() );
		let follower = match self.live( id ) {
			Some( live ) => Follower::new( live , after , ending , stopping ) ,
			None => Follower::of_ended( record.state , record.tries , ending , stopping ) ,
		};
		let answer = self.describe( id , &record );
		call.gives_beside = Some( Beside::Follow( Box::new( Follows::Job( follower ) ) ) );
		Ok( answer )
	}

	/// Finds a job that an input names, if the caller can see it.
	fn find( &self , reach: &Reach , input: &Input ) -> Result<( Arc<Instance> , Uuid , Record )> {
		let id: Uuid = input.text( "id" )?.parse().map_err( |_| Failure::no_job() )?;
		let instance = self.people.instance( reach.instance ).ok_or_else( Failure::key_expired )?;
		let record = instance.database.view( |tx| find_record( tx , id ) )?;
		let record = record.filter( |record| record.is_for( reach ) ).ok_or_else( Failure::no_job )?;
		Ok( ( instance , id , record ) )
	}

	fn describe( &self , id: Uuid , record: &Record ) -> Json {
		let about = record.about.iter().map( |About { collection , id }| {
			Json::object( [
				( "collection" , collection.as_str().into() ) ,
				( "id" , id.as_str().into() ) ,
			])
		});
		let progress = self.live( id ).and_then( |live| live.progress() );
		Json::object( [
			( "id" , id.into() ) ,
			( "lambda" , record.lambda.as_str().into() ) ,
			( "state" , record.state.name().into() ) ,
			( "try" , u64::from( record.tries ).into() ) ,
			( "about" , about.collect::<Vec<_>>().into() ) ,
			( "created_at" , record.created_at.into() ) ,
			( "started_at" , record.started_at.into() ) ,
			( "ended_at" , record.ended_at.into() ) ,
			( "kept_until" , record.kept_until.into() ) ,
			( "code" , record.code.as_deref().into() ) ,
			( "progress" , progress.into() ) ,
			( "is_private" , record.is_private().into() ) ,
		])
	}

	// What a lambda says about the job that it is. In a call that is no job, all of it does
	// nothing, so a lambda works both ways.

	fn progress( self: &Arc<Self> , call: &mut Call , input: &Input ) -> Result<Json> {
		let done = input
			.value( "done" )
			.map( |done| {
				read_done( done ).ok_or_else( || {
					Failure::bad_input( "done" , "done must be a number from 0 to 1." )
				})
			})
			.transpose()?;
		let text = input.optional_text( "text" )?;
		if text.is_some_and( |text| text.chars().count() > LONGEST_TEXT ) {
			let message = format!( "text can have {LONGEST_TEXT} characters at most." );
			return Err( Failure::bad_input( "text" , &message ).into() );
		}
		let job = call.reach()?.run.as_ref().and_then( |run| run.job.as_ref() );
		if let Some( InJob { live , part: Some( part ) , .. } ) = job {
			live.set_progress( done.map( |done| within( done , *part ) ) , text );
		}
		Ok( nothing() )
	}

	fn save_note( self: &Arc<Self> , call: &mut Call , input: &Input ) -> Result<Json> {
		let note = input.value( "note" ).cloned().unwrap_or( Json::Null );
		let text = note.to_string();
		let ( size , most ) = ( text.len() as u64 , self.settings.note_size );
		if size > most {
			return Err( Failure::too_big( most , size ).into() );
		}
		let reach = call.reach()?;
		if let Some( live ) = own_job( call )? {
			if !reach.is_keyed {
				let instance =
					self.people.instance( reach.instance ).ok_or_else( Failure::key_expired )?;
				instance.database.update( |tx| Data::Note.save( tx , live.id , &text ) )?;
			}
			live.set_note( note );
		}
		Ok( nothing() )
	}

	fn send( self: &Arc<Self> , call: &mut Call , input: &Input ) -> Result<Json> {
		let chunk = input
			.value( "chunk" )
			.ok_or_else( || Failure::bad_input( "chunk" , "chunk is missing." ) )?;
		let size = chunk.to_string().len();
		if size > MOST_CHUNK {
			return Err( Failure::too_big( MOST_CHUNK as u64 , size as u64 ).into() );
		}
		if let Some( live ) = own_job( call )? {
			live.send( chunk.clone() );
		}
		Ok( nothing() )
	}

	/// Also answers the lambdas that the one of the job calls.
	fn cancelled( self: &Arc<Self> , call: &mut Call , _: &Input ) -> Result<Json> {
		let run = call.reach()?.run.as_ref();
		let why = run.and_then( |run| run.job.as_ref() ).and_then( |job| job.live.tell_why() );
		let reason = why.map( |why| match why {
			Why::Cancel => "cancel" ,
			Why::HostStops => "host_stops" ,
		});
		Ok( Json::object( [ ( "cancelled" , why.is_some().into() ) , ( "reason" , reason.into() ) ] ) )
	}

	// Running them.

	/// Puts a job in the line. It gives false if the host stops, and a private one could not
	/// run after that.
	fn add( self: &Arc<Self> , job: Arc<Job> ) -> bool {
		let mut queue = self.lock();
		if queue.ends.is_some() && job.input.is_some() {
			drop( queue );
			self.close( &job , End::Is( Err( Failure::keys_lost() ) ) , None );
			return false;
		}
		queue.lives.insert( job.live.id , Arc::clone( &job.live ) );
		let is_first = job.lock().is_first;
		let at = if is_first {
			queue.waiting.partition_point( |other| other.lock().is_first )
		} else {
			queue.waiting.len()
		};
		queue.waiting.insert( at , job );
		true
	}

	/// Runs as many jobs as there is room for.
	fn run_next( self: &Arc<Self> ) {
		loop {
			let mut queue = self.lock();
			let Some( at ) = self.next( &queue ) else { return };
			let job = queue.waiting.remove( at );
			queue.running.push( Arc::clone( &job ) );
			drop( queue );
			let ( jobs , own ) = ( Arc::clone( self ) , Arc::clone( &job ) );
			let work = move || {
				// Also after a panic, so that the others go on.
				let _running = Running { jobs: &jobs , job: &own };
				jobs.run( &own );
			};
			if let Err( error ) = thread::Builder::new().name( "job".to_owned() ).spawn( work ) {
				log!( "[error] a job has no thread: {error}" );
				let mut queue = self.lock();
				queue.running.retain( |other| other.live != job.live );
				queue.waiting.insert( 0 , job );
				return;
			}
		}
	}

	/// The place in the line of the job that can run now. Calls that a page waits for always
	/// have some room besides the jobs.
	fn next( &self , queue: &Queue ) -> Option<usize> {
		if !queue.is_open || queue.ends.is_some() || queue.running.len() >= MOST_RUNNING {
			return None;
		}
		let is_free = |job: &Arc<Job>| {
			let own = queue.running.iter().filter( |other| other.account == job.account ).count();
			job.is_owner || own < job.most_running.saturating_sub( 1 ).max( 1 )
		};
		let at = queue.waiting.iter().position( is_free )?;
		// A large one is not passed by, or it could wait forever.
		let used: u64 = queue.running.iter().map( |job| job.memory ).sum();
		let most = self.lambdas.usual_memory() / 4 * 3;
		( used == 0 || used + queue.waiting[ at ].memory <= most ).then_some( at )
	}

	fn run( self: &Arc<Self> , job: &Job ) {
		let found = self.lambdas.find_live( &job.lock().lambda );
		let result = match &found {
			Ok( found ) => self.run_lambda( job , found ) ,
			Err( failure ) => Err( failure.clone() ) ,
		};
		let end = match ( job.live.why() , result ) {
			( ( Some( Why::Cancel ) , is_told ) , result ) if is_told || result.is_err() => {
				End::Cancelled
			}
			// What a lambda gives that knows of the stop is not all that it would have given.
			( ( Some( Why::HostStops ) , is_told ) , result ) if is_told || result.is_err() => {
				End::Again
			}
			( _ , result ) => End::Is( result ) ,
		};
		self.close( job , end , found.ok().map( |found| found.lambda.keep_results ) );
	}

	fn run_lambda( &self , job: &Job , found: &Found ) -> Result<Json , Failure> {
		let ( live , instance ) = ( &job.live , &job.instance );
		let record = job.lock().clone();
		let hide = |error| as_failure( live.id , error );
		let sent = match &job.input {
			Some( ( input , _ ) ) => input.clone() ,
			None => {
				let read = || {
					let text: Option<String> =
						instance.database.view( |tx| Data::Input.read( tx , live.id ) )?;
					Json::parse( text.context( "a job has no input" )?.as_bytes() )
						.map_err( |_| anyhow::anyhow!( "the input of a job" ) )
				};
				read().map_err( hide )?
			}
		};
		let into = record.into.as_ref().map( |( collection , doc )| {
			let named =
				[ ( "collection" , collection.as_str().into() ) , ( "doc" , doc.as_str().into() ) ];
			( "into".to_owned() , Json::object( named ) )
		});
		let input = [ ( "input".to_owned() , sent ) ].into_iter().chain( into );
		let input = Input::from( input.collect::<Object>() );
		let reach = Arc::new( record.reach( instance.id , job.keyed.as_ref() , job.opener.as_ref() ) );
		let longest = found.lambda.max_run.min( self.settings.longest );
		let begin = || {
			let ( tries , ends ) = live.begin( longest );
			let mut record = job.lock();
			( record.state , record.tries ) = ( State::Running , tries );
			record.started_at.get_or_insert_with( Timestamp::now );
			let record = record.clone();
			instance.database.update( |tx| save( tx , live.id , &record ) )?;
			Ok( ends )
		};
		self.lambdas.run_job( &JobRun {
			live ,
			reach: &reach ,
			page: record.page ,
			found ,
			instance ,
			input: &input ,
			action_id: record.action ,
			about: &record.within ,
			keyed: job.keyed.as_ref() ,
			begin: &begin ,
		})
	}

	/// Saves how a job ended.
	fn close( self: &Arc<Self> , job: &Job , end: End , keep: Option<Duration> ) {
		let id = job.live.id;
		let mut record = job.lock().clone();
		let end = match end {
			End::Again if record.is_keyed => End::Is( Err( Failure::keys_lost() ) ) ,
			end => end ,
		};
		let mut given = None;
		let ( state , failure , output ) = match end {
			End::Again => {
				( record.state , record.is_first ) = ( State::Waiting , true );
				if let Err( error ) = job.instance.database.update( |tx| save( tx , id , &record ) ) {
					log!( "[error] {id} job is not saved: {error:#}" );
				}
				return;
			}
			End::Cancelled => ( State::Cancelled , Some( Failure::cancelled() ) , None ) ,
			// It can never have an output, and the record says it all.
			End::Is( Err( failure ) ) if failure == Failure::keys_lost() => {
				( State::Failed , Some( failure ) , None )
			}
			End::Is( result ) => match self.seal( job , &record , &result ) {
				Ok( output ) => {
					let state = if result.is_ok() { State::Finished } else { State::Failed };
					let failure = result.as_ref().err().cloned();
					given = result.ok();
					( state , failure , Some( output ) )
				}
				Err( error ) => ( State::Failed , Some( as_failure( id , error ) ) , None ) ,
			} ,
		};
		let now = Timestamp::now();
		let code = failure.as_ref().map( |failure| failure.logged_code().to_owned() );
		record.end( state , code.clone() , now , keep.unwrap_or( USUAL_KEEP ) );
		record.size = output.as_ref().map_or( 0 , Output::size );
		let result = given.ok_or_else( || failure.unwrap_or_else( Failure::host_failed ) );
		let next = self.next_of( &job.instance , ( id , &record ) , &result );
		let saved = job.instance.database.update( |tx| {
			drop_data( tx , id )?;
			if let Some( output ) = &output {
				Data::Output.save( tx , id , output )?;
			}
			if let Some( next ) = &next {
				next.save( tx )?;
			}
			save( tx , id , &record )
		});
		if let Err( error ) = &saved {
			// After a restart of the host it runs again.
			log!( "[error] {id} the end of a job is not saved: {error:#}" );
		}
		let code = code.as_deref();
		log!(
			"[job] {id} {} {}{}" ,
			record.lambda ,
			state.name() ,
			code.map_or( String::new() , |code| format!( ": {code}" ) )
		);
		*job.lock() = record.clone();
		job.live.end( state , code );
		let mut queue = self.lock();
		queue.recent.push_back( ( Instant::now() , id ) );
		queue.drop_old();
		drop( queue );
		if let ( Some( work ) , Some( _ ) ) = ( self.when_closed.get() , record.alone ) {
			work( &job.instance , &record , id );
		}
		if let ( Ok( () ) , Some( Next::Job( next ) ) ) = ( saved , next ) {
			self.enter( next );
		}
	}

	/// What is saved of a result. If it can hold something of end-to-end docs, only the account
	/// can open it.
	fn seal( &self , job: &Job , record: &Record , result: &Result<Json , Failure> ) -> Result<Output> {
		let text = write_outcome( result );
		if !record.is_keyed {
			// It was about something that nobody else hears of.
			let is_told = !record.is_quiet || result.is_err();
			return Ok( Output::Open( if is_told {
				text
			} else {
				write_outcome( &Ok( Json::Null ) )
			}));
		}
		let keys =
			self.people.account_keys( record.account )?.context( "an account without keys" )?;
		let sealed = seal_job_result(
			&keys.seal ,
			job.live.id ,
			record.account ,
			keys.number ,
			text.as_bytes() ,
		);
		Ok( Output::Sealed { key_number: keys.number , sealed: URL_SAFE_NO_PAD.encode( sealed ) } )
	}

	fn live( &self , id: Uuid ) -> Option<Arc<Live>> {
		self.lock().lives.get( &id ).cloned()
	}

	/// Puts the jobs of an instance in the line that had not ended.
	fn recover( self: &Arc<Self> , instance: &Arc<Instance> ) -> Result<()> {
		let mut left = Vec::new();
		instance.database.view( |tx| {
			for ( place , record ) in tx.all::<Record>( JOBS )? {
				if !record.state.is_end() {
					let id = Place::job_in( &place )?;
					let note: Option<String> = Data::Note.read( tx , id )?;
					left.push( ( id , record , note ) );
				}
			}
			Ok( () )
		})?;
		// Those that ran before come first, and all of them by when they were made.
		left.sort_by_key( |( _ , record , _ )| record.created_at );
		for ( id , mut record , note ) in left {
			let was_running = record.state == State::Running;
			record.crashes += u32::from( was_running );
			record.is_first |= was_running;
			record.state = State::Waiting;
			let failure = if record.is_keyed {
				Some( Failure::keys_lost() )
			} else if record.crashes >= MOST_CRASHES {
				Some( Failure::host_restarted() )
			} else {
				None
			};
			if let Some( failure ) = failure {
				log!( "[job] {id} {} failed: {}" , record.lambda , failure.code );
				let code = Some( failure.code.to_string() );
				record.end( State::Failed , code , Timestamp::now() , USUAL_KEEP );
				record.size = 0;
				let next = self.next_of( instance , ( id , &record ) , &Err( failure ) );
				instance.database.update( |tx| {
					drop_data( tx , id )?;
					if let Some( next ) = &next {
						next.save( tx )?;
					}
					save( tx , id , &record )
				})?;
				if let Some( Next::Job( next ) ) = next {
					self.enter( next );
				}
				continue;
			}
			instance.database.update( |tx| save( tx , id , &record ) )?;
			let note = note.and_then( |note| Json::parse( note.as_bytes() ).ok() );
			let reach = record.reach( instance.id , None , None );
			let found = self.lambdas.find_live( &record.lambda );
			let limits = self.people.limits_of( reach.account )?;
			let job = Job {
				live: Live::new( id , record.depth , record.tries , note.unwrap_or( Json::Null ) ) ,
				instance: Arc::clone( instance ) ,
				account: record.account ,
				is_owner: limits.is_none() ,
				most_running: limits.unwrap_or_default().running ,
				memory: found.map_or( 0 , |found| self.lambdas.memory_of( &found.lambda ) ) ,
				record: Mutex::new( record ) ,
				keyed: None ,
				input: None ,
				opener: None ,
			};
			self.add( Arc::new( job ) );
		}
		Ok( () )
	}

	/// Removes the results that were kept for long enough, and forgets the oldest jobs.
	pub( crate ) fn sweep( &self , instance: &Instance , now: Timestamp ) -> Result<()> {
		let mut after = None::<Vec<u8>>;
		loop {
			let part = instance
				.database
				.view( |tx| tx.list::<Record>( JOBS , &[] , after.as_deref() , AT_ONCE ) )?;
			let is_end = part.len() < AT_ONCE;
			after = part.last().map( |( place , _ )| place.clone() );
			let old: Vec<_> = part
				.into_iter()
				.filter( |( _ , record )| record.state.is_end() )
				.filter( |( _ , record )| record.is_old( now ) || record.is_forgotten( now , KNOWN ) )
				.collect();
			if !old.is_empty() {
				instance.database.update( |tx| {
					for ( place , mut record ) in old {
						let id = Place::job_in( &place )?;
						drop_data( tx , id )?;
						if record.is_forgotten( now , KNOWN ) {
							forget( tx , id , &record )?;
						} else {
							( record.size , record.kept_until ) = ( 0 , None );
							save( tx , id , &record )?;
						}
					}
					Ok( () )
				})?;
			}
			if is_end {
				return Ok( () );
			}
		}
	}

	fn lock( &self ) -> MutexGuard<'_ , Queue> {
		// A panic cannot leave it half changed.
		self.queue.lock().unwrap_or_else( PoisonError::into_inner )
	}
}

impl Queue {
	/// Forgets what happened in the jobs that ended first.
	fn drop_old( &mut self ) {
		while let Some( ( at , id ) ) = self.recent.front().copied() {
			if at.elapsed() < RECENT && self.recent.len() <= MOST_RECENT {
				break;
			}
			self.recent.pop_front();
			self.lives.remove( &id );
		}
	}
}

impl Job {
	fn lock( &self ) -> MutexGuard<'_ , Record> {
		self.record.lock().unwrap_or_else( PoisonError::into_inner )
	}
}

/// A job that has a thread. The next one can run when this goes.
struct Running<'a> {
	jobs: &'a Arc<Jobs> ,
	job: &'a Job ,
}

impl Drop for Running<'_> {
	fn drop( &mut self ) {
		self.jobs.lock().running.retain( |other| other.live != self.job.live );
		self.jobs.ended.notify_all();
		self.jobs.run_next();
	}
}

/// Runs until the module is gone.
fn sweep_often( jobs: &Weak<Jobs> , gone: &Receiver<()> ) {
	loop {
		if let Some( jobs ) = jobs.upgrade() {
			for instance in jobs.people.instances() {
				if let Err( error ) = jobs.sweep( &instance , Timestamp::now() ) {
					log!( "[error] old jobs: {error:#}" );
				}
			}
			jobs.lock().drop_old();
		}
		if !matches!( gone.recv_timeout( LOOK_FOR_OLD ) , Err( RecvTimeoutError::Timeout ) ) {
			return;
		}
	}
}

/// Reads a part of a whole, from 0 to 1.
fn read_done( value: &Json ) -> Option<f64> {
	let Json::Number( digits ) = value else { return None };
	to_float( digits ).filter( |done| ( 0.0..=1.0 ).contains( done ) )
}

/// How far the whole is, if this much of a part of it is done. Four places are enough to draw it.
fn within( done: f64 , ( from , to ): Part ) -> Json {
	let ( from , to ) = ( f64::from( from ) , f64::from( to ) );
	Json::Number( format!( "{}" , ( ( to - from ).mul_add( done , from ) * 10.0 ).round() / 10_000.0 ) )
}

/// The part of the job that a call is, if its caller says so. A part of a part is one of the whole.
pub( crate ) fn part_of( input: &Input , above: Option<Part> ) -> Result<Option<Part> , Failure> {
	let Some( value ) = input.value( "progress" ) else { return Ok( None ) };
	let wrong = || {
		let message = "progress must be two numbers from 0 to 1, the smaller one first.";
		Failure::bad_input( "progress" , message )
	};
	let Json::List( both ) = value else { return Err( wrong() ) };
	let [ from , to ] = both.as_slice() else { return Err( wrong() ) };
	let ( from , to ) =
		read_done( from ).zip( read_done( to ) ).filter( |( from , to )| from <= to ).ok_or_else( wrong )?;
	Ok( above.map( |( low , high )| {
		let ( low , high ) = ( f64::from( low ) , f64::from( high ) );
		// Between 0 and 1000, so nothing is lost but what is after the point.
		#[ expect( clippy::cast_possible_truncation , clippy::cast_sign_loss ) ]
		let place = |done: f64| ( high - low ).mul_add( done , low ).round() as u16;
		( place( from ) , place( to ) )
	}))
}

/// The job that the caller is the lambda of.
fn own_job( call: &Call ) -> Result<Option<&Live> , Failure> {
	let job = call.reach()?.run.as_ref().and_then( |run| run.job.as_ref() );
	Ok( job.filter( |job| job.is_own ).map( |job| &*job.live ) )
}

fn nothing() -> Json {
	Json::Object( Object::new() )
}

/// Reads the docs that a job is about. They only help to find it again.
fn read_about( reach: &Reach , input: &Input ) -> Result<Vec<About> , Failure> {
	if input.value( "about" ).is_none() {
		return Ok( Vec::new() );
	}
	let mut about = Vec::new();
	for doc in input.objects( "about" )? {
		let doc = read_doc( &doc , "about" )?;
		if !reach.reads( &doc.collection ) {
			return Err( Failure::not_listed( &doc.collection ) );
		}
		if !about.contains( &doc ) {
			about.push( doc );
		}
	}
	if about.len() > MOST_ABOUT {
		let message = format!( "A job can be about {MOST_ABOUT} docs at most." );
		return Err( Failure::bad_input( "about" , &message ) );
	}
	Ok( about )
}

fn read_doc( doc: &Input , field: &str ) -> Result<About , Failure> {
	let wrong = |_| Failure::bad_input( field , "A doc here needs its collection and its id." );
	let read = |name| doc.text( name ).map( str::to_owned ).map_err( wrong );
	let id = read( "id" )?;
	check_id( field , &id )?;
	Ok( About { collection: read( "collection" )? , id } )
}
