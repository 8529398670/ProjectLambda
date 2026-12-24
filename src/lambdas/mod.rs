//! A call of a lambda, from the page or lambda that asks for it to the answer.

mod answer;
mod check;
mod keyed;
#[ cfg( test ) ]
mod tests;

use std::collections::HashMap;
use std::sync::atomic::{ AtomicUsize , Ordering };
use std::sync::{ Arc , Mutex , PoisonError };
use std::thread;
use std::time::{ Duration , Instant };

use anyhow::Result;
use jiff::Timestamp;
use zeroize::Zeroizing;

pub( crate ) use self::check::ONLY_STARTED;
pub use self::check::Tester;
pub use self::keyed::Keyed;
use crate::apps::Apps;
use crate::docs::doc_of;
use crate::encryption::Uuid;
use crate::json::Json;
use crate::log;
use crate::logs::Logs;
use crate::outside::Tell;
use crate::people::{ Instance , Member , People , Secrets };
use crate::pieces::{ LONGEST_CALL , Piece , PieceKind , full_name };
use crate::runner::Limits;
use crate::sandboxes::{ Ask , NoSandbox , Sandboxes , Way , Who };
use crate::wire::{ Call , Failure , Input , Kind , Reach , Registry , Run , Verb };

/// How much of a call's stderr reaches the log: this many bytes and lines.
const MOST_STDERR: usize = 64_000;
const MOST_LINES: usize = 1000;

/// How many signs of a line the owner sees when a check fails.
const LONGEST_LINE: usize = 300;

/// When to try again if too much runs.
const AFTER_BUSY: Duration = Duration::from_secs( 2 );

/// The longest wait before a call that failed runs again.
const LONGEST_PAUSE: Duration = Duration::from_secs( 60 );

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

/// The `lambdas.*` verbs.
pub struct Lambdas {
	settings: Settings ,
	people: Arc<People> ,
	apps: Arc<Apps> ,
	sandboxes: Arc<Sandboxes> ,
	logs: Arc<Logs> ,
	pauses: Pauses ,
}

impl Lambdas {
	#[ must_use ]
	pub fn new(
		settings: Settings ,
		people: Arc<People> ,
		apps: Arc<Apps> ,
		sandboxes: Arc<Sandboxes> ,
		logs: Arc<Logs> ,
	) -> Self {
		Self { settings , people , apps , sandboxes , logs , pauses: Pauses::default() }
	}

	/// Adds the verbs of this module.
	pub fn register( self: &Arc<Self> , registry: &mut Registry ) {
		let lambdas = Arc::clone( self );
		let verb = Verb {
			name: "lambdas.call" ,
			callers: &[ Kind::Page , Kind::Lambda ] ,
			changes: true ,
			before_setup: false ,
		};
		registry.add( verb , move |call , input| lambdas.call( call , input ) );
		let lambdas = Arc::clone( self );
		let verb = Verb {
			name: "secrets.get" ,
			callers: &[ Kind::Lambda ] ,
			changes: false ,
			before_setup: false ,
		};
		registry.add( verb , move |call , input| lambdas.secret( call.reach()? , input ) );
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
			.find_in( reach.trial.as_deref() , &name , PieceKind::Lambda )
			.map_err( |_| Failure::not_found( &format!( "There is no lambda {written}." ) ) )?;

		let longest = Timestamp::now() + LONGEST_CALL;
		let above = reach.run.as_ref();
		let ends = [ call.deadline , above.map( |above| above.ends ) ];
		let member = self.people.member_of( reach )?;
		let instance = self.people.instance( reach.instance ).ok_or_else( Failure::key_expired )?;
		// Everything up to the answer can take long, and is in nobody's way.
		call.seat.leave();
		let asked = Asked {
			call ,
			reach ,
			lambda: &lambda ,
			called: &name ,
			instance: &instance ,
			member ,
			input ,
			request_id: above.map_or( call.request_id , |above| above.request_id ) ,
			action_id: above.map_or( call.action_id , |above| above.action_id ) ,
			ends: ends.into_iter().flatten().fold( longest , Timestamp::min ) ,
			is_keyed: reach.is_keyed || input.value( "docs" ).is_some() ,
			said: Mutex::default() ,
		};
		let mut tried = 0;
		loop {
			let why = match self.run( &asked ) {
				Ok( result ) => return Ok( result ) ,
				Err( Ended::Before( error ) ) => return Err( error ) ,
				Err( Ended::Failed( failure ) ) => failure ,
			};
			let wait = Duration::from_secs( 1 << tried.min( 6 ) ).min( LONGEST_PAUSE );
			let goes_on =
				tried < lambda.retries && !why.is_refusal() && wait < until( asked.ends );
			if !goes_on || !self.pauses.rest( wait ) {
				return Err( why.into() );
			}
			tried += 1;
			log!( "[lambda] {} {name} runs again, for the {tried}. time" , asked.request_id );
		}
	}

	/// Runs the lambda once.
	fn run( &self , asked: &Asked<'_> ) -> Result<Json , Ended> {
		let Asked { call , reach , lambda , instance , ends , .. } = *asked;
		let ask = Ask {
			what: self.sandboxes.what( lambda ) ,
			who: Who { account: reach.account , instance: reach.instance , way: Way::Pages } ,
			is_owner: asked.member.is_owner() ,
			is_keyed: asked.is_keyed ,
			above: reach.run.as_ref().map( |above| Arc::clone( &above.step ) ) ,
			ends: Instant::now() + until( ends ) ,
		};
		let sandbox = self.sandboxes.take( &ask ).map_err( |why| match why {
			NoSandbox::Busy => Failure::too_busy( AFTER_BUSY ).into() ,
			NoSandbox::Failed => Ended::Failed( Failure::no_sandbox() ) ,
			NoSandbox::TooDeep => Failure::too_deep( self.sandboxes.depth() ).into() ,
			NoSandbox::ChainTooLarge => Failure::no_room_for_nested().into() ,
			NoSandbox::Stopped => Failure::host_failed().into() ,
		} )?;
		// The device can have been removed in between.
		drop( reach.ending.hold().ok_or_else( Failure::key_expired )? );

		let ends = ends.min( Timestamp::now() + lambda.timeout );
		let keyed = self.read_docs( asked )?;
		let run = Run {
			request_id: asked.request_id ,
			action_id: asked.action_id ,
			ends ,
			step: sandbox.step() ,
		};
		let its_reach = reach_of( asked , keyed , run );
		let ending = its_reach.ending.clone();
		// It ends together with this function, and so with the call. The keys of docs end
		// with it.
		let key = self.people.new_call_key( sandbox.id() , its_reach );
		let line = self.write_input( asked , ends , &key.reveal() );
		let limits = Limits { output: self.settings.call_size , time: until( ends ) };
		let telling = self.sandboxes.exits().tell( sandbox.id() , self.tell( asked ) );
		let mut stderr = Stderr::default();
		let mut lines = self.logs.lines( instance , lambda , asked.request_id );
		let outcome = sandbox.call( line , &limits , &mut |bytes| {
			// What a lambda says about docs that only their account can open goes to nobody
			// else.
			if !asked.is_keyed {
				stderr.add( bytes );
				lines.add( bytes );
			}
		} );
		drop( ( key , telling ) );
		instance.locks.release_all( &ending );
		drop( lines );
		let last = stderr.last( &instance.secrets );
		stderr.write( asked.request_id , &instance.secrets );
		let read = answer::read( &outcome , &limits , lambda.needs.is_warm ).map_err( |wrong| {
			if let Some( reason ) = wrong.reason {
				log!( "[lambda] {} {} {reason}" , asked.request_id , lambda.name );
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
		} );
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
		} )
	}

	/// Finds out which end-to-end docs the lambda can open. A page sends their keys, and a
	/// lambda the IDs of some that it can open itself.
	fn read_docs( &self , asked: &Asked<'_> ) -> Result<Option<Keyed>> {
		let Asked { reach , lambda , instance , input , .. } = *asked;
		if reach.run.is_none() {
			let newest = self.people.account_keys( reach.account )?;
			let read = Keyed::read(
				asked.action_id ,
				reach ,
				( lambda , asked.called ) ,
				instance ,
				newest.as_ref() ,
				input ,
			);
			return Ok( read? );
		}
		if input.value( "docs" ).is_none() {
			return Ok( None );
		}
		let keyed = reach.keyed.as_ref().ok_or_else( Failure::no_key_to_pass )?;
		let mut named = HashMap::new();
		for ( name , ids ) in input.object( "docs" )? {
			let Json::List( ids ) = ids else {
				let message = "docs must hold a list of IDs for each collection.";
				return Err( Failure::bad_input( "docs" , message ).into() );
			};
			let collection =
				instance.collections.find( name ).ok_or_else( || Failure::not_listed( name ) )?;
			let mut docs = Vec::new();
			for id in ids {
				let found = match id {
					Json::Text( id ) => doc_of( instance , collection.id , id )? ,
					_ => None ,
				};
				docs.push( found.ok_or_else( Failure::no_key_to_pass )? );
			}
			named.insert( collection.id , docs );
		}
		Ok( Some( keyed.below( lambda , instance , named )? ) )
	}

	/// Writes the one line that a lambda gets.
	fn write_input( &self , asked: &Asked<'_> , ends: Timestamp , key: &str ) -> Zeroizing<Vec<u8>> {
		let context = Json::object( [
			( "lambda" , asked.lambda.name.as_str().into() ) ,
			( "address" , self.settings.address.as_str().into() ) ,
			( "key" , key.into() ) ,
			( "request_id" , asked.request_id.into() ) ,
			( "action_id" , asked.action_id.into() ) ,
			( "deadline" , ends.into() ) ,
			( "caller" , Json::object( asked.member.clone().fields() ) ) ,
			( "instance" , asked.instance.to_json() ) ,
		] );
		let nothing = Json::Object( Default::default() );
		let input = asked.input.value( "input" ).unwrap_or( &nothing );
		Zeroizing::new( format!( "{{\"input\":{input},\"context\":{context}}}\n" ).into_bytes() )
	}
}

/// One call, which can run more than once.
struct Asked<'a> {
	call: &'a Call ,
	reach: &'a Reach ,
	lambda: &'a Arc<Piece> ,
	/// The name that the caller lists it by.
	called: &'a str ,
	instance: &'a Arc<Instance> ,
	member: Member ,
	input: &'a Input ,
	request_id: Uuid ,
	action_id: Uuid ,
	ends: Timestamp ,
	/// Whether anything in it can come from end-to-end docs.
	is_keyed: bool ,
	/// What a check says when it fails.
	said: Mutex<String> ,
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

/// How long it is until then.
fn until( time: Timestamp ) -> Duration {
	Duration::try_from( time.duration_since( Timestamp::now() ) ).unwrap_or_default()
}

/// What a lambda reaches: the collections it lists, and those its caller reached. Where both
/// have one, the wider access counts. The lambdas and secrets are only its own.
fn reach_of( asked: &Asked<'_> , keyed: Option<Keyed> , run: Run ) -> Reach {
	let ( lambda , caller ) = ( asked.lambda , asked.reach );
	let mut collections = caller.collections.clone();
	for ( name , access ) in &lambda.collections {
		let found = collections.entry( name.clone() ).or_insert( *access );
		*found = ( *found ).max( *access );
	}
	Reach {
		instance: caller.instance ,
		account: caller.account ,
		collections ,
		lambdas: lambda.lambdas.clone() ,
		piece: lambda.id ,
		name: lambda.name.clone() ,
		repo: lambda.repo.clone() ,
		trial: caller.trial.clone() ,
		secrets: lambda.secrets.clone() ,
		run: Some( run ) ,
		is_keyed: asked.is_keyed ,
		keyed: keyed.map( Arc::new ) ,
		ending: caller.ending.below() ,
	}
}

/// The start of what a lambda writes on stderr.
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

	/// The last line of it.
	fn last( &self , secrets: &Secrets ) -> Option<String> {
		let text = secrets.hide( &String::from_utf8_lossy( &self.kept ) );
		let line = text.lines().rev().find( |line| !line.trim().is_empty() )?;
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
