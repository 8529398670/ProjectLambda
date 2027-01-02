//! How fast the calls of each lambda are, where the time goes, and what would make a slow one
//! faster.

use std::collections::HashMap;
use std::time::Duration;

use jiff::Timestamp;

use super::habit::Past;
use super::{ Sandboxes , What };
use crate::config::Slow;
use crate::encryption::Uuid;
use crate::json::Json;
use crate::pieces::Ready;

/// Only calls from this long say that a lambda is slow now.
const LAST_DAYS: Duration = Duration::from_secs( 7 * 24 * 60 * 60 );

/// Calls of one page that start this close to each other could be one call.
const TOGETHER: Duration = Duration::from_secs( 1 );

/// What would make a slow lambda faster.
#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub( crate ) enum Advice {
	/// `ready: always`, because most of the time is for the start.
	Ready ,
	/// `run: warm`, because one is ready already and the start still takes most of the time.
	Warm ,
	/// More memory for all sandboxes, because the calls wait for room.
	Room ,
	/// Shared code in place of calls to other lambdas.
	Nested ,
	/// One call in place of the many that this page makes in a row.
	Combine( Uuid ) ,
	/// The code itself takes the time.
	Code ,
}

impl Advice {
	pub fn name( &self ) -> &'static str {
		match self {
			Self::Ready => "ready" ,
			Self::Warm => "warm" ,
			Self::Room => "room" ,
			Self::Nested => "nested" ,
			Self::Combine( _ ) => "combine" ,
			Self::Code => "code" ,
		}
	}
}

/// The times of one lambda.
#[ derive( Clone , Debug ) ]
pub( crate ) struct Times {
	pub lambda: Uuid ,
	/// How many of the last calls these are about.
	pub calls: usize ,
	pub since: Option<Timestamp> ,
	/// What the usual call takes, in milliseconds, and what only one in twenty takes longer than.
	pub usual: u64 ,
	pub slow: u64 ,
	/// What the calls take on average: waiting for room, the start, the lambda itself, and
	/// waiting for others that it calls.
	pub parts: [ u64; 4 ] ,
	/// The most memory that one used, and what it can have, in bytes.
	pub memory: ( u64 , u64 ) ,
	/// Those that were not dismissed.
	pub advice: Vec<Advice> ,
}

impl Times {
	pub fn to_json( &self , name_of: impl Fn( Uuid ) -> Json ) -> Json {
		let [ wait , start , own , nested ] = self.parts;
		let advice = self.advice.iter().map( |advice| {
			let page =
				if let Advice::Combine( page ) = advice { name_of( *page ) } else { Json::Null };
			Json::object( [ ( "name" , advice.name().into() ) , ( "page" , page ) ] )
		});
		Json::object( [
			( "id" , self.lambda.into() ) ,
			( "name" , name_of( self.lambda ) ) ,
			( "calls" , ( self.calls as u64 ).into() ) ,
			( "since" , self.since.into() ) ,
			( "usual" , self.usual.into() ) ,
			( "slow" , self.slow.into() ) ,
			( "wait" , wait.into() ) ,
			( "start" , start.into() ) ,
			( "own" , own.into() ) ,
			( "nested" , nested.into() ) ,
			( "memory" , self.memory.0.into() ) ,
			( "memory_limit" , self.memory.1.into() ) ,
			( "advice" , Json::List( advice.collect() ) ) ,
		])
	}
}

fn times_of(
	what: &What ,
	calls: &[ Past ] ,
	dismissed: &[ String ] ,
	now: Timestamp ,
	slow: Slow ,
) -> Times {
	// A job may take long.
	let calls: Vec<_> = calls.iter().filter( |past| !past.is_job ).collect();
	let mut all: Vec<_> = calls.iter().map( |past| past.whole() ).collect();
	all.sort_unstable();
	let at = |share: usize| all.get( ( all.len() * share / 100 ).min( all.len().max( 1 ) - 1 ) );
	let usual = at( 50 ).copied().unwrap_or( 0 );
	let average = |part: fn( &Past ) -> u64| {
		let sum: u64 = calls.iter().map( |past| part( past ) ).sum();
		sum / ( calls.len() as u64 ).max( 1 )
	};
	let parts = [
		average( |past| past.wait ) ,
		average( |past| past.start ) ,
		average( |past| past.took.saturating_sub( past.nested ) ) ,
		average( |past| past.nested ) ,
	];
	let is_new = |past: &&&Past| now.duration_since( past.at ).unsigned_abs() <= LAST_DAYS;
	let is_slow = u128::from( usual ) > slow.time.as_millis()
		&& calls.iter().filter( is_new ).count() >= slow.calls;
	let mut advice = if is_slow { advise( what , &calls , parts ) } else { Vec::new() };
	advice.retain( |advice| !dismissed.iter().any( |name| name == advice.name() ) );
	Times {
		lambda: what.id ,
		calls: calls.len() ,
		since: calls.first().map( |past| past.at ) ,
		usual ,
		slow: at( 95 ).copied().unwrap_or( 0 ) ,
		parts ,
		memory: ( calls.iter().map( |past| past.memory ).max().unwrap_or( 0 ) , what.memory ) ,
		advice ,
	}
}

/// Says what takes the most of the time, and whether a page could ask for less.
fn advise( what: &What , calls: &[ &Past ] , parts: [ u64; 4 ] ) -> Vec<Advice> {
	let mut advice = Vec::new();
	let most = parts.iter().copied().max().unwrap_or( 0 );
	let is_most = |part: usize| parts[ part ] == most;
	if is_most( 0 ) {
		advice.push( Advice::Room );
	} else if is_most( 1 ) && what.ready != Ready::Always {
		advice.push( Advice::Ready );
	} else if is_most( 1 ) && !what.is_warm && calls.iter().all( |past| !past.is_keyed ) {
		// One that had the keys of docs is never used again.
		advice.push( Advice::Warm );
	} else if is_most( 3 ) {
		advice.push( Advice::Nested );
	} else if is_most( 2 ) {
		advice.push( Advice::Code );
	}
	let mut last = HashMap::<Uuid , Timestamp>::new();
	let mut close = HashMap::<Uuid , usize>::new();
	for past in calls {
		let Some( page ) = past.page else { continue };
		let before = last.insert( page , past.at );
		if before.is_some_and( |before| past.at.duration_since( before ).unsigned_abs() < TOGETHER ) {
			*close.entry( page ).or_default() += 1;
		}
	}
	if let Some( ( page , count ) ) = close.into_iter().max_by_key( |( page , count )| ( *count , *page ) )
		&& count * 2 >= calls.len()
	{
		advice.push( Advice::Combine( page ) );
	}
	advice
}

impl Sandboxes {
	/// The times of each lambda that is live and was called.
	pub( crate ) fn times( &self , now: Timestamp ) -> Vec<Times> {
		let state = self.lock();
		let known = state.known.values();
		known.map( |known| {
			let calls: Vec<_> = known.habit.calls().copied().collect();
			times_of( &known.what , &calls , known.habit.dismissed() , now , self.settings.slow )
		})
		.filter( |times| times.calls > 0 )
		.collect()
	}

	/// Does not give this advice for a lambda any more. It says whether there is such a lambda.
	pub( crate ) fn dismiss( &self , lambda: Uuid , advice: &str ) -> bool {
		let is_there = {
			let mut state = self.lock();
			let known = state.known.get_mut( &lambda );
			known.map( |known| known.dismiss( advice ) ).is_some()
		};
		self.save();
		is_there
	}
}

#[ cfg( test ) ]
mod tests {
	use std::sync::Arc;

	use jiff::ToSpan as _;

	use super::*;
	use crate::outside::{ Hosts , Whose };

	const SLOW: Slow = Slow { calls: 100 , time: Duration::from_millis( 300 ) };

	fn what( ready: Ready , is_warm: bool ) -> What {
		What {
			id: Uuid( [ 1; 16 ] ) ,
			name: "test".to_owned() ,
			package: "/dev/null".into() ,
			stamp: ( Uuid( [ 2; 16 ] ) , None ) ,
			has_dockerfile: false ,
			is_wasm: false ,
			memory: 1000 ,
			cpu: 1 ,
			scratch: 0 ,
			is_warm ,
			ready ,
			whose: Arc::new( Whose::lambda( "" , Hosts::default() ) ) ,
		}
	}

	/// Calls this many seconds apart, that spend their time like this.
	fn calls( count: i64 , apart: i64 , [ wait , start , own , nested ]: [ u64; 4 ] ) -> Vec<Past> {
		let one = |number: i64| Past {
			wait ,
			start ,
			nested ,
			page: Some( Uuid( [ 9; 16 ] ) ) ,
			..Past::new( Timestamp::UNIX_EPOCH + ( number * apart ).seconds() , own + nested )
		};
		( 0..count ).map( one ).collect()
	}

	#[ test ]
	fn what_is_slow_and_why() {
		let now = Timestamp::UNIX_EPOCH + 1000.seconds();
		let usual = what( Ready::Auto , false );
		let advice = |what: &What , calls: &[ Past ] , dismissed: &[ String ]| {
			times_of( what , calls , dismissed , now , SLOW ).advice
		};
		for ( what , parts , wanted ) in [
			( &usual , [ 10 , 500 , 20 , 0 ] , Advice::Ready ) ,
			( &what( Ready::Always , false ) , [ 10 , 500 , 20 , 0 ] , Advice::Warm ) ,
			( &usual , [ 500 , 10 , 20 , 0 ] , Advice::Room ) ,
			( &usual , [ 0 , 10 , 400 , 0 ] , Advice::Code ) ,
			( &usual , [ 0 , 10 , 20 , 400 ] , Advice::Nested ) ,
		] {
			let calls = calls( 100 , 5 , parts );
			assert_eq!( advice( what , &calls , &[] ).as_slice() , std::slice::from_ref( &wanted ) );
			assert!( advice( what , &calls , &[ wanted.name().to_owned() ] ).is_empty() );
			// Too few, or fast enough.
			assert!( advice( what , &calls[ 1.. ] , &[] ).is_empty() );
		}
		assert!( advice( &usual , &calls( 100 , 5 , [ 0 , 100 , 200 , 0 ] ) , &[] ).is_empty() );
		let keyed = calls( 100 , 5 , [ 0 , 500 , 0 , 0 ] );
		let keyed: Vec<_> =
			keyed.into_iter().map( |past| Past { is_keyed: true , ..past } ).collect();
		assert!( advice( &what( Ready::Always , false ) , &keyed , &[] ).is_empty() );
		let page = Advice::Combine( Uuid( [ 9; 16 ] ) );
		assert_eq!( advice( &usual , &calls( 100 , 0 , [ 0 , 0 , 400 , 0 ] ) , &[] ) , [ Advice::Code , page ] );
		let jobs: Vec<_> = calls( 100 , 5 , [ 0 , 0 , 9000 , 0 ] )
			.into_iter()
			.map( |past| Past { is_job: true , ..past } )
			.collect();
		assert_eq!( times_of( &usual , &jobs , &[] , now , SLOW ).calls , 0 );
	}

	#[ test ]
	fn the_usual_and_the_slow() {
		let mut all = calls( 90 , 1 , [ 0 , 0 , 100 , 0 ] );
		all.extend( calls( 10 , 1 , [ 50 , 50 , 600 , 300 ] ) );
		let times = times_of( &what( Ready::Auto , false ) , &all , &[] , Timestamp::UNIX_EPOCH , SLOW );
		assert_eq!( ( times.usual , times.slow , times.calls ) , ( 100 , 1000 , 100 ) );
		assert_eq!( times.parts , [ 5 , 5 , 150 , 30 ] );
	}
}
