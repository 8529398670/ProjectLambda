//! A call of a lambda, from the page that asks for it to the answer.

mod answer;
mod keyed;
#[ cfg( test ) ]
mod tests;

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use jiff::Timestamp;
use tokio::sync::Semaphore;
use zeroize::Zeroizing;

pub use self::keyed::Keyed;
use crate::apps::Apps;
use crate::encryption::Uuid;
use crate::json::Json;
use crate::log;
use crate::people::People;
use crate::pieces::{ LONGEST_CALL , Piece , PieceKind , full_name };
use crate::room::{ NoTurn , Turn , Turns };
use crate::runner::{ Job , Outcome , Runner };
use crate::wire::{ Call , Failure , Input , Kind , Reach , Registry , Verb };

/// How many lambdas run at once.
const AT_ONCE: usize = 4;

/// How many calls can be open, with those that wait. Each holds a thread, and the
/// lambdas that run need some for their own requests. It has to be well below
/// `web::THREADS`.
const MOST_OPEN: usize = 32;

/// How many of them can be of one page. It is below what its browser can have in `web`, so that
/// the rest of the browser goes on.
const MOST_OF_ONE: usize = 12;

/// How many lines of a call's stderr reach the log.
const MOST_LINES: usize = 1000;

/// What this module needs to know from the settings.
#[ derive( Clone , Debug ) ]
pub struct Settings {
	/// Where lambdas send their requests, such as
	/// `http://127.0.0.1:41873/_host/api`.
	pub address: String ,
	/// The largest answer, in bytes.
	pub call_size: u64 ,
}

/// The `lambdas.*` verbs.
pub struct Lambdas {
	settings: Settings ,
	people: Arc<People> ,
	apps: Arc<Apps> ,
	runner: Arc<dyn Runner> ,
	/// One for each call that is open.
	open: Semaphore ,
	/// One for each lambda that runs.
	running: Turns ,
}

impl Lambdas {
	#[ must_use ]
	pub fn new(
		settings: Settings ,
		people: Arc<People> ,
		apps: Arc<Apps> ,
		runner: Arc<dyn Runner> ,
	) -> Self {
		let open = Semaphore::new( MOST_OPEN );
		let running = Turns::new( AT_ONCE ).with_most( MOST_OF_ONE );
		Self { settings , people , apps , runner , open , running }
	}

	/// Adds the verbs of this module.
	pub fn register( self: &Arc<Self> , registry: &mut Registry ) {
		let lambdas = Arc::clone( self );
		let verb = Verb {
			name: "lambdas.call" ,
			callers: &[ Kind::Page ] ,
			changes: true ,
			before_setup: false ,
		};
		registry.add( verb , move |call , input| lambdas.call( call , input ) );
	}

	/// Ends every call at once and takes no more.
	pub fn stop( &self ) {
		self.open.close();
		self.running.close();
		self.runner.stop();
	}

	fn call( &self , call: &Call , input: &Input ) -> Result<Json> {
		let reach = call.reach()?;
		let written = input.text( "lambda" )?;
		let name = full_name( written , PieceKind::Lambda , Some( &reach.repo ) ).ok_or_else( || {
			Failure::bad_input( "lambda" , "lambda must be a name such as lambdas/add-card." )
		} )?;
		if !reach.lambdas.contains( &name ) {
			return Err( Failure::not_listed( written ).into() );
		}
		// The log had the reason when the host started.
		let lambda = self
			.apps
			.pieces()
			.find( &name , PieceKind::Lambda )
			.map_err( |_| Failure::not_found( &format!( "There is no lambda {written}." ) ) )?;

		let longest = Timestamp::now() + LONGEST_CALL;
		let ends = call.deadline.map_or( longest , |deadline| deadline.min( longest ) );
		let _open =
			self.open.try_acquire().map_err( |_| Failure::too_many_requests( AFTER_TOO_MANY ) )?;
		let _running = self.wait_for_turn( reach , ends )?;
		// The device can have been removed in between.
		drop( reach.ending.hold().ok_or_else( Failure::key_expired )? );

		let ends = ends.min( Timestamp::now() + lambda.timeout );
		let instance = self.people.instance( reach.instance ).ok_or_else( Failure::key_expired )?;
		let newest = self.people.account_keys( reach.account )?;
		let keyed =
			Keyed::read( call.action_id , reach , lambda , &instance , newest.as_ref() , input )?;
		let is_keyed = keyed.is_some();
		// It ends together with this function, and so with the process. The keys of docs end
		// with it.
		let key = self.people.new_call_key( reach_of( lambda , reach , keyed ) );
		let line = self.write_input( call , reach , lambda , input , ends , &key.reveal() )?;
		let line = Zeroizing::new( line );
		let job = Job {
			folder: &lambda.folder ,
			input: line.as_bytes() ,
			output_limit: self.settings.call_size ,
			time: until( ends ) ,
		};
		let outcome = self.runner.run( &job )?;
		drop( key );

		// What a lambda says about docs that only their account can open goes to nobody else.
		if !is_keyed {
			write_stderr( call.request_id , &outcome );
		}
		let read = answer::read( &outcome , self.settings.call_size ).map_err( |wrong| {
			if let Some( reason ) = wrong.reason {
				log!( "[lambda] {} {name} {reason}" , call.request_id );
			}
			let failure = if is_keyed { wrong.failure.hide_code() } else { wrong.failure };
			( failure , wrong.held )
		} );
		let ( result , held ) = match read {
			Ok( ( result , held ) ) => ( Ok( result ) , Some( held ) ) ,
			Err( ( failure , held ) ) => ( Err( failure ) , held ) ,
		};
		if let Some( held ) = held {
			call.keep( held , outcome.stdout.len() )?;
		}
		Ok( result? )
	}

	/// Waits until fewer lambdas run than may.
	fn wait_for_turn( &self , reach: &Reach , ends: Timestamp ) -> Result<Turn<'_> , Failure> {
		self.running.take( reach.ending.asker() , until( ends ) ).map_err( |why| match why {
			NoTurn::TooMany => Failure::too_many_requests( AFTER_TOO_MANY ) ,
			NoTurn::TooLate => Failure::timed_out() ,
			// The host stops.
			NoTurn::Closed => Failure::host_failed() ,
		} )
	}

	/// Writes the one line that a lambda gets.
	fn write_input(
		&self ,
		call: &Call ,
		reach: &Reach ,
		lambda: &Piece ,
		input: &Input ,
		ends: Timestamp ,
		key: &str ,
	) -> Result<String> {
		let instance = self.people.instance( reach.instance ).ok_or_else( Failure::key_expired )?;
		let context = Json::object( [
			( "lambda" , lambda.name.as_str().into() ) ,
			( "address" , self.settings.address.as_str().into() ) ,
			( "key" , key.into() ) ,
			( "request_id" , call.request_id.into() ) ,
			( "action_id" , call.action_id.into() ) ,
			( "deadline" , ends.into() ) ,
			( "caller" , Json::object( self.people.member_of( reach )?.fields() ) ) ,
			( "instance" , instance.to_json() ) ,
		] );
		let nothing = Json::Object( Default::default() );
		let input = input.value( "input" ).unwrap_or( &nothing );
		Ok( format!( "{{\"input\":{input},\"context\":{context}}}\n" ) )
	}
}

/// When to try again if too many calls are open.
const AFTER_TOO_MANY: Duration = Duration::from_secs( 1 );

/// How long it is until then.
fn until( time: Timestamp ) -> Duration {
	Duration::try_from( time.duration_since( Timestamp::now() ) ).unwrap_or_default()
}

/// What a lambda reaches: the collections it lists, and those its caller reached.
/// Where both have one, the wider access counts.
fn reach_of( lambda: &Piece , caller: &Reach , keyed: Option<Keyed> ) -> Reach {
	let mut collections = caller.collections.clone();
	for ( name , access ) in &lambda.collections {
		let found = collections.entry( name.clone() ).or_insert( *access );
		*found = ( *found ).max( *access );
	}
	Reach {
		instance: caller.instance ,
		account: caller.account ,
		collections ,
		// A lambda cannot call others yet.
		lambdas: BTreeSet::new() ,
		repo: lambda.repo().to_owned() ,
		keyed: keyed.map( Arc::new ) ,
		ending: caller.ending.below() ,
	}
}

/// Copies what a lambda wrote on stderr to the log, each line with the request's
/// ID in front, so that none can pass for a line of the host.
fn write_stderr( id: Uuid , outcome: &Outcome ) {
	let text = String::from_utf8_lossy( &outcome.stderr );
	let mut lines = text.lines().filter( |line| !line.trim().is_empty() );
	for line in lines.by_ref().take( MOST_LINES ) {
		let line = line.replace( char::is_control , " " );
		log!( "[lambda] {id} | {line}" );
	}
	if outcome.stderr_cut || lines.next().is_some() {
		log!( "[lambda] {id} wrote more on stderr, which is left out" );
	}
}
