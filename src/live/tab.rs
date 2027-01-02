//! The stream of one page.

use std::collections::{ BTreeMap , HashMap , VecDeque };
use std::fmt;
use std::sync::atomic::{ AtomicBool , Ordering };
use std::sync::{ Arc , Mutex , MutexGuard , PoisonError };
use std::time::{ Duration , Instant };

use tokio::sync::{ Notify , watch };
use tokio::task::spawn_blocking;
use tokio::time::{ sleep , sleep_until };

use super::{ Live , MOST_PLACES , Place };
use crate::always::Running;
use crate::collections::Collection;
use crate::encryption::Uuid;
use crate::json::Json;
use crate::keys::PAGE_KEY_LASTS;
use crate::log;
use crate::people::Instance;
use crate::wire::Reach;

/// How much can wait for a page that takes nothing, in bytes.
const MOST: usize = 1024 * 1024;

/// How often a stream looks for what nobody tells it: a right or a link that ended by its time.
const LOOKS: Duration = Duration::from_secs( 2 );

/// How long it waits at least between two looks at the docs. Many changes at once are one event.
const REST: Duration = Duration::from_millis( 60 );

const SECOND: Duration = Duration::from_secs( 1 );

pub( super ) struct Tab {
	pub id: Uuid ,
	pub reach: Arc<Reach> ,
	pub instance: Arc<Instance> ,
	inner: Mutex<Inner> ,
	notify: Notify ,
	/// Whether it may hear nothing any more.
	is_over: AtomicBool ,
	/// The always-on lambda that it is for, if it is not for a page.
	pub lambda: Option<Arc<Running>> ,
	/// What a lambda calls the docs that it listens to.
	pub names: BTreeMap<Uuid , String> ,
}

struct Inner {
	/// Each collection that the page can read, and how far it was told of its changes.
	watched: BTreeMap<String , ( Arc<Collection> , String )> ,
	/// What it was told last about the lists of each.
	lists: BTreeMap<String , [ Uuid; 2 ]> ,
	/// What it listens to, and who it was told has that open, if it wants to know.
	places: HashMap<Place , Option<Vec<Uuid>>> ,
	/// Each with the place that it was sent to.
	messages: VecDeque<( Uuid , String )> ,
	size: usize ,
	/// Whether messages were dropped since it took some.
	has_missed: bool ,
	/// When it began to count its messages, and how many there were since.
	sent: ( Instant , u64 ) ,
	is_told: bool ,
	/// How many notifications the person has not read, if that is news.
	unread: Option<u64> ,
	/// Whether there are other announcements.
	has_notes: bool ,
	/// Whether a lambda was told that it has to stop.
	is_asked: bool ,
}

impl Inner {
	fn add( &mut self , place: Uuid , event: String ) {
		if self.size + event.len() > MOST {
			// Whoever is that late does not need any of them any more.
			self.messages.clear();
			( self.size , self.has_missed ) = ( 0 , true );
		}
		self.size += event.len();
		self.messages.push_back( ( place , event ) );
	}
}

/// Counts one more of what can happen `most` times in a second, or says how long to wait.
fn count( sent: &mut ( Instant , u64 ) , most: u64 , now: Instant ) -> Option<Duration> {
	let age = now.saturating_duration_since( sent.0 );
	if age >= SECOND {
		*sent = ( now , 0 );
	} else if sent.1 >= most {
		return Some( SECOND.saturating_sub( age ) );
	}
	sent.1 += 1;
	None
}

impl fmt::Debug for Tab {
	fn fmt( &self , out: &mut fmt::Formatter<'_> ) -> fmt::Result {
		write!( out , "[tab {}]" , self.id )
	}
}

impl Tab {
	pub fn new(
		reach: Arc<Reach> ,
		instance: Arc<Instance> ,
		watched: BTreeMap<String , ( Arc<Collection> , String )> ,
	) -> Self {
		let inner = Inner {
			watched ,
			lists: BTreeMap::new() ,
			places: HashMap::new() ,
			messages: VecDeque::new() ,
			size: 0 ,
			has_missed: false ,
			sent: ( Instant::now() , 0 ) ,
			is_told: false ,
			unread: None ,
			has_notes: false ,
			is_asked: false ,
		};
		let ( notify , is_over ) = ( Notify::new() , AtomicBool::new( false ) );
		let ( id , inner ) = ( Uuid::random() , Mutex::new( inner ) );
		let ( lambda , names ) = ( None , BTreeMap::new() );
		Self { id , reach , instance , inner , notify , is_over , lambda , names }
	}

	/// Listens to one more place, if there are not too many.
	pub fn join( &self , place: &Place , is_here: bool ) -> bool {
		let mut inner = self.lock();
		if !inner.places.contains_key( place ) && inner.places.len() >= MOST_PLACES {
			return false;
		}
		let known = inner.places.entry( place.clone() ).or_default();
		if is_here && known.is_none() {
			// Nobody yet, so that whoever is there now is told.
			*known = Some( Vec::new() );
		}
		true
	}

	pub fn leave( &self , id: Uuid ) -> Vec<Place> {
		self.lock()
			.places
			.extract_if( |place , _| place.id() == id )
			.map( |( place , _ )| place )
			.collect()
	}

	/// How its events say which doc or group something is about.
	pub fn name_of( &self , place: Uuid ) -> ( &'static str , Json ) {
		match self.names.get( &place ) {
			Some( doc ) => ( "doc" , doc.as_str().into() ) ,
			None => ( "place" , place.into() ) ,
		}
	}

	pub fn hears( &self , place: &Place ) -> bool {
		self.lock().places.contains_key( place )
	}

	pub fn places( &self ) -> Vec<Place> {
		self.lock().places.keys().cloned().collect()
	}

	/// Counts one more message, or says how long to wait.
	pub fn count( &self , most: u64 , now: Instant ) -> Option<Duration> {
		count( &mut self.lock().sent , most , now )
	}

	pub fn tell( &self , place: Uuid , event: String ) {
		self.lock().add( place , event );
		self.wake();
	}

	pub fn tell_unread( &self , unread: u64 ) {
		self.lock().unread = Some( unread );
		self.wake();
	}

	pub fn tell_notes( &self ) {
		self.lock().has_notes = true;
		self.wake();
	}

	/// Lets the stream end.
	pub fn end( &self ) {
		self.is_over.store( true , Ordering::Relaxed );
		self.wake();
	}

	pub fn wake( &self ) {
		self.notify.notify_one();
	}

	fn lock( &self ) -> MutexGuard<'_ , Inner> {
		self.inner.lock().unwrap_or_else( PoisonError::into_inner )
	}
}

/// Gives the events of one page, as they come.
pub struct Listener {
	live: Arc<Live> ,
	tab: Arc<Tab> ,
	/// Moves with everything that is saved in the instance and can matter to a page.
	feed: watch::Receiver<()> ,
	stopping: watch::Receiver<bool> ,
	/// When the page has to ask for it anew, as it does for its key. What the page may read can be
	/// something else by then. One for a lambda goes on for as long as that runs.
	ends: Option<Instant> ,
	/// Whether there can be changes that it has not looked for.
	is_behind: bool ,
	looked: Instant ,
}

impl fmt::Debug for Listener {
	fn fmt( &self , out: &mut fmt::Formatter<'_> ) -> fmt::Result {
		self.tab.fmt( out )
	}
}

impl Drop for Listener {
	fn drop( &mut self ) {
		self.live.end( &self.tab );
	}
}

impl Listener {
	pub( super ) fn new(
		live: Arc<Live> ,
		tab: Arc<Tab> ,
		feed: watch::Receiver<()> ,
		stopping: watch::Receiver<bool> ,
	) -> Self {
		// What changed since the positions that it was given is new to it.
		let looked = Instant::now();
		let ends = tab.lambda.is_none().then( || looked + PAGE_KEY_LASTS.unsigned_abs() );
		Self { live , tab , feed , stopping , ends , is_behind: true , looked }
	}

	/// Whether nobody may listen any more, or the host stops.
	#[ must_use ]
	pub fn is_cut( &self ) -> bool {
		self.tab.reach.ending.is_over()
			|| self.tab.is_over.load( Ordering::Relaxed )
			|| self.ends.is_some_and( |ends| *self.stopping.borrow() || Instant::now() >= ends )
	}

	/// Gives what is new.
	pub async fn take( &mut self ) -> Vec<String> {
		let has_moved = self.feed.has_changed().unwrap_or_default();
		if has_moved {
			self.feed.mark_unchanged();
		}
		let ( live , tab ) = ( Arc::clone( &self.live ) , Arc::clone( &self.tab ) );
		let is_behind = has_moved || self.is_behind;
		if is_behind {
			self.looked = Instant::now();
		}
		// It reads the database, and nothing else may wait for that.
		match spawn_blocking( move || look( &live , &tab , is_behind ) ).await {
			Ok( Ok( ( events , more ) ) ) => {
				self.is_behind = more;
				events
			}
			Ok( Err( error ) ) => {
				log!( "[error] the stream of a page: {error:#}" );
				self.tab.is_over.store( true , Ordering::Relaxed );
				Vec::new()
			}
			Err( error ) => {
				log!( "[error] the stream of a page: {error}" );
				self.tab.is_over.store( true , Ordering::Relaxed );
				Vec::new()
			}
		}
	}

	/// Waits for something new, but not long.
	pub async fn wait( &mut self ) {
		if self.is_behind {
			return;
		}
		tokio::select! {
			() = self.tab.notify.notified() => {}
			Ok( () ) = self.feed.changed() => {
				// So that the next look sees it, also if nothing else comes.
				self.is_behind = true;
				sleep_until( ( self.looked + REST ).into() ).await;
			}
			Ok( () ) = self.stopping.changed() => {}
			() = sleep( LOOKS ) => {}
		}
	}
}

/// Looks for what is new for a page, and whether there is more of it.
fn look( live: &Live , tab: &Tab , is_behind: bool ) -> anyhow::Result<( Vec<String> , bool )> {
	let ( reach , instance ) = ( &tab.reach , &tab.instance );
	if let Some( visit ) = &reach.visit
		&& live.people.check_visit( reach , visit.link ).is_err()
	{
		tab.is_over.store( true , Ordering::Relaxed );
		return Ok( ( Vec::new() , false ) );
	}
	let ( mut events , mut more ) = ( Vec::new() , false );
	if !std::mem::replace( &mut tab.lock().is_told , true ) {
		let positions = tab
			.lock()
			.watched
			.iter()
			.map( |( name , ( _ , at ) )| ( name.clone() , at.as_str().into() ) )
			.collect();
		let id = tab.lambda.is_none().then_some( tab.id );
		let first = [ ( "kind" , "open".into() ) , ( "id" , id.into() ) , ( "at" , Json::Object( positions ) ) ];
		events.push( Json::object( first ).to_string() );
	}
	if let Some( why ) = tab.lambda.as_ref().and_then( |lambda| lambda.why() )
		&& !std::mem::replace( &mut tab.lock().is_asked , true )
	{
		let event = [ ( "kind" , "stop".into() ) , ( "reason" , why.name().into() ) ];
		events.push( Json::object( event ).to_string() );
	}

	// Nothing that was sent to a place goes on to whoever cannot read it any more.
	let mut lost = Vec::new();
	for place in tab.places() {
		if !Live::may_hear( reach , instance , &place )? {
			lost.push( place );
		}
	}
	for place in lost {
		tab.lock().places.remove( &place );
		live.be_gone( tab , &place );
		let event = [ ( "kind" , "left".into() ) , tab.name_of( place.id() ) ];
		events.push( Json::object( event ).to_string() );
	}

	if is_behind {
		let mut lists = BTreeMap::new();
		let watched: Vec<_> =
			tab.lock().watched.iter().map( |( name , at )| ( name.clone() , at.clone() ) ).collect();
		for ( name , ( collection , at ) ) in watched {
			// Somebody with a link hears nothing of who else is there, and what a link gives stays.
			if reach.visit.is_none() && tab.lambda.is_none() {
				let now = live.docs.lists_now( reach , &collection )?;
				if tab.lock().lists.insert( name.clone() , now ) != Some( now ) {
					lists.insert( name.clone() , Json::List( now.map( Json::from ).into() ) );
				}
			}
			let news = live.docs.news( reach , &collection , &at )?;
			more |= news.more;
			if news.next == at {
				continue;
			}
			if let Some( ( _ , at ) ) = tab.lock().watched.get_mut( &name ) {
				at.clone_from( &news.next );
			}
			// Something changed that is not for this account. It is not told of that.
			if news.items.is_empty() && news.lost.is_empty() && !news.is_anew {
				continue;
			}
			let event = [
				( "kind" , "changed".into() ) ,
				( "collection" , name.into() ) ,
				( "docs" , Json::List( news.items ) ) ,
				( "lost" , Json::List( news.lost ) ) ,
				( "next" , news.next.into() ) ,
			];
			events.push( Json::object( event ).to_string() );
		}
		if !lists.is_empty() {
			let event = [ ( "kind" , "lists".into() ) , ( "lists" , Json::Object( lists ) ) ];
			events.push( Json::object( event ).to_string() );
		}
	}

	let here: Vec<_> = {
		let inner = tab.lock();
		let told = inner.places.iter().filter_map( |( place , told )| Some( ( place , told.as_ref()? ) ) );
		told.map( |( place , told )| ( place.clone() , told.clone() ) ).collect()
	};
	for ( place , told ) in here {
		let now = live.who_is_at( reach.instance , &place );
		if now == told {
			continue;
		}
		let accounts = now.iter().map( |account| Json::from( *account ) ).collect();
		let event = [
			( "kind" , "here".into() ) ,
			( "place" , place.id().into() ) ,
			( "accounts" , Json::List( accounts ) ) ,
		];
		events.push( Json::object( event ).to_string() );
		if let Some( told ) = tab.lock().places.get_mut( &place ) {
			*told = Some( now );
		}
	}

	let mut inner = tab.lock();
	inner.size = 0;
	if let Some( unread ) = inner.unread.take() {
		let event = [ ( "kind" , "notices".into() ) , ( "unread" , unread.into() ) ];
		events.push( Json::object( event ).to_string() );
	}
	if std::mem::take( &mut inner.has_notes ) {
		events.push( r#"{"kind":"notes"}"#.to_owned() );
	}
	if std::mem::take( &mut inner.has_missed ) {
		events.push( r#"{"kind":"missed"}"#.to_owned() );
	}
	let messages = std::mem::take( &mut inner.messages );
	let is_open = |id: Uuid| inner.places.keys().any( |place| place.id() == id );
	events.extend(
		messages.into_iter().filter( |( place , _ )| is_open( *place ) ).map( |( _ , event )| event ) ,
	);
	Ok( ( events , more ) )
}

#[ cfg( test ) ]
mod tests {
	use super::*;

	#[ test ]
	fn whoever_takes_nothing_costs_little() {
		let mut inner = Inner {
			watched: BTreeMap::new() ,
			lists: BTreeMap::new() ,
			places: HashMap::new() ,
			messages: VecDeque::new() ,
			size: 0 ,
			has_missed: false ,
			sent: ( Instant::now() , 0 ) ,
			is_told: true ,
			unread: None ,
			has_notes: false ,
			is_asked: false ,
		};
		let place = Uuid::random();
		for _ in 0..1000 {
			inner.add( place , "a".repeat( 20_000 ) );
			assert!( inner.size <= MOST );
			assert_eq!(
				inner.size ,
				inner.messages.iter().map( |( _ , one )| one.len() ).sum::<usize>()
			);
		}
		assert!( inner.has_missed );
	}

	#[ test ]
	fn a_page_sends_so_many_in_a_second() {
		let mut sent = ( Instant::now() , 0 );
		let start = sent.0;
		assert!( ( 0..20 ).all( |_| count( &mut sent , 20 , start ).is_none() ) );
		assert!( count( &mut sent , 20 , start + SECOND / 2 ).is_some_and( |wait| wait <= SECOND / 2 ) );
		assert!( count( &mut sent , 20 , start + SECOND ).is_none() );
	}
}
