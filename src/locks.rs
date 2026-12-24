//! Locks for lambdas that work on the same thing. They are in memory, because no call outlives
//! the host. Each time one is taken it gets a number, and a doc write that carries the number is
//! refused if someone else has taken the lock since.

use std::collections::HashMap;
use std::sync::{ Arc , Condvar , Mutex , MutexGuard , PoisonError };
use std::time::{ Duration , Instant };

use anyhow::Result;
use jiff::Timestamp;

use crate::docs::collection;
use crate::encryption::Uuid;
use crate::json::Json;
use crate::keys::Ending;
use crate::people::{ Instance , People };
use crate::store::{ Database , LOCK_NUMBERS };
use crate::wire::{ Access , Call , Failure , Input , Kind , Reach , Registry , Verb };

/// The one record in its bucket: a number that no lock has had yet.
const NEXT: &[ u8 ] = b"next";

/// So many numbers are saved as used at once, so that taking a lock rarely waits for the disk.
const AT_ONCE: u64 = 1000;

/// The longest name of a lock, in bytes.
const LONGEST_NAME: usize = 200;

/// How many calls can wait for a lock at the same time, in one instance. Each has a thread.
pub const MOST_WAITING: usize = 100;

/// How often one that waits looks whether its own call still goes on.
const LOOK: Duration = Duration::from_millis( 500 );

/// The locks of one instance.
#[ derive( Debug , Default ) ]
pub struct Locks {
	state: Mutex<State> ,
	changed: Condvar ,
}

/// The collection, the account and the name. Each account has docs of its own, so nobody waits for
/// another one.
type Place = ( Uuid , Uuid , String );

#[ derive( Debug , Default ) ]
struct State {
	/// Whoever took each one last, also if it is free again, for as long as their call runs.
	taken: HashMap<Place , Taken> ,
	/// Those that wait, the first one first.
	waiting: Vec<( u64 , Place )> ,
	next_waiting: u64 ,
	next: u64 ,
	/// From here on, numbers are not saved as used yet.
	end: u64 ,
}

#[ derive( Debug ) ]
struct Taken {
	number: u64 ,
	/// None once it was given back.
	until: Option<Instant> ,
	by: Ending ,
}

impl Taken {
	fn is_free( &self ) -> bool {
		self.until.is_none_or( |until| until <= Instant::now() ) || self.by.is_over()
	}
}

/// Keeps every lock with whoever has it until this goes.
pub struct Still<'a>( #[ allow( dead_code , reason = "it is only held" ) ] MutexGuard<'a , State> );

impl Locks {
	/// Takes a lock, and waits this long for it. There is no number if it is not free in time.
	///
	/// # Errors
	///
	/// Those of the disk, or if too many wait.
	fn take(
		&self ,
		database: &Database ,
		place: &Place ,
		by: &Ending ,
		last: Duration ,
		wait: Duration ,
	) -> Result<Option<u64>> {
		let ends = Instant::now() + wait;
		let mut state = self.lock();
		if state.waiting.len() >= MOST_WAITING {
			return Err( Failure::too_busy( Duration::from_secs( 1 ) ).into() );
		}
		let own = state.next_waiting;
		state.next_waiting += 1;
		state.waiting.push( ( own , place.clone() ) );
		let done = loop {
			let first = state.waiting.iter().find( |( _ , other )| other == place );
			let is_next = first.is_some_and( |( first , _ )| *first == own );
			if by.is_over() {
				break Err( Failure::key_expired().into() );
			}
			if is_next && state.taken.get( place ).is_none_or( Taken::is_free ) {
				if state.next == state.end {
					drop( state );
					// Not while the locks are held: whoever saves docs waits for them then.
					let saved = save_numbers( database );
					state = self.lock();
					match saved {
						Ok( start ) if start >= state.end => {
							( state.next , state.end ) = ( start , start + AT_ONCE );
						}
						Ok( _ ) => {}
						Err( error ) => break Err( error ) ,
					}
					continue;
				}
				let number = state.next;
				state.next += 1;
				let taken =
					Taken { number , until: Some( Instant::now() + last ) , by: by.clone() };
				state.taken.insert( place.clone() , taken );
				break Ok( Some( number ) );
			}
			let now = Instant::now();
			if now >= ends {
				break Ok( None );
			}
			let free = state.taken.get( place ).and_then( |taken| taken.until );
			let look = free.map_or( LOOK , |free| free.saturating_duration_since( now ).min( LOOK ) );
			let look = look.max( Duration::from_millis( 1 ) ).min( ends - now );
			state = self
				.changed
				.wait_timeout( state , look )
				.unwrap_or_else( PoisonError::into_inner )
				.0;
		};
		state.waiting.retain( |( other , _ )| *other != own );
		drop( state );
		self.changed.notify_all();
		done
	}

	/// Makes a lock last this long from now. It fails if someone else took it since.
	fn renew( &self , number: u64 , by: &Ending , last: Duration ) -> bool {
		let mut state = self.lock();
		let own = state.taken.values_mut().find( |one| one.number == number && one.by.is_same( by ) );
		let Some( own ) = own.filter( |own| own.until.is_some() ) else { return false };
		own.until = Some( Instant::now() + last );
		true
	}

	/// Gives a lock back. The answer is whether it was still there.
	fn release( &self , number: u64 , by: &Ending ) -> bool {
		let mut state = self.lock();
		let own = state.taken.values_mut().find( |one| one.number == number && one.by.is_same( by ) );
		let had = own.and_then( |own| own.until.take() ).is_some();
		drop( state );
		self.changed.notify_all();
		had
	}

	/// Gives back everything that a call has, because it is over.
	pub fn release_all( &self , by: &Ending ) {
		self.lock().taken.retain( |_ , one| !one.by.is_same( by ) );
		self.changed.notify_all();
	}

	/// Checks that nobody else has taken these locks since, and keeps it so until what this
	/// gives goes. One that has run out is good for as long as nobody else has it.
	///
	/// # Errors
	///
	/// `lock_lost`
	pub fn check( &self , numbers: &[ u64 ] ) -> Result<Option<Still<'_>> , Failure> {
		if numbers.is_empty() {
			return Ok( None );
		}
		let state = self.lock();
		for number in numbers {
			if !state.taken.values().any( |one| one.number == *number ) {
				return Err( Failure::lock_lost( *number ) );
			}
		}
		Ok( Some( Still( state ) ) )
	}

	fn lock( &self ) -> MutexGuard<'_ , State> {
		// The lists are right after each step.
		self.state.lock().unwrap_or_else( PoisonError::into_inner )
	}
}

/// Saves that the next numbers are used, and gives the first of them.
fn save_numbers( database: &Database ) -> Result<u64> {
	database.update( |tx| {
		let start = tx.get::<u64>( LOCK_NUMBERS , NEXT )?.unwrap_or( 1 );
		tx.put( LOCK_NUMBERS , NEXT , &( start + AT_ONCE ) )?;
		Ok( start )
	} )
}

/// The `locks.*` verbs.
pub struct LockVerbs {
	pub people: Arc<People> ,
	/// How long a lock lasts that is not renewed.
	pub last: Duration ,
}

impl LockVerbs {
	/// Adds them.
	pub fn register( self , registry: &mut Registry ) {
		let all = Arc::new( self );
		type Work = fn( &LockVerbs , &Call , &Reach , &Instance , &Input ) -> Result<Json>;
		let verbs: [ ( &'static str , Work ); 3 ] = [
			( "locks.take" , LockVerbs::take ) ,
			( "locks.renew" , LockVerbs::renew ) ,
			( "locks.release" , LockVerbs::release ) ,
		];
		for ( name , work ) in verbs {
			let all = Arc::clone( &all );
			let verb =
				Verb { name , callers: &[ Kind::Lambda ] , changes: true , before_setup: false };
			registry.add( verb , move |call , input| {
				let reach = call.reach()?;
				let instance = all.people.instance( reach.instance );
				work( &all , call , reach , &*instance.ok_or_else( Failure::key_expired )? , input )
			} );
		}
	}

	fn take(
		&self ,
		call: &Call ,
		reach: &Reach ,
		instance: &Instance ,
		input: &Input ,
	) -> Result<Json> {
		let name = input.text( "name" )?;
		if name.is_empty() || name.len() > LONGEST_NAME {
			let message = format!( "name must have 1 to {LONGEST_NAME} bytes." );
			return Err( Failure::bad_input( "name" , &message ).into() );
		}
		let found = collection( reach , instance , input , Access::Write )?;
		let wait = Duration::from_secs( input.optional_number( "wait" )?.unwrap_or( 0 ) );
		let ends = [ call.deadline , reach.run.as_ref().map( |run| run.ends ) ];
		let left = ends.into_iter().flatten().min().map_or( Duration::MAX , |ends| {
			Duration::try_from( ends.duration_since( Timestamp::now() ) ).unwrap_or_default()
		} );
		// It can take long, and is in nobody's way.
		call.seat.leave();
		let place = ( found.id , reach.account , name.to_owned() );
		let wait = wait.min( left ).min( crate::pieces::LONGEST_CALL );
		let number =
			instance.locks.take( &instance.database , &place , &reach.ending , self.last , wait )?;
		let number = number.ok_or_else( || Failure::lock_taken( name ) )?;
		Ok( Json::object( [ ( "number" , number.into() ) , ( "lasts" , self.last.as_secs().into() ) ] ) )
	}

	fn renew( &self , _: &Call , reach: &Reach , instance: &Instance , input: &Input ) -> Result<Json> {
		let number = read_number( input )?;
		if !instance.locks.renew( number , &reach.ending , self.last ) {
			return Err( Failure::lock_lost( number ).into() );
		}
		Ok( Json::object( [ ( "number" , number.into() ) , ( "lasts" , self.last.as_secs().into() ) ] ) )
	}

	fn release(
		&self ,
		_: &Call ,
		reach: &Reach ,
		instance: &Instance ,
		input: &Input ,
	) -> Result<Json> {
		let released = instance.locks.release( read_number( input )? , &reach.ending );
		Ok( Json::object( [ ( "released" , released.into() ) ] ) )
	}
}

fn read_number( input: &Input ) -> Result<u64 , Failure> {
	let number = input.optional_number( "number" )?;
	number.ok_or_else( || Failure::bad_input( "number" , "number must be the number of a lock." ) )
}
