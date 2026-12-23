//! A call of a lambda, from the page that asks for it to the answer.

mod answer;
mod keyed;
#[ cfg( test ) ]
mod tests;

use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::{ Duration , Instant };

use anyhow::Result;
use jiff::Timestamp;
use zeroize::Zeroizing;

pub use self::keyed::Keyed;
use crate::apps::Apps;
use crate::encryption::Uuid;
use crate::json::Json;
use crate::log;
use crate::people::{ Instance , Member , People };
use crate::pieces::{ LONGEST_CALL , Piece , PieceKind , full_name };
use crate::runner::Limits;
use crate::sandboxes::{ Ask , NoSandbox , Sandboxes , Way , Who };
use crate::wire::{ Call , Failure , Input , Kind , Reach , Registry , Verb };

/// How much of a call's stderr reaches the log: this many bytes and lines.
const MOST_STDERR: usize = 64_000;
const MOST_LINES: usize = 1000;

/// When to try again if too much runs.
const AFTER_BUSY: Duration = Duration::from_secs( 2 );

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
}

impl Lambdas {
	#[ must_use ]
	pub fn new(
		settings: Settings ,
		people: Arc<People> ,
		apps: Arc<Apps> ,
		sandboxes: Arc<Sandboxes> ,
	) -> Self {
		Self { settings , people , apps , sandboxes }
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
		let member = self.people.member_of( reach )?;
		// Everything up to the answer can take long, and is in nobody's way.
		call.seat.leave();
		let ask = Ask {
			lambda: lambda.id ,
			who: Who { account: reach.account , instance: reach.instance , way: Way::Pages } ,
			is_owner: member.is_owner() ,
			is_keyed: input.value( "docs" ).is_some() ,
			ends: Instant::now() + until( ends ) ,
		};
		let sandbox = self.sandboxes.take( &ask ).map_err( |why| match why {
			NoSandbox::Busy => Failure::too_busy( AFTER_BUSY ) ,
			NoSandbox::Failed => Failure::no_sandbox() ,
			NoSandbox::Stopped => Failure::host_failed() ,
		} )?;
		// The device can have been removed in between.
		drop( reach.ending.hold().ok_or_else( Failure::key_expired )? );

		let ends = ends.min( Timestamp::now() + lambda.timeout );
		let instance = self.people.instance( reach.instance ).ok_or_else( Failure::key_expired )?;
		let newest = self.people.account_keys( reach.account )?;
		let keyed =
			Keyed::read( call.action_id , reach , lambda , &instance , newest.as_ref() , input )?;
		let is_keyed = keyed.is_some();
		// It ends together with this function, and so with the call. The keys of docs end
		// with it.
		let key = self.people.new_call_key( sandbox.id() , reach_of( lambda , reach , keyed ) );
		let line = self.write_input( call , member , &instance , lambda , input , ends , &key.reveal() );
		let limits = Limits { output: self.settings.call_size , time: until( ends ) };
		let mut stderr = Stderr::default();
		let outcome = sandbox.call( line , &limits , &mut |bytes| {
			// What a lambda says about docs that only their account can open goes to nobody
			// else.
			if !is_keyed {
				stderr.add( bytes );
			}
		} );
		drop( key );
		stderr.write( call.request_id );
		let read = answer::read( &outcome , &limits , lambda.needs.is_warm ).map_err( |wrong| {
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

	/// Writes the one line that a lambda gets.
	#[ allow( clippy::too_many_arguments , reason = "all of them are in the line" ) ]
	fn write_input(
		&self ,
		call: &Call ,
		member: Member ,
		instance: &Instance ,
		lambda: &Piece ,
		input: &Input ,
		ends: Timestamp ,
		key: &str ,
	) -> Zeroizing<Vec<u8>> {
		let context = Json::object( [
			( "lambda" , lambda.name.as_str().into() ) ,
			( "address" , self.settings.address.as_str().into() ) ,
			( "key" , key.into() ) ,
			( "request_id" , call.request_id.into() ) ,
			( "action_id" , call.action_id.into() ) ,
			( "deadline" , ends.into() ) ,
			( "caller" , Json::object( member.fields() ) ) ,
			( "instance" , instance.to_json() ) ,
		] );
		let nothing = Json::Object( Default::default() );
		let input = input.value( "input" ).unwrap_or( &nothing );
		Zeroizing::new( format!( "{{\"input\":{input},\"context\":{context}}}\n" ).into_bytes() )
	}
}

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

	/// Copies it to the log, each line with the request's ID in front, so that none can pass
	/// for a line of the host.
	fn write( &self , id: Uuid ) {
		let text = String::from_utf8_lossy( &self.kept );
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
