//! Knows who may use the host: the owner, their accounts, the instances those are
//! in, and the links and sessions they sign in with.

mod accounts;
mod adding;
mod along;
mod app_keys;
mod app_rights;
mod carrying;
mod device;
mod everyone;
mod holders;
mod instances;
mod invites;
mod joining;
mod leaving;
mod limits;
mod linked;
mod links;
mod looks;
mod maintenance;
mod many;
mod members;
mod merging;
mod notes;
mod passes;
mod passkeys;
mod passwords;
mod picking;
#[ cfg( feature = "portal" ) ]
pub( crate ) mod portal;
mod restoring;
pub( crate ) mod roles;
mod second;
mod secrets;
mod service;
mod sessions;
mod setup;
pub( crate ) mod start_over;
#[ cfg( test ) ]
mod tests;
mod trust;
mod verbs;
pub( crate ) use app_rights::Shut;
pub( crate ) use carrying::{ Mover , NewAccount , Place , Placed };
pub( crate ) use picking::{ Changed , Preview };
pub( crate ) use roles::Role as Rank;
#[ cfg( test ) ]
pub( crate ) use verbs::NOTED;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{ AtomicBool , Ordering };
use std::sync::{ Arc , Mutex , OnceLock , RwLock };
use std::time::{ Duration , Instant };

use anyhow::{ Context as _ , Result };
use jiff::Timestamp;
use jiff::civil::Date;
use serde::{ Deserialize , Serialize };

pub use accounts::Member;
pub( crate ) use accounts::Other;
pub use along::Along;
pub( crate ) use along::{ accounts_in , along , current_accounts_in };
pub( crate ) use holders::{ person_of , signers };
pub use instances::Instance;
pub( crate ) use instances::{ instance_ids , instances_there };
pub( crate ) use invites::end_invites;
pub use links::Link;
pub( crate ) use merging::{ Human , Kept , Two };
use passes::Passes;
pub use secrets::Secrets;

use crate::config::{ LinkLimits , PeopleLimits , SigningIn };
use crate::encryption::{ BoxPublicKey , HostKeys , PushKey , SignPublicKey , Uuid , good_csrf_token };
use crate::keys::{ CallKeys , Credential , Ending , PageKeys };
use crate::links::Counts;
use crate::log;
use crate::owner::Whose;
use crate::packed::Pack;
use crate::pick::Pick;
use crate::store::{ Database , PEOPLE , REMOVED_DEVICES , SESSIONS , Tx };
use crate::usage;
use crate::web::Limits;
use crate::wire::{ Caller , Callers , Came , Failure , Reach , SignedIn , Site , Verb };

/// How many requests a minute the shell can send for one person, besides those of the pages. It is
/// as many as the pages have if the settings give those more.
const SHELL_REQUESTS: u32 = 600;

/// One human being. There is one record for each, above all instances.
#[ derive( Clone , Debug , Default , Serialize , Deserialize ) ]
struct Person {
	name: String ,
	owner: bool ,
	setup_done: bool ,
	time_zone: String ,
	/// The number that their key had when a browser at an app's own address was last
	/// put out. That browser had keys of the accounts, so they are new only once the
	/// number is higher.
	put_out: u64 ,
	/// Who did what to help them sign in, until they have read it.
	#[ serde( default ) ]
	helped: Vec<members::Help> ,
	/// Whether it is no person, but what a service account hangs on.
	#[ serde( default ) ]
	service: bool ,
	/// Whether the owner lets them send copies to other instances, and have mirrors.
	#[ serde( default ) ]
	mirrors: bool ,
}

impl Person {
	/// How their list and their keys are found.
	fn whose( &self , id: Uuid ) -> Whose {
		if self.owner { Whose::Owner } else { Whose::Person( id ) }
	}
}

/// A person in one instance.
#[ derive( Clone , Debug , Serialize , Deserialize ) ]
struct Account {
	person: Uuid ,
	instance: Uuid ,
	name: String ,
	role: String ,
	/// The public halves of its newest key, with the signature of the person.
	public: Option<SignedText> ,
	/// When it was made. The one from setup does not have it, and comes before all others.
	#[ serde( default ) ]
	made: Option<Timestamp> ,
	/// The day on which it pauses, where the person is.
	#[ serde( default ) ]
	ends: Option<Date> ,
	/// The time zone that they had when it was set, by its IANA name.
	#[ serde( default ) ]
	ends_in: Option<String> ,
	/// Whether that day has come. Another time zone does not take it back.
	#[ serde( default ) ]
	paused: bool ,
	/// The account that made the invite it came with.
	#[ serde( default ) ]
	invited_by: Option<Uuid> ,
	/// Their own limits, where they differ from those of the instance.
	#[ serde( default ) ]
	limits: limits::OwnLimits ,
	/// The link between instances that made this guest place, if it is one.
	#[ serde( default ) ]
	link: Option<Uuid> ,
	/// The account in the other instance that it is for.
	#[ serde( default ) ]
	stands_for: Option<Uuid> ,
	/// Since when the link does not cover that one. It is paused for as long.
	#[ serde( default ) ]
	uncovered: Option<Timestamp> ,
}

impl Account {
	fn new( person: Uuid , instance: Uuid , name: String , role: String ) -> Self {
		Self {
			person ,
			instance ,
			name ,
			role ,
			public: None ,
			made: None ,
			ends: None ,
			ends_in: None ,
			paused: false ,
			invited_by: None ,
			limits: limits::OwnLimits::default() ,
			link: None ,
			stands_for: None ,
			uncovered: None ,
		}
	}

	/// Whether a link made it, and not somebody who added the person here.
	fn is_guest( &self ) -> bool {
		self.link.is_some()
	}

	/// The account at home that it is for, if it is the place of a guest.
	fn guest_of( &self ) -> Option<Uuid> {
		self.stands_for.filter( |_| self.is_guest() )
	}
}

/// A text and its signature, exactly as the owner's browser wrote them.
#[ derive( Clone , Debug , Serialize , Deserialize ) ]
pub( crate ) struct SignedText {
	text: String ,
	signature: String ,
}

/// The role of the owner's own accounts.
const ROLE_OWNER: &str = "owner";
const ROLE_USER: &str = "user";

/// What this module needs to know from the settings.
#[ derive( Clone , Debug ) ]
pub struct Settings {
	pub address: String ,
	pub data_dir: PathBuf ,
	pub link_lasts: Duration ,
	/// Whether there are passwords, and who needs a second way.
	pub signing_in: SigningIn ,
	/// How long an invite works if nobody says anything else.
	pub invite_lasts: Duration ,
	/// How much can be done through one link.
	pub links: LinkLimits ,
	/// What everybody has whose instance says nothing else.
	pub limits: PeopleLimits ,
	/// Without backups, nobody has to save keys that would open them.
	pub has_backups: bool ,
	/// The only app there is, if this host came with one.
	pub pack: Option<Arc<Pack>> ,
}

type AfterSetup = Box<dyn Fn() -> Result<()> + Send + Sync>;

/// Answers who someone is. Many requests use it at once.
pub struct People {
	settings: Settings ,
	database: Database ,
	keys: HostKeys ,
	now: Box<dyn Fn() -> Timestamp + Send + Sync> ,
	set_up: AtomicBool ,
	/// Lets one `setup.finish` run at a time.
	setup: Mutex<()> ,
	/// Lets one look at a time who is covered by the links between instances.
	linking: Mutex<()> ,
	/// What comes after it.
	after_setup: OnceLock<AfterSetup> ,
	/// What ends with somebody's place besides their pages.
	when_ended: OnceLock<leaving::WhenEnded> ,
	instances: RwLock<HashMap<Uuid , Arc<Instance>>> ,
	/// What the owner picked, if anything.
	pick: RwLock<Option<Arc<Pick>>> ,
	/// What the owner planned, also after it is over.
	maintenance: RwLock<Option<maintenance::Maintenance>> ,
	page_keys: PageKeys ,
	call_keys: Arc<CallKeys> ,
	/// What goes on for API keys, by the key, the instance, the account and the app.
	api_calls: Mutex<HashMap<( Uuid , Uuid , Uuid , Uuid ) , Ending>> ,
	passes: Passes ,
	tries: passwords::Tries ,
	sizes: limits::Sizes ,
	/// Counts the requests of each account.
	requests: Limits ,
	/// Counts the calls of lambdas through each link.
	link_calls: Counts ,
	counts: usage::Counts ,
}

impl People {
	/// Reads who there is and opens every instance.
	///
	/// # Errors
	///
	/// If something in the data cannot be read. It names the file.
	pub fn open( settings: Settings , database: Database , keys: HostKeys ) -> Result<Self> {
		let set_up = database
			.view( |tx| Ok( find_owner( tx )?.is_some_and( |( _ , owner )| owner.setup_done ) ) )?;
		let maintenance = RwLock::new( maintenance::Maintenance::load( &database )? );
		let people = Self {
			settings ,
			database ,
			keys ,
			now: Box::new( Timestamp::now ) ,
			set_up: AtomicBool::new( set_up ) ,
			setup: Mutex::default() ,
			linking: Mutex::default() ,
			after_setup: OnceLock::new() ,
			when_ended: OnceLock::new() ,
			instances: RwLock::default() ,
			pick: RwLock::default() ,
			maintenance ,
			page_keys: PageKeys::default() ,
			call_keys: Arc::default() ,
			api_calls: Mutex::default() ,
			passes: Passes::default() ,
			tries: passwords::Tries::default() ,
			sizes: limits::Sizes::default() ,
			requests: Limits::default() ,
			link_calls: Counts::default() ,
			counts: usage::Counts::default() ,
		};
		people.open_instances()?;
		people.follow_pick()?;
		Ok( people )
	}

	/// What counts how much is used.
	pub( crate ) fn counts( &self ) -> &usage::Counts {
		&self.counts
	}

	/// The host's own address.
	#[ must_use ]
	pub fn address( &self ) -> &str {
		&self.settings.address
	}

	/// The only app there is, if this host came with one.
	#[ must_use ]
	pub fn pack( &self ) -> Option<&Arc<Pack>> {
		self.settings.pack.as_ref()
	}

	/// Has something done as soon as the owner has finished the setup. Only the first counts.
	pub fn after_setup( &self , work: impl Fn() -> Result<()> + Send + Sync + 'static ) {
		let _ = self.after_setup.set( Box::new( work ) );
	}

	/// What the host signs with for push services.
	pub( crate ) fn push_key( &self ) -> PushKey {
		self.keys.push()
	}

	/// What the copies are sealed to that stay on this machine.
	pub( crate ) fn local_copies( &self ) -> BoxPublicKey {
		self.keys.local_copies().public()
	}

	/// The host's own database.
	pub( crate ) fn database( &self ) -> &Database {
		&self.database
	}
}

impl Callers for People {
	fn by_key( &self , key: &str , came: Came ) -> Result<Caller , Failure> {
		// It ends with its call, also when the person has signed out.
		let from = if let Came::FromLambda( from ) = came { from } else { None };
		let is_there = |reach: &Reach| self.instance( reach.instance ).is_some();
		if let Some( reach ) = self.call_keys.find( key , from ) {
			// Its instance can have been removed since the call began.
			if !is_there( &reach ) {
				return Err( Failure::key_expired() );
			}
			if let Some( visit ) = &reach.visit {
				self.check_visit( &reach , visit.link )?;
			} else {
				self.check_place( reach.account )?;
			}
			// Each thing that an always-on lambda does is an action of its own.
			return Ok( Caller::Lambda( reach.anew().map_or( reach , Arc::new ) ) );
		}
		let found = self.page_keys.find( key , ( self.now )() ).ok_or_else( Failure::key_expired )?;
		if !is_there( &found.reach ) {
			return Err( Failure::key_expired() );
		}
		if let Some( visit ) = &found.reach.visit {
			// Whoever is signed in leaves that behind when they open a link.
			if matches!( came , Came::Sealed( Some( _ ) ) ) {
				return Err( Failure::key_expired() );
			}
			self.check_visit( &found.reach , visit.link )?;
			return Ok( Caller::Visitor( found.reach ) );
		}
		// In any other browser it is a copy.
		if let Came::Sealed( session ) = came
			&& session != Some( found.session )
		{
			return Err( Failure::key_expired() );
		}
		// However a session ends, its keys end with it.
		match self.person_of( found.session ) {
			Ok( Some( _ ) ) => {
				self.check_place( found.reach.account )?;
				Ok( Caller::Page( found.reach ) )
			}
			Ok( None ) => Err( Failure::key_expired() ) ,
			Err( error ) => {
				log!( "[error] the session of a page key: {error:#}" );
				Err( Failure::host_failed() )
			}
		}
	}

	fn by_cookie( &self , cookie: &str , site: &Site ) -> Result<Option<SignedIn>> {
		let Some( credential ) = Credential::parse_host( cookie ) else { return Ok( None ) };
		let session: Option<sessions::Session> =
			self.database.view( |tx| tx.get( SESSIONS , credential.id.as_bytes() ) )?;
		Ok( session
			.filter( |session| credential.matches( &session.hash ) && session.is_at( site ) )
			.map( |session| SignedIn { session: credential.id , person: session.person } ) )
	}

	fn device_of( &self , session: Uuid ) -> Result<Option<SignPublicKey>> {
		let found: Option<sessions::Session> =
			self.database.view( |tx| tx.get( SESSIONS , session.as_bytes() ) )?;
		found.and_then( |session| session.device ).map( |device| device.signer() ).transpose()
	}

	fn removed_device( &self , cookie: &str , site: &Site ) -> Result<Option<SignPublicKey>> {
		let Some( credential ) = Credential::parse_host( cookie ) else { return Ok( None ) };
		let found: Option<sessions::Removed> =
			self.database.view( |tx| tx.get( REMOVED_DEVICES , credential.id.as_bytes() ) )?;
		let found = found
			.filter( |one| credential.matches( &one.hash ) && one.site.as_ref() == site.of_app() );
		found.map( |one| one.device.signer() ).transpose()
	}

	fn check_second( &self , signed_in: &SignedIn , verb: &str ) -> Result<()> {
		self.check_second( signed_in , verb )
	}

	fn check_role( &self , reach: &Reach , verb: &str , changes: bool ) -> Result<()> {
		self.check_role( reach , verb , changes )
	}

	fn check_maintenance( &self , caller: &Caller , verb: &Verb ) -> Result<()> {
		self.check_maintenance( caller , verb )
	}

	fn ended( &self , id: Uuid , caller: &Caller , failure: Option<&Failure> ) {
		self.counts.ended( id , caller , failure );
	}

	fn take_request( &self , reach: &Reach ) -> Result<Option<Duration>> {
		let Some( limits ) = self.limits_of( reach.account )? else { return Ok( None ) };
		let most = u32::try_from( limits.requests ).unwrap_or( u32::MAX );
		Ok( self.requests.take( "account" , &reach.account.to_string() , most , Instant::now() ) )
	}

	fn take_visit( &self , link: Uuid , visitor: &str ) -> Option<Duration> {
		self.take_visit( link , visitor )
	}

	fn take_shell_request( &self , signed_in: &SignedIn ) -> Option<Duration> {
		let person = signed_in.person.to_string();
		let pages = u32::try_from( self.settings.limits.requests ).unwrap_or( u32::MAX );
		self.requests.take( "shell" , &person , pages.max( SHELL_REQUESTS ) , Instant::now() )
	}

	fn good_csrf( &self , signed_in: &SignedIn , token: &str ) -> bool {
		good_csrf_token( &self.keys.csrf , signed_in.session , token )
	}

	fn is_set_up( &self ) -> bool {
		self.set_up.load( Ordering::Acquire )
	}
}

/// There is none if nobody has used a link from `host owner-link` yet.
/// The person who owns the host, once there is one.
pub( crate ) fn owner_in( tx: &Tx ) -> Result<Option<Uuid>> {
	Ok( find_owner( tx )?.map( |( id , _ )| id ) )
}

fn find_owner( tx: &Tx ) -> Result<Option<( Uuid , Person )>> {
	for ( place , person ) in tx.all::<Person>( PEOPLE )? {
		if person.owner {
			return Ok( Some( ( Uuid::from_slice( &place )? , person ) ) );
		}
	}
	Ok( None )
}

/// It is an error if there is no such person, because then a record points at
/// nothing.
fn read_person( tx: &Tx , id: Uuid ) -> Result<Person> {
	tx.get( PEOPLE , id.as_bytes() )?.context( "a record names a person who does not exist" )
}
