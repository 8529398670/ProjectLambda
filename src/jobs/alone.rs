//! Jobs that no page or lambda asks for: those of schedules and triggers, and what is called once
//! another job has ended.

use std::sync::{ Arc , Mutex , PoisonError };

use anyhow::Result;
use jiff::Timestamp;

use super::record::{ Callback , From , Record , State , save };
use super::{ Data , Job , Jobs , Live };
use crate::actions::About;
use crate::api_keys;
use crate::disk::Stage;
use crate::encryption::Uuid;
use crate::hooks;
use crate::json::{ Json , Object };
use crate::lambdas::Found;
use crate::log;
use crate::people::Instance;
use crate::schedules::Alone;
use crate::store::WriteTx;
use crate::wire::{ Call , Failure , Input , Reach };

/// A job to be, with everything that a request would say.
pub( crate ) struct Start<'a> {
	pub instance: &'a Arc<Instance> ,
	pub account: Uuid ,
	pub app: Uuid ,
	pub page: Uuid ,
	/// The full name of the lambda.
	pub lambda: &'a str ,
	pub from: From ,
	pub input: String ,
	pub depth: usize ,
	pub key: Option<Uuid> ,
	pub alone: Option<Alone> ,
	pub is_tight: bool ,
	/// Whether nothing of what its lambda does is kept.
	pub is_quiet: bool ,
	/// The action that it is, and what its changes are a part of.
	pub action: Uuid ,
	pub within: About ,
}

/// One that only has to be saved. Whoever does that puts it in the line after.
pub( crate ) struct Prepared {
	job: Arc<Job> ,
	input: String ,
}

impl Prepared {
	pub fn id( &self ) -> Uuid {
		self.job.live.id
	}

	/// Saves it together with whatever led to it.
	pub fn save( &self , tx: &WriteTx ) -> Result<()> {
		save( tx , self.id() , &self.job.lock() )?;
		Data::Input.save( tx , self.id() , &self.input )
	}
}

impl Jobs {
	/// Makes one that can be saved.
	///
	/// # Errors
	///
	/// `not_found` if there is no such lambda, and those of the disk.
	pub( crate ) fn prepare( &self , start: Start<'_> ) -> Result<Prepared> {
		if start.input.len() as u64 > self.settings.space.left_in( Stage::Low )? {
			return Err( Failure::out_of_space().into() );
		}
		self.prepare_in( start )
	}

	/// The same however little room there is, for what follows something that ran already. It is saved
	/// together with the end of that, once there is room.
	fn prepare_in( &self , start: Start<'_> ) -> Result<Prepared> {
		let Start { instance , account , input , .. } = start;
		let found = self.lambdas.find_live( start.lambda )?;
		let limits = self.people.limits_of( account )?;
		let record = Record {
			lambda: found.called ,
			lambda_id: found.lambda.id ,
			account ,
			from: start.from ,
			page: start.page ,
			action: start.action ,
			app: start.app ,
			within: start.within ,
			depth: start.depth ,
			about: Vec::new() ,
			is_keyed: false ,
			state: State::Waiting ,
			created_at: Timestamp::now() ,
			started_at: None ,
			ended_at: None ,
			tries: 0 ,
			crashes: 0 ,
			is_first: false ,
			kept_until: None ,
			size: input.len() as u64 ,
			code: None ,
			key: start.key ,
			alone: start.alone ,
			is_tight: start.is_tight ,
			is_quiet: start.is_quiet ,
			into: None ,
			callback: None ,
		};
		let job = Job {
			live: Live::new( Uuid::random() , start.depth , 0 , Json::Null ) ,
			instance: Arc::clone( instance ) ,
			account ,
			record: Mutex::new( record ) ,
			opener: None ,
			keyed: None ,
			input: None ,
			is_owner: limits.is_none() ,
			most_running: limits.unwrap_or_default().running ,
			memory: self.lambdas.memory_of( &found.lambda ) ,
			missed: Mutex::default() ,
		};
		Ok( Prepared { job: Arc::new( job ) , input } )
	}

	/// Runs one at once that is no job, for somebody who waits for what it gives.
	///
	/// # Errors
	///
	/// As `prepare`, and those of the lambda.
	pub( crate ) fn call_alone( &self , start: Start<'_> , ends: Timestamp ) -> Result<Json> {
		let found = self.lambdas.find_live( start.lambda )?;
		let ( instance , within ) = ( Arc::clone( start.instance ) , start.within.clone() );
		let Prepared { job , input } = self.prepare( start )?;
		let record = job.lock().clone();
		let input = Json::parse( input.as_bytes() ).map_err( |_| Failure::host_failed() )?;
		let input = Input::from( Object::from( [ ( "input".to_owned() , input ) ] ) );
		let mut reach = record.reach( instance.id , None , None );
		if let Some( key ) = record.key {
			// It ends with the webhook, also while it waits for a sandbox.
			reach.ending = self.people.ending_of( key , &reach );
			if !self.key_counts( &instance , &record )? {
				return Err( Failure::key_ended().into() );
			}
		}
		let reach = Arc::new( reach );
		let call = Call {
			about: within ,
			action_id: record.action ,
			deadline: Some( ends ) ,
			..Call::by_host( reach )
		};
		self.lambdas.call( &call , &input , &found )
	}

	/// Whether an account can have one more that waits.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub( crate ) fn has_room( &self , account: Uuid ) -> Result<bool> {
		let failed = match self.check_room( account ) {
			Ok( () ) => return Ok( true ) ,
			Err( failed ) => failed ,
		};
		if failed.downcast_ref::<Failure>().is_some() { Ok( false ) } else { Err( failed ) }
	}

	/// Fails if it cannot.
	pub( crate ) fn check_room( &self , account: Uuid ) -> Result<()> {
		let limits = self.people.limits_of( account )?;
		let ( is_owner , most ) = ( limits.is_none() , limits.unwrap_or_default().queue );
		Ok( self.check_queue( account , is_owner , most )? )
	}

	/// Finds a lambda that a caller can call.
	pub( crate ) fn find_lambda( &self , reach: &Reach , input: &Input ) -> Result<Found> {
		self.lambdas.find( reach , input )
	}

	/// Finds the live version of a lambda by its full name.
	pub( crate ) fn find_live( &self , name: &str ) -> Result<Found , Failure> {
		self.lambdas.find_live( name )
	}

	/// Puts one in the line that is saved.
	pub( crate ) fn enter( self: &Arc<Self> , prepared: Prepared ) {
		let record = prepared.job.lock().clone();
		log!( "[job] {} {} is started by {}" , prepared.id() , record.lambda , record.from.name );
		self.add( prepared.job );
		self.run_next();
	}

	/// How many with this key wait or run.
	pub( crate ) fn going( &self , key: Uuid ) -> usize {
		let queue = self.lock();
		let all = queue.waiting.iter().chain( &queue.running );
		all.filter( |job| job.lock().key == Some( key ) ).count()
	}

	/// Says what is told of each job that a schedule or trigger started, once it has ended. Only
	/// the first counts.
	pub( crate ) fn when_closed(
		&self ,
		work: impl Fn( &Arc<Instance> , &Record , Uuid ) + Send + Sync + 'static ,
	) {
		let _ = self.when_closed.set( Box::new( work ) );
		// Those that the host gave up when it started.
		let early = std::mem::take(
			&mut *self.closed_early.lock().unwrap_or_else( PoisonError::into_inner ) ,
		);
		for ( instance , record , id ) in early {
			self.tell_closed( &instance , &record , id );
		}
	}

	/// Whether the API key or the webhook that a job goes back to is still good. Most have none.
	pub( super ) fn key_counts( &self , instance: &Instance , record: &Record ) -> Result<bool> {
		// Its lambda can have started this one after the webhook was removed.
		if let Some( hook ) = record.alone.filter( |alone| alone.is_hook ) {
			let whose = ( record.account , record.app );
			return hooks::incoming::still_lets(
				instance ,
				hook.id ,
				whose ,
				&record.from.reached() ,
			);
		}
		// The run of a schedule has that one as its key.
		let key = record.alone.map_or( record.key , |alone| alone.by );
		let Some( key ) = key else { return Ok( true ) };
		let now = self.people.time();
		let database = self.people.database();
		database.view( |tx| api_keys::is_good_for( tx , key , record.account , now ) )
	}

	/// What has to be called now that a job has ended. An outgoing webhook only has to be saved.
	pub( super ) fn next_of(
		&self ,
		instance: &Arc<Instance> ,
		( id , record ): ( Uuid , &Record ) ,
		result: &Result<Json , Failure> ,
	) -> Option<Next> {
		let callback = record.callback.as_ref()?;
		if instance.removed().is_some() {
			return None;
		}
		// After a fault of the disk, the database is open again the second time.
		match self.key_counts( instance , record ).or_else( |_| self.key_counts( instance , record ) ) {
			Ok( true ) => {}
			Ok( false ) => {
				log!( "[job] {id} calls nothing back, because its API key has ended" );
				return None;
			}
			// Before a lambda runs, this is looked at again.
			Err( _ ) if matches!( callback , Callback::Lambda( _ ) ) => {}
			Err( error ) => {
				log!( "[error] {id} calls nothing back: {error:#}" );
				return None;
			}
		}
		let mut told = vec![
			( "job" , id.into() ) ,
			( "lambda" , Json::from( record.lambda.as_str() ) ) ,
			( "state" , record.state.name().into() ) ,
		];
		// What came out of a private job is for its account alone.
		if !record.is_private() {
			match result {
				Ok( result ) => told.push( ( "result" , result.clone() ) ) ,
				Err( failure ) => told.push( ( "error" , failure.to_json() ) ) ,
			}
		}
		let told = Json::object( told );
		let name = match callback {
			Callback::Webhook( name ) => {
				let body = hooks::body_of( "job.ended" , record.ended_at , &told );
				return Some( Next::Webhook( name.clone() , body ) );
			}
			Callback::Lambda( name ) => name ,
		};
		if record.depth + 1 >= self.lambdas.depth() {
			log!( "[job] {id} calls nothing back, because too many called one another" );
			return None;
		}
		let start = || Start {
			instance ,
			account: record.account ,
			app: record.app ,
			page: record.page ,
			lambda: name ,
			from: record.from.clone() ,
			input: told.to_string() ,
			depth: record.depth + 1 ,
			key: record.key ,
			alone: record.alone ,
			is_tight: record.is_tight ,
			is_quiet: record.is_quiet ,
			action: record.action ,
			within: record.within.clone() ,
		};
		let mut prepared = self.prepare_in( start() );
		if prepared.as_ref().is_err_and( |error| error.downcast_ref::<Failure>().is_none() ) {
			prepared = self.prepare_in( start() );
		}
		match prepared {
			Ok( prepared ) => Some( Next::Job( prepared ) ) ,
			Err( error ) => {
				log!( "[job] {id} calls nothing back: {error:#}" );
				None
			}
		}
	}
}

/// What follows a job.
pub( super ) enum Next {
	Job( Prepared ) ,
	/// The name of the webhook and the body.
	Webhook( String , String ) ,
}

impl Next {
	pub fn save( &self , tx: &WriteTx ) -> Result<()> {
		match self {
			Self::Job( prepared ) => prepared.save( tx ) ,
			Self::Webhook( name , body ) => hooks::leave( tx , name , body , Timestamp::now() ) ,
		}
	}
}
