//! What the calls of a lambda so far say about the next ones: how long a sandbox that is
//! ready is worth keeping, and how many of them. It is only counting.

use std::collections::VecDeque;
use std::time::Duration;

use jiff::Timestamp;
use serde::{ Deserialize , Serialize };

use crate::config::Sandboxes as Settings;
use crate::encryption::Uuid;

/// How many calls are kept.
const KEPT: usize = 200;

/// With fewer calls than this they say nothing yet.
const FEW: usize = 10;

/// How much of what happened should be covered.
const COVERED: f64 = 0.95;

/// What happened this long ago counts half.
const HALF: Duration = Duration::from_secs( 7 * 24 * 60 * 60 );

/// The last calls of one lambda, in the order in which they started.
#[ derive( Clone , Debug , Default , Serialize , Deserialize ) ]
pub struct Habit {
	calls: VecDeque<Past> ,
	/// The names of the advice that the owner does not want to see again.
	#[ serde( default ) ]
	dismissed: Vec<String> ,
}

/// One call that has ended.
#[ derive( Clone , Copy , Debug , Serialize , Deserialize ) ]
pub struct Past {
	pub at: Timestamp ,
	/// In milliseconds.
	pub took: u64 ,
	/// The most memory it used, in bytes. 0 if nobody knows.
	pub memory: u64 ,
	/// Whether it had a sandbox that its person had used before. Then it had no use for one
	/// that is ready.
	pub reused: bool ,
	/// How long it waited for room, how long its sandbox took to start, and how long it waited
	/// for the lambdas that it called, all in milliseconds.
	#[ serde( default ) ]
	pub wait: u64 ,
	#[ serde( default ) ]
	pub start: u64 ,
	#[ serde( default ) ]
	pub nested: u64 ,
	/// The page that it was for, if one asked.
	#[ serde( default ) ]
	pub page: Option<Uuid> ,
	#[ serde( default ) ]
	pub is_job: bool ,
	#[ serde( default ) ]
	pub is_keyed: bool ,
}

impl Past {
	/// Makes one that only took time.
	#[ cfg( test ) ]
	pub fn new( at: Timestamp , took: u64 ) -> Self {
		Self {
			at ,
			took ,
			memory: 0 ,
			reused: false ,
			wait: 0 ,
			start: 0 ,
			nested: 0 ,
			page: None ,
			is_job: false ,
			is_keyed: false ,
		}
	}

	/// How long whoever called it waited, in milliseconds.
	pub fn whole( &self ) -> u64 {
		self.wait.saturating_add( self.start ).saturating_add( self.took )
	}
}

/// How many should be ready, and until when.
#[ derive( Clone , Copy , Debug , PartialEq , Eq ) ]
pub struct Wanted {
	pub count: usize ,
	pub lasts: Duration ,
}

impl Habit {
	pub fn add( &mut self , past: Past ) {
		// Calls end in another order than they start.
		let place = self.calls.partition_point( |other| other.at <= past.at );
		self.calls.insert( place , past );
		if self.calls.len() > KEPT {
			self.calls.pop_front();
		}
	}

	/// The calls that are kept, the oldest first.
	pub fn calls( &self ) -> impl Iterator<Item = &Past> {
		self.calls.iter()
	}

	pub fn dismissed( &self ) -> &[ String ] {
		&self.dismissed
	}

	pub fn dismiss( &mut self , advice: &str ) {
		if !self.dismissed.iter().any( |one| one == advice ) {
			self.dismissed.push( advice.to_owned() );
		}
	}

	/// When the last call started that could have used one that is ready.
	pub fn latest( &self ) -> Option<Timestamp> {
		self.counted().last().map( |past| past.at )
	}

	/// How many calls an hour there are.
	pub fn rate( &self , now: Timestamp ) -> f64 {
		let Some( first ) = self.calls.front() else { return 0.0 };
		// A few calls in the same second are not thousands an hour.
		let hours = ( seconds( first.at , now ) / 3600.0 ).max( 0.1 );
		f64::from( u32::try_from( self.calls.len() ).unwrap_or( u32::MAX ) ) / hours
	}

	/// How many to keep ready for how long after a call.
	pub fn wanted( &self , now: Timestamp , settings: &Settings ) -> Wanted {
		let calls: Vec<_> = self.counted().collect();
		if calls.len() < FEW {
			return Wanted { count: 1 , lasts: settings.ready_for };
		}
		let weight = |at: Timestamp| 0.5_f64.powf( seconds( at , now ) / HALF.as_secs_f64() );
		let gaps = calls.windows( 2 ).map( |two| ( seconds( two[ 0 ].at , two[ 1 ].at ) , weight( two[ 1 ].at ) ) );
		let gap = Duration::try_from_secs_f64( cover( gaps.collect() ) ).unwrap_or( Duration::MAX );
		if gap > settings.ready_longest {
			return Wanted { count: 0 , lasts: Duration::ZERO };
		}
		let overlaps = calls.iter().enumerate().map( |( place , call )| {
			let runs = |other: &&&Past| {
				seconds( other.at , call.at ) < Duration::from_millis( other.took ).as_secs_f64()
			};
			let before = calls[ ..place ].iter().filter( runs ).count();
			( f64::from( u32::try_from( before + 1 ).unwrap_or( u32::MAX ) ) , weight( call.at ) )
		} );
		let overlap = cover( overlaps.collect() );
		let count = ( 1..settings.ready_most )
			.find( |count| f64::from( u32::try_from( *count ).unwrap_or( u32::MAX ) ) >= overlap )
			.unwrap_or( settings.ready_most );
		Wanted { count , lasts: gap }
	}

	fn counted( &self ) -> impl Iterator<Item = &Past> {
		self.calls.iter().filter( |past| !past.reused )
	}
}

/// The time from one to the other. It is never less than nothing, also if someone has set the
/// clock.
fn seconds( from: Timestamp , to: Timestamp ) -> f64 {
	to.duration_since( from ).as_secs_f64().max( 0.0 )
}

/// The least number that covers enough of them, each with its weight.
fn cover( mut all: Vec<( f64 , f64 )> ) -> f64 {
	all.sort_by( |one , other| one.0.total_cmp( &other.0 ) );
	let enough = COVERED * all.iter().map( |( _ , weight )| weight ).sum::<f64>();
	let mut sum = 0.0;
	for ( number , weight ) in &all {
		sum += weight;
		// Sums of the same weights in another order can differ in the last digit.
		if sum >= enough * ( 1.0 - 1e-9 ) {
			return *number;
		}
	}
	all.last().map_or( 0.0 , |last| last.0 )
}

#[ cfg( test ) ]
mod tests {
	use jiff::ToSpan as _;

	use super::*;
	use crate::config::tests::sandboxes;

	const MINUTE: u64 = 60;
	const HOUR: u64 = 60 * MINUTE;

	/// Calls at these seconds, each of which takes this many milliseconds.
	fn habit( calls: impl IntoIterator<Item = ( u64 , u64 )> ) -> Habit {
		let mut habit = Habit::default();
		for ( at , took ) in calls {
			habit.add( Past::new( time( at ) , took ) );
		}
		habit
	}

	fn time( second: u64 ) -> Timestamp {
		Timestamp::UNIX_EPOCH + i64::try_from( second ).unwrap().seconds()
	}

	fn wanted( habit: &Habit , now: u64 ) -> ( usize , u64 ) {
		let Wanted { count , lasts } = habit.wanted( time( now ) , &sandboxes() );
		( count , lasts.as_secs() )
	}

	#[ test ]
	fn a_new_lambda() {
		assert_eq!( habit( [] ).latest() , None );
		for few in [ 1 , 9 ] {
			// Whatever the gaps are.
			let calls = ( 0..few ).map( |day| ( day * 24 * HOUR , 100 ) );
			assert_eq!( wanted( &habit( calls ) , 9 * 24 * HOUR ) , ( 1 , 10 * MINUTE ) , "{few}" );
		}
	}

	/// Someone works with an app for two hours each day, and it calls a lambda every four
	/// minutes. Another lambda runs twice a day, and a page calls one four times at once.
	#[ test ]
	fn a_week_of_calls() {
		let days = |calls: fn( u64 ) -> Vec<( u64 , u64 )>| {
			( 0..7 ).flat_map( move |day| {
				calls( 0 ).into_iter().map( move |( at , took )| ( day * 24 * HOUR + at , took ) )
			} )
		};
		let week = 7 * 24 * HOUR;
		let work =
			habit( days( |_| ( 0..30 ).map( |call| ( 9 * HOUR + call * 4 * MINUTE , 200 ) ).collect() ) );
		// 200 calls are left, and 6 of their gaps are nights, which is less than 5%.
		assert_eq!( wanted( &work , week ) , ( 1 , 4 * MINUTE ) );
		assert_eq!( work.latest() , Some( time( 6 * 24 * HOUR + 9 * HOUR + 29 * 4 * MINUTE ) ) );

		let nightly = habit( days( |_| vec![ ( 2 * HOUR , 60_000 ) , ( 14 * HOUR , 60_000 ) ] ) );
		assert_eq!( wanted( &nightly , week ) , ( 0 , 0 ) );

		// Four at once, every half hour in the day.
		let four = habit( days( |_| {
			let round = |round: u64| ( 0..4 ).map( move |_| ( 9 * HOUR + round * 30 * MINUTE , 900 ) );
			( 0..16 ).flat_map( round ).collect()
		} ) );
		assert_eq!( wanted( &four , week ) , ( 4 , 30 * MINUTE ) );

		// More than the most.
		let many = habit( ( 0..200 ).map( |call| ( call / 50 * 60 , 5000 ) ) );
		assert_eq!( wanted( &many , 240 ).0 , 5 );
	}

	/// What someone does now counts more than what they did a month ago.
	#[ test ]
	fn old_habits_fade() {
		let month = 30 * 24 * HOUR;
		let old = ( 0..60 ).map( |call| ( call * 50 * MINUTE , 100 ) );
		let new = ( 0..90 ).map( |call| ( month + call * MINUTE , 100 ) );
		assert_eq!( wanted( &habit( old.clone() ) , month ) , ( 1 , 50 * MINUTE ) );
		// The old ones are 40% of the calls, but far less of the weight.
		let both = habit( old.chain( new ) );
		assert_eq!( wanted( &both , month + 90 * MINUTE ) , ( 1 , MINUTE ) );
	}

	#[ test ]
	fn calls_that_had_no_use_for_one() {
		let mut one = habit( [ ( 0 , 100 ) ] );
		for second in 1..100 {
			one.add( Past { reused: true , ..Past::new( time( second ) , 100 ) } );
		}
		assert_eq!( one.latest() , Some( time( 0 ) ) );
		assert_eq!( wanted( &one , 100 ) , ( 1 , 10 * MINUTE ) );
		assert!( one.rate( time( 3600 ) ) > 90.0 );
	}

	#[ test ]
	fn only_the_last_ones_are_kept_in_order() {
		let mut all = habit( ( 0..500 ).rev().map( |second| ( second , 1 ) ) );
		assert_eq!( all.calls.len() , KEPT );
		assert!( all.calls.iter().is_sorted_by_key( |past| past.at ) );
		all.add( Past::new( time( 900 ) , 1 ) );
		assert_eq!( ( all.calls.len() , all.latest() ) , ( KEPT , Some( time( 900 ) ) ) );
	}
}
