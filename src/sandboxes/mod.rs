//! Which sandbox a call gets: one that its person used before, one that is ready, a new one,
//! or a place in the queue. Everything that decides it is behind one lock, and nothing that
//! takes long happens there.

mod builds;
mod chain;
mod habit;
mod held;
mod keeper;
#[ cfg( test ) ]
mod tests;
mod times;

use std::collections::{ BTreeMap , HashMap };
use std::mem::take;
use std::path::PathBuf;
use std::sync::atomic::AtomicU64;
use std::sync::mpsc::{ Receiver , RecvTimeoutError , SendError , SyncSender , sync_channel };
use std::sync::{ Arc , Mutex , MutexGuard , PoisonError , Weak };
use std::thread;
use std::time::{ Duration , Instant };

use anyhow::Result;
use jiff::Timestamp;
use zeroize::Zeroizing;

pub use self::builds::BuildRoom;
pub use self::chain::Step;
use self::chain::{ Pause , Running };
use self::habit::{ Habit , Past };
pub( crate ) use self::held::{ FOR_EVER , Lasting };
use self::keeper::Day;
use crate::config::{ PeopleLimits , RunnerKind , Sandboxes as Settings };
use crate::encryption::Uuid;
use crate::log;
use crate::outside::{ Exit , Exits , Whose };
use crate::people::People;
use crate::pieces::{ Piece , PieceKind , Ready };
use crate::room::{ Line , Place };
use crate::runner::{ End , Limits , Outcome , Runner , Sandbox , Start , Stop };

/// How long a sandbox lives at most. The runner ends it then. The longest job has room in it
/// after the last moment at which it can get one that was ready.
const LIVES: Duration = Duration::from_secs( 8 * 24 * 60 * 60 );

/// After this long it gets no more calls, so that none is cut short by its end.
const OLD: Duration = Duration::from_secs( 12 * 60 * 60 );

/// How many accounts could have a full queue at the same time. Each call that waits has a
/// thread.
const FULL_QUEUES: usize = 2;

/// How often one that waits looks whether it still should.
const LOOKS: Duration = Duration::from_millis( 200 );

/// The least memory that a lambda can have.
const LEAST_MEMORY: u64 = 64 * 1000 * 1000;

/// The way in which a call came. What a lambda keeps in memory from one never reaches another
/// one, which can have fewer rights.
#[ derive( Clone , Copy , Debug , PartialEq , Eq ) ]
pub enum Way {
	/// From a page of someone who is signed in.
	Pages ,
	/// From something with an ID of its own, such as a key.
	Own( Uuid ) ,
}

/// Whom a sandbox belongs to once it has handled a call.
#[ derive( Clone , Copy , Debug , PartialEq , Eq ) ]
pub struct Who {
	pub account: Uuid ,
	pub instance: Uuid ,
	pub way: Way ,
}

/// A call that needs a sandbox.
#[ derive( Clone , Debug ) ]
pub struct Ask {
	pub what: Arc<What> ,
	pub who: Who ,
	/// For the owner only what the machine has counts.
	pub is_owner: bool ,
	/// Whether it brings keys of docs. Then no other call uses the same sandbox, before or
	/// after.
	pub is_keyed: bool ,
	/// The call whose lambda makes this one, if one does.
	pub above: Option<Arc<Step>> ,
	/// The longest it can wait.
	pub ends: Instant ,
	/// Can end the wait earlier.
	pub stop: Option<Arc<Stop>> ,
	/// The page that asks, and whether it is for a job. That is only for the times.
	pub page: Option<Uuid> ,
	pub is_job: bool ,
}

/// Why a call gets no sandbox.
#[ derive( Clone , Copy , Debug , PartialEq , Eq ) ]
pub enum NoSandbox {
	/// Too much runs, or waits.
	Busy ,
	/// It could not be started. The log says why.
	Failed ,
	/// Too many lambdas call one another in a row.
	TooDeep ,
	/// The chain of calls would need more than the part of the memory that is for them.
	ChainTooLarge ,
	/// The host stops.
	Stopped ,
}

/// One version of a lambda, as far as its sandboxes go.
#[ derive( Debug ) ]
pub struct What {
	id: Uuid ,
	name: String ,
	/// Its files.
	package: PathBuf ,
	/// Its version and its image. Sandboxes with another one are never used for it.
	stamp: ( Uuid , Option<Uuid> ) ,
	has_dockerfile: bool ,
	is_wasm: bool ,
	memory: u64 ,
	cpu: u8 ,
	scratch: u64 ,
	is_warm: bool ,
	ready: Ready ,
	/// Where its sandboxes can go.
	whose: Arc<Whose> ,
}

impl What {
	fn new( piece: &Piece , settings: &Settings ) -> Self {
		let mut hosts = piece.allowed_hosts.clone();
		for service in piece.accounts.keys().filter_map( |name| settings.service_hosts.get( name ) ) {
			hosts.join( service );
		}
		// WebAssembly has one thread, so more processors would be for nothing.
		let ( memory , cpu ) = if piece.is_wasm {
			( settings.wasm_memory , 1 )
		} else {
			( settings.one_memory , piece.needs.cpu.unwrap_or( settings.one_cpu ) )
		};
		Self {
			id: piece.id ,
			name: piece.name.clone() ,
			package: piece.package.clone() ,
			stamp: piece.stamp() ,
			has_dockerfile: piece.has_dockerfile ,
			is_wasm: piece.is_wasm ,
			memory: piece.needs.memory.unwrap_or( memory ) ,
			cpu ,
			scratch: piece.needs.scratch ,
			is_warm: piece.needs.is_warm ,
			ready: piece.needs.ready ,
			whose: Arc::new( Whose::lambda( &piece.name , hosts ) ) ,
		}
	}
}

/// All sandboxes of the host.
pub struct Sandboxes {
	settings: Settings ,
	limits: PeopleLimits ,
	runner: Arc<dyn Runner> ,
	people: Arc<People> ,
	exits: Arc<Exits> ,
	state: Mutex<State> ,
	/// What always-on lambdas have of the memory that calls share, in bytes.
	held: AtomicU64 ,
	/// Tells the keeper to look again.
	wake: SyncSender<()> ,
	own: Weak<Self> ,
}

#[ derive( Default ) ]
struct State {
	is_stopped: bool ,
	/// What all sandboxes may use that are there, in bytes, without those in the reserve.
	memory: u64 ,
	/// The calls whose sandboxes are in the reserve, and how large each is.
	reserve: Vec<( u64 , u64 )> ,
	/// By their places in the line.
	running: HashMap<u64 , Running> ,
	/// The accounts take turns.
	line: Line<Uuid> ,
	/// By their places in the line.
	waiting: HashMap<u64 , Waiting> ,
	/// What runs of each account, without what waits for a call of its own.
	loads: HashMap<Uuid , Load> ,
	/// Those that wait for another call of the same person.
	used: Vec<Used> ,
	/// Those that have not seen anyone's data yet.
	ready: Vec<Alive> ,
	known: HashMap<Uuid , Known> ,
	saved: Option<Instant> ,
}

struct Waiting {
	ask: Ask ,
	memory: u64 ,
	cpu: u64 ,
	since: Instant ,
	give: SyncSender<Given> ,
	/// Those of its person.
	limits: PeopleLimits ,
}

/// The place of a call in the line, its lambda, and the pause of the call above it.
type Entry = ( Place<Uuid> , Arc<What> , Option<Pause> );

/// What a call gets when it is its turn.
enum Given {
	There {
		alive: Alive ,
		was_used: bool ,
	} ,
	/// Room for a new one, once these have ended.
	Room {
		room: Room ,
		old: Vec<Alive> ,
	} ,
}

#[ derive( Clone , Copy , Default ) ]
struct Load {
	running: usize ,
	memory: u64 ,
	cpu: u64 ,
}

struct Used {
	alive: Alive ,
	who: Who ,
	until: Instant ,
}

/// How many are made ready for schedules of one lambda that come at once.
const MOST_EXPECTED: usize = 4;

/// What the host knows of one lambda.
struct Known {
	what: Arc<What> ,
	habit: Habit ,
	/// When the last one started that could have used one that is ready.
	latest: Option<Timestamp> ,
	/// How many calls of schedules are about to come.
	soon: usize ,
	/// How long the last start took.
	start: Duration ,
	/// Until then none is made ready, because one ended by itself or did not start.
	paused: Option<Instant> ,
	/// What is not saved yet, by the day.
	days: BTreeMap<String , Day> ,
}

/// A sandbox that is there. It ends when this goes, which can take a moment, so that never
/// happens while the state is locked.
struct Alive {
	id: Uuid ,
	lambda: Uuid ,
	stamp: ( Uuid , Option<Uuid> ) ,
	born: Instant ,
	sandbox: Option<Box<dyn Sandbox>> ,
	_exit: Exit ,
	/// After the sandbox, so that its memory is free only then.
	room: Room ,
}

/// Memory for one sandbox.
struct Room {
	bytes: u64 ,
	/// The call that it is for, if it is in the reserve.
	reserved_by: Option<u64> ,
	/// Whether it is in what is held for always-on lambdas.
	is_held: bool ,
	home: Weak<Sandboxes> ,
}

/// The place of a running call. It is free again when this goes.
struct Turn {
	place: Place<Uuid> ,
	home: Arc<Sandboxes> ,
}

/// A sandbox for one call.
pub struct Taken {
	alive: Alive ,
	was_used: bool ,
	ask: Ask ,
	what: Arc<What> ,
	at: Timestamp ,
	/// How long it waited, and how long the start took.
	wait: Duration ,
	start: Duration ,
	turn: Turn ,
	step: Arc<Step> ,
	/// The call above counts again when this one is over.
	pause: Option<Pause> ,
}

impl Sandboxes {
	/// Gets the lambdas among the pieces, and starts to keep some of them ready.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn open(
		settings: Settings ,
		limits: PeopleLimits ,
		runner: Arc<dyn Runner> ,
		people: Arc<People> ,
		pieces: &[ Arc<Piece> ] ,
	) -> Result<Arc<Self>> {
		let ( wake , woken ) = sync_channel( 1 );
		let all = Arc::new_cyclic( |own| Self {
			settings ,
			limits ,
			runner ,
			people ,
			exits: Arc::default() ,
			state: Mutex::default() ,
			held: AtomicU64::new( 0 ) ,
			wake ,
			own: own.clone() ,
		});
		all.change( pieces )?;
		let own = all.own.clone();
		thread::Builder::new()
			.name( "keeper".to_owned() )
			.spawn( move || keeper::keep( &own , &woken ) )?;
		Ok( all )
	}

	/// Takes these for the lambdas that are live. Calls that run go on with what they have, and
	/// sandboxes of another version that wait for a call end.
	///
	/// # Errors
	///
	/// Those of the disk. Then nothing has changed.
	pub fn change( &self , pieces: &[ Arc<Piece> ] ) -> Result<()> {
		let mut new = HashMap::new();
		for piece in pieces.iter().filter( |piece| piece.kind == PieceKind::Lambda ) {
			let what = What::new( piece , &self.settings );
			if what.memory > self.usual_memory() {
				log!(
					"[config] warning: {} needs more memory than sandboxes.memory has without the nested part" ,
					what.name
				);
			}
			new.insert( what.id , Known::read( what , self.people.database() )? );
		}
		let gone = {
			let mut state = self.lock();
			let before = take( &mut state.known );
			for ( id , mut known ) in before {
				// What is known of its calls stays true.
				if let Some( new ) = new.get_mut( &id ) {
					std::mem::swap( &mut known.what , &mut new.what );
					std::mem::swap( &mut known , new );
				}
			}
			state.known = new;
			let State { known , used , ready , .. } = &mut *state;
			let is_old = |alive: &Alive| {
				known.get( &alive.lambda ).is_none_or( |known| known.what.stamp != alive.stamp )
			};
			let used = used.extract_if( .. , |used| is_old( &used.alive ) ).map( |used| used.alive );
			let mut gone: Vec<_> = used.collect();
			gone.extend( ready.extract_if( .. , |alive| is_old( alive ) ) );
			gone
		};
		end( gone );
		self.wake();
		Ok( () )
	}

	/// What a call of this version needs. It can be one that is not live.
	#[ must_use ]
	pub fn what( &self , piece: &Piece ) -> Arc<What> {
		let state = self.lock();
		let known = state.known.get( &piece.id ).filter( |known| known.what.stamp == piece.stamp() );
		known.map_or_else(
			|| Arc::new( What::new( piece , &self.settings ) ) ,
			|known| Arc::clone( &known.what ) ,
		)
	}

	/// Whether the sandboxes that calls outside the reserve share are large enough for one of
	/// this version.
	#[ must_use ]
	pub fn fits( &self , piece: &Piece ) -> bool {
		self.what( piece ).memory <= self.usual_memory()
	}

	/// What a call of this version needs, in bytes.
	pub( crate ) fn memory_of( &self , piece: &Piece ) -> u64 {
		self.what( piece ).memory
	}

	/// How many calls can wait or run at the same time. Each has a thread.
	#[ must_use ]
	pub fn most_calls( &self ) -> usize {
		let running = usize::try_from( self.settings.memory / LEAST_MEMORY ).unwrap_or( usize::MAX );
		// Each that runs can wait for one of its own.
		self.most_waiting().saturating_add( running.saturating_mul( 2 ) )
	}

	/// Whether each is a virtual machine.
	#[ must_use ]
	pub fn has_machines( &self ) -> bool {
		self.settings.runner == RunnerKind::Firecracker
	}

	/// Which of them may go where.
	#[ must_use ]
	pub fn exits( &self ) -> &Arc<Exits> {
		&self.exits
	}

	/// How many lambdas can call one another in a row.
	#[ must_use ]
	pub fn depth( &self ) -> usize {
		self.settings.depth
	}

	fn most_waiting( &self ) -> usize {
		FULL_QUEUES * self.limits.queue
	}

	/// Waits for a sandbox for one call.
	///
	/// # Errors
	///
	/// If there is none in time, or never.
	pub fn take( &self , ask: &Ask ) -> Result<Taken , NoSandbox> {
		let asked = Instant::now();
		let ( give , given ) = sync_channel( 1 );
		let ( place , what , pause ) = self.wait( ask , give )?;
		let home = self.own.upgrade().ok_or( NoSandbox::Stopped )?;
		let given = self.wait_for( ask , place , &given )?;
		let ( at , wait , given_at ) = ( Timestamp::now() , asked.elapsed() , Instant::now() );
		let turn = Turn { place , home };
		let ( alive , was_used ) = match given {
			Given::There { alive , was_used } => ( alive , was_used ) ,
			Given::Room { room , old } => {
				drop( old );
				let started = self.start( &what , room ).map_err( |error| {
					log!( "[error] no sandbox for {}: {error:#}" , what.name );
					NoSandbox::Failed
				});
				( started? , false )
			}
		};
		let start = if was_used { Duration::ZERO } else { given_at.elapsed() };
		let step = Arc::new( Step::new( place.own , what.memory , ask.above.as_deref() ) );
		let ask = ask.clone();
		Ok( Taken { alive , was_used , ask , what , at , wait , start , turn , step , pause } )
	}

	/// Puts a call in the line.
	fn wait( &self , ask: &Ask , give: SyncSender<Given> ) -> Result<Entry , NoSandbox> {
		let limits = self.people.limits_of( ask.who.account ).unwrap_or_else( |error| {
			log!( "[error] the limits of an account: {error:#}" );
			None
		});
		let limits = limits.unwrap_or_else( || self.limits.clone() );
		let mut state = self.lock();
		if state.is_stopped {
			return Err( NoSandbox::Stopped );
		}
		let what = Arc::clone( &ask.what );
		if what.memory > self.usual_memory() && ask.above.is_none() {
			return Err( NoSandbox::Failed );
		}
		self.check_chain( ask , what.memory )?;
		let account = ask.who.account;
		let is_full = !ask.is_owner && state.line.waiting_of( account ) >= limits.queue
			|| state.waiting.len() >= self.most_waiting();
		if is_full && !Self::is_only_one( &state , ask ) {
			return Err( NoSandbox::Busy );
		}
		let pause = self.pause( &mut state , ask );
		let place = state.line.add( account );
		let waiting = Waiting {
			ask: ask.clone() ,
			memory: what.memory ,
			cpu: what.cpu.into() ,
			limits ,
			since: Instant::now() ,
			give ,
		};
		state.waiting.insert( place.own , waiting );
		self.give( state );
		Ok( ( place , what , pause ) )
	}

	fn wait_for(
		&self ,
		ask: &Ask ,
		place: Place<Uuid> ,
		given: &Receiver<Given> ,
	) -> Result<Given , NoSandbox> {
		loop {
			let left = ask.ends.saturating_duration_since( Instant::now() );
			let is_stopped = ask.stop.as_ref().is_some_and( |stop| stop.is_asked() );
			if left.is_zero() || is_stopped {
				break;
			}
			let wait = if ask.stop.is_some() { left.min( LOOKS ) } else { left };
			match given.recv_timeout( wait ) {
				Ok( given ) => return Ok( given ) ,
				Err( RecvTimeoutError::Disconnected ) => return Err( NoSandbox::Stopped ) ,
				Err( RecvTimeoutError::Timeout ) => {}
			}
		}
		let mut state = self.lock();
		if state.waiting.remove( &place.own ).is_some() {
			state.line.leave( place );
			// It can have been the one that the others waited for.
			self.give( state );
			return Err( NoSandbox::Busy );
		}
		drop( state );
		// It was its turn at the last moment, or the host stops.
		given.try_recv().map_err( |_| NoSandbox::Stopped )
	}

	/// Starts a new one in this room.
	fn start( &self , what: &What , room: Room ) -> Result<Alive> {
		self.start_for( what , room , LIVES )
	}

	/// The same with the longest that it can be there.
	fn start_for( &self , what: &What , room: Room , longest: Duration ) -> Result<Alive> {
		let ( id , born ) = ( Uuid::random() , Instant::now() );
		// Its lambda runs before there is a call, and can load something then.
		let exit = self.exits.add( id , Arc::clone( &what.whose ) );
		let sandbox = self.runner.start( &Start {
			id ,
			package: &what.package ,
			version: what.stamp.0 ,
			has_dockerfile: what.has_dockerfile ,
			is_wasm: what.is_wasm ,
			image: what.stamp.1 ,
			memory: what.memory ,
			cpu: what.cpu ,
			scratch: what.scratch ,
			longest ,
			is_warm: what.is_warm ,
		})?;
		if let Some( known ) = self.lock().known.get_mut( &what.id ) {
			known.start = born.elapsed();
		}
		let ( lambda , stamp , sandbox ) = ( what.id , what.stamp , Some( sandbox ) );
		Ok( Alive { id , lambda , stamp , born , sandbox , _exit: exit , room } )
	}

	/// Gives everyone in the line what there is for them, in their order. What is not good any
	/// more ends after the state is free again.
	fn give( &self , mut state: MutexGuard<'_ , State> ) {
		let mut gone = Vec::new();
		loop {
			self.give_usual( &mut state , &mut gone );
			let Some( ( place , given ) ) = self.open_reserve( &mut state ) else { break };
			state.hand_over( place , given , &mut gone );
		}
		drop( state );
		self.wake();
		end( gone );
	}

	/// Gives what there is without the reserve.
	fn give_usual( &self , state: &mut State , gone: &mut Vec<Given> ) {
		let mut is_full = false;
		for place in state.line.in_order() {
			let Some( waiting ) = state.waiting.get( &place.own ) else { continue };
			let load = Load { running: 1 , memory: waiting.memory , cpu: waiting.cpu };
			let ask = waiting.ask.clone();
			if !ask.is_owner && !has_room( state , ask.who.account , &waiting.limits , load ) {
				continue;
			}
			let given = if let Some( alive ) = state.take_used( &ask , gone ) {
				Given::There { alive , was_used: true }
			} else if let Some( alive ) = state.take_ready( &ask.what , gone ) {
				Given::There { alive , was_used: false }
			} else if is_full {
				continue;
			} else if let Some( given ) = self.make_room( state , load.memory , f64::INFINITY ) {
				given
			} else {
				// Whoever needs less does not get in front of it, or it could wait for ever.
				is_full = true;
				continue;
			};
			state.hand_over( place , given , gone );
		}
	}

	/// What all sandboxes of calls together may use without the reserve.
	pub( crate ) fn usual_memory( &self ) -> u64 {
		let all = self.settings.memory.saturating_sub( self.settings.nested_memory );
		all.saturating_sub( self.held() )
	}

	/// Finds memory for one more. If there is not enough, some have to end: first used ones,
	/// then those that are ready and worth less than this, the least first.
	fn make_room( &self , state: &mut State , bytes: u64 , worth: f64 ) -> Option<Given> {
		let mut free = self.usual_memory().saturating_sub( state.memory );
		let mut old = Vec::new();
		if free < bytes {
			let now = Timestamp::now();
			let mut ready: Vec<_> = state
				.ready
				.iter()
				.map( |alive| ( state.worth_of( alive.lambda , now ) , alive.id , alive.room.bytes ) )
				.filter( |( own , .. )| *own < worth )
				.collect();
			ready.sort_by( |one , other| one.0.total_cmp( &other.0 ) );
			let mut used: Vec<_> = state.used.iter().collect();
			used.sort_by_key( |used| used.until );
			let used = used.into_iter().map( |used| ( used.alive.id , used.alive.room.bytes ) );
			let mut ending = Vec::new();
			for ( id , bytes_of_it ) in used.chain( ready.iter().map( |( _ , id , bytes )| ( *id , *bytes ) ) )
			{
				if free >= bytes {
					break;
				}
				free += bytes_of_it;
				ending.push( id );
			}
			if free < bytes {
				return None;
			}
			old.extend(
				state.used
					.extract_if( .. , |used| ending.contains( &used.alive.id ) )
					.map( |used| used.alive ) ,
			);
			old.extend( state.ready.extract_if( .. , |alive| ending.contains( &alive.id ) ) );
		}
		state.memory += bytes;
		let room = Room { bytes , reserved_by: None , is_held: false , home: self.own.clone() };
		Some( Given::Room { room , old } )
	}

	/// What runs now, the oldest first: the lambda, and since when.
	pub( crate ) fn running( &self ) -> Vec<( Uuid , Timestamp )> {
		let state = self.lock();
		let running = state.running.values();
		let mut all: Vec<_> = running.map( |one| ( one.what.id , one.since ) ).collect();
		all.sort_by_key( |( _ , since )| *since );
		all
	}

	/// What all sandboxes take and may take, in bytes, and how many wait for a call.
	pub( crate ) fn memory( &self ) -> ( u64 , u64 , usize ) {
		let state = self.lock();
		let reserve: u64 = state.reserve.iter().map( |( _ , bytes )| bytes ).sum();
		(
			state.memory + reserve + self.held() ,
			self.settings.memory ,
			state.used.len() + state.ready.len() ,
		)
	}

	/// Learns how many calls of each lambda are about to come, so that one is ready for them.
	pub( crate ) fn expect( &self , soon: &HashMap<Uuid , usize> ) {
		let is_new = {
			let mut state = self.lock();
			let mut is_new = false;
			for ( id , known ) in &mut state.known {
				let count = soon.get( id ).map_or( 0 , |count| ( *count ).min( MOST_EXPECTED ) );
				is_new |= count > known.soon;
				known.soon = count;
			}
			is_new
		};
		if is_new {
			self.wake();
		}
	}

	/// Ends every call at once and takes no more.
	pub fn stop( &self ) {
		let ( waiting , used , ready ) = {
			let mut state = self.lock();
			state.is_stopped = true;
			let State { waiting , used , ready , .. } = &mut *state;
			( take( waiting ) , take( used ) , take( ready ) )
		};
		self.runner.stop();
		drop( ( waiting , used , ready ) );
		self.wake();
		self.save();
	}

	fn wake( &self ) {
		// If it is told already, once is enough.
		let _ = self.wake.try_send( () );
	}

	fn lock( &self ) -> MutexGuard<'_ , State> {
		// A panic there is one of the host's own, and the lists are right after each step.
		self.state.lock().unwrap_or_else( PoisonError::into_inner )
	}
}

fn millis( time: Duration ) -> u64 {
	u64::try_from( time.as_millis() ).unwrap_or( u64::MAX )
}

/// Lets sandboxes end, which takes a moment, while the others go on.
fn end<T: Send + 'static>( gone: Vec<T> ) {
	if !gone.is_empty() {
		// Without a thread they end right here.
		let _ = thread::Builder::new().name( "end".to_owned() ).spawn( move || drop( gone ) );
	}
}

impl State {
	/// Begins a call that has waited, with what it gets.
	fn hand_over( &mut self , place: Place<Uuid> , given: Given , gone: &mut Vec<Given> ) {
		let Some( waiting ) = self.waiting.remove( &place.own ) else {
			gone.push( given );
			return;
		};
		self.line.leave( place );
		self.line.begin( place );
		let load = Load { running: 1 , memory: waiting.memory , cpu: waiting.cpu };
		self.load( place.asker , load );
		self.running.insert(
			place.own ,
			Running {
				account: place.asker ,
				load ,
				waits: 0 ,
				paused: None ,
				nested: Duration::ZERO ,
				what: Arc::clone( &waiting.ask.what ) ,
				since: Timestamp::now() ,
			} ,
		);
		if let Some( known ) = self.known.get_mut( &waiting.ask.what.id )
			&& !matches!( given , Given::There { was_used: true , .. } )
		{
			known.latest = Some( Timestamp::now() );
		}
		if let Err( SendError( given ) ) = waiting.give.send( given ) {
			gone.push( given );
		}
	}

	/// Takes one that this person has used, if the call can have it.
	fn take_used( &mut self , ask: &Ask , gone: &mut Vec<Given> ) -> Option<Alive> {
		if ask.is_keyed {
			return None;
		}
		let is_same =
			|alive: &Alive| alive.lambda == ask.what.id && alive.stamp == ask.what.stamp;
		let fits = |used: &Used| is_same( &used.alive ) && used.who == ask.who;
		// The last one first, so that those that are not needed can end.
		while let Some( place ) = self.used.iter().rposition( fits ) {
			let mut alive = self.used.remove( place ).alive;
			if alive.is_good() {
				return Some( alive );
			}
			gone.push( Given::There { alive , was_used: true } );
		}
		None
	}

	fn take_ready( &mut self , what: &What , gone: &mut Vec<Given> ) -> Option<Alive> {
		let fits = |alive: &Alive| alive.lambda == what.id && alive.stamp == what.stamp;
		while let Some( place ) = self.ready.iter().position( fits ) {
			let mut alive = self.ready.remove( place );
			if alive.is_good() {
				return Some( alive );
			}
			self.pause( what.id );
			gone.push( Given::There { alive , was_used: false } );
		}
		None
	}
}

impl Alive {
	/// Whether it can take a call.
	fn is_good( &mut self ) -> bool {
		self.born.elapsed() < OLD
			&& self.sandbox.as_mut().is_some_and( |sandbox| sandbox.is_waiting() )
	}
}

impl Drop for Alive {
	fn drop( &mut self ) {
		if let Some( sandbox ) = self.sandbox.take() {
			sandbox.end();
		}
	}
}

impl Drop for Room {
	fn drop( &mut self ) {
		// What is held stays so until it is said otherwise.
		let Some( home ) = self.home.upgrade().filter( |_| !self.is_held ) else { return };
		let mut state = home.lock();
		match self.reserved_by {
			Some( own ) => state.reserve.retain( |( other , _ )| *other != own ) ,
			None => state.memory = state.memory.saturating_sub( self.bytes ) ,
		}
		home.give( state );
	}
}

impl Drop for Turn {
	fn drop( &mut self ) {
		let mut state = self.home.lock();
		state.line.end( self.place );
		if let Some( Running { account , load , waits: 0 , .. } ) =
			state.running.remove( &self.place.own )
		{
			state.unload( account , load );
		}
		self.home.give( state );
	}
}

impl Taken {
	/// Which one it is. No other call has it at the same time.
	#[ must_use ]
	pub fn id( &self ) -> Uuid {
		self.alive.id
	}

	/// For the calls that its lambda makes.
	#[ must_use ]
	pub fn step( &self ) -> Arc<Step> {
		Arc::clone( &self.step )
	}

	/// Waits until the lambda runs, and gives what is wrong if it does not stay.
	#[ must_use ]
	pub fn check( mut self , longest: Duration ) -> Option<End> {
		self.alive.sandbox.as_mut().map_or( Some( End::Gone ) , |sandbox| sandbox.check( longest ) )
	}

	/// Runs the call. A warm lambda keeps its sandbox for the next one of the same person.
	#[ must_use ]
	pub fn call(
		self ,
		input: Zeroizing<Vec<u8>> ,
		limits: &Limits<'_> ,
		stderr: &mut dyn FnMut( &[ u8 ] ) ,
	) -> Outcome {
		let Self { mut alive , was_used , ask , what , at , wait , start , turn , pause: _pause , .. } =
			self;
		let Some( sandbox ) = alive.sandbox.as_mut() else {
			return Outcome::gone();
		};
		let outcome = sandbox.call( input , limits , stderr );
		let home = Arc::clone( &turn.home );
		let took = millis( outcome.took );
		let mut past = Past {
			at ,
			took ,
			memory: outcome.memory.unwrap_or( 0 ) ,
			reused: was_used ,
			wait: millis( wait ) ,
			start: millis( start ) ,
			nested: 0 ,
			page: ask.page ,
			is_job: ask.is_job ,
			is_keyed: ask.is_keyed ,
		};
		let is_kept = what.is_warm && outcome.end == End::Answered && !ask.is_keyed;
		// The reserve is for the next one.
		let is_kept = is_kept && alive.room.reserved_by.is_none();
		let mut gone = Vec::new();
		{
			let mut state = home.lock();
			let nested = state.running.get( &turn.place.own ).map( |running| running.nested );
			past.nested = nested.map_or( 0 , millis ).min( took );
			let mut is_live = false;
			if let Some( known ) = state.known.get_mut( &what.id ) {
				is_live = known.what.stamp == what.stamp;
				if is_live {
					known.add( past );
				}
			}
			let is_kept = is_kept && is_live;
			if is_kept && !state.is_stopped {
				let until = Instant::now() + home.settings.used_for;
				state.used.push( Used { alive , who: ask.who , until } );
			} else {
				gone.push( alive );
			}
		}
		end( gone );
		outcome
	}
}

/// Whether an account can have this much more. One call can always run, whatever it needs.
fn has_room( state: &State , account: Uuid , limits: &PeopleLimits , more: Load ) -> bool {
	let Some( load ) = state.loads.get( &account ) else { return true };
	load.running < limits.running
		&& load.memory + more.memory <= limits.memory
		&& load.cpu + more.cpu <= limits.cpu
}
