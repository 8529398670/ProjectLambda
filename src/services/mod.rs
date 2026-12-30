//! Outside services that people connect: an account somewhere else, or a key that they were given.
//! The host keeps what opens them, and gives a lambda only what it needs for one call.
//!
//! What is connected belongs to one account. A yes is for one app, so another app that uses the
//! same service asks again.

mod going;
mod own;
mod record;

use std::collections::btree_map::Entry;
use std::collections::{ BTreeMap , BTreeSet };
use std::sync::{ Arc , Condvar , Mutex , MutexGuard , PoisonError };
use std::time::Duration;

use anyhow::Result;
use jiff::SignedDuration;
use jiff::tz::TimeZone;

use self::going::Started;
pub( crate ) use self::record::forget_account;
use self::record::{ Connected , count , find , place_of };
pub( crate ) use self::record::{ end_others , standing };
use crate::apps::Apps;
use crate::config::{ Given , Service , ServiceKind , SignIn , has_all };
use crate::encryption::Uuid;
use crate::json::Json;
use crate::notices::{ Notice , Way , leave };
use crate::people::{ Instance , People };
use crate::pieces::PieceKind;
use crate::store::CONNECTED;
use crate::wire::{ Call , Failure , Input , Kind , Reach , Registry , Verb , as_failure };

/// A token that ends sooner than this is replaced before a lambda gets it.
const LEAST: SignedDuration = SignedDuration::from_secs( 60 );

/// What this module needs to know from the settings.
pub struct Settings {
	pub services: BTreeMap<String , Service> ,
	/// The main address of the host, to which every service leads back.
	pub address: String ,
}

/// How many calls of lambdas can wait for tokens of services at once. Each has a thread.
pub const MOST_WAITING: usize = 60;
/// How many of those can be for one account.
const MOST_OF_ONE: usize = 16;
/// How often one that waits looks whether its call is still there.
const LOOK: Duration = Duration::from_secs( 1 );

/// What came of asking a service for a new token. All who waited meanwhile get the same.
#[ derive( Default ) ]
struct Renewal {
	done: Mutex<Option<Result<record::Token , Failure>>> ,
	told: Condvar ,
}

/// Counts one who waits, for as long as this is there.
struct Waiting<'a>( &'a Services , Uuid );

impl Drop for Waiting<'_> {
	fn drop( &mut self ) {
		let mut all = lock( &self.0.waiting );
		if let Some( count ) = all.get_mut( &self.1 ) {
			*count -= 1;
			if *count == 0 {
				all.remove( &self.1 );
			}
		}
	}
}

/// The one who asks for the others. They are told also if it breaks.
struct Asks<'a> {
	services: &'a Services ,
	place: ( Uuid , String ) ,
	renewal: Arc<Renewal> ,
	outcome: Result<record::Token , Failure> ,
}

impl Drop for Asks<'_> {
	fn drop( &mut self ) {
		lock( &self.services.renewing ).remove( &self.place );
		*lock( &self.renewal.done ) = Some( self.outcome.clone() );
		self.renewal.told.notify_all();
	}
}

/// Everything that is connected.
pub struct Services {
	settings: Settings ,
	people: Arc<People> ,
	apps: Arc<Apps> ,
	/// Those who are at a service right now, by what the service brings back.
	started: Mutex<BTreeMap<String , Started>> ,
	/// One for each token that is renewed right now, because some services end both if two ask.
	renewing: Mutex<BTreeMap<( Uuid , String ) , Arc<Renewal>>> ,
	/// How many wait for each account.
	waiting: Mutex<BTreeMap<Uuid , usize>> ,
}

/// Which key of a service counts for somebody.
enum Level {
	Own( Connected ) ,
	Instance( Given ) ,
	Host( Given ) ,
}

fn lock<T>( mutex: &Mutex<T> ) -> MutexGuard<'_ , T> {
	mutex.lock().unwrap_or_else( PoisonError::into_inner )
}

fn no_service( name: &str ) -> Failure {
	Failure::not_found( &format!( "This host has no service {name}." ) )
}

impl Services {
	#[ must_use ]
	pub fn new( settings: Settings , people: Arc<People> , apps: Arc<Apps> ) -> Arc<Self> {
		let ( started , renewing , waiting ) = Default::default();
		Arc::new( Self { settings , people , apps , started , renewing , waiting } )
	}

	/// Adds the verbs of this module.
	pub fn register( self: &Arc<Self> , registry: &mut Registry ) {
		const LAMBDA: &[ Kind ] = &[ Kind::Lambda ];
		const SHELL: &[ Kind ] = &[ Kind::Session ];
		type Run = fn( &Services , &Call , &Input ) -> Result<Json>;
		let verbs: [ ( &'static str , &'static [ Kind ] , bool , Run ); 9 ] = [
			( "services.key" , LAMBDA , false , Self::key ) ,
			( "services.list" , &[ Kind::Page , Kind::Lambda ] , false , Self::list ) ,
			( "services.token" , LAMBDA , false , Self::token ) ,
			( "connected.allow" , SHELL , true , Self::allow ) ,
			( "connected.begin" , SHELL , true , Self::begin ) ,
			( "connected.finish" , SHELL , true , Self::finish ) ,
			( "connected.list" , SHELL , false , Self::list_own ) ,
			( "connected.remove" , SHELL , true , Self::remove ) ,
			( "connected.save_key" , SHELL , true , Self::save_key ) ,
		];
		for ( name , callers , changes , run ) in verbs {
			let services = Arc::clone( self );
			let verb = Verb { name , callers , changes , before_setup: false };
			registry.add( verb , move |call , input| run( &services , call , input ) );
		}
	}

	fn service( &self , name: &str ) -> Result<&Service , Failure> {
		self.settings.services.get( name ).ok_or_else( || no_service( name ) )
	}

	/// Whom a call is for. A link has no account that could have anything connected.
	fn whose( &self , reach: &Reach ) -> Result<Arc<Instance>> {
		if reach.visit.is_some() {
			let message = "Through a link there is no account with a service.";
			return Err( Failure::not_allowed( message ).into() );
		}
		self.people.member_of( reach )?;
		Ok( self.people.instance( reach.instance ).ok_or_else( Failure::key_expired )? )
	}

	fn find( &self , account: Uuid , name: &str ) -> Result<Option<Connected>> {
		self.people.database().view( |tx| find( tx , account , name ) )
	}

	/// The nearest key of a service for an account.
	fn level_of(
		&self ,
		name: &str ,
		service: &Service ,
		instance: &Instance ,
		own: Option<Connected> ,
	) -> Option<Level> {
		let ServiceKind::Key( key ) = &service.kind else { return own.map( Level::Own ) };
		// If the owner changed the fields, an old key does not fit any more.
		let fits = |values: &BTreeMap<String , _>| has_all( &key.fields , values );
		if let Some( own ) = own.filter( |own| has_all( &key.fields , &own.keys ) ) {
			return Some( Level::Own( own ) );
		}
		let of_instance = instance.secrets.key_of( name ).filter( |given| fits( &given.values ) );
		let of_instance = of_instance.map( |given| Level::Instance( given.clone() ) );
		of_instance.or_else( || key.own.clone().map( Level::Host ) )
	}

	/// The service that a lambda names and lists, with what it lists of it.
	fn asked<'a>(
		&'a self ,
		reach: &'a Reach ,
		input: &'a Input ,
	) -> Result<( &'a str , &'a Service , Option<&'a BTreeSet<String>> ) , Failure> {
		let name = input.text( "service" )?;
		let wants = reach.accounts.get( name ).ok_or_else( || {
			let message = format!( "The lambda does not list {name} under accounts." );
			Failure::not_allowed( &message )
		})?;
		Ok( ( name , self.service( name )? , wants.as_ref() ) )
	}

	/// Gives a lambda a token that works for a while.
	fn token( &self , call: &Call , input: &Input ) -> Result<Json> {
		let reach = call.reach()?;
		let ( name , service , wants ) = self.asked( reach , input )?;
		let ( ServiceKind::SignIn( sign_in ) , Some( wants ) ) = ( &service.kind , wants ) else {
			let message = "This service gives out a key, so ask with services.key.";
			return Err( Failure::not_supported( message ).into() );
		};
		let instance = self.whose( reach )?;
		let found = self.find( reach.account , name )?;
		let missing = missing_in( found.as_ref() , reach.app , wants );
		if let Some( missing ) = missing {
			return Err( Failure::needs_connect( name , &missing ).into() );
		}
		let is_fresh = |token: &record::Token| token.lasts( self.people.time() );
		let token = match found.and_then( |one| one.token ).filter( is_fresh ) {
			Some( token ) => token ,
			None => {
				let _waiting = self.wait_for( reach.account )?;
				// Waiting for the service is in nobody's way.
				call.seat.leave();
				self.renewed( call , ( reach.account , name ) , sign_in , wants )?
			}
		};
		instance.secrets.note_given( token.access.reveal() );
		Ok( Json::object( [
			( "token" , token.access.reveal().into() ) ,
			( "ends_at" , token.until.into() ) ,
		]))
	}

	/// A place for one more who waits for a service.
	fn wait_for( &self , account: Uuid ) -> Result<Waiting<'_> , Failure> {
		let mut all = lock( &self.waiting );
		let own = all.get( &account ).copied().unwrap_or_default();
		if own >= MOST_OF_ONE || all.values().sum::<usize>() >= MOST_WAITING {
			return Err( Failure::no_room() );
		}
		all.insert( account , own + 1 );
		Ok( Waiting( self , account ) )
	}

	/// A new token of an account. One asks for it, and the others wait for what comes of that.
	fn renewed(
		&self ,
		call: &Call ,
		( account , name ): ( Uuid , &str ) ,
		sign_in: &SignIn ,
		wants: &BTreeSet<String> ,
	) -> Result<record::Token> {
		let ending = &call.reach()?.ending;
		if ending.is_over() {
			return Err( Failure::key_expired().into() );
		}
		let place = ( account , name.to_owned() );
		let ( renewal , is_first ) = match lock( &self.renewing ).entry( place.clone() ) {
			Entry::Occupied( there ) => ( Arc::clone( there.get() ) , false ) ,
			Entry::Vacant( free ) => ( Arc::clone( free.insert( Arc::default() ) ) , true ) ,
		};
		if is_first {
			let mut asks =
				Asks { services: self , place , renewal , outcome: Err( Failure::host_failed() ) };
			let done = self.renew( account , name , sign_in , wants );
			asks.outcome = done.map_err( |error| as_failure( call.request_id , error ) );
			return Ok( asks.outcome.clone()? );
		}
		let mut done = lock( &renewal.done );
		loop {
			match &*done {
				Some( Ok( token ) ) => return Ok( token.clone() ) ,
				// What is missing can be another thing for this one.
				Some( Err( failure ) ) if failure.code == "needs_connect" => {
					let wants: Vec<_> = wants.iter().cloned().collect();
					return Err( Failure::needs_connect( name , &wants ).into() );
				}
				Some( Err( failure ) ) => return Err( failure.clone().into() ) ,
				None if ending.is_over() => return Err( Failure::key_expired().into() ) ,
				None => {}
			}
			let waited = renewal.told.wait_timeout( done , LOOK );
			( done , _ ) = waited.unwrap_or_else( PoisonError::into_inner );
		}
	}

	fn renew(
		&self ,
		account: Uuid ,
		name: &str ,
		sign_in: &SignIn ,
		wants: &BTreeSet<String> ,
	) -> Result<record::Token> {
		let needs = || Failure::needs_connect( name , &wants.iter().cloned().collect::<Vec<_>>() );
		// Another call can have done it meanwhile, or somebody disconnected it.
		let now = self.people.time();
		let found = self.find( account , name )?.filter( |one| !one.is_broken ).ok_or_else( needs )?;
		if let Some( token ) = found.token.as_ref().filter( |token| token.lasts( now ) ) {
			return Ok( token.clone() );
		}
		let place = place_of( account , name );
		let given = match &found.renews {
			None => Err( going::Wrong::Refused ) ,
			Some( renews ) => going::ask(
				sign_in ,
				&[ ( "grant_type" , "refresh_token" ) , ( "refresh_token" , renews.reveal() ) ] ,
			) ,
		};
		let given = match given {
			Ok( given ) => given ,
			Err( going::Wrong::Away ) => {
				return Err( Failure::service_failed( name ).into() );
			}
			Err( going::Wrong::Refused ) => {
				self.people.database().update( |tx| {
					let Some( mut one ) = tx.get::<Connected>( CONNECTED , &place )? else {
						return Ok( () );
					};
					// Somebody connected it again in this moment.
					if one.at != found.at {
						return Ok( () );
					}
					( one.is_broken , one.token , one.renews ) = ( true , None , None );
					tx.put( CONNECTED , &place , &one )?;
					let Some( person ) = self.people.who_hears( tx , account )? else {
						return Ok( () );
					};
					let title = self.service( name )?.title.clone();
					let link = format!( "/_host/services#{name}.{account}" );
					let notice =
						Notice::of_host( "told.service" , &[ ( "name" , &title ) ] , &link , now );
					let notice = Notice { account: Some( account ) , ..notice };
					leave(
						tx ,
						person ,
						&notice.tagged( format!( "service {name}" ) ) ,
						Way::default() ,
					)?;
					Ok( () )
				})?;
				return Err( needs().into() );
			}
		};
		let token = given.token( now );
		self.people.database().update( |tx| {
			let one = tx.get::<Connected>( CONNECTED , &place )?.filter( |one| one.at == found.at );
			let mut one = one.ok_or_else( needs )?;
			one.token = Some( token.clone() );
			// Some give a new one each time, and end the old one.
			one.renews = given.renews.clone().or( one.renews );
			tx.put( CONNECTED , &place , &one )
		})?;
		Ok( token )
	}

	/// Gives a lambda a key.
	fn key( &self , call: &Call , input: &Input ) -> Result<Json> {
		let reach = call.reach()?;
		let ( name , service , wants ) = self.asked( reach , input )?;
		if wants.is_some() || matches!( service.kind , ServiceKind::SignIn( _ ) ) {
			let message = "People sign in at this service, so ask with services.token.";
			return Err( Failure::not_supported( message ).into() );
		}
		let instance = self.whose( reach )?;
		let own = self.find( reach.account , name )?;
		let needs = || Failure::needs_connect( name , &[] );
		let level = self.level_of( name , service , &instance , own ).ok_or_else( needs )?;
		let ( whose , values , a_day ) = match &level {
			// Another app of the same person has not been allowed to have it.
			Level::Own( own ) if !own.apps.contains( &reach.app ) => return Err( needs().into() ) ,
			Level::Own( own ) => ( Some( reach.account ) , &own.keys , own.a_day ) ,
			Level::Instance( given ) => ( Some( instance.id ) , &given.values , given.a_day ) ,
			Level::Host( given ) => ( None , &given.values , given.a_day ) ,
		};
		let now = self.people.time();
		if let Some( most ) = a_day {
			let left = self.people.database().update( |tx| count( tx , name , whose , most , now ) )?;
			if !left {
				let day = now.to_zoned_datetime( TimeZone::UTC ).start_of_day()?;
				let wait = day.tomorrow()?.timestamp().duration_since( now );
				return Err( Failure::service_limit( name , most , wait.unsigned_abs() ).into() );
			}
		}
		for value in values.values() {
			instance.secrets.note_given( value.reveal() );
		}
		let values = values.iter().map( |( field , value )| ( field.clone() , value.reveal().into() ) );
		Ok( Json::object( [
			( "values" , Json::Object( values.collect() ) ) ,
			( "level" , name_of( &level ).into() ) ,
		]))
	}

	/// What a page or a lambda can know: which services it uses, and whether they are connected.
	fn list( &self , call: &Call , _: &Input ) -> Result<Json> {
		let reach = call.reach()?;
		let instance = self.whose( reach )?;
		let mut items = Vec::new();
		let mut all = self.used_in( &reach.lambdas );
		for ( name , wants ) in &reach.accounts {
			all.entry( name.clone() ).or_default().wants.extend( wants.iter().flatten().cloned() );
		}
		for ( name , used ) in all {
			let Some( service ) = self.settings.services.get( &name ) else {
				items.push( Json::object( [
					( "service" , name.as_str().into() ) ,
					( "is_known" , false.into() ) ,
					( "is_connected" , false.into() ) ,
				]));
				continue;
			};
			let own = self.find( reach.account , &name )?;
			let missing = match service.kind {
				ServiceKind::SignIn( _ ) => {
					missing_in( own.as_ref() , reach.app , &used.wants ).unwrap_or_default()
				}
				ServiceKind::Key( _ ) => Vec::new() ,
			};
			let is_sign_in = matches!( service.kind , ServiceKind::SignIn( _ ) );
			let is_there = own.is_some();
			let is_allowed = own.as_ref().is_some_and( |own| own.apps.contains( &reach.app ) );
			let level = self.level_of( &name , service , &instance , own );
			let is_connected = match &level {
				Some( Level::Own( own ) ) => is_allowed && missing.is_empty() && !own.is_broken ,
				found => found.is_some() ,
			};
			let hosts: BTreeSet<_> = service.hosts.names().chain( used.hosts ).collect();
			items.push( Json::object( [
				( "service" , name.as_str().into() ) ,
				( "is_known" , true.into() ) ,
				( "name" , service.title.as_str().into() ) ,
				( "kind" , if is_sign_in { "sign_in" } else { "key" }.into() ) ,
				( "is_connected" , is_connected.into() ) ,
				// Whether it is there, but not for this app or not with all that it needs.
				( "is_there" , is_there.into() ) ,
				( "is_allowed" , is_allowed.into() ) ,
				( "level" , level.as_ref().map( name_of ).into() ) ,
				( "wants" , used.wants.into_iter().collect::<Vec<_>>().into() ) ,
				( "missing" , missing.into() ) ,
				( "hosts" , hosts.into_iter().collect::<Vec<_>>().into() ) ,
			]));
		}
		Ok( Json::object( [ ( "items" , Json::List( items ) ) ] ) )
	}

	/// What the lambdas in reach need of each service, those that they call too.
	fn used_in( &self , lambdas: &BTreeSet<String> ) -> BTreeMap<String , Used> {
		let mut all: BTreeMap<String , Used> = BTreeMap::new();
		let mut left: Vec<_> = lambdas.iter().cloned().collect();
		let mut seen = BTreeSet::new();
		while let Some( lambda ) = left.pop() {
			if !seen.insert( lambda.clone() ) {
				continue;
			}
			let Ok( lambda ) = self.apps.pieces().find( &lambda , PieceKind::Lambda ) else {
				continue;
			};
			for ( name , wants ) in &lambda.accounts {
				let used = all.entry( name.clone() ).or_default();
				used.wants.extend( wants.iter().flatten().cloned() );
				used.hosts.extend( lambda.allowed_hosts.names() );
			}
			left.extend( lambda.lambdas.iter().cloned() );
		}
		all
	}
}

/// What the lambdas of a page need of one service.
#[ derive( Default ) ]
struct Used {
	wants: BTreeSet<String> ,
	/// The other sites that they reach.
	hosts: BTreeSet<String> ,
}

/// What is missing for a lambda of an app, or nothing if it can have a token. That can be a yes
/// alone.
fn missing_in(
	found: Option<&Connected> ,
	app: Uuid ,
	wants: &BTreeSet<String> ,
) -> Option<Vec<String>> {
	let Some( found ) = found.filter( |found| !found.is_broken ) else {
		return Some( wants.iter().cloned().collect() );
	};
	let missing: Vec<_> = wants.difference( &found.can ).cloned().collect();
	( !missing.is_empty() || !found.apps.contains( &app ) ).then_some( missing )
}

fn name_of( level: &Level ) -> &'static str {
	match level {
		Level::Own( _ ) => "own" ,
		Level::Instance( _ ) => "instance" ,
		Level::Host( _ ) => "host" ,
	}
}
