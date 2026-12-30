//! Requests with an idempotency key. The host does each of them once, and gives a repeat the
//! same result. Changes to docs save it in their own transaction, so there is no moment between
//! the two.
//!
//! What still runs is only in memory: if the host stops, it did not finish, and a repeat runs
//! again. So is everything about a call that has the keys of docs, apart from the docs it
//! changed.

use std::collections::{ HashMap , VecDeque };
use std::sync::atomic::{ AtomicBool , Ordering };
use std::sync::{ Arc , Mutex , MutexGuard , PoisonError };
use std::time::{ Duration , Instant };

use anyhow::{ Context as _ , Result };
use jiff::Timestamp;
use serde::{ Deserialize , Serialize };

use crate::disk::{ Space , Stage };
use crate::encryption::{ Uuid , hash_request };
use crate::json::{ Json , Object , write_object };
use crate::log;
use crate::people::{ Instance , People };
use crate::room::{ Held , Share };
use crate::store::{ RETRY_KEYS , RETRY_TIMES , WriteTx };
use crate::wire::{ Failure , Input , Reach };

/// The longest key, in bytes.
const LONGEST_KEY: usize = 200;

/// How much of what is only in memory is kept, in bytes, and for how long.
const MOST_IN_MEMORY: usize = 64 * 1024 * 1024;
const IN_MEMORY: Duration = Duration::from_secs( 10 * 60 );

/// About what each takes besides its result, in bytes.
const AROUND: usize = 500;

/// The largest result that is kept on the disk. A larger one is only in memory.
const MOST_ON_DISK: usize = 64 * 1024;

/// How many old ones go each time a new one is saved.
const GONE_AT_ONCE: usize = 10;

/// Stands for one key of one page or lambda, for one account.
type Place = [ u8; 32 ];

#[ derive( Clone ) ]
pub struct Settings {
	/// How long a result is kept at least.
	pub keep: Duration ,
	pub space: Space ,
}

/// The results of requests with a key.
pub struct Retries {
	settings: Settings ,
	people: Arc<People> ,
	state: Mutex<State> ,
}

#[ derive( Default ) ]
struct State {
	/// The hashes of the requests that run.
	running: HashMap<Place , Place> ,
	memory: HashMap<Place , InMemory> ,
	/// The oldest first.
	order: VecDeque<( Instant , Place )> ,
	size: usize ,
}

struct InMemory {
	hash: Place ,
	/// None if the result is in the database.
	result: Option<Result<Json , Failure>> ,
	is_job: bool ,
	size: usize ,
}

/// What the database has of one.
#[ derive( Serialize , Deserialize ) ]
struct Record {
	/// None if it would say something about end-to-end docs.
	hash: Option<Place> ,
	result: Saved ,
}

#[ derive( Serialize , Deserialize ) ]
enum Saved {
	/// As JSON.
	Done( String ) ,
	/// It began this job.
	Job( Uuid ) ,
	/// An error that a lambda gave itself.
	Refused { status: u16 , code: String , message: String , details: String } ,
}

/// What to do with a request that has a key.
pub enum Repeat {
	/// It is the first one.
	No( Retry ) ,
	/// It was done before, with this result.
	Done { result: Result<Json , Failure> , held: Held , is_job: bool } ,
}

/// A request that runs, and whose result is kept.
pub struct Retry {
	all: Arc<Retries> ,
	instance: Arc<Instance> ,
	place: Place ,
	hash: Place ,
	/// Whether anything in it can come from end-to-end docs.
	is_keyed: bool ,
	is_saved: AtomicBool ,
}

impl std::fmt::Debug for Retry {
	fn fmt( &self , out: &mut std::fmt::Formatter<'_> ) -> std::fmt::Result {
		out.write_str( "[retry]" )
	}
}

impl Retries {
	#[ must_use ]
	pub fn new( settings: Settings , people: Arc<People> ) -> Self {
		Self { settings , people , state: Mutex::default() }
	}

	/// Looks whether a request was made before.
	///
	/// # Errors
	///
	/// If it still runs, or the key was used for something else. And those of the disk.
	pub fn begin(
		self: &Arc<Self> ,
		reach: &Reach ,
		verb: &str ,
		key: &str ,
		input: &Input ,
	) -> Result<Repeat> {
		if key.is_empty() || key.len() > LONGEST_KEY {
			let message = format!( "idempotency_key must have 1 to {LONGEST_KEY} bytes." );
			return Err( Failure::bad_request( &message ).into() );
		}
		let instance = self.people.instance( reach.instance ).ok_or_else( Failure::key_expired )?;
		let is_call = verb.starts_with( "lambdas." );
		let is_keyed = reach.is_keyed || is_call && input.value( "docs" ).is_some();
		// The permit of a keyed call is a new one each time. What came out of one never goes to a
		// call without keys, whose result the host saves readable.
		let sent = input.text_without( if is_call { &[ "docs" , "about" ] } else { &[] } );
		let hashes = &instance.keys.requests;
		let ids = place_of( reach );
		let place = hash_request( hashes , "key" , &[ &ids , key.as_bytes() ] );
		let kind: &[ u8 ] = if is_keyed { b"\0keyed\0" } else { b"\0" };
		let hash = hash_request( hashes , "request" , &[ verb.as_bytes() , kind , sent.as_bytes() ] );
		let retry = {
			let mut state = self.lock();
			if let Some( other ) = state.running.get( &place ) {
				let same = *other == hash;
				let failure =
					if same { Failure::still_running() } else { Failure::other_request() };
				return Err( failure.into() );
			}
			state.drop_old();
			if let Some( kept ) = state.memory.get( &place ) {
				if kept.hash != hash {
					return Err( Failure::other_request().into() );
				}
				if let Some( result ) = &kept.result {
					let ( result , held ) = ( result.clone() , Held::of( Share::Answers ) );
					return Ok( Repeat::Done { result , held , is_job: kept.is_job } );
				}
			}
			state.running.insert( place , hash );
			Retry {
				all: Arc::clone( self ) ,
				instance: Arc::clone( &instance ) ,
				place ,
				hash ,
				is_keyed ,
				is_saved: AtomicBool::new( false ) ,
			}
		};
		let record = instance.database.view( |tx| tx.get::<Record>( RETRY_KEYS , &place ) )?;
		let Some( record ) = record else { return Ok( Repeat::No( retry ) ) };
		// One without a hash was keyed.
		if record.hash.map_or( !is_keyed , |other| other != hash ) {
			return Err( Failure::other_request().into() );
		}
		let is_job = matches!( record.result , Saved::Job( _ ) );
		let ( result , held ) = record.result.open()?;
		Ok( Repeat::Done { result , held , is_job } )
	}

	/// Whether a result can go to the disk. The last of the room is for docs.
	fn has_room( &self , size: usize ) -> bool {
		size <= MOST_ON_DISK
			&& self.settings.space.stage().is_ok_and( |stage| stage > Stage::OnlyDocs )
	}

	fn lock( &self ) -> MutexGuard<'_ , State> {
		// A panic cannot leave the lists half changed.
		self.state.lock().unwrap_or_else( PoisonError::into_inner )
	}
}

/// Whose key it is. What a lambda reaches depends on who called it, so what it got for one that
/// reaches more must not go to another.
fn place_of( reach: &Reach ) -> Vec<u8> {
	let mut ids = [ reach.account.as_bytes() , reach.piece.as_bytes() ].concat();
	if reach.key.is_some() || reach.alone.is_some() || reach.run.is_some() {
		let alone = reach.alone.as_ref().map( |alone| ( alone.id , alone.right , alone.by ) );
		let who = ( reach.app , reach.key , alone );
		let what = ( &reach.collections , &reach.lambdas , &reach.accounts , &reach.secrets );
		ids.extend( format!( "{who:?}{what:?}" ).into_bytes() );
	}
	ids
}

impl State {
	fn drop_old( &mut self ) {
		while let Some( ( at , place ) ) = self.order.front().copied() {
			if at.elapsed() < IN_MEMORY && self.size <= MOST_IN_MEMORY {
				break;
			}
			self.order.pop_front();
			if let Some( gone ) = self.memory.remove( &place ) {
				self.size -= gone.size;
			}
		}
	}

	fn keep( &mut self , place: Place , one: InMemory ) {
		self.size += one.size;
		self.order.push_back( ( Instant::now() , place ) );
		if let Some( old ) = self.memory.insert( place , one ) {
			self.size -= old.size;
		}
		self.drop_old();
	}
}

impl Saved {
	fn of( result: &Result<Json , Failure> ) -> Self {
		match result {
			Ok( result ) => Self::Done( result.to_string() ) ,
			Err( failure ) => Self::Refused {
				status: failure.status ,
				code: failure.code.to_string() ,
				message: failure.message.clone() ,
				details: write_object( &failure.details ) ,
			} ,
		}
	}

	fn size( &self ) -> usize {
		match self {
			Self::Done( text ) => text.len() ,
			Self::Job( _ ) => 0 ,
			Self::Refused { message , details , .. } => message.len() + details.len() ,
		}
	}

	fn open( self ) -> Result<( Result<Json , Failure> , Held )> {
		let read = |text: &str| {
			Json::parse_request( text.as_bytes() , Held::of( Share::Answers ) )
				.map_err( |_| Failure::no_room() )
		};
		match self {
			Self::Done( text ) => {
				let ( result , held ) = read( &text )?;
				Ok( ( Ok( result ) , held ) )
			}
			Self::Job( id ) => Ok( ( Ok( id.into() ) , Held::of( Share::Answers ) ) ) ,
			Self::Refused { status , code , message , details } => {
				let ( details , held ) = read( &details )?;
				let details = match details {
					Json::Object( details ) => details ,
					_ => Object::new() ,
				};
				Ok( ( Err( Failure::by_lambda( status , code , message , details ) ) , held ) )
			}
		}
	}
}

impl Retry {
	/// Whether anything in its result can come from end-to-end docs.
	#[ must_use ]
	pub fn is_keyed( &self ) -> bool {
		self.is_keyed
	}

	/// Saves the result together with the change that it is of.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn save_with( &self , tx: &WriteTx , result: &Json ) -> Result<()> {
		// It names docs, which the host knows anyway. The hash is of what was in them.
		self.put( tx , Saved::Done( result.to_string() ) )?;
		self.is_saved.store( true , Ordering::Relaxed );
		Ok( () )
	}

	/// Saves that the request began a job, together with the job.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn save_job( &self , tx: &WriteTx , id: Uuid ) -> Result<()> {
		self.put( tx , Saved::Job( id ) )?;
		self.is_saved.store( true , Ordering::Relaxed );
		Ok( () )
	}

	fn put( &self , tx: &WriteTx , result: Saved ) -> Result<()> {
		let now = Timestamp::now().as_millisecond();
		let place_of = |at: i64| at.max( 0 ).to_be_bytes();
		let hash = ( !self.is_keyed ).then_some( self.hash );
		tx.put( RETRY_KEYS , &self.place , &Record { hash , result } )?;
		tx.put( RETRY_TIMES , &[ &place_of( now )[ .. ] , &self.place ].concat() , &() )?;
		let keep = i64::try_from( self.all.settings.keep.as_millis() ).unwrap_or( i64::MAX );
		let oldest = place_of( now.saturating_sub( keep ) );
		for ( time , () ) in tx.list::<()>( RETRY_TIMES , &[] , None , GONE_AT_ONCE )? {
			let ( at , place ) = time.split_at_checked( 8 ).context( "the time of a retry key" )?;
			if at >= &oldest[ .. ] {
				break;
			}
			tx.delete( RETRY_KEYS , place )?;
			tx.delete( RETRY_TIMES , &time )?;
		}
		Ok( () )
	}

	/// Keeps what came out of it, unless a repeat should run again: after a fault, nothing
	/// says that it would fail the next time too.
	pub fn finish( self , result: &Result<Json , Failure> , is_job: bool ) {
		let kept = match result {
			Ok( _ ) => true ,
			Err( failure ) => failure.is_refusal() ,
		};
		if !kept {
			return;
		}
		let is_saved = self.is_saved.load( Ordering::Relaxed );
		if !is_saved && !self.is_keyed {
			let saved = Saved::of( result );
			if self.all.has_room( saved.size() ) {
				match self.instance.database.update( |tx| self.put( tx , saved ) ) {
					Ok( () ) => return ,
					Err( error ) => {
						log!( "[error] the result of a request is not saved: {error:#}" )
					}
				}
			}
		}
		if self.is_keyed || !is_saved {
			let takes = |result: &Json| result.takes() + result.texts();
			let size = AROUND + if is_saved { 0 } else { result.as_ref().map_or( 0 , takes ) };
			let result = ( !is_saved ).then( || result.clone() );
			self.all.lock().keep( self.place , InMemory { hash: self.hash , result , is_job , size } );
		}
	}
}

impl Drop for Retry {
	fn drop( &mut self ) {
		self.all.lock().running.remove( &self.place );
	}
}
