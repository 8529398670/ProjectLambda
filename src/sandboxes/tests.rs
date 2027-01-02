use std::thread::{ self , sleep };

use anyhow::ensure;
use tempfile::TempDir;

use super::*;
use crate::config::tests::sandboxes as usual;
use crate::encryption::{ HostKeys , Key };
use crate::outside::Hosts;
use crate::people;
use crate::runner::{ Build , Built , Usage };
use crate::store::{ Database , LAMBDA_TIMES };

const MB: u64 = 1000 * 1000;
const LONG: Duration = Duration::from_secs( 20 );

/// A lambda that takes as long as its input says, in milliseconds. `out` ends it as if it had
/// used too much memory.
#[ derive( Default ) ]
struct Pretend( Mutex<Seen> );

#[ derive( Default ) ]
struct Seen {
	started: usize ,
	alive: Vec<Uuid> ,
	/// The most that were there at once.
	most: usize ,
	is_broken: bool ,
}

struct One {
	id: Uuid ,
	all: Arc<Pretend> ,
}

impl Runner for Arc<Pretend> {
	fn start( &self , what: &Start ) -> Result<Box<dyn Sandbox>> {
		let mut seen = self.0.lock().unwrap();
		ensure!( !seen.is_broken , "it is broken" );
		seen.started += 1;
		seen.alive.push( what.id );
		seen.most = seen.most.max( seen.alive.len() );
		Ok( Box::new( One { id: what.id , all: Arc::clone( self ) } ) )
	}

	fn usage( &self ) -> Usage {
		Usage::default()
	}

	fn build(
		&self ,
		_: &Build ,
		_: &mut dyn FnMut( &[ u8 ] ) ,
		_: &mut dyn FnMut() -> bool ,
	) -> Result<Built> {
		anyhow::bail!( "there are no images here" );
	}

	fn stop( &self ) {
		self.0.lock().unwrap().alive.clear();
	}
}

impl Sandbox for One {
	fn check( &mut self , _: Duration ) -> Option<End> {
		( !self.is_waiting() ).then_some( End::Gone )
	}

	fn is_waiting( &mut self ) -> bool {
		self.all.0.lock().unwrap().alive.contains( &self.id )
	}

	fn call(
		&mut self ,
		input: Zeroizing<Vec<u8>> ,
		_: &Limits ,
		_: &mut dyn FnMut( &[ u8 ] ) ,
	) -> Outcome {
		let text = String::from_utf8( input.to_vec() ).unwrap();
		let took = Duration::from_millis( text.parse().unwrap_or( 0 ) );
		sleep( took );
		let end = if text == "out" { End::OutOfMemory } else { End::Answered };
		Outcome { end , stdout: Vec::new() , took , memory: Some( 50 * MB ) }
	}

	fn end( self: Box<Self> ) {
		self.all.0.lock().unwrap().alive.retain( |id| *id != self.id );
	}
}

struct Setup {
	all: Arc<Sandboxes> ,
	pretend: Arc<Pretend> ,
	people: Arc<People> ,
	_folder: TempDir ,
}

/// Lambdas 1 and 2 are warm, 3 is not, and 4 needs more than there is. None is ready before a
/// call.
fn setup( settings: Settings , limits: PeopleLimits ) -> Setup {
	let folder = TempDir::new().unwrap();
	let keys = HostKeys::new( Key::random() );
	let database = Database::open_host( folder.path() , &keys ).unwrap();
	let people_settings = people::Settings {
		address: "https://lambda.example.com".to_owned() ,
		data_dir: folder.path().to_owned() ,
		link_lasts: LONG ,
		signing_in: Default::default() ,
		invite_lasts: std::time::Duration::from_secs( 7 * 24 * 60 * 60 ) ,
		links: Default::default() ,
		limits: limits.clone() ,
		has_backups: false ,
		pack: None ,
	};
	let people = Arc::new( People::open( people_settings , database , keys ).unwrap() );
	let pretend = Arc::new( Pretend::default() );
	let runner = Arc::new( Arc::clone( &pretend ) );
	let all = Sandboxes::open( settings , limits , runner , Arc::clone( &people ) , &[] ).unwrap();
	Setup { all , pretend , people , _folder: folder }
}

impl Setup {
	fn add( &self , number: u8 , ready: Ready , memory: u64 , is_warm: bool ) {
		let what = What {
			id: lambda( number ) ,
			name: format!( "test/lambdas/{number}" ) ,
			package: PathBuf::new() ,
			stamp: ( lambda( number ) , None ) ,
			has_dockerfile: false ,
			is_wasm: false ,
			memory ,
			cpu: 1 ,
			scratch: 0 ,
			is_warm ,
			ready ,
			whose: Arc::new( Whose::lambda( "" , Hosts::default() ) ) ,
		};
		let known = Known::read( what , self.people.database() ).unwrap();
		self.all.lock().known.insert( lambda( number ) , known );
		self.all.wake();
	}

	fn ask( &self , number: u8 , account: u8 ) -> Ask {
		let who = Who { account: Uuid( [ account; 16 ] ) , instance: Uuid( [ 9; 16 ] ) , way: Way::Pages };
		Ask {
			what: Arc::clone( &self.all.lock().known[ &lambda( number ) ].what ) ,
			who ,
			is_owner: false ,
			is_keyed: false ,
			above: None ,
			ends: Instant::now() + LONG ,
			stop: None ,
			page: None ,
			is_job: false ,
		}
	}

	/// Runs a call and says which sandbox it had.
	fn call( &self , ask: &Ask , input: &str ) -> Result<Uuid , NoSandbox> {
		let taken = self.all.take( ask )?;
		let id = taken.id();
		let limits = Limits { output: 100 , time: LONG , stop: None };
		let _ = taken.call( Zeroizing::new( input.as_bytes().to_vec() ) , &limits , &mut |_| {} );
		Ok( id )
	}

	fn ready( &self ) -> usize {
		self.all.lock().ready.len()
	}

	fn alive( &self ) -> usize {
		self.pretend.0.lock().unwrap().alive.len()
	}
}

/// Waits until it is so.
fn soon( what: &str , is_so: impl Fn() -> bool ) {
	let end = Instant::now() + LONG;
	while !is_so() {
		assert!( Instant::now() < end , "{what}" );
		sleep( Duration::from_millis( 5 ) );
	}
}

fn lambda( number: u8 ) -> Uuid {
	Uuid( [ number; 16 ] )
}

/// Room for this many of 256 MB.
fn room_for( count: u64 ) -> Settings {
	Settings { memory: count * 256 * MB , nested_memory: 0 , ..usual() }
}

fn limits( running: usize , queue: usize ) -> PeopleLimits {
	PeopleLimits { memory: 100_000 * MB , cpu: 100 , running , queue , storage: 0 , requests: 600 }
}

#[ test ]
fn a_used_one_is_only_for_the_same() {
	let setup = setup( room_for( 20 ) , limits( 10 , 10 ) );
	setup.add( 1 , Ready::Never , 256 * MB , true );
	setup.add( 2 , Ready::Never , 256 * MB , true );
	setup.add( 3 , Ready::Never , 256 * MB , false );
	let first = setup.ask( 1 , 1 );
	let id = setup.call( &first , "" ).unwrap();
	assert_eq!( setup.call( &first , "" ) , Ok( id ) );

	let who = first.who;
	for ( what , other ) in [
		( "another lambda" , setup.ask( 2 , 1 ) ) ,
		( "another account" , setup.ask( 1 , 2 ) ) ,
		( "another instance" , Ask { who: Who { instance: lambda( 8 ) , ..who } , ..first.clone() } ) ,
		( "another way in" , Ask { who: Who { way: Way::Own( lambda( 7 ) ) , ..who } , ..first.clone() } ) ,
		( "keys of docs" , Ask { is_keyed: true , ..first.clone() } ) ,
	] {
		assert_ne!( setup.call( &other , "" ).unwrap() , id , "{what}" );
	}
	// One that had keys is not used again, and neither is one of a lambda that is not warm, or
	// one that did not answer.
	let keyed = Ask { is_keyed: true , ..setup.ask( 1 , 5 ) };
	let had_keys = setup.call( &keyed , "" ).unwrap();
	assert_ne!( setup.call( &keyed , "" ).unwrap() , had_keys );
	assert_ne!( setup.call( &setup.ask( 1 , 5 ) , "" ).unwrap() , had_keys );
	assert_ne!( setup.call( &setup.ask( 3 , 1 ) , "" ) , setup.call( &setup.ask( 3 , 1 ) , "" ) );
	assert_eq!( setup.call( &first , "out" ) , Ok( id ) );
	assert_ne!( setup.call( &first , "" ).unwrap() , id );

	// Two calls at once are never in the same one.
	let one = setup.all.take( &first ).unwrap();
	assert_ne!( setup.all.take( &first ).unwrap().id() , one.id() );
}

#[ test ]
fn a_used_one_ends_after_a_while() {
	let settings = Settings { used_for: Duration::from_millis( 100 ) , ..room_for( 4 ) };
	let setup = setup( settings , limits( 10 , 10 ) );
	setup.add( 1 , Ready::Never , 256 * MB , true );
	setup.call( &setup.ask( 1 , 1 ) , "" ).unwrap();
	assert_eq!( setup.alive() , 1 );
	soon( "it ends" , || setup.alive() == 0 );
	soon( "its memory is free" , || setup.all.lock().memory == 0 );
}

/// Two people with 100 calls each. Whoever asked for all of them first does not get them first.
#[ test ]
fn many_calls_take_turns() {
	let setup = setup( room_for( 4 ) , limits( 50 , 200 ) );
	setup.add( 3 , Ready::Never , 256 * MB , false );
	let done = Mutex::new( Vec::new() );
	thread::scope( |scope| {
		let ( setup , done ) = ( &setup , &done );
		for account in [ 1 , 2 ] {
			for _ in 0..100 {
				scope.spawn( move || {
					setup.call( &setup.ask( 3 , account ) , "10" ).unwrap();
					done.lock().unwrap().push( account );
				});
			}
			soon( "they wait" , || {
				let all = setup.all.lock();
				all.line.waiting_of( Uuid( [ account; 16 ] ) ) > 60 || done.lock().unwrap().len() > 60
			});
		}
	});
	let done = done.into_inner().unwrap();
	assert_eq!( done.len() , 200 );
	let start = done.iter().position( |account| *account == 2 ).unwrap();
	let both = &done[ start..( start + 80 ).min( 200 ) ];
	let second = both.iter().filter( |account| **account == 2 ).count();
	assert!( ( 30..=50 ).contains( &second ) , "{second} of {}: {done:?}" , both.len() );
	let state = setup.all.lock();
	assert!( state.loads.is_empty() && state.waiting.is_empty() );
	drop( state );
	soon( "all have ended" , || setup.alive() == 0 && setup.all.lock().memory == 0 );
	assert!( setup.pretend.0.lock().unwrap().most <= 4 );
}

#[ test ]
fn what_one_person_can_have() {
	let setup = setup( room_for( 20 ) , PeopleLimits { memory: 600 * MB , ..limits( 3 , 2 ) } );
	setup.add( 1 , Ready::Never , 256 * MB , true );
	setup.add( 2 , Ready::Never , 1000 * MB , true );
	setup.add( 4 , Ready::Never , 6000 * MB , true );
	let short = |ask: Ask| Ask { ends: Instant::now() + Duration::from_millis( 50 ) , ..ask };
	let take = |ask| setup.all.take( &ask ).map( |_| () );
	{
		// Two of 256 MB fit into 600 MB.
		let _running = [ (); 2 ].map( |()| setup.all.take( &setup.ask( 1 , 1 ) ).unwrap() );
		assert_eq!( take( short( setup.ask( 1 , 1 ) ) ) , Err( NoSandbox::Busy ) );
		// Neither others nor the owner are held up by it.
		assert_eq!( take( setup.ask( 1 , 2 ) ) , Ok( () ) );
		assert_eq!( take( Ask { is_owner: true , ..setup.ask( 1 , 1 ) } ) , Ok( () ) );
		thread::scope( |scope| {
			let waiting = [ (); 2 ].map( |()| {
				scope.spawn( || {
					take( Ask {
						ends: Instant::now() + Duration::from_millis( 500 ) ,
						..setup.ask( 1 , 1 )
					})
				})
			});
			soon( "two wait" , || setup.all.lock().waiting.len() == 2 );
			let started = Instant::now();
			assert_eq!( take( setup.ask( 1 , 1 ) ) , Err( NoSandbox::Busy ) );
			assert!( started.elapsed() < Duration::from_millis( 300 ) );
			// Twice the queue of one person is what everyone has together.
			let others = [ (); 2 ].map( |()| {
				scope.spawn( || {
					take( Ask {
						ends: Instant::now() + Duration::from_millis( 500 ) ,
						is_owner: false ,
						..setup.ask( 1 , 1 )
					})
				})
			});
			for one in others.into_iter().chain( waiting ) {
				assert_eq!( one.join().unwrap() , Err( NoSandbox::Busy ) );
			}
		});
	}
	// More than they can have, but nothing else of theirs runs.
	assert_eq!( take( setup.ask( 2 , 1 ) ) , Ok( () ) );
	// More than there is.
	assert_eq!( take( setup.ask( 4 , 1 ) ) , Err( NoSandbox::Failed ) );
}

#[ test ]
fn those_that_only_wait_make_room() {
	let setup = setup( room_for( 3 ) , limits( 10 , 10 ) );
	for number in [ 1 , 2 ] {
		setup.add( number , Ready::Never , 256 * MB , true );
	}
	for account in [ 1 , 2 , 3 ] {
		setup.call( &setup.ask( 1 , account ) , "" ).unwrap();
	}
	assert_eq!( setup.alive() , 3 );
	setup.call( &setup.ask( 2 , 1 ) , "" ).unwrap();
	assert_eq!( setup.alive() , 3 );
	// The first one had waited the longest.
	let left: Vec<_> = setup.all.lock().used.iter().map( |used| used.who.account.0[ 0 ] ).collect();
	assert_eq!( left , [ 2 , 3 , 1 ] );
}

/// One that needs a lot is not passed again and again by those that need little.
#[ test ]
fn a_big_one_gets_its_turn() {
	let setup = setup( room_for( 4 ) , limits( 100 , 100 ) );
	setup.add( 2 , Ready::Never , 1024 * MB , true );
	setup.add( 3 , Ready::Never , 256 * MB , false );
	let ( done , started ) = ( Mutex::new( false ) , Instant::now() );
	thread::scope( |scope| {
		for _ in 0..6 {
			scope.spawn( || {
				while !*done.lock().unwrap() && started.elapsed() < LONG {
					setup.call( &setup.ask( 3 , 1 ) , "5" ).unwrap();
				}
			});
		}
		sleep( Duration::from_millis( 50 ) );
		setup.call( &setup.ask( 2 , 2 ) , "" ).unwrap();
		*done.lock().unwrap() = true;
	});
	assert!( started.elapsed() < Duration::from_secs( 5 ) , "{:?}" , started.elapsed() );
}

#[ test ]
fn ready_ones() {
	let setup = setup( room_for( 3 ) , limits( 10 , 10 ) );
	setup.add( 3 , Ready::Auto , 256 * MB , false );
	sleep( Duration::from_millis( 100 ) );
	assert_eq!( setup.ready() , 0 , "nobody has called it" );
	setup.call( &setup.ask( 3 , 1 ) , "" ).unwrap();
	soon( "one is ready after the call" , || setup.ready() == 1 );
	let ready = setup.all.lock().ready[ 0 ].id;
	assert_eq!( setup.call( &setup.ask( 3 , 2 ) , "" ) , Ok( ready ) );
	soon( "and another one" , || setup.ready() == 1 );

	setup.add( 1 , Ready::Always , 256 * MB , true );
	soon( "this one always is" , || setup.ready() == 2 );
	// A call that waits is worth more than any of them.
	setup.add( 2 , Ready::Never , 256 * MB , true );
	let _running = [ (); 3 ].map( |()| setup.all.take( &setup.ask( 2 , 1 ) ).unwrap() );
	assert_eq!( setup.ready() , 0 );
}

#[ test ]
fn one_that_ends_by_itself_is_not_made_again_at_once() {
	let setup = setup( room_for( 3 ) , limits( 10 , 10 ) );
	setup.add( 1 , Ready::Always , 256 * MB , true );
	soon( "it is ready" , || setup.ready() == 1 );
	setup.pretend.0.lock().unwrap().alive.clear();
	soon( "it is found" , || setup.ready() == 0 );
	sleep( Duration::from_millis( 1200 ) );
	assert_eq!( setup.pretend.0.lock().unwrap().started , 1 );
	// A call gets one anyway.
	setup.call( &setup.ask( 1 , 1 ) , "" ).unwrap();

	setup.pretend.0.lock().unwrap().is_broken = true;
	assert_eq!( setup.call( &setup.ask( 1 , 2 ) , "" ) , Err( NoSandbox::Failed ) );
	assert!( setup.all.lock().loads.is_empty() );
	soon( "its memory is free" , || setup.all.lock().memory == 256 * MB );
}

#[ test ]
fn a_stop() {
	let setup = setup( room_for( 1 ) , limits( 10 , 10 ) );
	setup.add( 1 , Ready::Never , 256 * MB , true );
	thread::scope( |scope| {
		let running = scope.spawn( || setup.call( &setup.ask( 1 , 1 ) , "300" ) );
		soon( "it runs" , || setup.alive() == 1 );
		let waiting = scope.spawn( || setup.call( &setup.ask( 1 , 2 ) , "" ) );
		soon( "one waits" , || setup.all.lock().waiting.len() == 1 );
		setup.all.stop();
		assert_eq!( waiting.join().unwrap() , Err( NoSandbox::Stopped ) );
		assert!( running.join().unwrap().is_ok() );
	});
	assert_eq!( setup.call( &setup.ask( 1 , 1 ) , "" ) , Err( NoSandbox::Stopped ) );
	assert!( setup.all.lock().used.is_empty() );
}

#[ test ]
fn the_times_are_saved() {
	let setup = setup( room_for( 4 ) , limits( 10 , 10 ) );
	setup.add( 1 , Ready::Never , 256 * MB , true );
	setup.call( &setup.ask( 1 , 1 ) , "20" ).unwrap();
	setup.all.save();
	setup.call( &setup.ask( 1 , 1 ) , "5" ).unwrap();
	setup.all.stop();
	let database = setup.people.database();
	let all = database.view( |tx| tx.all::<serde_json::Value>( LAMBDA_TIMES ) ).unwrap();
	let days: Vec<_> = all.iter().filter( |( place , _ )| place.len() > 16 ).collect();
	let sum = |name: &str| days.iter().map( |( _ , day )| day[ name ].as_u64().unwrap() ).sum::<u64>();
	assert_eq!( ( sum( "calls" ) , sum( "took" ) ) , ( 2 , 25 ) );
	assert_eq!( days[ 0 ].1[ "memory" ] , 50 * MB );

	// After a restart the host still knows when it was called.
	setup.add( 1 , Ready::Auto , 256 * MB , true );
	assert!( setup.all.lock().known[ &lambda( 1 ) ].latest.is_some() );
}

/// Runs a call whose lambda makes one of its own, and so on for as many as `rest` says.
fn chain( setup: &Setup , ask: &Ask , rest: usize ) -> Result<() , NoSandbox> {
	let taken = setup.all.take( ask )?;
	if rest > 0 {
		chain( setup , &Ask { above: Some( taken.step() ) , ..ask.clone() } , rest - 1 )?;
	}
	let limits = Limits { output: 100 , time: LONG , stop: None };
	let _ = taken.call( Zeroizing::new( b"1".to_vec() ) , &limits , &mut |_| {} );
	Ok( () )
}

#[ test ]
fn nested_calls_on_a_full_machine_all_finish() {
	let settings = Settings { memory: 5 * 256 * MB , nested_memory: 2 * 256 * MB , ..usual() };
	let setup = setup( settings , limits( 2 , 100 ) );
	setup.add( 1 , Ready::Auto , 256 * MB , true );
	setup.add( 3 , Ready::Auto , 256 * MB , false );
	thread::scope( |scope| {
		for number in 0..60 {
			let setup = &setup;
			let lambda = if number % 2 == 0 { 1 } else { 3 };
			scope.spawn( move || {
				assert_eq!( chain( setup , &setup.ask( lambda , number % 7 ) , 2 ) , Ok( () ) );
			});
		}
	});
	assert!( setup.pretend.0.lock().unwrap().most <= 5 );
	let state = setup.all.lock();
	assert!( state.loads.is_empty() && state.running.is_empty() && state.waiting.is_empty() );
}

#[ test ]
fn a_chain_has_its_limits() {
	let settings =
		Settings { memory: 9 * 256 * MB , nested_memory: 5 * 256 * MB , depth: 5 , ..usual() };
	let setup = setup( settings , limits( 1 , 1 ) );
	setup.add( 3 , Ready::Never , 256 * MB , false );
	setup.add( 4 , Ready::Never , 3 * 256 * MB , false );
	// One that only waits does not count, or not even the second could run.
	assert_eq!( chain( &setup , &setup.ask( 3 , 1 ) , 4 ) , Ok( () ) );
	assert_eq!( chain( &setup , &setup.ask( 3 , 1 ) , 5 ) , Err( NoSandbox::TooDeep ) );
	assert_eq!( chain( &setup , &setup.ask( 4 , 1 ) , 1 ) , Ok( () ) );
	assert_eq!( chain( &setup , &setup.ask( 4 , 1 ) , 2 ) , Err( NoSandbox::ChainTooLarge ) );
	assert!( setup.all.lock().loads.is_empty() );
}

/// A lambda can end just when a call that it made arrives. Everything goes on then.
#[ test ]
fn a_call_from_one_that_has_ended() {
	let settings = Settings { memory: 4 * 256 * MB , nested_memory: 256 * MB , ..usual() };
	let setup = setup( settings , limits( 10 , 10 ) );
	setup.add( 1 , Ready::Never , 256 * MB , false );
	let above = setup.all.take( &setup.ask( 1 , 1 ) ).unwrap();
	let ask = Ask { above: Some( above.step() ) , ..setup.ask( 1 , 1 ) };
	drop( above );
	let ( all , ( tell , told ) ) = ( Arc::clone( &setup.all ) , sync_channel( 1 ) );
	thread::spawn( move || tell.send( all.take( &ask ).map( drop ) ) );
	assert_eq!( told.recv_timeout( LONG ) , Ok( Ok( () ) ) );
	setup.call( &setup.ask( 1 , 2 ) , "" ).unwrap();
	assert!( setup.all.lock().loads.is_empty() );
}

/// A build gets memory only when no call waits, and a call that waits for it is noticed.
#[ test ]
fn a_build_gives_way_to_calls() {
	let setup = setup( room_for( 2 ) , limits( 10 , 10 ) );
	setup.add( 1 , Ready::Never , 256 * MB , true );
	setup.add( 2 , Ready::Never , 512 * MB , true );
	let soon_over = || Instant::now() + Duration::from_millis( 50 );
	assert!( setup.all.room_for_build( 513 * MB , Instant::now() + LONG ).is_none() );
	let running = setup.all.take( &setup.ask( 1 , 1 ) ).unwrap();
	assert!( setup.all.room_for_build( 512 * MB , soon_over() ).is_none() );
	drop( running );
	soon( "it has ended" , || setup.alive() == 0 );
	let room = setup.all.room_for_build( 256 * MB , Instant::now() + LONG ).unwrap();
	// There is room for this one beside it.
	setup.call( &setup.ask( 1 , 2 ) , "" ).unwrap();
	assert!( !room.is_needed() );
	thread::scope( |scope| {
		let call = scope.spawn( || setup.call( &setup.ask( 2 , 3 ) , "" ) );
		soon( "it waits" , || !setup.all.lock().waiting.is_empty() );
		assert!( !room.is_needed() );
		soon( "it is needed" , || room.is_needed() );
		drop( room );
		call.join().unwrap().unwrap();
	});
}
