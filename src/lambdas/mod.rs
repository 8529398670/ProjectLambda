//! A call of a lambda, from the page or lambda that asks for it to the answer.

mod always;
mod answer;
mod check;
mod failing;
mod keyed;
#[ cfg( test ) ]
mod tests;
mod undo;

use std::collections::{ BTreeMap , HashMap };
use std::sync::atomic::{ AtomicBool , AtomicUsize , Ordering };
use std::sync::{ Arc , Mutex , PoisonError };
use std::thread;
use std::time::{ Duration , Instant };

use anyhow::Result;
use jiff::Timestamp;
use zeroize::Zeroizing;

pub( crate ) use self::always::AlwaysRun;
pub( crate ) use self::check::ONLY_STARTED;
pub use self::check::Tester;
pub use self::failing::failing;
pub use self::keyed::Keyed;
pub use self::undo::{ Outside , TakeBack };
use crate::actions::About;
use crate::apps::Apps;
use crate::docs::{ Holder , doc_of , is_closed };
use crate::encryption::Uuid;
use crate::jobs::{ InJob , Live , Part , part_of };
use crate::json::{ Json , Object };
use crate::log;
use crate::logs::Logs;
use crate::outside::{ Home , Place , Tell };
use crate::people::{ Instance , Member , People , Secrets };
use crate::pieces::{ LONGEST_CALL , Piece , PieceKind , full_name };
use crate::runner::Limits;
use crate::sandboxes::{ Ask , NoSandbox , Sandboxes , Way , Who };
use crate::schema::Schema;
use crate::wire::{
	Access , Call , Failure , Fetcher , Input , Into , Kind , Reach , Registry , Run , Verb , as_failure ,
};

/// How much of a call's stderr reaches the log: this many bytes and lines.
const MOST_STDERR: usize = 64_000;
const MOST_LINES: usize = 1000;

/// How many signs of a line the owner sees when a check fails.
const LONGEST_LINE: usize = 300;

/// When to try again if too much runs.
const AFTER_BUSY: Duration = Duration::from_secs( 2 );

/// The longest wait before a call that failed runs again.
const LONGEST_PAUSE: Duration = Duration::from_secs( 60 );

/// How long a job waits for a sandbox at most. There is one much earlier.
const LONGEST_LINE_WAIT: Duration = Duration::from_secs( 30 * 24 * 60 * 60 );

/// How many calls can wait for that at the same time.
pub const MOST_PAUSES: usize = 100;

/// What this module needs to know from the settings.
#[ derive( Clone , Debug ) ]
pub struct Settings {
	/// Where lambdas send their requests, such as
	/// `http://127.0.0.1:41873/_host/api`.
	pub address: String ,
	/// The largest answer, in bytes.
	pub call_size: u64 ,
}

/// Runs lambdas. What asks for that is in `jobs`.
pub struct Lambdas {
	settings: Settings ,
	people: Arc<People> ,
	apps: Arc<Apps> ,
	sandboxes: Arc<Sandboxes> ,
	logs: Arc<Logs> ,
	home: Arc<Home> ,
	pauses: Pauses ,
	failing: failing::Failing ,
}

impl Lambdas {
	#[ must_use ]
	pub fn new(
		settings: Settings ,
		people: Arc<People> ,
		apps: Arc<Apps> ,
		sandboxes: Arc<Sandboxes> ,
		logs: Arc<Logs> ,
		home: Arc<Home> ,
	) -> Self {
		Self {
			settings ,
			people ,
			apps ,
			sandboxes ,
			logs ,
			home ,
			pauses: Pauses::default() ,
			failing: Default::default() ,
		}
	}

	/// Adds the verbs of this module.
	pub fn register( self: &Arc<Self> , registry: &mut Registry ) {
		let lambdas = Arc::clone( self );
		let verb = Verb {
			name: "secrets.get" ,
			callers: &[ Kind::Lambda ] ,
			changes: false ,
			before_setup: false ,
		};
		registry.add( verb , move |call , input| lambdas.secret( call.reach()? , input ) );
		let lambdas = Arc::clone( self );
		let verb = Verb { name: "run.outside" , changes: true , ..verb };
		registry.add( verb , move |call , _| lambdas.outside( call ) );
		let lambdas = Arc::clone( self );
		let callers = &[ Kind::Page , Kind::Lambda ];
		let verb = Verb { name: "lambdas.describe" , callers , changes: false , ..verb };
		registry.add( verb , move |call , input| lambdas.describe( call.reach()? , input ) );
	}

	/// Says what the lambdas of a caller do, take and give. Nothing runs for it.
	fn describe( &self , reach: &Reach , input: &Input ) -> Result<Json> {
		let found = if input.value( "lambda" ).is_some() {
			vec![ self.find( reach , input )?.lambda ]
		} else {
			let pieces = self.apps.pieces();
			let trial = reach.trial.as_deref();
			// One that is not there any more cannot be called. A key has each by all its names.
			let all = reach
				.lambdas
				.iter()
				.filter_map( |name| pieces.find_in( trial , name , PieceKind::Lambda ).ok() );
			all.map( |lambda| ( lambda.name.clone() , lambda ) )
				.collect::<BTreeMap<_ , _>>()
				.into_values()
				.collect()
		};
		let shown = found.into_iter().map( |lambda| {
			let schema =
				|schema: &Option<Schema>| schema.as_ref().map( |one| one.to_json().clone() );
			Json::object( [
				( "id" , lambda.id.into() ) ,
				( "name" , lambda.name.as_str().into() ) ,
				( "description" , lambda.description.clone().into() ) ,
				( "input" , schema( &lambda.input ).unwrap_or( Json::Null ) ) ,
				( "output" , schema( &lambda.output ).unwrap_or( Json::Null ) ) ,
				( "jobs_only" , lambda.jobs_only.into() ) ,
			])
		});
		Ok( Json::object( [ ( "items" , Json::List( shown.collect() ) ) ] ) )
	}

	/// Opens a secret for a lambda. Its own list and that of the instance must both allow it.
	fn secret( &self , reach: &Reach , input: &Input ) -> Result<Json> {
		let name = input.text( "name" )?;
		if !reach.secrets.contains( name ) {
			return Err( Failure::secret_not_allowed( name ).into() );
		}
		let instance = self.people.instance( reach.instance ).ok_or_else( Failure::key_expired )?;
		let value = instance
			.secrets
			.open( name , |one| self.apps.pieces().is_name_of( one , reach.piece ) )?;
		Ok( Json::object( [ ( "value" , value.into() ) ] ) )
	}

	/// Finds the lambda that an input names, if this caller lists it.
	///
	/// # Errors
	///
	/// If it does not, or there is none.
	pub( crate ) fn find( &self , reach: &Reach , input: &Input ) -> Result<Found> {
		let written = input.text( "lambda" )?;
		let name = full_name( written , PieceKind::Lambda , Some( &reach.repo ) ).ok_or_else( || {
			Failure::bad_input( "lambda" , "lambda must be a name such as lambdas/add-card." )
		})?;
		if !reach.lambdas.contains( &name ) {
			return Err( Failure::not_listed( written ).into() );
		}
		// The log had the reason when the host started.
		let lambda = self
			.apps
			.pieces()
			.find_in( reach.trial.as_deref() , &name , PieceKind::Lambda )
			.map_err( |_| Failure::not_found( &format!( "There is no lambda {written}." ) ) )?;
		check_takes_calls( &lambda )?;
		Ok( Found { lambda , called: name } )
	}

	/// How many lambdas can call one another in a row.
	pub( crate ) fn depth( &self ) -> usize {
		self.sandboxes.depth()
	}

	/// What a call of this lambda needs, in bytes.
	pub( crate ) fn memory_of( &self , lambda: &Piece ) -> u64 {
		self.sandboxes.memory_of( lambda )
	}

	/// What all calls outside the reserve can have together, in bytes.
	pub( crate ) fn usual_memory( &self ) -> u64 {
		self.sandboxes.usual_memory()
	}

	/// Finds the live version of a lambda by the name that its caller lists.
	pub( crate ) fn find_live( &self , called: &str ) -> Result<Found , Failure> {
		let found = self.apps.pieces().find_in( None , called , PieceKind::Lambda );
		let lambda =
			found.map_err( |_| Failure::not_found( &format!( "There is no lambda {called}." ) ) )?;
		check_takes_calls( &lambda )?;
		Ok( Found { lambda , called: called.to_owned() } )
	}

	/// Runs a call, and waits for its end.
	///
	/// # Errors
	///
	/// Those of the lambda, and all that can keep it from running.
	pub( crate ) fn call( &self , call: &Call , input: &Input , found: &Found ) -> Result<Json> {
		self.call_as( call , input , found , About::below( call , call.reach()? ) )
	}

	/// The same with something else that its changes belong to.
	fn call_as( &self , call: &Call , input: &Input , found: &Found , about: About ) -> Result<Json> {
		let ( reach , Found { lambda , called } ) = ( call.reach()? , found );
		let above = reach.run.as_ref();
		let in_job = above.and_then( |above| above.job.as_ref() );
		// Only what waits outside of the host has to have its answer soon.
		let longest =
			if in_job.is_some() && lambda.jobs_only { lambda.max_run } else { lambda.timeout };
		let part = part_of( input , in_job.and_then( |job| job.part ) )?;
		let ends = [ call.deadline , above.map( |above| above.ends ) ];
		if let Some( visit ) = &reach.visit {
			if input.value( "docs" ).is_some() {
				let message = "What a link shows cannot be opened for a lambda.";
				return Err( Failure::not_allowed( message ).into() );
			}
			if lambda.allowed_hosts.are_any() {
				let message = "A link cannot use a lambda that reaches every site.";
				return Err( Failure::not_allowed( message ).into() );
			}
			if let Some( wait ) = self.people.take_call_of( visit.link ) {
				return Err( Failure::too_many_requests( wait ).into() );
			}
		}
		let member = self.people.member_of( reach )?;
		let instance = self.people.instance( reach.instance ).ok_or_else( Failure::key_expired )?;
		// Everything up to the answer can take long, and is in nobody's way.
		call.seat.leave();
		let asked = Asked {
			call ,
			reach ,
			lambda ,
			called ,
			instance: &instance ,
			is_owner: member.is_owner() ,
			member ,
			input ,
			request_id: above.map_or( call.request_id , |above| above.request_id ) ,
			action_id: above.map_or( call.action_id , |above| above.action_id ) ,
			about ,
			ends: ends
				.into_iter()
				.flatten()
				.fold( Timestamp::now() + longest.max( LONGEST_CALL ) , Timestamp::min ) ,
			longest ,
			part ,
			is_keyed: reach.is_keyed || input.value( "docs" ).is_some() ,
			job: None ,
			said: Mutex::default() ,
			outside: Outside::default() ,
		};
		let mut tried = 0;
		loop {
			let why = match self.run( &asked ) {
				Ok( result ) => {
					self.keep_for_undo( &asked , Some( &result ) );
					return Ok( result );
				}
				Err( Ended::Before( error ) ) => {
					self.keep_for_undo( &asked , None );
					return Err( error );
				}
				Err( Ended::Failed( failure ) ) => failure ,
			};
			let wait = pause_after( tried );
			let goes_on =
				tried < lambda.retries && !why.is_refusal() && wait < until( asked.ends );
			if !goes_on || !self.pauses.rest( wait ) {
				self.keep_for_undo( &asked , None );
				return Err( why.into() );
			}
			tried += 1;
			log!( "[lambda] {} {called} runs again, for the {tried}. time" , asked.request_id );
		}
	}

	/// Runs the lambda of a job until it gives something, or may not run again.
	///
	/// # Errors
	///
	/// As `call`. If the job was stopped, the error says nothing about why.
	pub( crate ) fn run_job( &self , job: &JobRun<'_> ) -> Result<Json , Failure> {
		let JobRun { live , reach , found , instance , input , .. } = *job;
		let member = self.people.member_in( reach.account );
		let member = member.map_err( |error| as_failure( live.id , error ) )?;
		// Their time, or the app for them, can be over since it was asked for.
		if member.is_over {
			return Err( Failure::place_ended() );
		}
		let may_open = self.people.may_open( &member , reach.app );
		if !may_open.map_err( |error| as_failure( live.id , error ) )? {
			return Err( Failure::not_allowed( "This app is closed for this person." ) );
		}
		let is_owner = member.is_owner();
		let member = self.people.member_of( reach );
		let member = member.map_err( |error| as_failure( live.id , error ) )?;
		let call = Call::by_host( Arc::clone( reach ) );
		let asked = Asked {
			call: &call ,
			reach ,
			lambda: &found.lambda ,
			called: &found.called ,
			instance ,
			member ,
			is_owner ,
			input ,
			request_id: live.id ,
			action_id: job.action_id ,
			about: job.about.clone() ,
			ends: Timestamp::now() + LONGEST_LINE_WAIT ,
			longest: found.lambda.max_run ,
			part: Some( WHOLE ) ,
			is_keyed: reach.is_keyed ,
			job: Some( job ) ,
			said: Mutex::default() ,
			outside: Outside::default() ,
		};
		let mut failed = 0;
		loop {
			job.has_begun.store( false , Ordering::Relaxed );
			let why = match self.run( &asked ) {
				Ok( result ) => {
					self.keep_for_undo( &asked , Some( &result ) );
					return Ok( result );
				}
				Err( Ended::Before( error ) ) => {
					let why = as_failure( live.id , error );
					// It only had no place in the line for a sandbox.
					if [ Failure::too_busy( AFTER_BUSY ).code , Failure::home_unknown().code ]
						.contains( &why.code ) && live.stop.rest( AFTER_BUSY )
					{
						continue;
					}
					self.keep_for_undo( &asked , None );
					return Err( why );
				}
				Err( Ended::Failed( failure ) ) => failure ,
			};
			let wait = pause_after( failed );
			let has_time = live.ends().is_none_or( |ends| wait < until( ends ) );
			let goes_on = failed < found.lambda.retries && !why.is_refusal() && has_time;
			if !goes_on || !live.stop.rest( wait ) {
				self.keep_for_undo( &asked , None );
				return Err( why );
			}
			failed += 1;
			log!( "[lambda] {} {} runs again, for the {failed}. time" , live.id , found.called );
		}
	}

	/// Runs the lambda once, and notes how that ended.
	fn run( &self , asked: &Asked<'_> ) -> Result<Json , Ended> {
		let done = self.run_once( asked );
		let failure = match &done {
			Ok( _ ) => None ,
			Err( Ended::Failed( failure ) ) => Some( failure ) ,
			Err( Ended::Before( _ ) ) => return done ,
		};
		// A new version that is only tried is told by its release.
		if asked.reach.trial.is_none()
			&& let Err( error ) = self.failing.note( &self.people , asked.lambda , failure )
		{
			log!( "[error] noting how {} ended: {error:#}" , asked.lambda.name );
		}
		if asked.reach.trial.is_none() {
			let counts = self.people.counts();
			counts.ran( asked.request_id , asked.reach , asked.lambda.id , failure );
		}
		done
	}

	fn run_once( &self , asked: &Asked<'_> ) -> Result<Json , Ended> {
		let Asked { call , reach , lambda , instance , ends , job , .. } = *asked;
		// Its place among those that reach every site.
		let _place = self.let_out( lambda )?;
		let within = match job {
			Some( job ) => {
				Some( InJob { live: Arc::clone( job.live ) , is_own: true , part: asked.part } )
			}
			None => {
				let above = reach.run.as_ref().and_then( |run| run.job.as_ref() );
				above.map( |above| InJob { is_own: false , part: asked.part , ..above.clone() } )
			}
		};
		let ask = Ask {
			what: self.sandboxes.what( lambda ) ,
			who: Who {
				account: reach.account ,
				instance: reach.instance ,
				way: reach.key.map_or( Way::Pages , Way::Own ) ,
			} ,
			is_owner: asked.is_owner ,
			// Nothing of what one sender sends is there for the next.
			// The same holds for one that any site could have changed.
			is_keyed: asked.is_keyed
				|| reach.alone.is_some_and( |alone| alone.is_hook )
				|| lambda.allowed_hosts.are_any() ,
			above: reach.run.as_ref().map( |above| Arc::clone( &above.step ) ) ,
			ends: Instant::now() + until( ends ) ,
			stop: within.as_ref().map( |within| Arc::clone( &within.live.stop ) ) ,
			page: Some( page_of( reach , job ) ) ,
			is_job: job.is_some() || reach.trial.is_some() ,
		};
		let sandbox = self.sandboxes.take( &ask ).map_err( |why| match why {
			NoSandbox::Busy => Failure::too_busy( AFTER_BUSY ).into() ,
			NoSandbox::Failed => Ended::Failed( Failure::no_sandbox() ) ,
			NoSandbox::TooDeep => Failure::too_deep( self.sandboxes.depth() ).into() ,
			NoSandbox::ChainTooLarge => Failure::no_room_for_nested().into() ,
			NoSandbox::Stopped => Failure::host_failed().into() ,
		})?;
		// The device can have been removed in between.
		drop( reach.ending.hold().ok_or_else( Failure::key_expired )? );

		let ( ends , keyed ) = if let Some( job ) = job {
			( ( job.begin )()? , job.keyed.cloned() )
		} else {
			let whose = ( lambda.as_ref() , asked.called );
			let keyed = self.read_docs( asked.action_id , reach , whose , instance , asked.input )?;
			( ends.min( Timestamp::now() + asked.longest ) , keyed.map( Arc::new ) )
		};
		// A collection names them as the repo does, and from the first call on it knows their UUIDs.
		instance
			.collections
			.find_writers( &instance.database , |name| self.apps.pieces().id_of( name ) )?;
		let run = Run {
			request_id: asked.request_id ,
			action_id: asked.action_id ,
			about: asked.about.clone() ,
			ends ,
			step: sandbox.step() ,
			page: page_of( reach , job ) ,
			job: within.clone() ,
			outside: asked.outside.clone() ,
			always: None ,
		};
		let into = self.read_into( reach , lambda , instance , asked.input )?;
		let its_reach = reach_of( asked , keyed , run , into );
		let ending = its_reach.ending.clone();
		// It ends together with this function, and so with the call. The keys of docs end
		// with it.
		let key = self.people.new_call_key( sandbox.id() , its_reach );
		let line = self.write_input( asked , ends , &key.reveal() );
		let live = within.as_ref().map( |within| &*within.live );
		let limits = Limits {
			output: self.settings.call_size ,
			time: until( ends ) ,
			stop: live.map( |live| &*live.stop ) ,
		};
		let telling = self.sandboxes.exits().tell( sandbox.id() , self.tell( asked ) );
		let mut stderr = Stderr::default();
		let mut lines =
			self.logs.lines( instance , lambda , asked.request_id , live , !asked.is_keyed );
		let outcome = sandbox.call( line , &limits , &mut |bytes| {
			// What a lambda says about docs that only their account can open goes to nobody
			// else.
			if !asked.is_keyed {
				stderr.add( bytes );
			}
			lines.add( bytes );
		});
		drop( ( key , telling ) );
		instance.locks.release_all( &ending );
		drop( lines );
		let last = stderr.last( &instance.secrets );
		stderr.write( asked.request_id , &instance.secrets );
		let read = answer::read( &outcome , &limits , lambda.needs.is_warm ).map_err( |wrong| {
			if let Some( reason ) = wrong.reason {
				log!( "[lambda] {} {} {reason}" , asked.request_id , lambda.name );
				if let Some( live ) = live {
					live.line( "host" , reason.clone() , None );
				}
				if !asked.is_keyed {
					let said = last.map_or_else(
						|| reason.clone() ,
						|line| format!( "{reason}. It wrote: {line}" ) ,
					);
					*asked.said.lock().unwrap_or_else( PoisonError::into_inner ) =
						format!( "it {said}" );
					self.logs.host_says( instance , lambda , asked.request_id , &reason );
				}
			}
			let failure = if asked.is_keyed { wrong.failure.hide_code() } else { wrong.failure };
			( failure , wrong.held )
		});
		let ( result , held ) = match read {
			Ok( ( result , held ) ) => ( Ok( result ) , Some( held ) ) ,
			Err( ( failure , held ) ) => ( Err( failure ) , held ) ,
		};
		if let Some( held ) = held {
			call.keep( held , outcome.stdout.len() )?;
		}
		result.map_err( Ended::Failed )
	}

	/// Puts what the sandbox of a call is refused in the logs.
	fn tell( &self , asked: &Asked<'_> ) -> Tell {
		let ( id , is_keyed , logs ) = ( asked.request_id , asked.is_keyed , Arc::clone( &self.logs ) );
		let ( instance , lambda ) = ( Arc::clone( asked.instance ) , Arc::clone( asked.lambda ) );
		Arc::new( move |text| {
			if is_keyed {
				// The name of a site can hold what is in a doc.
				log!( "[outside] {id} {} was refused a site" , lambda.name );
			} else {
				log!( "[outside] {id} {}" , instance.secrets.hide( text ) );
				logs.host_says( &instance , &lambda , id , text );
			}
		})
	}

	/// Finds out which end-to-end docs the lambda can open. A page sends their keys, and a
	/// lambda the IDs of some that it can open itself.
	///
	/// # Errors
	///
	/// If the account did not allow it, or the lambda does not have such a key itself.
	pub( crate ) fn read_docs(
		&self ,
		action: Uuid ,
		reach: &Reach ,
		( lambda , called ): ( &Piece , &str ) ,
		instance: &Instance ,
		input: &Input ,
	) -> Result<Option<Keyed>> {
		let into = into_of( lambda , input )?;
		if reach.run.is_none() && reach.key.is_some() && input.value( "docs" ).is_some() {
			let message = "An API key cannot open end-to-end docs for a lambda.";
			return Err( Failure::not_supported( message ).into() );
		}
		if reach.run.is_none() {
			let newest = self.people.account_keys( reach.account )?;
			let whose = ( lambda , called );
			let listed = listed_by( lambda , into.as_ref() );
			let newest = newest.as_ref();
			return Ok( Keyed::read( action , reach , whose , &listed , instance , newest , input )? );
		}
		if let Some( ( collection , doc ) ) = &into {
			// Its caller passes nothing on by itself, because it cannot open the doc.
			let Some( keyed ) = &reach.keyed else { return Ok( None ) };
			let found =
				instance.collections.find( collection ).ok_or_else( Failure::no_key_to_pass )?;
			let doc = doc_of( instance , found.id , doc )?.ok_or_else( Failure::no_key_to_pass )?;
			if keyed.key( found.id , doc ).is_none() {
				// Its files are for the host to open then, or the doc says that it cannot be.
				return Ok( None );
			}
			let named = [ ( found.id , vec![ doc ] ) ].into();
			let listed = listed_by( lambda , into.as_ref() );
			return Ok( Some( keyed.below( &listed , instance , named )? ) );
		}
		if input.value( "docs" ).is_none() {
			return Ok( None );
		}
		let keyed = reach.keyed.as_ref();
		let mut named = HashMap::new();
		for ( name , ids ) in input.object( "docs" )? {
			let Json::List( ids ) = ids else {
				let message = "docs must hold a list of IDs for each collection.";
				return Err( Failure::bad_input( "docs" , message ).into() );
			};
			let collection =
				instance.collections.find( name ).ok_or_else( || Failure::not_listed( name ) )?;
			// The other one opens those by itself, so the same code works whatever the owner picked.
			let is_open = !is_closed( instance , reach.account , &collection );
			let mut docs = Vec::new();
			for id in ids {
				let found = match id {
					Json::Text( id ) => doc_of( instance , collection.id , id )? ,
					_ => None ,
				};
				let doc = found.ok_or_else( Failure::no_key_to_pass )?;
				let has_key =
					keyed.is_some_and( |keyed| keyed.key( collection.id , doc ).is_some() );
				if has_key || !is_open {
					docs.push( doc );
				}
			}
			if !docs.is_empty() {
				named.insert( collection.id , docs );
			}
		}
		match keyed {
			Some( keyed ) => Ok( Some( keyed.below( &lambda.collections , instance , named )? ) ) ,
			None if named.is_empty() => Ok( None ) ,
			None => Err( Failure::no_key_to_pass().into() ) ,
		}
	}

	/// Gives a call its place if its lambda reaches every site. The settings are looked at once
	/// more, because everything else of what it can do hangs on them.
	fn let_out( &self , lambda: &Piece ) -> Result<Option<Place> , Failure> {
		if !lambda.allowed_hosts.are_any() {
			return Ok( None );
		}
		if !( lambda.collections.is_empty()
			&& lambda.secrets.is_empty()
			&& lambda.accounts.is_empty()
			&& lambda.lambdas.is_empty() )
		{
			let message = "A lambda that reaches every site cannot reach anything here.";
			return Err( Failure::not_allowed( message ) );
		}
		if !self.home.is_known() {
			return Err( Failure::home_unknown() );
		}
		self.home.enter().map( Some ).ok_or_else( || Failure::too_busy( AFTER_BUSY ) )
	}

	/// Finds the doc that a lambda brings files into. Its caller has to be able to change it.
	fn read_into(
		&self ,
		reach: &Reach ,
		lambda: &Piece ,
		instance: &Instance ,
		input: &Input ,
	) -> Result<Option<InDoc>> {
		let Some( ( collection , doc ) ) = into_of( lambda , input )? else { return Ok( None ) };
		let named = [ ( "collection" , collection.as_str() ) , ( "doc" , doc.as_str() ) ];
		let named = named.map( |( key , value )| ( key.to_owned() , Json::from( value ) ) );
		let doc = instance.database.view( |tx| {
			Holder::named( tx , instance , reach , &Input::from( Object::from( named ) ) , Access::Write )
				.map( |holder| ( holder.collection.id , holder.doc ) )
		})?;
		Ok( Some( InDoc { collection , doc } ) )
	}

	/// Checks the doc that a job is to bring files into, before it waits.
	///
	/// # Errors
	///
	/// If its caller cannot change that doc.
	pub( crate ) fn check_into(
		&self ,
		reach: &Reach ,
		lambda: &Piece ,
		instance: &Instance ,
		input: &Input ,
	) -> Result<Option<( String , String )>> {
		self.read_into( reach , lambda , instance , input )?;
		Ok( into_of( lambda , input )? )
	}

	/// Writes the one line that a lambda gets.
	fn write_input( &self , asked: &Asked<'_> , ends: Timestamp , key: &str ) -> Zeroizing<Vec<u8>> {
		let job = asked.job.map( |job| ( "job" , job.live.for_lambda() ) );
		let context = [
			( "lambda" , asked.lambda.name.as_str().into() ) ,
			( "address" , self.settings.address.as_str().into() ) ,
			( "key" , key.into() ) ,
			( "request_id" , asked.request_id.into() ) ,
			( "action_id" , asked.action_id.into() ) ,
			( "deadline" , ends.into() ) ,
		];
		// One that reaches every site learns nothing about who it works for.
		let who = ( !asked.lambda.allowed_hosts.are_any() ).then( || {
			[
				( "caller" , Json::object( asked.member.clone().fields() ) ) ,
				( "instance" , asked.instance.to_json() ) ,
			]
		});
		let context =
			Json::object( context.into_iter().chain( who.into_iter().flatten() ).chain( job ) );
		let nothing = Json::Object( Default::default() );
		let input = asked.input.value( "input" ).unwrap_or( &nothing );
		Zeroizing::new( format!( "{{\"input\":{input},\"context\":{context}}}\n" ).into_bytes() )
	}
}

/// Fails for one that always runs.
fn check_takes_calls( lambda: &Piece ) -> Result<() , Failure> {
	if !lambda.needs.is_always {
		return Ok( () );
	}
	let message = format!(
		"{} always runs and takes no calls. Write a doc that it watches, or send a message." ,
		lambda.name
	);
	Err( Failure::not_supported( &message ) )
}

/// Checks what is sent to a lambda, if that says what it takes.
///
/// # Errors
///
/// With the first field that is wrong.
pub( crate ) fn check_input( lambda: &Piece , input: &Input ) -> Result<() , Failure> {
	let Some( schema ) = &lambda.input else { return Ok( () ) };
	let nothing = Json::Object( Object::new() );
	schema.check( input.value( "input" ).unwrap_or( &nothing ) ).map_err( |wrong| {
		let place = if wrong.place.is_empty() {
			"input".to_owned()
		} else {
			format!( "input.{}" , wrong.place )
		};
		Failure::bad_input( &place , &format!( "{place} {}." , wrong.why ) )
	})
}

/// The doc that a lambda brings files into, by the name of its collection.
struct InDoc {
	collection: String ,
	doc: ( Uuid , Uuid ) ,
}

/// Reads which doc a request names for the files of its lambda: the name of the collection, and
/// the ID.
fn into_of( lambda: &Piece , input: &Input ) -> Result<Option<( String , String )> , Failure> {
	if input.value( "into" ).is_none() {
		return Ok( None );
	}
	if !lambda.allowed_hosts.are_any() {
		let message = "into is only for lambdas with allowed_hosts: any.";
		return Err( Failure::bad_input( "into" , message ) );
	}
	let named = Input::from( input.object( "into" )?.clone() );
	Ok( Some( ( named.text( "collection" )?.to_owned() , named.text( "doc" )?.to_owned() ) ) )
}

/// The collections of which a lambda can get docs that the host cannot open.
fn listed_by( lambda: &Piece , into: Option<&( String , String )> ) -> BTreeMap<String , Access> {
	into.map_or_else(
		|| lambda.collections.clone() ,
		|( collection , _ )| [ ( collection.clone() , Access::Write ) ].into() ,
	)
}

/// All of a job.
const WHOLE: Part = ( 0 , 1000 );

/// One call, which can run more than once.
struct Asked<'a> {
	call: &'a Call ,
	reach: &'a Reach ,
	lambda: &'a Arc<Piece> ,
	/// The name that the caller lists it by.
	called: &'a str ,
	instance: &'a Arc<Instance> ,
	member: Member ,
	/// Whether the account is the owner's, for whom there are no limits.
	is_owner: bool ,
	input: &'a Input ,
	request_id: Uuid ,
	action_id: Uuid ,
	about: About ,
	ends: Timestamp ,
	/// How long one run of it can take.
	longest: Duration ,
	/// The part of a job that it is.
	part: Option<Part> ,
	/// Whether anything in it can come from end-to-end docs.
	is_keyed: bool ,
	/// The job that this runs for.
	job: Option<&'a JobRun<'a>> ,
	/// What a check says when it fails.
	said: Mutex<String> ,
	/// Whether it did something outside, in any of its runs.
	outside: Outside ,
}

/// A lambda, and the name that its caller lists it by.
pub( crate ) struct Found {
	pub lambda: Arc<Piece> ,
	pub called: String ,
}

/// What it takes to run a job.
#[ derive( Clone , Copy ) ]
pub( crate ) struct JobRun<'a> {
	pub live: &'a Arc<Live> ,
	/// That of whoever started it.
	pub reach: &'a Arc<Reach> ,
	/// The page that all of it began with.
	pub page: Uuid ,
	pub found: &'a Found ,
	pub instance: &'a Arc<Instance> ,
	pub input: &'a Input ,
	pub action_id: Uuid ,
	pub about: &'a About ,
	pub keyed: Option<&'a Arc<Keyed>> ,
	/// Is called each time it has a sandbox, and says until when it can run.
	pub begin: &'a dyn Fn() -> Result<Timestamp> ,
	/// Whether the last try came that far.
	pub has_begun: &'a AtomicBool ,
}

/// Why a run gave no result.
enum Ended {
	/// The lambda did not run, and would not the next time either.
	Before( anyhow::Error ) ,
	Failed( Failure ) ,
}

impl From<anyhow::Error> for Ended {
	fn from( error: anyhow::Error ) -> Self {
		Self::Before( error )
	}
}

impl From<Failure> for Ended {
	fn from( failure: Failure ) -> Self {
		Self::Before( failure.into() )
	}
}

/// The calls that wait before they run again. Each has a thread.
#[ derive( Default ) ]
struct Pauses( AtomicUsize );

impl Pauses {
	/// Waits this long, unless too many do.
	fn rest( &self , time: Duration ) -> bool {
		let fits = self.0.fetch_add( 1 , Ordering::Relaxed ) < MOST_PAUSES;
		if fits {
			thread::sleep( time );
		}
		self.0.fetch_sub( 1 , Ordering::Relaxed );
		fits
	}
}

/// How long a lambda rests that has failed, by how often it has before.
fn pause_after( failed: u32 ) -> Duration {
	Duration::from_secs( 1 << failed.min( 6 ) ).min( LONGEST_PAUSE )
}

/// The page that a call began with.
fn page_of( caller: &Reach , job: Option<&JobRun<'_>> ) -> Uuid {
	let above = caller.run.as_ref().map( |run| run.page );
	job.map( |job| job.page ).or( above ).unwrap_or( caller.piece )
}

/// How long it is until then.
fn until( time: Timestamp ) -> Duration {
	Duration::try_from( time.duration_since( Timestamp::now() ) ).unwrap_or_default()
}

/// What a lambda reaches: the collections it lists, and those its caller reached. Where both
/// have one, the wider access counts. If somebody chose collections, it is only those. The
/// lambdas and secrets are only its own.
fn reach_of( asked: &Asked<'_> , keyed: Option<Arc<Keyed>> , run: Run , into: Option<InDoc> ) -> Reach {
	let ( lambda , caller ) = ( asked.lambda , asked.reach );
	if lambda.allowed_hosts.are_any() {
		// What its caller reaches is not for it either.
		let nothing = Reach {
			collections: BTreeMap::new() ,
			keyed: None ,
			fetcher: None ,
			..reach_with( asked , BTreeMap::new() , None , run )
		};
		let into = into.map( |into| Into {
			doc: into.doc ,
			reach: Reach {
				collections: [ ( into.collection , Access::Write ) ].into() ,
				keyed ,
				..nothing.clone()
			} ,
		});
		return Reach { fetcher: Some( Arc::new( Fetcher { into } ) ) , ..nothing };
	}
	let mut collections = caller.collections.clone();
	for ( name , access ) in lambda.collections.iter().filter( |_| !caller.is_tight ) {
		let found = collections.entry( name.clone() ).or_insert( *access );
		*found = ( *found ).max( *access );
	}
	reach_with( asked , collections , keyed , run )
}

fn reach_with(
	asked: &Asked<'_> ,
	collections: BTreeMap<String , Access> ,
	keyed: Option<Arc<Keyed>> ,
	run: Run ,
) -> Reach {
	let ( lambda , caller ) = ( asked.lambda , asked.reach );
	Reach {
		instance: caller.instance ,
		account: caller.account ,
		app: caller.app ,
		collections ,
		lambdas: lambda.lambdas.clone() ,
		piece: lambda.id ,
		name: lambda.name.clone() ,
		repo: lambda.repo.clone() ,
		trial: caller.trial.clone() ,
		secrets: lambda.secrets.clone() ,
		accounts: lambda.accounts.clone() ,
		run: Some( run ) ,
		is_keyed: asked.is_keyed ,
		keyed ,
		ending: caller.ending.below() ,
		visit: caller.visit.clone() ,
		key: caller.key ,
		alone: caller.alone ,
		is_tight: caller.is_tight ,
		opener: caller.opener.clone().filter( |_| caller.run.is_none() ) ,
		fetcher: None ,
	}
}

/// The start of what a lambda writes on stderr, or the end of it.
#[ derive( Default ) ]
struct Stderr {
	kept: Vec<u8> ,
	is_cut: bool ,
}

impl Stderr {
	fn add( &mut self , bytes: &[ u8 ] ) {
		let fits = bytes.len().min( MOST_STDERR - self.kept.len() );
		self.kept.extend_from_slice( &bytes[ ..fits ] );
		self.is_cut |= fits < bytes.len();
	}

	/// Adds more and keeps only the end.
	fn add_last( &mut self , bytes: &[ u8 ] ) {
		self.kept.extend_from_slice( bytes );
		if self.kept.len() > MOST_STDERR {
			self.kept.drain( ..self.kept.len() - MOST_STDERR / 2 );
		}
	}

	/// The last line of it that is not indented. In JavaScript an error comes before the places it
	/// went through, and in Python after them, and only the places are indented.
	fn last( &self , secrets: &Secrets ) -> Option<String> {
		let text = secrets.hide( &String::from_utf8_lossy( &self.kept ) );
		let has_text = |line: &&str| !line.trim().is_empty();
		let is_outside = |line: &&str| !line.starts_with( [ ' ' , '\t' ] );
		let mut lines = text.lines().rev().filter( has_text );
		let line = lines.clone().find( is_outside ).or_else( || lines.next() )?;
		Some( line.trim().chars().filter( |sign| !sign.is_control() ).take( LONGEST_LINE ).collect() )
	}

	/// Copies it to the log, each line with the request's ID in front, so that none can pass
	/// for a line of the host.
	fn write( &self , id: Uuid , secrets: &Secrets ) {
		let text = secrets.hide( &String::from_utf8_lossy( &self.kept ) );
		let mut lines = text.lines().filter( |line| !line.trim().is_empty() );
		for line in lines.by_ref().take( MOST_LINES ) {
			let line = line.replace( char::is_control , " " );
			log!( "[lambda] {id} | {line}" );
		}
		if self.is_cut || lines.next().is_some() {
			log!( "[lambda] {id} wrote more on stderr, which is left out" );
		}
	}
}
