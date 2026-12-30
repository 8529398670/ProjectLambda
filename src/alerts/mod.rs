//! Tells the owner that something needs them. What that is comes from the list of the screen
//! Needs attention, which is looked at every minute. Each problem is told once, and again only if
//! it gets worse or was gone in between. A message that no sender takes is tried again for a day.
//!
//! A message names pages, lambdas and repos, and nothing that a doc or a lambda says.

mod send;

use std::collections::{ BTreeMap , BTreeSet };
use std::sync::mpsc::{ RecvTimeoutError , SyncSender , sync_channel };
use std::sync::{ Arc , Mutex , MutexGuard , PoisonError };
use std::thread;
use std::time::Duration;

use anyhow::Result;
use jiff::{ SignedDuration , Timestamp };
use serde::{ Deserialize , Serialize };

pub use self::send::{ Curl , Message , Post , Sent };
use crate::config;
use crate::encryption::Uuid;
use crate::json::{ Json , Object };
use crate::log;
use crate::log::caught;
use crate::notices::{ self , Notice , Way };
use crate::people::{ self , People };
use crate::store::{ ALERTS , MESSAGES , Tx , WriteTx };

/// How often it looks.
const EVERY: Duration = Duration::from_secs( 60 );
/// How long a message is tried.
const TRIED_FOR: SignedDuration = SignedDuration::from_hours( 24 );
/// The first wait after a failure. Each one is twice as long, up to the last.
const FIRST_WAIT: SignedDuration = SignedDuration::from_mins( 1 );
const LAST_WAIT: SignedDuration = SignedDuration::from_mins( 60 );

/// Those of which a message is sent. The others only are on the screen.
pub( crate ) const TOLD: [ &str; 7 ] = [
	"backup_late" ,
	"disk" ,
	"lambda" ,
	"release" ,
	"restore_test_failed" ,
	"restore_test_late" ,
	"update_failed" ,
];

/// Something that needs the owner.
#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub struct Entry {
	pub kind: &'static str ,
	/// What it is about, or nothing.
	pub name: String ,
	/// More for the screen. It never goes into a message.
	pub reason: Option<String> ,
	/// How bad it is. Only one that gets worse has more than 0.
	pub level: u8 ,
}

/// What is known of a problem as long as it lasts.
#[ derive( Clone , Debug , Serialize , Deserialize ) ]
struct Known {
	since: Timestamp ,
	/// How bad it was when it was told last.
	told: u8 ,
	later: Option<Later> ,
}

/// That the owner put it off.
#[ derive( Clone , Copy , Debug , Serialize , Deserialize ) ]
struct Later {
	until: Timestamp ,
	/// If it gets worse than this, it is back.
	level: u8 ,
}

/// A message on its way to one sender.
#[ derive( Clone , Debug , Serialize , Deserialize ) ]
struct Waiting {
	to: String ,
	kind: String ,
	name: String ,
	made: Timestamp ,
	next: Timestamp ,
	wait: SignedDuration ,
}

/// What the text of a message is about when nothing is wrong.
const TEST: &str = "test";

/// Looks, remembers and sends.
pub struct Alerts {
	settings: config::Alerts ,
	people: Arc<People> ,
	post: Box<dyn Post> ,
	texts: Object ,
	/// What each sender said last, if that was no.
	problems: Mutex<BTreeMap<String , String>> ,
	/// Lets one send at a time.
	sending: Mutex<()> ,
}

fn lock<T>( one: &Mutex<T> ) -> MutexGuard<'_ , T> {
	// Whatever a panic leaves half done is done again.
	one.lock().unwrap_or_else( PoisonError::into_inner )
}

fn place_of( kind: &str , name: &str ) -> Vec<u8> {
	[ kind.as_bytes() , &[ 0 ] , name.as_bytes() ].concat()
}

/// Writes a message for every sender. It goes out as soon as a host runs.
///
/// # Errors
///
/// Those of the disk.
pub fn leave(
	tx: &WriteTx ,
	settings: &config::Alerts ,
	kind: &str ,
	name: &str ,
	now: Timestamp ,
) -> Result<()> {
	for sender in &settings.to {
		let one = Waiting {
			to: sender.kind.clone() ,
			kind: kind.to_owned() ,
			name: name.to_owned() ,
			made: now ,
			next: now ,
			wait: FIRST_WAIT ,
		};
		tx.put( MESSAGES , Uuid::random().as_bytes() , &one )?;
	}
	// It is in the list of the owner too, and on their devices. What brings it already does not
	// bring it twice.
	let Some( owner ) = people::owner_in( tx )? else { return Ok( () ) };
	let except: Vec<_> = settings.to.iter().map( |sender| sender.kind.as_str() ).collect();
	let notice =
		Notice::of_host( &format!( "alerts.{kind}" ) , &[ ( "name" , name ) ] , "/_host/attention" , now );
	let notice = notice.urgent().tagged( format!( "{kind} {name}" ) );
	notices::leave( tx , owner , &notice , Way { except: &except , ..Way::default() } ).map( drop )
}

impl Alerts {
	/// `texts` are those of `language.yaml`.
	#[ must_use ]
	pub fn new(
		settings: config::Alerts ,
		people: Arc<People> ,
		texts: Object ,
		post: Box<dyn Post> ,
	) -> Arc<Self> {
		let ( problems , sending ) = ( Mutex::default() , Mutex::default() );
		Arc::new( Self { settings , people , post , texts , problems , sending } )
	}

	/// Looks every minute from now on, until what this gives is dropped. It does nothing while
	/// `look` gives nothing.
	///
	/// # Errors
	///
	/// If there can be no thread.
	pub fn start(
		self: &Arc<Self> ,
		look: impl Fn() -> Result<Option<Vec<Entry>>> + Send + 'static ,
	) -> Result<SyncSender<()>> {
		let ( going , gone ) = sync_channel( 0 );
		let alerts = Arc::downgrade( self );
		thread::Builder::new().name( "alerts".to_owned() ).spawn( move || {
			while gone.recv_timeout( EVERY ) == Err( RecvTimeoutError::Timeout ) {
				let Some( alerts ) = alerts.upgrade() else { return };
				let now = Timestamp::now();
				let seen = match caught( &look ) {
					Ok( None ) => continue ,
					Ok( Some( all ) ) => caught( || alerts.look( &all , now ) ) ,
					Err( error ) => Err( error ) ,
				};
				if let Err( error ) = seen {
					log!( "[error] looking for what needs the owner: {error:#}" );
				}
				if let Err( error ) = caught( || alerts.send( now ) ) {
					log!( "[error] sending what needs the owner: {error:#}" );
				}
			}
		})?;
		Ok( going )
	}

	/// Compares what needs the owner now with what was known, and writes the messages.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn look( &self , all: &[ Entry ] , now: Timestamp ) -> Result<()> {
		self.people.database().update( |tx| {
			let mut there = BTreeSet::new();
			for one in all {
				let place = place_of( one.kind , &one.name );
				if !there.insert( place.clone() ) {
					continue;
				}
				let known: Option<Known> = tx.get( ALERTS , &place )?;
				let is_new = known.as_ref().is_none_or( |known| one.level > known.told );
				// One that was put off is told again once that is over.
				let is_back = known
					.as_ref()
					.is_some_and( |known| known.later.is_some_and( |later| later.until <= now ) );
				if !is_new && !is_back {
					continue;
				}
				let later = known.as_ref().and_then( |known| known.later );
				let later = later.filter( |later| later.until > now && one.level <= later.level );
				let since = known.map_or( now , |known| known.since );
				tx.put( ALERTS , &place , &Known { since , told: one.level , later } )?;
				if TOLD.contains( &one.kind ) && later.is_none() {
					self.write( tx , one.kind , &one.name , now )?;
				}
			}
			for place in tx.places( ALERTS , &[] , None , usize::MAX )? {
				if !there.contains( &place ) {
					tx.delete( ALERTS , &place )?;
				}
			}
			Ok( () )
		})
	}

	/// Tells something that happened and does not last.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn tell( &self , kind: &str ) -> Result<()> {
		self.people.database().update( |tx| self.write( tx , kind , "" , Timestamp::now() ) )
	}

	fn write( &self , tx: &WriteTx , kind: &str , name: &str , now: Timestamp ) -> Result<()> {
		leave( tx , &self.settings , kind , name , now )
	}

	/// Sends what waits and is due.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn send( &self , now: Timestamp ) -> Result<()> {
		let _one_at_a_time = lock( &self.sending );
		let database = self.people.database();
		for ( place , one ) in database.view( |tx| tx.all::<Waiting>( MESSAGES ) )? {
			if one.next > now {
				continue;
			}
			let sender = self.settings.to.iter().find( |sender| sender.kind == one.to );
			let sent = sender.map( |sender| self.post( sender , &one.kind , &one.name ) );
			if matches!( sent , Some( Sent::NotNow( _ ) ) ) && one.made + TRIED_FOR > now {
				let later = |one: &mut Waiting| {
					one.next = now + one.wait;
					one.wait = ( one.wait * 2 ).min( LAST_WAIT );
				};
				database.update( |tx| tx.change( MESSAGES , &place , later ) )?;
			} else {
				database.update( |tx| tx.delete( MESSAGES , &place ) )?;
			}
		}
		Ok( () )
	}

	fn post( &self , to: &config::Sender , kind: &str , name: &str ) -> Sent {
		let text = |key: &str| match self.texts.get( key ) {
			Some( Json::Text( text ) ) => text.replace( "{name}" , name ) ,
			_ => kind.to_owned() ,
		};
		let message = Message {
			title: text( "alerts.title" ) ,
			text: text( &format!( "alerts.{kind}" ) ) ,
			link: format!( "{}/_host/attention" , self.people.address() ) ,
		};
		let sent = self.post.send( to , &message );
		let mut problems = lock( &self.problems );
		match &sent {
			Sent::Taken => drop( problems.remove( &to.kind ) ) ,
			Sent::NotNow( problem ) | Sent::Refused( problem ) => {
				log!( "[alerts] {}: {problem}" , to.kind );
				problems.insert( to.kind.clone() , problem.clone() );
			}
		}
		sent
	}

	/// Sends a message to every sender now, and says what is wrong with each.
	#[ must_use ]
	pub fn test( &self ) -> Json {
		let all = self.settings.to.iter().map( |sender| {
			let problem = match self.post( sender , TEST , "" ) {
				Sent::Taken => None ,
				Sent::NotNow( problem ) | Sent::Refused( problem ) => Some( problem ) ,
			};
			Json::object( [ ( "kind" , sender.kind.as_str().into() ) , ( "problem" , problem.into() ) ] )
		});
		Json::object( [ ( "senders" , Json::List( all.collect() ) ) ] )
	}

	/// What the Host screen shows.
	#[ must_use ]
	pub fn show( &self ) -> Json {
		let problems = lock( &self.problems );
		let senders = self.settings.to.iter().map( |sender| {
			let problem = problems.get( &sender.kind ).cloned();
			Json::object( [ ( "kind" , sender.kind.as_str().into() ) , ( "problem" , problem.into() ) ] )
		});
		Json::object( [
			( "senders" , Json::List( senders.collect() ) ) ,
			( "watched_by" , self.settings.watched_by.as_str().into() ) ,
		])
	}

	/// What needs the owner about the alerts themselves.
	#[ must_use ]
	pub fn needs( &self ) -> Vec<Entry> {
		let entry =
			|kind , name: &str , reason| Entry { kind , name: name.to_owned() , reason , level: 0 };
		let mut found = Vec::new();
		if self.settings.to.is_empty() {
			found.push( entry( "senders" , "" , None ) );
		}
		for ( kind , problem ) in &*lock( &self.problems ) {
			found.push( entry( "sender_failed" , kind , Some( problem.clone() ) ) );
		}
		found
	}

	/// Puts something off for a time.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn put_off( &self , one: &Entry , time: SignedDuration , now: Timestamp ) -> Result<()> {
		self.people.database().update( |tx| {
			let place = place_of( one.kind , &one.name );
			let known: Option<Known> = tx.get( ALERTS , &place )?;
			let later = Some( Later { until: now + time , level: one.level } );
			let since = known.map_or( now , |known| known.since );
			tx.put( ALERTS , &place , &Known { since , told: one.level , later } )
		})
	}

	/// Leaves out what the owner put off, and gives how many that are.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn without_later( tx: &Tx , all: Vec<Entry> , now: Timestamp ) -> Result<( Vec<Entry> , usize )> {
		let ( mut left , mut count ) = ( Vec::new() , 0 );
		for one in all {
			let known: Option<Known> = tx.get( ALERTS , &place_of( one.kind , &one.name ) )?;
			let later = known.and_then( |known| known.later );
			if later.is_some_and( |later| later.until > now && one.level <= later.level ) {
				count += 1;
			} else {
				left.push( one );
			}
		}
		Ok( ( left , count ) )
	}
}

#[ cfg( test ) ]
pub( crate ) mod tests;
