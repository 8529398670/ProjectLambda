//! Tells people something: what an app sends them, and what the host itself has to say. Each goes
//! into the person's list, and out to their devices, Pushover or iPB, as they chose.
//!
//! The host writes all of it, so it can read every notification. The services that carry one to a
//! browser cannot.

pub mod carry;
mod choices;
mod send;
#[ cfg( test ) ]
pub( crate ) mod tests;
mod told;
mod verbs;

use std::collections::{ BTreeMap , BTreeSet , HashMap };
use std::sync::mpsc::{ RecvTimeoutError , SyncSender , sync_channel };
use std::sync::{ Arc , Mutex , MutexGuard , PoisonError };
use std::thread;
use std::time::{ Duration , Instant };

use anyhow::Result;
use jiff::{ SignedDuration , Timestamp };
use serde::{ Deserialize , Serialize };

pub( crate ) use self::carry::quoted;
use self::carry::{ Carried , Carry };
use self::choices::Choices;
pub use self::choices::Urgency;
pub use self::told::Told;
pub( crate ) use self::told::{ Thing , tell_shared };
use crate::apps::Apps;
use crate::config::{ Notifications , Sender };
use crate::docs::Docs;
use crate::encryption::{ PushKey , Uuid , hash_text };
use crate::json::{ Json , Object };
use crate::keeping::steady_now;
use crate::live::Live;
use crate::log;
use crate::log::caught;
use crate::people::People;
use crate::store::{
	NOTICE_CHOICES , NOTICES , NOTICES_UNREAD , NOTICES_WAITING , PUSH_DEVICES , Tx , WriteTx ,
};

/// How often it looks for what is to be sent, if nobody wakes it before.
const EVERY: Duration = Duration::from_secs( 2 );
/// How often it forgets what is too old.
const THINS: SignedDuration = SignedDuration::from_mins( 30 );
/// The first wait after a failure. Each one is twice as long, up to the last.
const FIRST_WAIT: SignedDuration = SignedDuration::from_mins( 1 );
const LAST_WAIT: SignedDuration = SignedDuration::from_mins( 60 );
/// How many are on their way at once.
const AT_ONCE: usize = 8;
/// How long somebody counts as looking at an app after their browser last said so.
const LOOKS_FOR: Duration = Duration::from_secs( 45 );
/// How many one person can have in their list. The oldest go first.
const MOST_KEPT: usize = 2000;

/// The names of the senders that are no browser.
const PUSHOVER: &str = "pushover";
const IPB: &str = "ipb";

/// One notification, as it is in the list of a person.
#[ derive( Clone , Debug , Default , Serialize , Deserialize ) ]
#[ serde( default ) ]
pub( crate ) struct Notice {
	/// The app that it is from. The host's own have none.
	pub app: Option<Uuid> ,
	/// The account that it is for, which an app knows the person by.
	pub account: Option<Uuid> ,
	/// The name of the text that the host has for it, with what goes into that.
	pub kind: Option<String> ,
	pub names: BTreeMap<String , String> ,
	/// What an app says.
	pub title: String ,
	pub text: String ,
	/// Where a tap leads to: a view of the app, or a screen of the host.
	pub link: String ,
	pub urgency: Urgency ,
	/// A newer one with the same takes its place.
	pub tag: Option<String> ,
	pub at: Timestamp ,
	/// After this nobody needs it any more.
	pub until: Option<Timestamp> ,
	pub read: bool ,
}

impl Notice {
	/// One of the host's own.
	pub fn of_host( kind: &str , names: &[ ( &str , &str ) ] , link: &str , now: Timestamp ) -> Self {
		let names = names.iter().map( |( name , value )| ( ( *name ).to_owned() , ( *value ).to_owned() ) );
		Self {
			kind: Some( kind.to_owned() ) ,
			names: names.collect() ,
			link: link.to_owned() ,
			at: now ,
			..Self::default()
		}
	}

	pub fn urgent( self ) -> Self {
		Self { urgency: Urgency::High , ..self }
	}

	pub fn tagged( self , tag: String ) -> Self {
		Self { tag: Some( tag ) , ..self }
	}

	/// What makes the place of an older one free, for a service that keeps it for a device.
	fn topic( &self ) -> Option<String> {
		let tag = self.tag.as_ref()?;
		let app = self.app.map( |app| app.to_string() ).unwrap_or_default();
		Some( hash_text( &format!( "{app} {tag}" ) )
			.chars()
			.filter( char::is_ascii_alphanumeric )
			.take( 32 )
			.collect() )
	}
}

/// A browser that somebody lets show notifications, by its session.
#[ derive( Clone , Debug , Serialize , Deserialize ) ]
pub( crate ) struct PushDevice {
	pub person: Uuid ,
	/// If it is signed in at the address of an app, that app. It gets nothing else.
	pub app: Option<Uuid> ,
	/// The session that this one came from.
	pub parent: Option<Uuid> ,
	/// Where to send to. Whoever knows it can send there, so it is never shown.
	pub endpoint: String ,
	pub public: String ,
	pub auth: String ,
	pub made: Timestamp ,
}

/// One that is on its way through one sender.
#[ derive( Clone , Debug , Serialize , Deserialize ) ]
struct Waiting {
	person: Uuid ,
	notice: Uuid ,
	to: Target ,
	next: Timestamp ,
	wait: SignedDuration ,
}

#[ derive( Clone , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
enum Target {
	/// The browser with a session. All of it is here, because the host's own notifications still
	/// reach one that is signed out in the same moment.
	Device { session: Uuid , app: Option<Uuid> , endpoint: String , public: String , auth: String } ,
	/// Pushover or iPB.
	Service( String ) ,
}

impl Target {
	/// How it is called in answers.
	fn kind( &self ) -> &str {
		match self {
			Self::Device { .. } => "device" ,
			Self::Service( name ) => name ,
		}
	}

	/// What a person chooses for.
	fn id( &self ) -> String {
		match self {
			Self::Device { session , .. } => session.to_string() ,
			Self::Service( name ) => name.clone() ,
		}
	}
}

/// How one is left for somebody.
#[ derive( Clone , Copy , Debug , Default ) ]
pub( crate ) struct Way<'a> {
	/// Whether it only goes into the list.
	pub only_list: bool ,
	/// Services that bring it already.
	pub except: &'a [ &'a str ] ,
}

fn place_of( person: Uuid , id: Uuid ) -> Vec<u8> {
	[ person.as_bytes() , id.as_bytes() ].concat()
}

/// An ID that comes after all before it.
fn new_id( now: Timestamp ) -> Uuid {
	let mut id = Uuid::random().0;
	let time = u64::try_from( now.as_millisecond() ).unwrap_or_default().to_be_bytes();
	id[ ..6 ].copy_from_slice( &time[ 2.. ] );
	Uuid( id )
}

/// The smallest ID of a time.
fn first_id( at: Timestamp ) -> Uuid {
	let mut id = [ 0; 16 ];
	let time = u64::try_from( at.as_millisecond() ).unwrap_or_default().to_be_bytes();
	id[ ..6 ].copy_from_slice( &time[ 2.. ] );
	Uuid( id )
}

/// Where it is noted that somebody was told something that lasts.
fn place_of_mark( person: Uuid , about: &str ) -> Vec<u8> {
	[ person.as_bytes() , about.as_bytes() ].concat()
}

fn choices_of( tx: &Tx , person: Uuid ) -> Result<Choices> {
	Ok( tx.get( NOTICE_CHOICES , person.as_bytes() )?.unwrap_or_default() )
}

/// All that a person has in the list, with the oldest first.
fn all_of( tx: &Tx , person: Uuid ) -> Result<Vec<( Uuid , Notice )>> {
	let found = tx.list::<Notice>( NOTICES , person.as_bytes() , None , usize::MAX )?;
	found.into_iter().map( |( place , one )| Ok( ( Uuid::from_slice( &place[ 16.. ] )? , one ) ) ).collect()
}

pub( super ) fn unread_of( tx: &Tx , person: Uuid ) -> Result<u64> {
	Ok( tx.get( NOTICES_UNREAD , person.as_bytes() )?.unwrap_or_default() )
}

fn count( tx: &WriteTx , person: Uuid , more: i64 ) -> Result<()> {
	let now = unread_of( tx , person )?.saturating_add_signed( more );
	if now == 0 {
		return tx.delete( NOTICES_UNREAD , person.as_bytes() );
	}
	tx.put( NOTICES_UNREAD , person.as_bytes() , &now )
}

fn devices_of( tx: &Tx , person: Uuid ) -> Result<Vec<( Uuid , PushDevice )>> {
	let all = tx.all::<PushDevice>( PUSH_DEVICES )?.into_iter();
	all.filter( |( _ , one )| one.person == person )
		.map( |( place , one )| Ok( ( Uuid::from_slice( &place )? , one ) ) )
		.collect()
}

/// Every sender that a person has set up for an app, or for the host.
fn targets_of( tx: &Tx , person: Uuid , app: Option<Uuid> , choices: &Choices ) -> Result<Vec<Target>> {
	let devices = devices_of( tx , person )?;
	let is_for = |one: &PushDevice| one.app.is_none() || one.app == app;
	// The same device can have the app on its home screen too. Then it shows it there.
	let has_own: BTreeSet<_> = devices
		.iter()
		.filter( |( _ , one )| one.app.is_some() && one.app == app )
		.filter_map( |( _ , one )| one.parent )
		.collect();
	let mut found: Vec<_> = devices
		.into_iter()
		.filter( |( session , one )| is_for( one ) && !has_own.contains( session ) )
		.map( |( session , one )| {
			let PushDevice { app , endpoint , public , auth , .. } = one;
			Target::Device { session , app , endpoint , public , auth }
		})
		.collect();
	let services = [ ( PUSHOVER , &choices.pushover ) , ( IPB , &choices.ipb ) ];
	let set = services.into_iter().filter( |( _ , key )| !key.is_empty() );
	found.extend( set.map( |( name , _ )| Target::Service( name.to_owned() ) ) );
	Ok( found )
}

/// Whether a person has anything set up that the host's own notifications go to.
pub( crate ) fn has_sender( tx: &Tx , person: Uuid ) -> Result<bool> {
	let choices = choices_of( tx , person )?;
	Ok( !targets_of( tx , person , None , &choices )?.is_empty() )
}

/// Puts one into the list of a person, and on its way. It gives the senders that it goes to.
///
/// # Errors
///
/// Those of the disk.
pub( crate ) fn leave(
	tx: &WriteTx ,
	person: Uuid ,
	notice: &Notice ,
	way: Way<'_> ,
) -> Result<BTreeSet<String>> {
	let ( now , id ) = ( notice.at , new_id( notice.at ) );
	if notice.tag.is_some() {
		for ( old , one ) in all_of( tx , person )? {
			if one.tag == notice.tag && one.app == notice.app && one.account == notice.account {
				remove( tx , person , old , &one )?;
			}
		}
	}
	tx.put( NOTICES , &place_of( person , id ) , notice )?;
	count( tx , person , 1 )?;
	if way.only_list {
		return Ok( BTreeSet::new() );
	}
	let choices = choices_of( tx , person )?;
	let mut goes_to = BTreeSet::new();
	for to in targets_of( tx , person , notice.app , &choices )? {
		if way.except.contains( &to.kind() )
			|| !choices.wants( notice.app , &to.id() , notice.urgency , now )
		{
			continue;
		}
		goes_to.insert( to.kind().to_owned() );
		let one = Waiting { person , notice: id , to , next: now , wait: FIRST_WAIT };
		tx.put( NOTICES_WAITING , Uuid::random().as_bytes() , &one )?;
	}
	Ok( goes_to )
}

fn remove( tx: &WriteTx , person: Uuid , id: Uuid , one: &Notice ) -> Result<()> {
	if !one.read {
		count( tx , person , -1 )?;
	}
	tx.delete( NOTICES , &place_of( person , id ) )
}

/// Forgets what an account got, because it is gone.
///
/// # Errors
///
/// Those of the disk.
pub( crate ) fn forget_account( tx: &WriteTx , person: Uuid , account: Uuid ) -> Result<()> {
	for ( id , one ) in all_of( tx , person )? {
		if one.account == Some( account ) {
			remove( tx , person , id , &one )?;
		}
	}
	Ok( () )
}

/// Forgets all of a person who has no account any more.
///
/// # Errors
///
/// Those of the disk.
pub( crate ) fn forget_person( tx: &WriteTx , person: Uuid ) -> Result<()> {
	tx.delete_all( NOTICES , person.as_bytes() )?;
	tx.delete( NOTICES_UNREAD , person.as_bytes() )?;
	tx.delete( NOTICE_CHOICES , person.as_bytes() )
}

/// What the module works with.
pub struct Parts {
	pub people: Arc<People> ,
	pub apps: Arc<Apps> ,
	pub docs: Arc<Docs> ,
	pub live: Arc<Live> ,
	pub settings: Notifications ,
	/// Those of `language.yaml`.
	pub texts: Object ,
	pub carry: Box<dyn Carry> ,
}

/// Sends, and answers the verbs.
pub struct Notices {
	parts: Parts ,
	key: PushKey ,
	/// Who has an app in front of them, and until when that counts.
	looking: Mutex<HashMap<( Uuid , Uuid ) , Instant>> ,
	/// What each app sent to each person lately.
	sent: Mutex<HashMap<( Uuid , Uuid ) , send::Sent>> ,
	/// Lets one send at a time.
	sending: Mutex<()> ,
	wake: Mutex<Option<SyncSender<()>>> ,
	thinned: Mutex<Timestamp> ,
	/// How many unread ones the open pages of each person know of.
	told: Mutex<BTreeMap<Uuid , u64>> ,
}

fn lock<T>( one: &Mutex<T> ) -> MutexGuard<'_ , T> {
	// Whatever a panic leaves half done is done again.
	one.lock().unwrap_or_else( PoisonError::into_inner )
}

impl Notices {
	#[ must_use ]
	pub fn new( parts: Parts ) -> Arc<Self> {
		let key = parts.people.push_key();
		Arc::new( Self {
			parts ,
			key ,
			looking: Mutex::default() ,
			sent: Mutex::default() ,
			told: Mutex::default() ,
			sending: Mutex::default() ,
			wake: Mutex::default() ,
			thinned: Mutex::new( Timestamp::UNIX_EPOCH ) ,
		})
	}

	/// Sends what there is from now on, until what this gives is dropped. While the host is not open,
	/// another one sends.
	///
	/// # Errors
	///
	/// If there can be no thread.
	pub fn start(
		self: &Arc<Self> ,
		is_open: impl Fn() -> bool + Send + 'static ,
	) -> Result<SyncSender<()>> {
		let ( going , gone ) = sync_channel::<()>( 0 );
		let ( waker , woken ) = sync_channel( 1 );
		*lock( &self.wake ) = Some( waker );
		let notices = Arc::downgrade( self );
		thread::Builder::new().name( "notices".to_owned() ).spawn( move || {
			loop {
				let _ = woken.recv_timeout( EVERY );
				if gone.try_recv() == Err( std::sync::mpsc::TryRecvError::Disconnected ) {
					return;
				}
				let Some( notices ) = notices.upgrade() else { return };
				if !is_open() {
					continue;
				}
				let send = || {
					notices.tell_pages()?;
					// Those whose time is over are dropped, and a wrong clock must not do that.
					let Some( now ) = steady_now() else { return Ok( () ) };
					notices.send_due( now )?;
					notices.thin( now )
				};
				if let Err( error ) = caught( send ) {
					log!( "[error] sending notifications: {error:#}" );
					// Nothing is gained by trying again at once.
					if let Err( RecvTimeoutError::Disconnected ) = gone.recv_timeout( EVERY ) {
						return;
					}
				}
			}
		})?;
		Ok( going )
	}

	fn wake( &self ) {
		if let Some( waker ) = &*lock( &self.wake ) {
			// It is awake already if this is full.
			let _ = waker.try_send( () );
		}
	}

	/// Lets the open pages of everybody know whose number of unread ones is another one now.
	fn tell_pages( &self ) -> Result<()> {
		let all = self.database().view( |tx| tx.all::<u64>( NOTICES_UNREAD ) )?.into_iter();
		let now: BTreeMap<Uuid , u64> = all
			.map( |( place , unread )| Ok( ( Uuid::from_slice( &place )? , unread ) ) )
			.collect::<Result<_>>()?;
		let before = std::mem::replace( &mut *lock( &self.told ) , now.clone() );
		let people: BTreeSet<_> = now.keys().chain( before.keys() ).collect();
		for person in people {
			if now.get( person ) != before.get( person ) {
				let accounts =
					self.parts.people.accounts_of( *person )?.into_iter().map( |one| one.id );
				self.parts.live.tell_unread(
					&accounts.collect() ,
					now.get( person ).copied().unwrap_or_default() ,
				);
			}
		}
		Ok( () )
	}

	/// Sends what is due.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn send_due( &self , now: Timestamp ) -> Result<()> {
		let _one_at_a_time = lock( &self.sending );
		let mut all = self.database().view( |tx| tx.all::<Waiting>( NOTICES_WAITING ) )?;
		// One that is further away than any wait is from a clock that was ahead.
		all.retain( |( _ , one )| {
			one.next <= now || one.next.duration_since( now ) > SignedDuration::from_hours( 24 )
		});
		for some in all.chunks( AT_ONCE ) {
			thread::scope( |scope| {
				let work: Vec<_> = some
					.iter()
					.map( |( place , one )| scope.spawn( move || self.send_one( place , one , now ) ) )
					.collect();
				for one in work {
					if let Ok( Err( error ) ) = one.join() {
						log!( "[error] a notification: {error:#}" );
					}
				}
			});
		}
		Ok( () )
	}

	fn send_one( &self , place: &[ u8 ] , one: &Waiting , now: Timestamp ) -> Result<()> {
		let ends = |notice: &Notice| {
			let last = notice.at
				+ SignedDuration::try_from( self.parts.settings.try_for ).unwrap_or( LAST_WAIT );
			notice.until.map_or( last , |until| until.min( last ) )
		};
		let ( found , is_there , key , unread ) = self.database().view( |tx| {
			let found: Option<Notice> = tx.get( NOTICES , &place_of( one.person , one.notice ) )?;
			let choices = choices_of( tx , one.person )?;
			let ( is_there , key ) = match &one.to {
				Target::Device { session , .. } => {
					let is_there =
						tx.get::<PushDevice>( PUSH_DEVICES , session.as_bytes() )?.is_some();
					( is_there , String::new() )
				}
				Target::Service( name ) => ( true , choices.key_of( name ).to_owned() ) ,
			};
			Ok( ( found , is_there , key , unread_of( tx , one.person )? ) )
		})?;
		// It was replaced, somebody read it elsewhere, or nobody needs it any more.
		let notice = found.filter( |notice| {
			!notice.read && ends( notice ) > now && ( is_there || notice.app.is_none() )
		});
		let Some( notice ) = notice else { return self.done( place ) };
		if let ( Some( app ) , Some( account ) ) = ( notice.app , notice.account )
			&& !self.may_see( app , account )?
		{
			return self.done( place );
		}
		match self.carry( one , &notice , &key , unread , ends( &notice ) , now ) {
			Carried::Taken => self.done( place ) ,
			Carried::Gone => self.database().update( |tx| {
				if let Target::Device { session , .. } = &one.to {
					tx.delete( PUSH_DEVICES , session.as_bytes() )?;
				}
				tx.delete( NOTICES_WAITING , place )
			}) ,
			Carried::Refused( problem ) => {
				log!( "[notices] {}: {problem}" , one.to.kind() );
				self.done( place )
			}
			Carried::NotNow( problem ) => {
				log!( "[notices] {}, for now: {problem}" , one.to.kind() );
				// It can have been read or replaced while it was on its way, and then it stays away.
				let later = |one: &mut Waiting| {
					one.next = now + one.wait;
					one.wait = ( one.wait * 2 ).min( LAST_WAIT );
				};
				self.database().update( |tx| tx.change( NOTICES_WAITING , place , later ) ).map( drop )
			}
		}
	}

	fn done( &self , place: &[ u8 ] ) -> Result<()> {
		self.database().update( |tx| tx.delete( NOTICES_WAITING , place ) )
	}

	fn may_see( &self , app: Uuid , account: Uuid ) -> Result<bool> {
		// An account that is gone has nothing in any list.
		let Ok( member ) = self.parts.people.member_in( account ) else { return Ok( false ) };
		Ok( !member.is_over
			&& self.parts.apps.is_in( app , member.instance )
			&& self.parts.people.may_open( &member , app )? )
	}

	/// The title and the text as somebody reads them.
	fn words( &self , notice: &Notice ) -> ( String , String ) {
		let fill = |name: &str| {
			let mut text = match self.parts.texts.get( name ) {
				Some( Json::Text( text ) ) => text.clone() ,
				_ => name.to_owned() ,
			};
			for ( name , value ) in &notice.names {
				text = text.replace( &format!( "{{{name}}}" ) , value );
			}
			text
		};
		let app = notice.app.and_then( |app| self.parts.apps.name_of( app ) );
		match &notice.kind {
			Some( kind ) => ( app.unwrap_or_else( || fill( "alerts.title" ) ) , fill( kind ) ) ,
			None => {
				let app = app.unwrap_or_default();
				let title = if app.is_empty() || notice.title.is_empty() {
					app + &notice.title
				} else {
					format!( "{app}: {}" , notice.title )
				};
				( title , notice.text.clone() )
			}
		}
	}

	fn carry(
		&self ,
		one: &Waiting ,
		notice: &Notice ,
		key: &str ,
		unread: u64 ,
		ends: Timestamp ,
		now: Timestamp ,
	) -> Carried {
		let ( title , text ) = self.words( notice );
		let link = |address: &str| format!( "{address}/_host/notices/{}" , one.notice );
		match &one.to {
			Target::Service( name ) => {
				let Some( sender ) = self.service( name ).filter( |_| !key.is_empty() ) else {
					return Carried::Refused( "it is not set up any more".to_owned() );
				};
				let link = link( self.parts.people.address() );
				self.parts.carry.message(
					&sender ,
					key ,
					&carry::cut( &title , &text , link , notice.urgency ) ,
				)
			}
			Target::Device { app , endpoint , public , auth , .. } => {
				// It opens there only what is of that address.
				let address = app.and_then( |app| self.parts.apps.address_of( app ) );
				let link = link( address.as_deref().unwrap_or( self.parts.people.address() ) );
				let tag = notice.topic();
				let shown = carry::Shown {
					title: &title ,
					text: &text ,
					link: &link ,
					tag: tag.as_deref() ,
					unread ,
				};
				let push = carry::Push {
					endpoint ,
					public ,
					auth ,
					body: carry::payload( &shown ) ,
					lasts: ends.duration_since( now ) ,
					urgency: notice.urgency ,
					topic: tag.as_deref() ,
				};
				self.parts.carry.push( &push , &self.key , self.parts.people.address() )
			}
		}
	}

	/// One of the services, if the owner has set it up.
	fn service( &self , name: &str ) -> Option<Sender> {
		self.parts.settings.senders.iter().find( |one| one.kind == name ).cloned()
	}

	/// Whether a sender can be used on this host.
	fn is_on( &self , kind: &str ) -> bool {
		if kind == "device" { self.parts.settings.devices } else { self.service( kind ).is_some() }
	}

	/// Forgets what is too old, and what is about an account that is gone.
	fn thin( &self , now: Timestamp ) -> Result<()> {
		if now.duration_since( *lock( &self.thinned ) ) < THINS {
			return Ok( () );
		}
		*lock( &self.thinned ) = now;
		lock( &self.looking ).retain( |_ , ends| *ends > Instant::now() );
		let oldest = first_id( now - SignedDuration::try_from( self.parts.settings.keep )? );
		self.database().update( |tx| {
			let mut by_person: BTreeMap<Uuid , Vec<( Uuid , bool )>> = BTreeMap::new();
			for ( place , one ) in tx.all::<Notice>( NOTICES )? {
				let ( person , id ) =
					( Uuid::from_slice( &place[ ..16 ] )? , Uuid::from_slice( &place[ 16.. ] )? );
				by_person.entry( person ).or_default().push( ( id , one.read ) );
			}
			for ( person , all ) in by_person {
				let too_many = all.len().saturating_sub( MOST_KEPT );
				let mut unread = 0;
				for ( at , ( id , is_read ) ) in all.into_iter().enumerate() {
					if at < too_many || id < oldest {
						tx.delete( NOTICES , &place_of( person , id ) )?;
					} else if !is_read {
						unread += 1;
					}
				}
				// Whatever went wrong with the number before is right again after this.
				count( tx , person , i64::MIN )?;
				count( tx , person , unread )?;
			}
			Ok( () )
		})
	}

	fn database( &self ) -> &crate::store::Database {
		self.parts.people.database()
	}

	/// Whether somebody has an app in front of them now.
	fn is_looking( &self , person: Uuid , app: Uuid ) -> bool {
		lock( &self.looking ).get( &( person , app ) ).is_some_and( |ends| *ends > Instant::now() )
	}
}
