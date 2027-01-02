//! The check of a new version of a lambda, before it goes live.

use std::collections::BTreeSet;
use std::sync::{ Arc , Mutex , PoisonError };
use std::time::{ Duration , Instant };

use jiff::Timestamp;

use super::{ Asked , Ended , Lambdas , Outside , check_input };
use crate::actions::About;
use crate::encryption::Uuid;
use crate::json::{ Json , Object };
use crate::people::Instance;
use crate::pieces::{ Piece , Trial };
use crate::runner::End;
use crate::sandboxes::{ Ask , NoSandbox , Way , Who };
use crate::wire::{ Call , Input , Reach };

/// How the note starts about one that was not called, because it lacks a secret.
pub( crate ) const ONLY_STARTED: &str = "it was only started and not called";

/// How long a check waits for its turn. Calls of people go on meanwhile.
pub( super ) const LONGEST_WAIT: Duration = Duration::from_secs( 10 * 60 );

/// How long a lambda may take until it runs, without a sample to call it with.
const LONGEST_START: Duration = Duration::from_secs( 60 );

/// The test instance, and its only user.
#[ derive( Clone , Debug ) ]
pub struct Tester {
	pub instance: Arc<Instance> ,
	pub account: Uuid ,
}

impl Lambdas {
	/// Checks a lambda in the test instance. The other lambdas that it calls are the versions in
	/// the trial, where there are such. If less was checked than the owner may think, this says so.
	///
	/// # Errors
	///
	/// With a reason for the owner.
	pub fn check(
		&self ,
		lambda: &Arc<Piece> ,
		trial: &Arc<Trial> ,
		tester: &Tester ,
	) -> Result<Option<String> , String> {
		let Tester { instance , account } = tester;
		let pieces = self.apps.pieces();
		let is_open = |name: &&String| {
			instance.secrets.open( name , |one| pieces.is_name_of( one , lambda.id ) ).is_ok()
		};
		let missing = lambda.secrets.iter().find( |name| !is_open( name ) );
		match ( &lambda.health , missing ) {
			( None , None ) if lambda.needs.is_always => {
				self.check_always( lambda , trial , tester ).map( |()| None )
			}
			( None , None ) => self.check_start( lambda , tester ).map( |()| None ) ,
			( None , Some( _ ) ) if !lambda.needs.is_always => {
				self.check_start( lambda , tester ).map( |()| None )
			}
			( _ , Some( name ) ) => {
				self.check_start( lambda , tester )?;
				Ok( Some( format!(
					"{ONLY_STARTED}, because the test instance has no secret {name} \
					 for it. Add it in instances/{}/config.yaml in the data folder" ,
					instance.id
				)))
			}
			( Some( sample ) , None ) => {
				let input =
					Object::from_iter( [ ( "input".to_owned() , Json::Object( sample.clone() ) ) ] );
				self.check_call( lambda , trial , ( instance , *account ) , &input.into() )
					.map( |()| None )
			}
		}
	}

	/// Sees whether it can run at all.
	///
	/// # Errors
	///
	/// As `check`.
	pub fn check_start( &self , lambda: &Piece , tester: &Tester ) -> Result<() , String> {
		let who = Who {
			account: tester.account ,
			instance: tester.instance.id ,
			way: Way::Own( Uuid::random() ) ,
		};
		let ask = Ask {
			what: self.sandboxes.what( lambda ) ,
			who ,
			is_owner: true ,
			is_keyed: false ,
			above: None ,
			ends: Instant::now() + LONGEST_WAIT ,
			stop: None ,
			page: None ,
			// It says nothing about the calls of people.
			is_job: true ,
		};
		let sandbox = self.sandboxes.take( &ask ).map_err( |why| {
			match why {
				NoSandbox::Failed => "it has no sandbox. The log of the host says why" ,
				NoSandbox::Stopped => "the host stops" ,
				_ => "there was no room to check it" ,
			}
			.to_owned()
		})?;
		let Some( end ) = sandbox.check( LONGEST_START ) else { return Ok( () ) };
		Err( match end {
			End::Answered | End::Exited( Some( 0 ) ) => return Ok( () ) ,
			End::Exited( Some( code ) ) => format!( "it ended at once, with the exit code {code}" ) ,
			End::Exited( None ) => "it was ended at once by a signal".to_owned() ,
			End::TimedOut => format!( "it did not start in {} s" , LONGEST_START.as_secs() ) ,
			End::TooMuchOutput( _ ) => "it wrote too much before it was called".to_owned() ,
			End::OutOfMemory => {
				"it used all the memory it can have before it was called".to_owned()
			}
			End::Gone | End::Stopped => "it lost its sandbox".to_owned() ,
			End::NotStarted( reason ) => format!( "it cannot be started: {reason}" ) ,
		})
	}

	/// Calls it, as a page would.
	fn check_call(
		&self ,
		lambda: &Arc<Piece> ,
		trial: &Arc<Trial> ,
		( instance , account ): ( &Arc<Instance> , Uuid ) ,
		input: &Input ,
	) -> Result<() , String> {
		let reach = Arc::new( Reach {
			lambdas: BTreeSet::from( [ lambda.name.clone() ] ) ,
			piece: lambda.id ,
			name: lambda.name.clone() ,
			repo: lambda.repo.clone() ,
			trial: Some( Arc::clone( trial ) ) ,
			..Reach::of_host( instance.id , account )
		});
		check_input( lambda , input ).map_err( |failure| failure.message )?;
		let member = self.people.member_of( &reach ).map_err( |error| format!( "{error:#}" ) )?;
		let ends = Timestamp::now() + LONGEST_WAIT + lambda.timeout;
		let call = Call::by_host( Arc::clone( &reach ) );
		let asked = Asked {
			call: &call ,
			reach: &reach ,
			lambda ,
			called: &lambda.name ,
			instance ,
			is_owner: member.is_owner() ,
			member ,
			input ,
			request_id: call.request_id ,
			action_id: call.action_id ,
			about: About::default() ,
			ends ,
			longest: lambda.timeout ,
			part: None ,
			is_keyed: false ,
			job: None ,
			said: Mutex::default() ,
			outside: Outside::default() ,
		};
		let failure = match self.run( &asked ) {
			Ok( output ) => {
				let wrong =
					lambda.output.as_ref().and_then( |schema| schema.check( &output ).err() );
				return wrong.map_or( Ok( () ) , |wrong| {
					Err( format!( "what its check gave does not fit its output: {wrong}" ) )
				});
			}
			Err( Ended::Before( error ) ) => format!( "{error:#}" ) ,
			Err( Ended::Failed( failure ) ) => failure.to_string() ,
		};
		let said = asked.said.into_inner().unwrap_or_else( PoisonError::into_inner );
		Err( if said.is_empty() {
			format!( "its check failed with {failure}" )
		} else {
			format!( "its check failed: {said}" )
		})
	}
}
