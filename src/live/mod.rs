//! What an open page hears by itself: which docs changed, what others send to it, and who else has
//! a doc open. Nothing here is saved. After a break the browser says how far it had come, and gets
//! what it missed from the docs themselves.

mod lambda;
mod tab;

pub use self::tab::Listener;

use std::collections::{ BTreeMap , BTreeSet , HashMap };
use std::sync::{ Arc , Mutex , MutexGuard , PoisonError };
use std::time::{ Duration , Instant };

use anyhow::Result;
use tokio::sync::watch;

use self::tab::Tab;
use crate::collections::Collection;
use crate::docs::{ Docs , open_place };
use crate::encryption::Uuid;
use crate::json::Json;
use crate::lists;
use crate::lists::text::Can;
use crate::people::{ Instance , People };
use crate::wire::{ Access , Beside , Call , Failure , Follows , Input , Kind , Reach , Registry , Verb };

/// The longest message, as it is sent. What is sealed and written in Base64 is longer than what
/// was in it, which can be 16 KB.
const MOST_MESSAGE: usize = 23 * 1024;

/// How many docs and groups one page can listen to.
const MOST_PLACES: usize = 50;

/// How long somebody is said to have a doc open after their browser last said so.
const HERE_FOR: Duration = Duration::from_secs( 30 );

/// How long that is after its stream ended. Most open another one at once.
const HERE_AFTER: Duration = Duration::from_secs( 5 );

/// A doc or a group, which everybody who can read it can send to.
#[ derive( Clone , Debug , PartialEq , Eq , PartialOrd , Ord , Hash ) ]
pub( crate ) enum Place {
	Doc { collection: Uuid , doc: Uuid } ,
	Group( Uuid ) ,
}

impl Place {
	/// What messages are bound to, and events name.
	fn id( &self ) -> Uuid {
		match self {
			Self::Doc { doc , .. } => *doc ,
			Self::Group( group ) => *group ,
		}
	}
}

/// Who has each place open, by the tab, and until when that counts.
type Present = HashMap<( Uuid , Place ) , HashMap<Uuid , ( Uuid , Instant )>>;

/// The `live.*` and `channels.*` verbs.
pub struct Live {
	docs: Arc<Docs> ,
	people: Arc<People> ,
	/// How many messages one page can send in a second.
	messages: u64 ,
	stopping: watch::Receiver<bool> ,
	tabs: Mutex<HashMap<Uuid , Arc<Tab>>> ,
	present: Mutex<Present> ,
}

impl Live {
	#[ must_use ]
	pub fn new(
		docs: Arc<Docs> ,
		people: Arc<People> ,
		messages: u64 ,
		stopping: watch::Receiver<bool> ,
	) -> Arc<Self> {
		let ( tabs , present ) = ( Mutex::default() , Mutex::default() );
		Arc::new( Self { docs , people , messages , stopping , tabs , present } )
	}

	/// Adds the verbs of this module. None of them changes anything that is saved.
	pub fn register( self: &Arc<Self> , registry: &mut Registry ) {
		const PAGE: &[ Kind ] = &[ Kind::Page ];
		const EITHER: &[ Kind ] = &[ Kind::Page , Kind::Visitor ];
		type Run = fn( &Arc<Live> , &mut Call , &Input ) -> Result<Json>;
		let verbs: [ ( _ , _ , Run ); 4 ] = [
			( "live.open" , EITHER , Self::open ) ,
			( "live.join" , EITHER , Self::join ) ,
			( "live.leave" , EITHER , Self::leave ) ,
			( "channels.send" , PAGE , Self::send ) ,
		];
		for ( name , callers , run ) in verbs {
			let live = Arc::clone( self );
			let verb = Verb { name , callers , changes: false , before_setup: false };
			registry.add( verb , move |call , input| run( &live , call , input ) );
		}
		self.register_for_lambdas( registry );
	}

	/// Begins the stream of a page. It says what changes in every collection that the page can
	/// read, after the positions in `after`, or from now on.
	fn open( self: &Arc<Self> , call: &mut Call , input: &Input ) -> Result<Json> {
		if !call.can_follow {
			let message = "This works only through /_host/sealed-stream.";
			return Err( Failure::not_supported( message ).into() );
		}
		let reach = Arc::clone( call.caller.reach_arc().ok_or_else( Failure::key_expired )? );
		let instance = self.people.instance( reach.instance ).ok_or_else( Failure::key_expired )?;
		let given = match input.value( "after" ) {
			None => None ,
			Some( Json::Object( given ) ) => Some( given ) ,
			Some( _ ) => {
				return Err( Failure::bad_input( "after" , "after must be an object." ).into() );
			}
		};
		// The one that this page had. The host can be the last to hear that it broke.
		if input.value( "old" ).is_some()
			&& let Ok( old ) = self.tab_named( &reach , input , "old" )
		{
			old.end();
		}
		// Before the positions, so that nothing in between is missed.
		let feed = instance.database.feed();
		let mut watched: BTreeMap<String , ( Arc<Collection> , String )> = BTreeMap::new();
		for ( name , access ) in &reach.collections {
			let Some( collection ) = instance.collections.find( name ) else { continue };
			if *access < Access::Read {
				continue;
			}
			let known = given.and_then( |given| given.get( name ) );
			let position = match known {
				Some( Json::Text( known ) ) if !known.is_empty() => {
					self.docs.check_position( &reach , &collection , known )?;
					known.clone()
				}
				_ => self.docs.position_now( &reach , &collection )? ,
			};
			watched.insert( name.clone() , ( collection , position ) );
		}
		let tab = Arc::new( Tab::new( Arc::clone( &reach ) , instance , watched ) );
		self.tabs().insert( tab.id , Arc::clone( &tab ) );
		let listener = Listener::new( Arc::clone( self ) , tab , feed , self.stopping.clone() );
		call.gives_beside = Some( Beside::Follow( Box::new( Follows::Tab( listener ) ) ) );
		Ok( Json::object( [] ) )
	}

	/// Begins to give a page what is sent to a doc or a group. With `here` it is also told who
	/// has that open, and counts as somebody who does. A browser says so again and again.
	fn join( self: &Arc<Self> , call: &mut Call , input: &Input ) -> Result<Json> {
		let reach = call.reach()?;
		let tab = self.tab_of( reach , input )?;
		let place = self.read_place( reach , &tab.instance , input )?;
		let is_here = input.flag( "here" )?;
		if is_here && reach.visit.is_some() {
			return Err( Failure::not_allowed( "A link cannot be used for that." ).into() );
		}
		if !tab.join( &place , is_here ) {
			let message = format!( "A page can listen to {MOST_PLACES} docs and groups at once." );
			return Err( Failure::not_allowed( &message ).into() );
		}
		if is_here {
			let mut present = self.present();
			let all = present.entry( ( reach.instance , place.clone() ) ).or_default();
			let is_new =
				all.insert( tab.id , ( reach.account , Instant::now() + HERE_FOR ) ).is_none();
			drop( present );
			if is_new {
				self.wake( reach.instance , &place );
			}
		}
		Ok( Json::object( [ ( "place" , place.id().into() ) ] ) )
	}

	fn leave( self: &Arc<Self> , call: &mut Call , input: &Input ) -> Result<Json> {
		let reach = call.reach()?;
		let tab = self.tab_of( reach , input )?;
		// It can be one that the account cannot read any more.
		let id = read_uuid( input , "place" )?;
		for place in tab.leave( id ) {
			self.be_gone( &tab , &place );
		}
		Ok( Json::object( [] ) )
	}

	/// Gives a message to every page that listens to a doc or a group, but this one. The host
	/// does not look into it, and keeps nothing.
	fn send( self: &Arc<Self> , call: &mut Call , input: &Input ) -> Result<Json> {
		let reach = call.reach()?;
		let tab = self.tab_of( reach , input )?;
		if let Some( wait ) = tab.count( self.messages , Instant::now() ) {
			return Err( Failure::too_many_requests( wait ).into() );
		}
		let place = self.read_place( reach , &tab.instance , input )?;
		// It changes nothing, but others see it, so it is for whoever can change something there.
		let can = open_place( reach , &tab.instance , &place )?;
		if can.is_none_or( |can| can < Can::Add ) || !self.people.may_change( reach.account )? {
			return Err( Failure::read_only().into() );
		}
		// Whoever was taken off a group knows its older secrets.
		if let ( Place::Group( group ) , Some( secret ) ) = ( &place , input.optional_number( "secret" )? ) {
			let newest = tab.instance.database.view( |tx| lists::find( tx , *group ) )?;
			if newest.is_none_or( |( _ , list )| list.secret.number != secret ) {
				return Err( Failure::changed( None ).into() );
			}
		}
		let ( from , message ) = ( read_uuid( input , "from" )? , input.text( "message" )? );
		if message.len() > MOST_MESSAGE {
			let ( most , size ) = ( MOST_MESSAGE as u64 , message.len() as u64 );
			return Err( Failure::too_big( most , size ).into() );
		}
		let number = input.optional_number( "number" )?.filter( |number| *number > 0 );
		let number =
			number.ok_or_else( || Failure::bad_input( "number" , "number must be 1 or more." ) )?;
		let parts = [
			( "kind" , "message".into() ) ,
			( "place" , place.id().into() ) ,
			( "from" , from.into() ) ,
			( "number" , number.into() ) ,
			( "message" , message.into() ) ,
		];
		let event = Json::object( parts.clone() ).to_string();
		let named = parts.into_iter().chain( [ ( "by" , reach.account.into() ) ] );
		let named = Json::object( named ).to_string();
		for other in self.others( reach.instance , &place ) {
			if other.id != tab.id {
				if other.lambda.is_some() {
					// Nothing that is sealed gets here, so it is what the page sent.
					if let Some( event ) =
						lambda::heard( &other , place.id() , reach.account , message )
					{
						other.tell( place.id() , event );
					}
					continue;
				}
				// Whoever has only a link is not told who anybody is.
				let event = if other.reach.visit.is_some() { &event } else { &named };
				other.tell( place.id() , event.clone() );
			}
		}
		Ok( Json::object( [] ) )
	}

	/// The stream of the same page. It has the same key, or the one after that.
	fn tab_of( &self , reach: &Reach , input: &Input ) -> Result<Arc<Tab> , Failure> {
		self.tab_named( reach , input , "stream" )
	}

	fn tab_named( &self , reach: &Reach , input: &Input , name: &str ) -> Result<Arc<Tab> , Failure> {
		let id = read_uuid( input , name )?;
		let found = self.tabs().get( &id ).cloned();
		let is_same = |tab: &Arc<Tab>| {
			let other = &tab.reach;
			( other.instance , other.account , other.app , other.piece )
				== ( reach.instance , reach.account , reach.app , reach.piece )
		};
		// The browser opens another one then.
		found.filter( is_same ).ok_or_else( || Failure::not_found( "There is no such stream." ) )
	}

	fn read_place( &self , reach: &Reach , instance: &Instance , input: &Input ) -> Result<Place> {
		if let Some( group ) = input.optional_text( "group" )? {
			let group = group.parse().map_err( |_| {
				Failure::bad_input( "group" , "group must be a UUID in lowercase." )
			})?;
			let place = Place::Group( group );
			if reach.visit.is_some() || open_place( reach , instance , &place )?.is_none() {
				return Err( Failure::not_found( "There is no such group." ).into() );
			}
			return Ok( place );
		}
		let ( collection , doc ) = self.docs.find_open( reach , instance , input )?;
		Ok( Place::Doc { collection , doc } )
	}

	/// Whether a page may still hear of a place.
	fn may_hear( reach: &Reach , instance: &Instance , place: &Place ) -> Result<bool> {
		Ok( open_place( reach , instance , place )?.is_some() )
	}

	/// Lets the open pages of a person know how many notifications they have not read.
	pub( crate ) fn tell_unread( &self , accounts: &BTreeSet<Uuid> , unread: u64 ) {
		for tab in self.tabs().values() {
			if tab.reach.visit.is_none()
				&& tab.lambda.is_none()
				&& accounts.contains( &tab.reach.account )
			{
				tab.tell_unread( unread );
			}
		}
	}

	/// Lets every open page know that there are other announcements. A link gets none.
	pub( crate ) fn tell_notes( &self ) {
		let of_pages = |tab: &&Arc<Tab>| tab.reach.visit.is_none() && tab.lambda.is_none();
		for tab in self.tabs().values().filter( of_pages ) {
			tab.tell_notes();
		}
	}

	fn others( &self , instance: Uuid , place: &Place ) -> Vec<Arc<Tab>> {
		let tabs = self.tabs();
		let here = tabs.values().filter( |tab| tab.reach.instance == instance && tab.hears( place ) );
		here.map( Arc::clone ).collect()
	}

	fn wake( &self , instance: Uuid , place: &Place ) {
		for tab in self.others( instance , place ) {
			tab.wake();
		}
	}

	/// The accounts that have a place open now, each once.
	fn who_is_at( &self , instance: Uuid , place: &Place ) -> Vec<Uuid> {
		let mut present = self.present();
		let Some( all ) = present.get_mut( &( instance , place.clone() ) ) else { return Vec::new() };
		all.retain( |_ , ( _ , ends )| Instant::now() < *ends );
		let mut found: Vec<_> = all.values().map( |( account , _ )| *account ).collect();
		if found.is_empty() {
			present.remove( &( instance , place.clone() ) );
		}
		found.sort_unstable();
		found.dedup();
		found
	}

	fn be_gone( &self , tab: &Tab , place: &Place ) {
		let key = ( tab.reach.instance , place.clone() );
		let was_there =
			self.present().get_mut( &key ).is_some_and( |all| all.remove( &tab.id ).is_some() );
		if was_there {
			self.wake( tab.reach.instance , place );
		}
	}

	/// Forgets a tab whose stream ended.
	fn end( &self , tab: &Tab ) {
		self.tabs().remove( &tab.id );
		let mut present = self.present();
		for place in tab.places() {
			let all = present.get_mut( &( tab.reach.instance , place ) );
			if let Some( ( _ , ends ) ) = all.and_then( |all| all.get_mut( &tab.id ) ) {
				*ends = ( *ends ).min( Instant::now() + HERE_AFTER );
			}
		}
	}

	fn tabs( &self ) -> MutexGuard<'_ , HashMap<Uuid , Arc<Tab>>> {
		self.tabs.lock().unwrap_or_else( PoisonError::into_inner )
	}

	fn present( &self ) -> MutexGuard<'_ , Present> {
		self.present.lock().unwrap_or_else( PoisonError::into_inner )
	}
}

fn read_uuid( input: &Input , name: &str ) -> Result<Uuid , Failure> {
	let wrong = |_| Failure::bad_input( name , &format!( "{name} must be a UUID in lowercase." ) );
	input.text( name )?.parse().map_err( wrong )
}
