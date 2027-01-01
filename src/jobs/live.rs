//! What is only in memory of a job: how far it is, what it said, and whether it has to stop.

use std::collections::VecDeque;
use std::fmt;
use std::sync::{ Arc , Mutex , MutexGuard , PoisonError };
use std::time::Duration;

use jiff::Timestamp;
use tokio::sync::watch;
use tokio::time::sleep;

use super::record::State;
use crate::encryption::Uuid;
use crate::json::Json;
use crate::keys::Ending;
use crate::runner::Stop;

/// How much of what happened in one job is kept, in bytes.
const MOST: usize = 1024 * 1024;

/// About what each event takes besides its text, in bytes.
const AROUND: usize = 100;

/// How often whoever follows a job looks whether they still can.
const LOOKS: Duration = Duration::from_secs( 2 );

/// Why a job has to stop.
#[ derive( Clone , Copy , Debug , PartialEq , Eq ) ]
pub enum Why {
	Cancel ,
	HostStops ,
}

/// A job that waits, runs, or has ended a moment ago.
pub struct Live {
	pub id: Uuid ,
	/// Ends its lambda, and those that this one calls.
	pub stop: Arc<Stop> ,
	/// How many jobs started one another before this one.
	pub depth: usize ,
	/// Tells the places of its events from those before a restart of the host.
	name: String ,
	inner: Mutex<Inner> ,
	changed: watch::Sender<()> ,
}

struct Inner {
	state: State ,
	tries: u32 ,
	/// Until when it can run.
	ends: Option<Timestamp> ,
	why: Option<Why> ,
	/// Whether its lambda knows that.
	is_told: bool ,
	progress: Option<Json> ,
	note: Json ,
	events: VecDeque<Event> ,
	size: usize ,
	/// The number of the last event, and that of the last one that is not kept any more.
	last: u64 ,
	gone: u64 ,
}

struct Event {
	number: u64 ,
	kind: Kind ,
	text: String ,
}

#[ derive( Clone , Copy , PartialEq , Eq ) ]
enum Kind {
	State ,
	Progress ,
	Line ,
	Chunk ,
}

/// The job that a call belongs to.
#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub struct InJob {
	pub live: Arc<Live> ,
	/// Whether it is that of the job's own lambda, and not of one that this calls.
	pub is_own: bool ,
	/// The part of the job that this call is, in thousandths. Without one, what it says of its
	/// progress goes nowhere.
	pub part: Option<Part> ,
}

/// From where to where, of 1000.
pub type Part = ( u16 , u16 );

impl fmt::Debug for Live {
	fn fmt( &self , out: &mut fmt::Formatter<'_> ) -> fmt::Result {
		write!( out , "[job {}]" , self.id )
	}
}

impl PartialEq for Live {
	fn eq( &self , other: &Self ) -> bool {
		self.id == other.id
	}
}

impl Eq for Live {}

impl Live {
	pub( super ) fn new( id: Uuid , depth: usize , tries: u32 , note: Json ) -> Arc<Self> {
		let inner = Inner {
			state: State::Waiting ,
			tries ,
			ends: None ,
			why: None ,
			is_told: false ,
			progress: None ,
			note ,
			events: VecDeque::new() ,
			size: 0 ,
			last: 0 ,
			gone: 0 ,
		};
		let live = Self {
			id ,
			stop: Arc::default() ,
			depth ,
			name: Uuid::random().to_string()[ ..8 ].to_owned() ,
			inner: Mutex::new( inner ) ,
			changed: watch::Sender::new( () ) ,
		};
		live.tell_state( &mut live.lock() , None );
		Arc::new( live )
	}

	/// What its lambda is told about it.
	pub( crate ) fn for_lambda( &self ) -> Json {
		let inner = self.lock();
		Json::object( [
			( "id" , self.id.into() ) ,
			( "try" , u64::from( inner.tries ).into() ) ,
			( "note" , inner.note.clone() ) ,
		])
	}

	/// Until when it can run, once it does.
	pub( crate ) fn ends( &self ) -> Option<Timestamp> {
		self.lock().ends
	}

	/// Counts one more run of its lambda. The first one says until when all of them can go on.
	pub( super ) fn begin( &self , longest: Duration ) -> ( u32 , Timestamp ) {
		let mut inner = self.lock();
		let ends = *inner.ends.get_or_insert_with( || Timestamp::now() + longest );
		inner.tries += 1;
		inner.state = State::Running;
		self.tell_state( &mut inner , None );
		( inner.tries , ends )
	}

	/// Takes back a `begin` that could not be saved, so the job waits as before.
	pub( super ) fn wait_again( &self ) {
		let mut inner = self.lock();
		inner.ends = None;
		inner.tries = inner.tries.saturating_sub( 1 );
		inner.state = State::Waiting;
		self.tell_state( &mut inner , None );
	}

	/// Puts it back to waiting after the host had it stop, with all its time for the next run.
	pub( super ) fn go_on_later( &self ) {
		let mut inner = self.lock();
		( inner.why , inner.is_told , inner.ends ) = ( None , false , None );
		inner.state = State::Waiting;
		self.stop.forget();
		self.tell_state( &mut inner , None );
	}

	pub( super ) fn end( &self , state: State , code: Option<&str> ) {
		let mut inner = self.lock();
		inner.state = state;
		self.tell_state( &mut inner , code );
	}

	/// Has it stop within this time. That someone cancelled it counts more than that the host
	/// stops.
	pub( super ) fn ask_to_stop( &self , why: Why , within: Duration ) {
		let mut inner = self.lock();
		if inner.why != Some( Why::Cancel ) {
			inner.why = Some( why );
		}
		drop( inner );
		self.stop.within( within );
	}

	/// Why it has to stop, for its lambda.
	pub( super ) fn tell_why( &self ) -> Option<Why> {
		let mut inner = self.lock();
		inner.is_told |= inner.why.is_some();
		inner.why
	}

	/// Why it has to stop, and whether its lambda knows.
	pub( super ) fn why( &self ) -> ( Option<Why> , bool ) {
		let inner = self.lock();
		( inner.why , inner.is_told )
	}

	pub( super ) fn progress( &self ) -> Option<Json> {
		self.lock().progress.clone()
	}

	pub( super ) fn set_progress( &self , done: Option<Json> , text: Option<&str> ) {
		let done = done.map( |done| ( "done" , done ) );
		let text = text.map( |text| ( "text" , text.into() ) );
		let fields: Vec<_> = done.into_iter().chain( text ).collect();
		let mut inner = self.lock();
		inner.progress = Some( Json::object( fields.clone() ) );
		self.add( &mut inner , Kind::Progress , "progress" , fields );
	}

	pub( super ) fn set_note( &self , note: Json ) {
		self.lock().note = note;
	}

	pub( super ) fn send( &self , chunk: Json ) {
		self.add( &mut self.lock() , Kind::Chunk , "chunk" , [ ( "chunk" , chunk ) ] );
	}

	/// Adds a line that one of its lambdas wrote. The fields are JSON.
	pub( crate ) fn line( &self , level: &str , text: String , fields: Option<String> ) {
		let fields = fields.and_then( |fields| Json::parse( fields.as_bytes() ).ok() );
		let line =
			[ ( "time" , Timestamp::now().into() ) , ( "level" , level.into() ) , ( "text" , text.into() ) ];
		let line = line.into_iter().chain( fields.map( |fields| ( "fields" , fields ) ) );
		self.add( &mut self.lock() , Kind::Line , "line" , line );
	}

	/// The lines that are kept, and whether some are not any more.
	pub( super ) fn lines( &self ) -> ( bool , Vec<Json> ) {
		let inner = self.lock();
		let lines = inner.events.iter().filter( |event| event.kind == Kind::Line );
		let read = lines.filter_map( |event| Json::parse( event.text.as_bytes() ).ok() );
		let mut lines: Vec<_> = read.collect();
		for line in &mut lines {
			if let Json::Object( line ) = line {
				line.remove( "at" );
				line.remove( "kind" );
			}
		}
		( inner.gone > 0 , lines )
	}

	fn tell_state( &self , inner: &mut Inner , code: Option<&str> ) {
		let ( state , tries ) = ( inner.state.name().into() , u64::from( inner.tries ).into() );
		let code = code.map( |code| ( "code" , code.into() ) );
		let fields = [ ( "state" , state ) , ( "try" , tries ) ].into_iter().chain( code );
		self.add( inner , Kind::State , "state" , fields );
	}

	fn add<'a>(
		&self ,
		inner: &mut Inner ,
		kind: Kind ,
		name: &'a str ,
		fields: impl IntoIterator<Item = ( &'a str , Json )> ,
	) {
		// Nobody needs to know how far it was before.
		if kind == Kind::Progress
			&& let Some( last ) = inner.events.pop_back_if( |last| last.kind == kind )
		{
			inner.size -= last.text.len() + AROUND;
		}
		inner.last += 1;
		let text = self.write( inner.last , name , fields );
		inner.size += text.len() + AROUND;
		inner.events.push_back( Event { number: inner.last , kind , text } );
		while inner.size > MOST {
			let Some( old ) = inner.events.pop_front() else { break };
			inner.size -= old.text.len() + AROUND;
			inner.gone = old.number;
		}
		self.changed.send_replace( () );
	}

	fn write<'a>(
		&self ,
		number: u64 ,
		name: &'a str ,
		fields: impl IntoIterator<Item = ( &'a str , Json )> ,
	) -> String {
		let place = [ ( "at" , format!( "{}.{number}" , self.name ).into() ) , ( "kind" , name.into() ) ];
		Json::object( place.into_iter().chain( fields ) ).to_string()
	}

	/// The number in a place that this gave, or 0 for any other one.
	fn number_of( &self , place: Option<&str> ) -> u64 {
		let number = place.and_then( |place| place.split_once( '.' ) );
		let number = number.filter( |( name , _ )| *name == self.name );
		let number = number.and_then( |( _ , number )| number.parse().ok() );
		number.filter( |number| *number <= self.lock().last ).unwrap_or( 0 )
	}

	/// Gives every event after this one, the number of the last, and whether there will be no
	/// more. If some are gone, it says so, and how the job is now.
	fn after( &self , number: u64 ) -> ( Vec<String> , u64 , bool ) {
		let inner = self.lock();
		let mut found = Vec::new();
		if number < inner.gone {
			let at = inner.gone;
			let state =
				[ ( "state" , inner.state.name().into() ) , ( "try" , u64::from( inner.tries ).into() ) ];
			found.push( self.write( at , "missed" , [] ) );
			found.push( self.write( at , "state" , state ) );
			if let Some( Json::Object( progress ) ) = &inner.progress {
				let fields =
					progress.iter().map( |( name , value )| ( name.as_str() , value.clone() ) );
				found.push( self.write( at , "progress" , fields ) );
			}
		}
		let new = inner.events.iter().filter( |event| event.number > number );
		found.extend( new.map( |event| event.text.clone() ) );
		( found , inner.last , inner.state.is_end() )
	}

	fn lock( &self ) -> MutexGuard<'_ , Inner> {
		// A panic cannot leave it half changed.
		self.inner.lock().unwrap_or_else( PoisonError::into_inner )
	}
}

/// What happens in a job, for one page that listens.
#[ derive( Debug ) ]
pub struct Follower {
	/// None if all there is to say is in `first`.
	live: Option<Arc<Live>> ,
	first: Vec<String> ,
	last: u64 ,
	changed: watch::Receiver<()> ,
	/// Of the page.
	ending: Ending ,
	stopping: watch::Receiver<bool> ,
}

impl Follower {
	/// Follows a job from the event after this place.
	pub( super ) fn new(
		live: Arc<Live> ,
		after: Option<&str> ,
		ending: Ending ,
		stopping: watch::Receiver<bool> ,
	) -> Self {
		// Before it looks for the first time, so that it misses nothing.
		let changed = live.changed.subscribe();
		let last = live.number_of( after );
		Self { live: Some( live ) , first: Vec::new() , last , changed , ending , stopping }
	}

	/// For a job of which only the end is known.
	pub( super ) fn of_ended(
		state: State ,
		tries: u32 ,
		ending: Ending ,
		stopping: watch::Receiver<bool> ,
	) -> Self {
		let state = Json::object( [
			( "at" , "0.0".into() ) ,
			( "kind" , "state".into() ) ,
			( "state" , state.name().into() ) ,
			( "try" , u64::from( tries ).into() ) ,
		]);
		let ( first , changed ) = ( vec![ state.to_string() ] , watch::channel( () ).1 );
		Self { live: None , first , last: 0 , changed , ending , stopping }
	}

	/// Gives the events that are new, and whether these are the last.
	pub fn take( &mut self ) -> ( Vec<String> , bool ) {
		let Some( live ) = &self.live else { return ( std::mem::take( &mut self.first ) , true ) };
		let ( found , last , is_end ) = live.after( self.last );
		self.last = last;
		( found , is_end )
	}

	/// Whether nobody may listen any more, or the host stops.
	#[ must_use ]
	pub fn is_cut( &self ) -> bool {
		self.ending.is_over() || *self.stopping.borrow()
	}

	/// Waits for something new, but not long.
	pub async fn wait( &mut self ) {
		tokio::select! {
			// Without the other end, only the time counts.
			Ok( () ) = self.changed.changed() => {}
			Ok( () ) = self.stopping.changed() => {}
			() = sleep( LOOKS ) => {}
		}
	}
}

#[ cfg( test ) ]
mod tests {
	use super::*;

	fn text( value: &Json ) -> String {
		let Json::Text( text ) = value else { panic!( "{value}" ) };
		text.clone()
	}

	fn kinds( events: &[ String ] ) -> Vec<String> {
		let read = |event: &String| {
			let Ok( Json::Object( event ) ) = Json::parse( event.as_bytes() ) else { panic!() };
			text( &event[ "kind" ] )
		};
		events.iter().map( read ).collect()
	}

	fn follow( live: &Arc<Live> , after: Option<&str> ) -> Follower {
		Follower::new( Arc::clone( live ) , after , Ending::default() , watch::channel( false ).1 )
	}

	fn place( event: &str ) -> String {
		let Ok( Json::Object( event ) ) = Json::parse( event.as_bytes() ) else { panic!() };
		text( &event[ "at" ] )
	}

	#[ test ]
	fn each_event_comes_once() {
		let live = Live::new( Uuid::random() , 0 , 0 , Json::Null );
		let mut one = follow( &live , None );
		live.begin( Duration::from_secs( 60 ) );
		live.set_progress( Some( 1.into() ) , None );
		live.send( "a".into() );
		let ( events , is_end ) = one.take();
		assert_eq!( kinds( &events ) , [ "state" , "state" , "progress" , "chunk" ] );
		assert!( !is_end && one.take().0.is_empty() );

		// Whoever comes back goes on after what they had.
		let after = place( &events[ 1 ] );
		assert_eq!( kinds( &follow( &live , Some( &after ) ).take().0 ) , [ "progress" , "chunk" ] );
		live.set_progress( None , Some( "x" ) );
		live.set_progress( None , Some( "y" ) );
		let ( events , _ ) = one.take();
		assert!( events.len() == 1 && events[ 0 ].contains( "\"y\"" ) , "{events:?}" );
		live.end( State::Finished , None );
		assert!( matches!( one.take() , ( events , true ) if events.len() == 1 ) );

		// One from before a restart, or that nobody gave, starts anew.
		for other in [ "00000000.3" , "x" , &format!( "{}.99" , live.name ) ] {
			assert_eq!( follow( &live , Some( other ) ).take().0.len() , 6 , "{other}" );
		}
	}

	#[ test ]
	fn old_events_go() {
		let live = Live::new( Uuid::random() , 0 , 0 , Json::Null );
		live.set_progress( Some( 1.into() ) , None );
		let mut one = follow( &live , None );
		let chunk = "x".repeat( 64 * 1024 );
		for _ in 0..40 {
			live.send( chunk.as_str().into() );
		}
		assert!( live.lock().size <= MOST );
		let ( events , _ ) = one.take();
		assert_eq!( kinds( &events )[ ..4 ] , [ "missed" , "state" , "progress" , "chunk" ] );
		// Nothing is told twice after the note that some are missing.
		let rest = follow( &live , Some( &place( &events[ 1 ] ) ) ).take().0;
		assert_eq!( rest , events[ 3.. ] );
	}
}
