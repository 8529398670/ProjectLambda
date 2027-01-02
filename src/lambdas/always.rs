//! A run of an always-on lambda, which has no answer and no end of its own.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::thread::sleep;
use std::time::{ Duration , Instant };

use anyhow::Result;
use jiff::Timestamp;
use zeroize::Zeroizing;

use super::check::{ LONGEST_WAIT , Tester };
use super::{ Lambdas , Outside , Stderr };
use crate::actions::About;
use crate::always::{ KEY_LASTS , Running , Why };
use crate::encryption::Uuid;
use crate::json::Json;
use crate::log;
use crate::people::{ Instance , Member };
use crate::pieces::{ Piece , Trial };
use crate::runner::{ End , Limits , Outcome };
use crate::sandboxes::{ Ask , FOR_EVER , Lasting , NoSandbox , Step , Taken , Way , Who };
use crate::wire::{ Access , Reach , Run };

/// How long a new version is tried.
const TRIED_FOR: Duration = Duration::from_secs( if cfg!( test ) { 4 } else { 30 } );

/// How often that looks how it is.
const LOOKS: Duration = Duration::from_millis( 200 );

/// What it takes to run one.
pub( crate ) struct AlwaysRun<'a> {
	pub lambda: &'a Arc<Piece> ,
	pub instance: &'a Arc<Instance> ,
	/// Who it acts for.
	pub account: Uuid ,
	pub collections: BTreeMap<String , Access> ,
	pub running: &'a Arc<Running> ,
	pub note: Json ,
	/// The versions that are checked right now, if it is only tried.
	pub trial: Option<Arc<Trial>> ,
	/// How long it may say nothing.
	pub quiet: Duration ,
}

/// Where one runs. One that is only tried has no room of its own, and waits for its turn.
enum Place {
	Own( Lasting ) ,
	Shared( Box<Taken> ) ,
}

impl Place {
	fn id( &self ) -> Uuid {
		match self {
			Self::Own( one ) => one.id() ,
			Self::Shared( one ) => one.id() ,
		}
	}

	fn step( &self ) -> Arc<Step> {
		match self {
			Self::Own( one ) => one.step() ,
			Self::Shared( one ) => one.step() ,
		}
	}

	fn run(
		self ,
		input: Zeroizing<Vec<u8>> ,
		limits: &Limits<'_> ,
		stderr: &mut dyn FnMut( &[ u8 ] ) ,
	) -> Outcome {
		match self {
			Self::Own( one ) => one.run( input , limits , stderr ) ,
			Self::Shared( one ) => one.call( input , limits , stderr ) ,
		}
	}
}

impl Lambdas {
	/// Runs one until it stops, and says why it did. Nothing of it is left then.
	pub( crate ) fn run_always( &self , run: &AlwaysRun<'_> ) -> String {
		let member = match self.people.member_in( run.account ) {
			Ok( member ) => member ,
			Err( error ) => {
				log!( "[error] whoever an always-on lambda acts for: {error:#}" );
				return "the person it acts for could not be found".to_owned();
			}
		};
		let what = self.sandboxes.what( run.lambda );
		let place = if run.trial.is_some() {
			let who = Who {
				account: run.account ,
				instance: run.instance.id ,
				way: Way::Own( Uuid::random() ) ,
			};
			let ask = Ask {
				what ,
				who ,
				is_owner: true ,
				is_keyed: false ,
				above: None ,
				ends: Instant::now() + LONGEST_WAIT ,
				stop: None ,
				page: None ,
				is_job: true ,
			};
			self.sandboxes.take( &ask ).map( |one| Place::Shared( Box::new( one ) ) )
		} else {
			self.sandboxes.start_lasting( &what , &run.running.stop ).map( Place::Own )
		};
		match place {
			Ok( place ) => self.run_in( run , member , place ) ,
			Err( NoSandbox::Failed ) => {
				"it has no sandbox. The log of the host says why".to_owned()
			}
			Err( NoSandbox::Stopped ) => "the host stops".to_owned() ,
			Err( _ ) => "there was no room for it".to_owned() ,
		}
	}

	fn run_in( &self , run: &AlwaysRun<'_> , member: Member , place: Place ) -> String {
		let AlwaysRun { lambda , instance , running , .. } = *run;
		let request_id = Uuid::random();
		log!( "[always] {request_id} {} starts in {}" , lambda.name , instance.id );
		// A collection names its writers as the repo does, and knows their UUIDs from here on.
		let names = |name: &str| self.apps.pieces().id_of( name );
		if let Err( error ) = instance.collections.find_writers( &instance.database , names ) {
			log!( "[error] who writes to the collections of {}: {error:#}" , instance.id );
		}
		let its_run = Run {
			request_id ,
			action_id: Uuid::random() ,
			about: About::default() ,
			ends: Timestamp::now() + KEY_LASTS ,
			step: place.step() ,
			page: lambda.id ,
			job: None ,
			outside: Outside::default() ,
			always: Some( Arc::clone( running ) ) ,
		};
		let reach = Reach {
			collections: run.collections.clone() ,
			lambdas: lambda.lambdas.clone() ,
			piece: lambda.id ,
			name: lambda.name.clone() ,
			repo: lambda.repo.clone() ,
			trial: run.trial.clone() ,
			secrets: lambda.secrets.clone() ,
			accounts: lambda.accounts.clone() ,
			run: Some( its_run ) ,
			..Reach::of_host( instance.id , run.account )
		};
		let ending = reach.ending.clone();
		let key = self.people.new_call_key( place.id() , reach );
		let context = Json::object( [
			( "lambda" , lambda.name.as_str().into() ) ,
			( "address" , self.settings.address.as_str().into() ) ,
			( "key" , key.reveal().into() ) ,
			( "request_id" , request_id.into() ) ,
			( "caller" , Json::object( member.fields() ) ) ,
			( "instance" , instance.to_json() ) ,
		]);
		let line = format!( "{{\"context\":{context},\"note\":{}}}\n" , run.note );
		let line = Zeroizing::new( line.into_bytes() );
		// Whatever it writes on stdout is too much.
		let limits = Limits { output: 0 , time: FOR_EVER , stop: Some( &running.stop ) };
		let tell = {
			let ( instance , lambda ) = ( Arc::clone( instance ) , Arc::clone( lambda ) );
			let logs = Arc::clone( &self.logs );
			Arc::new( move |text: &str| {
				log!( "[outside] {request_id} {}" , instance.secrets.hide( text ) );
				logs.host_says( &instance , &lambda , request_id , text );
			})
		};
		let telling = self.sandboxes.exits().tell( place.id() , tell );
		let mut stderr = Stderr::default();
		let mut lines = self.logs.lines( instance , lambda , request_id , None , true );
		running.begin( key.id() );
		let outcome = place.run( line , &limits , &mut |bytes| {
			// Only the end of it says why it stopped.
			stderr.add_last( bytes );
			lines.add( bytes );
		});
		drop( ( key , telling ) );
		instance.locks.release_all( &ending );
		drop( lines );
		let reason = why_over( &outcome.end , running.why() , run.quiet );
		let reason = stderr
			.last( &instance.secrets )
			.map_or_else( || reason.clone() , |line| format!( "{reason}. It wrote: {line}" ) );
		self.logs.host_says( instance , lambda , request_id , &reason );
		reason
	}

	/// Lets a new version run for a while in the test instance. It has to say that it is alive, and
	/// must not stop.
	///
	/// # Errors
	///
	/// With a reason for the owner.
	pub( super ) fn check_always(
		&self ,
		lambda: &Arc<Piece> ,
		trial: &Arc<Trial> ,
		tester: &Tester ,
	) -> Result<() , String> {
		let Tester { instance , account } = tester;
		let running = Running::new( instance , lambda.id , true );
		let run = AlwaysRun {
			lambda ,
			instance ,
			account: *account ,
			collections: lambda.collections.clone() ,
			running: &running ,
			note: Json::Null ,
			trial: Some( Arc::clone( trial ) ) ,
			quiet: TRIED_FOR ,
		};
		let reason = std::thread::scope( |scope| {
			let work = scope.spawn( || self.run_always( &run ) );
			while !work.is_finished()
				&& running.began().is_none_or( |began| began.elapsed() < TRIED_FOR )
			{
				sleep( LOOKS );
			}
			running.ask_to_stop( Why::Tried , Duration::ZERO );
			let has_stayed = running.began().is_some_and( |began| began.elapsed() >= TRIED_FOR );
			let reason = work.join().unwrap_or_else( |_| "the host failed".to_owned() );
			( !has_stayed ).then_some( reason )
		});
		match reason {
			Some( reason ) => Err( format!( "it did not stay: {reason}" ) ) ,
			None if !running.has_said_alive() => Err( format!(
				"it did not say that it is alive in {} s, with the verb always.alive" ,
				TRIED_FOR.as_secs()
			)) ,
			None => Ok( () ) ,
		}
	}

	/// Notes that an always-on lambda fails again and again, or that it works, for the owner.
	pub( crate ) fn note_failing( &self , lambda: &Piece , is_failing: bool ) -> Result<()> {
		super::failing::set( &self.people , lambda , is_failing )
	}
}

/// Why one is over, in the words of the owner.
fn why_over( end: &End , why: Option<Why> , quiet: Duration ) -> String {
	match ( why , end ) {
		( Some( Why::Quiet ) , _ ) => {
			format!( "it did not say that it is alive for {} s" , quiet.as_secs() )
		}
		( Some( why ) , _ ) => format!( "it was asked to ({})" , why.name() ) ,
		( None , End::TooMuchOutput( _ ) ) => {
			"it wrote on stdout, where an always-on lambda says nothing".to_owned()
		}
		( None , End::OutOfMemory ) => "it used all the memory it can have".to_owned() ,
		( None , End::Exited( Some( code ) ) ) => format!( "it ended, with the exit code {code}" ) ,
		( None , End::Exited( None ) ) => "it was ended by a signal".to_owned() ,
		( None , End::NotStarted( reason ) ) => format!( "it cannot be started: {reason}" ) ,
		( None , End::Answered | End::TimedOut | End::Stopped ) => "its time was up".to_owned() ,
		( None , End::Gone ) => "it lost its sandbox".to_owned() ,
	}
}
