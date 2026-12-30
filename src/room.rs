//! How much memory all requests together can use. The container ends a host that uses more
//! than it has, so a request that would need more is refused instead.

use std::any::Any;
use std::collections::HashMap;
use std::fmt;
use std::sync::atomic::{ AtomicUsize , Ordering };
use std::sync::{ Arc , Condvar , LazyLock , Mutex , MutexGuard , PoisonError };
use std::time::Duration;

use tokio::sync::Semaphore;

use crate::encryption::Uuid;

/// Who the memory is for. Each has a share of its own, so that strangers cannot take what
/// someone who is signed in needs.
#[ derive( Clone , Copy , Debug , PartialEq , Eq , Hash ) ]
pub enum Share {
	Strangers ,
	Known ,
	/// What docs take on their way out, until they are sent.
	Answers ,
	/// The pieces of files on their way in, and those that lambdas read.
	Files ,
}

impl Share {
	/// In bytes. The container gives the host 1 GB, and calls that wait and the rest of it
	/// need some too.
	pub fn most( self ) -> usize {
		match self {
			Self::Strangers => 40 * 1000 * 1000 ,
			Self::Known => 165 * 1000 * 1000 ,
			Self::Answers => 120 * 1000 * 1000 ,
			Self::Files => 70 * 1000 * 1000 ,
		}
	}

	fn used( self ) -> &'static AtomicUsize {
		static USED: [ AtomicUsize; 4 ] = [ const { AtomicUsize::new( 0 ) }; 4 ];
		&USED[ self as usize ]
	}
}

/// How much of [`Share::Known`] the requests of one browser, or of all lambdas, take together, so
/// that something is left for the others. One request of the largest size fits. All browsers of a
/// person together have twice that.
#[ derive( Clone , Debug ) ]
pub struct Part {
	used: Arc<AtomicUsize> ,
	/// The most of this one, in bytes.
	most: usize ,
	/// What it is in, and the most of that.
	above: Option<( Arc<AtomicUsize> , usize )> ,
}

impl Default for Part {
	fn default() -> Self {
		Self { used: Arc::default() , most: Self::MOST , above: None }
	}
}

impl Part {
	/// In bytes.
	pub const MOST: usize = 62 * 1000 * 1000;

	/// The part of one browser, inside this one of a person.
	#[ must_use ]
	pub fn below( &self ) -> Self {
		Self { above: Some( ( Arc::clone( &self.used ) , 2 * Self::MOST ) ) , ..Self::default() }
	}

	/// A smaller part inside this one, so that one cannot take all of it.
	#[ must_use ]
	pub fn of_most( &self , most: usize ) -> Self {
		Self { used: Arc::default() , most , above: Some( ( Arc::clone( &self.used ) , self.most ) ) }
	}

	fn take( &self , bytes: usize ) -> bool {
		if !take_from( &self.used , self.most , bytes ) {
			return false;
		}
		let fits = self.above.as_ref().is_none_or( |( above , most )| take_from( above , *most , bytes ) );
		if !fits {
			self.used.fetch_sub( bytes , Ordering::Relaxed );
		}
		fits
	}

	fn give_back( &self , bytes: usize ) {
		self.used.fetch_sub( bytes , Ordering::Relaxed );
		if let Some( ( above , _ ) ) = &self.above {
			above.fetch_sub( bytes , Ordering::Relaxed );
		}
	}

	/// Whether something uses it besides this one.
	#[ must_use ]
	pub fn is_used( &self ) -> bool {
		Arc::strong_count( &self.used ) > 1
	}
}

/// A piece of the memory. It is given back when this goes.
#[ derive( Debug ) ]
pub struct Held {
	share: Share ,
	part: Option<Part> ,
	/// Whose answer it is, once that counts.
	whose: Option<Asker> ,
	bytes: usize ,
}

/// What the answers of each person take that are not sent yet, and the files, in bytes.
static UNREAD: LazyLock<Mutex<HashMap<( Share , Asker ) , usize>>> = LazyLock::new( Mutex::default );

fn unread() -> MutexGuard<'static , HashMap<( Share , Asker ) , usize>> {
	UNREAD.lock().unwrap_or_else( PoisonError::into_inner )
}

impl Held {
	#[ must_use ]
	pub fn of( share: Share ) -> Self {
		Self::within( share , None )
	}

	/// The part is counted too, if there is one.
	#[ must_use ]
	pub fn within( share: Share , part: Option<Part> ) -> Self {
		Self { share , part , whose: None , bytes: 0 }
	}

	/// One that counts for a person from the start. It does not grow if they have more than a quarter
	/// of the share then and only a quarter is left for the others.
	#[ must_use ]
	pub( crate ) fn of_one( share: Share , part: Option<Part> , asker: Asker ) -> Self {
		Self { share , part , whose: Some( asker ) , bytes: 0 }
	}

	fn is_too_much( &self , bytes: usize ) -> bool {
		let Some( asker ) = self.whose else { return false };
		let own = unread().get( &( self.share , asker ) ).copied().unwrap_or_default();
		let ( most , used ) = ( self.share.most() , self.share.used().load( Ordering::Relaxed ) );
		own.saturating_add( bytes ) > most / 4 && used.saturating_add( bytes ) > most / 4 * 3
	}

	/// Counts it for a person until it goes. There is no room if they have more than a quarter of
	/// the share already and only a quarter is left for the others.
	#[ must_use ]
	pub( crate ) fn count_for( &mut self , asker: Asker ) -> bool {
		let ( most , used ) = ( self.share.most() , self.share.used().load( Ordering::Relaxed ) );
		let mut all = unread();
		let own = all.get( &( self.share , asker ) ).copied().unwrap_or_default() + self.bytes;
		if own > most / 4 && used > most / 4 * 3 {
			return false;
		}
		if self.whose.is_none() && self.bytes > 0 {
			all.insert( ( self.share , asker ) , own );
			self.whose = Some( asker );
		}
		true
	}

	/// Takes some more, or says that there is not enough left.
	#[ must_use ]
	pub fn grow( &mut self , bytes: usize ) -> bool {
		self.grow_to( bytes , self.share.most() )
	}

	/// The same for what takes long or needs a lot, so that a quarter is always left for the rest.
	#[ must_use ]
	pub fn grow_behind_others( &mut self , bytes: usize ) -> bool {
		self.grow_to( bytes , self.share.most() / 4 * 3 )
	}

	fn grow_to( &mut self , bytes: usize , most: usize ) -> bool {
		if self.share == Share::Files && self.is_too_much( bytes ) {
			return false;
		}
		if self.part.as_ref().is_some_and( |part| !part.take( bytes ) ) {
			return false;
		}
		let fits = take_from( self.share.used() , most , bytes );
		if fits {
			self.bytes += bytes;
			self.count_more( bytes );
		} else if let Some( part ) = &self.part {
			part.give_back( bytes );
		}
		fits
	}

	/// Gives some of it back.
	pub fn shrink( &mut self , bytes: usize ) {
		let bytes = bytes.min( self.bytes );
		self.bytes -= bytes;
		self.share.used().fetch_sub( bytes , Ordering::Relaxed );
		if let Some( asker ) = self.whose {
			let mut all = unread();
			let left = all
				.get( &( self.share , asker ) )
				.copied()
				.unwrap_or_default()
				.saturating_sub( bytes );
			if left == 0 {
				all.remove( &( self.share , asker ) );
			} else {
				all.insert( ( self.share , asker ) , left );
			}
		}
		if let Some( part ) = &self.part {
			part.give_back( bytes );
		}
	}

	/// Takes over what the other one holds. Both have to be of the same share.
	pub fn join( &mut self , mut other: Self ) {
		assert_eq!( self.share , other.share , "each share is counted on its own" );
		assert!( self.part.is_none() && other.part.is_none() , "so is each part" );
		assert!( other.whose.is_none() , "an answer is whole before it counts for somebody" );
		let more = std::mem::take( &mut other.bytes );
		self.bytes += more;
		self.count_more( more );
	}

	fn count_more( &self , bytes: usize ) {
		if let Some( asker ) = self.whose {
			*unread().entry( ( self.share , asker ) ).or_default() += bytes;
		}
	}
}

fn take_from( used: &AtomicUsize , most: usize , bytes: usize ) -> bool {
	let more = |used: usize| used.checked_add( bytes ).filter( |used| *used <= most );
	used.try_update( Ordering::Relaxed , Ordering::Relaxed , more ).is_ok()
}

impl Drop for Held {
	fn drop( &mut self ) {
		self.shrink( usize::MAX );
	}
}

/// What a request takes from the others for as long as it is worked on. A call that waits for
/// something slow gives it up before.
#[ derive( Clone , Default ) ]
pub struct Seat( Arc<Mutex<Option<Box<dyn Any + Send>>>> );

impl Seat {
	#[ must_use ]
	pub fn of( what: impl Send + 'static ) -> Self {
		Self( Arc::new( Mutex::new( Some( Box::new( what ) ) ) ) )
	}

	/// Waits for a place in each of these, one after the other.
	pub async fn in_all( turns: &[ Arc<Semaphore> ] ) -> Self {
		let mut held = Vec::new();
		for turns in turns {
			held.push( Arc::clone( turns ).acquire_owned().await.expect( "it is never closed" ) );
		}
		Self::of( held )
	}

	pub fn leave( &self ) {
		self.0.lock().unwrap_or_else( PoisonError::into_inner ).take();
	}
}

impl fmt::Debug for Seat {
	fn fmt( &self , out: &mut fmt::Formatter<'_> ) -> fmt::Result {
		out.write_str( "[seat]" )
	}
}

/// The account that something is for.
#[ derive( Clone , Copy , Debug , PartialEq , Eq , Hash ) ]
pub struct Asker( pub( crate ) usize );

impl Asker {
	/// The host itself, when it tidies up.
	pub const HOST: Self = Self( usize::MAX );

	/// The one with this ID, or a person.
	pub( crate ) fn of( id: Uuid ) -> Self {
		let [ first , .. ] = id.as_bytes().as_chunks::<8>().0 else { return Self::HOST };
		Self( usize::from_ne_bytes( *first ) )
	}
}

/// Lets only a few do something at once, because it takes memory that cannot be counted well
/// before. The others wait, and the people take turns: one that asks for a lot is only in their own
/// way.
#[ derive( Debug ) ]
pub struct Turns {
	at_once: usize ,
	/// How many of those one asker can have.
	most_running: usize ,
	/// How many one page can have, with those that wait.
	most_of_one: usize ,
	counts: Mutex<Counts> ,
	freed: Condvar ,
}

#[ derive( Debug , Default ) ]
struct Counts {
	line: Line<Asker> ,
	is_closed: bool ,
}

/// Those that have a turn and those that wait for one, in a fair order.
#[ derive( Debug ) ]
pub( crate ) struct Line<Who> {
	running: Vec<Place<Who>> ,
	waiting: Vec<Place<Who>> ,
	newest: u64 ,
	/// The round of the turn that began last.
	round: u64 ,
	/// Who had a turn in that round. They are behind those that wait for the next one.
	had: Vec<Who> ,
}

/// Where someone stands in the order: by round, and in one by who came first.
#[ derive( Clone , Copy , Debug , PartialEq , Eq ) ]
pub( crate ) struct Place<Who> {
	round: u64 ,
	/// No other place has it.
	pub own: u64 ,
	pub asker: Who ,
}

impl<Who> Default for Line<Who> {
	fn default() -> Self {
		let ( running , waiting , had ) = ( Vec::new() , Vec::new() , Vec::new() );
		Self { running , waiting , newest: 0 , round: 0 , had }
	}
}

impl<Who: Copy + PartialEq> Line<Who> {
	/// Everyone who has a turn or waits for one, of this asker.
	fn of( &self , asker: Who ) -> impl Iterator<Item = &Place<Who>> {
		self.running.iter().chain( &self.waiting ).filter( move |place| place.asker == asker )
	}

	/// How many of this asker wait.
	pub fn waiting_of( &self , asker: Who ) -> usize {
		self.waiting.iter().filter( |place| place.asker == asker ).count()
	}

	/// The place for one more. An asker has one turn a round.
	pub fn add( &mut self , asker: Who ) -> Place<Who> {
		let had = self.had.contains( &asker ).then_some( self.round + 1 );
		let after = self.of( asker ).map( |place| place.round + 1 ).chain( had ).max().unwrap_or( 0 );
		self.newest += 1;
		let place = Place { round: after.max( self.round ) , own: self.newest , asker };
		self.waiting.push( place );
		place
	}

	/// Takes a place out of those that wait.
	pub fn leave( &mut self , place: Place<Who> ) {
		self.waiting.retain( |other| other.own != place.own );
	}

	/// Gives a turn to one that has left.
	pub fn begin( &mut self , place: Place<Who> ) {
		if place.round > self.round {
			self.round = place.round;
			self.had.clear();
		}
		self.had.push( place.asker );
		self.running.push( place );
	}

	pub fn end( &mut self , place: Place<Who> ) {
		self.running.retain( |other| other.own != place.own );
	}

	/// Whose turn is next, of those who do not have as many as they can.
	fn next( &self , most: usize ) -> Option<&Place<Who>> {
		let has_most = |asker: Who| {
			self.running.iter().filter( |place| place.asker == asker ).count() >= most
		};
		let free = self.waiting.iter().filter( |place| !has_most( place.asker ) );
		free.min_by_key( |place| ( place.round , place.own ) )
	}

	/// Everyone who waits, the next one first.
	pub fn in_order( &self ) -> Vec<Place<Who>> {
		let mut all = self.waiting.clone();
		all.sort_by_key( |place| ( place.round , place.own ) );
		all
	}
}

/// Why there was no turn.
#[ derive( Clone , Copy , Debug , PartialEq , Eq ) ]
pub enum NoTurn {
	/// The page has as many as it can have.
	TooMany ,
	TooLate ,
	/// There are none any more.
	Closed ,
}

/// Is over when it goes.
#[ derive( Debug ) ]
pub struct Turn<'a>( &'a Turns , Place<Asker> );

impl Turns {
	#[ must_use ]
	pub fn new( at_once: usize ) -> Self {
		let ( most_running , most_of_one ) = ( usize::MAX , usize::MAX );
		let ( counts , freed ) = ( Mutex::default() , Condvar::new() );
		Self { at_once , most_running , most_of_one , counts , freed }
	}

	#[ must_use ]
	pub fn with_most( self , most_of_one: usize ) -> Self {
		Self { most_of_one , ..self }
	}

	/// Nobody has all of the turns, so that one is always free or in use by somebody else.
	#[ must_use ]
	pub fn with_one_left( self ) -> Self {
		Self { most_running: ( self.at_once - 1 ).max( 1 ) , ..self }
	}

	/// Waits for a turn.
	///
	/// # Errors
	///
	/// If it takes too long, if the page has too many, or if there are none any more.
	pub fn take( &self , asker: Asker , longest: Duration ) -> Result<Turn<'_> , NoTurn> {
		let mut counts = self.counts();
		if counts.line.of( asker ).count() >= self.most_of_one {
			return Err( NoTurn::TooMany );
		}
		let place = counts.line.add( asker );
		let has_to_wait = |counts: &Counts| {
			!counts.is_closed
				&& ( counts.line.running.len() >= self.at_once
					|| counts.line.next( self.most_running ) != Some( &place ) )
		};
		let waited = self.freed.wait_timeout_while( counts , longest , |counts| has_to_wait( counts ) );
		let ( mut counts , _ ) = waited.unwrap_or_else( PoisonError::into_inner );
		let is_too_late = has_to_wait( &counts );
		counts.line.leave( place );
		// Another one can be the next now.
		self.freed.notify_all();
		if counts.is_closed {
			return Err( NoTurn::Closed );
		}
		if is_too_late {
			return Err( NoTurn::TooLate );
		}
		counts.line.begin( place );
		Ok( Turn( self , place ) )
	}

	/// Sends away those that wait and everyone who comes later.
	pub fn close( &self ) {
		self.counts().is_closed = true;
		self.freed.notify_all();
	}

	fn counts( &self ) -> MutexGuard<'_ , Counts> {
		self.counts.lock().unwrap_or_else( PoisonError::into_inner )
	}
}

impl Drop for Turn<'_> {
	fn drop( &mut self ) {
		self.0.counts().line.end( self.1 );
		self.0.freed.notify_all();
	}
}

/// Bytes that hold their memory until they are gone.
pub struct HeldBytes {
	pub bytes: Vec<u8> ,
	pub held: Option<Held> ,
}

impl fmt::Debug for HeldBytes {
	fn fmt( &self , out: &mut fmt::Formatter<'_> ) -> fmt::Result {
		write!( out , "[{} bytes]" , self.bytes.len() )
	}
}

impl AsRef<[ u8 ]> for HeldBytes {
	fn as_ref( &self ) -> &[ u8 ] {
		&self.bytes
	}
}

#[ cfg( test ) ]
mod tests {
	use super::*;
	use crate::json::VALUES_TAKE;

	#[ test ]
	fn no_more_than_there_is() {
		let used = AtomicUsize::new( 0 );
		assert!( take_from( &used , 100 , 60 ) );
		assert!( !take_from( &used , 100 , 41 ) );
		assert!( take_from( &used , 100 , 40 ) );
		assert!( !take_from( &used , 100 , usize::MAX ) );
		assert_eq!( used.into_inner() , 100 );
	}

	#[ test ]
	fn a_part_leaves_something_for_the_others() {
		let part = Part::default();
		let mut one = Held::within( Share::Known , Some( part.clone() ) );
		let mut other = Held::within( Share::Known , Some( part.clone() ) );
		assert!( !one.grow( Part::MOST + 1 ) );
		assert!( one.grow( 600 ) && other.grow( 400 ) );
		other.shrink( 100 );
		assert_eq!( part.used.load( Ordering::Relaxed ) , 900 );
		assert!( !other.grow( Part::MOST - 899 ) );
		drop( one );
		assert_eq!( part.used.load( Ordering::Relaxed ) , 300 );
		drop( other );
		assert!( part.used.load( Ordering::Relaxed ) == 0 && !part.is_used() );
		// The largest request of the usual size, which counts twice, and its texts three times more
		// if it saves docs.
		const { assert!( 5 * 6_000_000 + 2 * 128 * 1024 + VALUES_TAKE <= Part::MOST ) };
		// Two that take all they can leave enough for 500 changes of 6 MB.
		assert!( 2 * Part::MOST + 38_000_000 <= Share::Known.most() );
	}

	#[ test ]
	fn only_a_few_at_once() {
		let turns = Turns::new( 1 );
		let ( short , long ) = ( Duration::from_millis( 50 ) , Duration::from_secs( 20 ) );
		let ( one , other ) = ( Asker( 1 ) , Asker( 2 ) );
		let first = turns.take( one , short ).unwrap();
		assert_eq!( turns.take( one , short ).unwrap_err() , NoTurn::TooLate );
		let was_there = AtomicUsize::new( 0 );
		std::thread::scope( |scope| {
			scope.spawn( || {
				let _turn = turns.take( one , long ).unwrap();
				was_there.store( 1 , Ordering::Relaxed );
			});
			while turns.counts().line.waiting.is_empty() {
				std::thread::yield_now();
			}
			drop( first );
			// Whoever asks again at once is behind the one that waited.
			let _turn = turns.take( one , long ).unwrap();
			assert_eq!( was_there.load( Ordering::Relaxed ) , 1 );
		});
		assert!( turns.take( other , short ).is_ok() );
	}

	#[ test ]
	fn people_take_turns() {
		let turns = Turns::new( 1 ).with_most( 4 );
		let ( greedy , other ) = ( Asker( 1 ) , Asker( 2 ) );
		let long = Duration::from_secs( 20 );
		let first = turns.take( greedy , long ).unwrap();
		let order = Mutex::new( Vec::new() );
		std::thread::scope( |scope| {
			for ( at , asker ) in [ greedy , greedy , greedy , other ].into_iter().enumerate() {
				let ( turns , order ) = ( &turns , &order );
				scope.spawn( move || {
					let _turn = turns.take( asker , long ).unwrap();
					order.lock().unwrap().push( at );
				});
				while turns.counts().line.waiting.len() <= at {
					std::thread::yield_now();
				}
			}
			assert_eq!( turns.take( greedy , long ).unwrap_err() , NoTurn::TooMany );
			drop( first );
		});
		// The other person came last and had to wait for one at most.
		let order = order.into_inner().unwrap();
		assert!( order[ ..2 ].contains( &3 ) , "{order:?}" );
		turns.close();
		assert_eq!( turns.take( other , long ).unwrap_err() , NoTurn::Closed );
	}

	#[ test ]
	fn nobody_has_all_of_the_turns() {
		let turns = Turns::new( 2 ).with_one_left();
		let ( greedy , other ) = ( Asker( 1 ) , Asker( 2 ) );
		let short = Duration::from_millis( 50 );
		let first = turns.take( greedy , short ).unwrap();
		std::thread::scope( |scope| {
			let more = scope.spawn( || turns.take( greedy , Duration::from_secs( 20 ) ).is_ok() );
			while turns.counts().line.waiting.is_empty() {
				std::thread::yield_now();
			}
			// The one that waits is before this one, and is not in its way.
			drop( turns.take( other , short ).unwrap() );
			assert!( !more.is_finished() );
			drop( first );
			assert!( more.join().unwrap() );
		});
	}

	/// Two pages that ask again and again, but never have two open, are not before one that waits.
	#[ test ]
	fn whoever_waits_gets_a_turn() {
		let [ a , b , c ] = [ 1 , 2 , 3 ].map( Asker );
		let mut line = Line::default();
		let begin = |line: &mut Line<Asker>| {
			let place = *line.next( usize::MAX ).unwrap();
			line.leave( place );
			line.begin( place );
			line.end( place );
			place.asker
		};
		for asker in [ a , a , a , b , c ] {
			line.add( asker );
		}
		let mut order = Vec::new();
		for _ in 0..9 {
			let asker = begin( &mut line );
			order.push( asker );
			if asker != a {
				line.add( asker );
			}
		}
		assert_eq!( order , [ a , b , c , a , b , c , a , b , c ] );
	}

	/// Whoever reads slowly cannot take the last quarter from the others.
	#[ test ]
	fn answers_leave_some_for_the_others() {
		// This share is not used by the tests beside it.
		let ( share , quarter ) = ( Share::Files , Share::Files.most() / 4 );
		let ( slow , other ) = ( Asker( 11 ) , Asker( 12 ) );
		let answer = |bytes: usize| {
			let mut held = Held::of( share );
			assert!( held.grow( bytes ) );
			held
		};
		let mut first = answer( quarter * 2 );
		assert!( first.count_for( slow ) , "nobody else has anything" );
		let mut second = answer( quarter + quarter / 4 );
		assert!( !second.count_for( slow ) );
		assert!( !second.count_for( other ) , "it is more than a quarter too" );
		drop( second );
		let mut small = answer( quarter + quarter / 8 - quarter / 4 );
		assert!( small.count_for( other ) );
		drop( first );
		assert!( !unread().contains_key( &( share , slow ) ) );
		assert!( small.grow( 10 ) );
		drop( small );
		// Files count from the start.
		let mut many: Vec<Held> = ( 0..8 ).map( |_| Held::of_one( share , None , slow ) ).collect();
		assert_eq!(
			many.iter_mut().filter_map( |one| one.grow( quarter / 2 ).then_some( () ) ).count() ,
			6
		);
		assert!( Held::of_one( share , None , other ).grow( quarter ) );
		drop( many );
		let mut alone = Held::of_one( share , None , slow );
		assert!( alone.grow( quarter * 3 ) , "nobody else wants it" );
		assert!( !alone.grow( quarter / 2 ) , "the last quarter is for the others" );
		drop( alone );
		assert!( !unread().contains_key( &( share , slow ) ) );
		assert!( !unread().contains_key( &( share , other ) ) );
	}

	#[ test ]
	fn strangers_take_nothing_from_the_others() {
		let mut strangers = Held::of( Share::Strangers );
		assert!( !strangers.grow( Share::Strangers.most() + 1 ) );
		// The whole share would get in the way of the tests that run at the same time.
		assert!( strangers.grow( 1000 ) );
		assert!( Share::Strangers.used().load( Ordering::Relaxed ) >= 1000 );
		strangers.shrink( 400 );
		assert_eq!( strangers.bytes , 600 );
		let together =
			[ Share::Strangers , Share::Known , Share::Answers , Share::Files ].map( Share::most );
		assert!( together.iter().sum::<usize>() < 400 * 1000 * 1000 );
	}
}
