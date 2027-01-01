use std::panic::{ AssertUnwindSafe , catch_unwind };
use std::sync::{ Arc , Mutex , PoisonError };
use std::time::Instant;

use jiff::Timestamp;

use super::registry::{
	AS_OWNER , AskedByKey , ByApiKey , Call , Caller , Callers , Kind , Reach , Registered , Registry ,
	SignedIn , Verb ,
};
use super::request::{ self , Came , Request , Sent };
use super::{ Envelope , Failure };
use crate::encryption::Uuid;
use crate::json::{ Json , Object };
use crate::log;
use crate::retries::{ Repeat , Retries };
use crate::room::{ Held , Share };

/// All that is for a shell at an app's own address, besides what it does with a page
/// key. The app's pages need no more, and whoever is signed in there got in with less.
const AT_AN_APP: [ &str; 13 ] = [
	"accounts.last" ,
	"app_keys.read" ,
	"app_keys.save" ,
	"links.look" ,
	"links.open" ,
	"links.use" ,
	"owner.read" ,
	"passes.use" ,
	"session.me" ,
	"session.new_app_link" ,
	"session.new_icon" ,
	"session.open_page" ,
	"shortcuts.save" ,
];

/// Those of them that mean nothing at the host's own address.
const ONLY_AT_AN_APP: [ &str; 3 ] = [ "app_keys.read" , "app_keys.save" , "passes.use" ];

/// Takes a request and gives back an envelope, whatever happens.
pub struct Dispatcher {
	registry: Registry ,
	callers: Arc<dyn Callers> ,
	/// Without it there are no idempotency keys.
	retries: Option<Arc<Retries>> ,
	/// Without it no API key works.
	api_keys: Option<Arc<dyn ByApiKey>> ,
}

/// What an app elsewhere uses before it has a key. The way there is open to read, so nothing in it is
/// secret: the key that it gets is sealed for it alone.
pub( crate ) const FOR_CLIENTS: [ &str; 2 ] = [ "clients.ask" , "clients.take" ];

/// All that a lambda can use that reaches every site. Nothing here tells it anything that it did
/// not get or bring itself.
pub( crate ) const FOR_FETCHERS: [ &str; 8 ] = [
	"files.details" ,
	"files.read" ,
	"files.start" ,
	"logs.write" ,
	"run.cancelled" ,
	"run.progress" ,
	"run.save" ,
	"run.send" ,
];

impl Dispatcher {
	#[ must_use ]
	pub fn new( registry: Registry , callers: Arc<dyn Callers> ) -> Self {
		Self { registry , callers , retries: None , api_keys: None }
	}

	/// Lets pages and lambdas send idempotency keys.
	#[ must_use ]
	pub fn with_retries( self , retries: Arc<Retries> ) -> Self {
		Self { retries: Some( retries ) , ..self }
	}

	/// Lets scripts and apps elsewhere in with keys of their own.
	#[ must_use ]
	pub fn with_api_keys( self , api_keys: Arc<dyn ByApiKey> ) -> Self {
		Self { api_keys: Some( api_keys ) , ..self }
	}

	/// Whose API key it is, if there is such a one. It waits for the disk.
	#[ must_use ]
	pub fn whose_key( &self , key: &str ) -> Option<SignedIn> {
		self.api_keys.as_ref()?.whose( key )
	}

	/// Whether a client of an app runs there.
	#[ must_use ]
	pub fn has_client_at( &self , origin: &str ) -> bool {
		self.api_keys.as_ref().is_some_and( |keys| keys.has_client_at( origin ) )
	}

	/// Who shows a cookie or a key is asked here, so that a sealed connection and the
	/// requests in it get the same answer.
	#[ must_use ]
	pub fn callers( &self ) -> &dyn Callers {
		&*self.callers
	}

	/// Every verb there is.
	#[ cfg( test ) ]
	pub fn names( &self ) -> Vec<String> {
		self.registry.0.keys().map( |name| ( *name ).to_owned() ).collect()
	}

	/// The same with what is known of each.
	#[ cfg( test ) ]
	pub fn verbs( &self ) -> Vec<Verb> {
		self.registry.0.values().map( |found| found.verb ).collect()
	}

	/// Handles one request. It can wait for the disk or for a lambda.
	#[ must_use ]
	pub fn answer( &self , sent: Sent ) -> Envelope {
		let started = Instant::now();
		let ( id , request ) = request::read( &sent );
		// A verb the host does not know is the caller's own text, so it is not
		// written down.
		let mut name = "-";
		let envelope = match request {
			Err( failure ) => Envelope::failed( id , failure ) ,
			Ok( request ) => {
				let found = self.registry.find( &request.verb );
				name = found.map_or( name , |found| found.verb.name );
				// The hook of `log::hide_panics` has written where it was.
				catch_unwind( AssertUnwindSafe( || self.run( id , sent , &request , found ) ) )
					.unwrap_or_else( |_| {
						log!( "[error] {id} panic" );
						Envelope::failed( id , Failure::host_failed() )
					})
			}
		};
		let code = envelope.outcome.as_ref().err().map_or( "-" , Failure::logged_code );
		let took = started.elapsed().as_secs_f64() * 1000.0;
		log!( "[call] {id} {name} {} {code} {took:.1}ms" , envelope.status() );
		envelope
	}

	/// Uses a verb for the host itself, with this reach.
	///
	/// # Errors
	///
	/// Those of the verb.
	pub( crate ) fn run_by_host(
		&self ,
		reach: &Arc<Reach> ,
		verb: &str ,
		input: Object ,
	) -> Result<Json , Failure> {
		let found = self.registry.find( verb ).ok_or_else( Failure::unknown_verb )?;
		let mut call = Call::by_host( Arc::clone( reach ) );
		let id = call.request_id;
		( found.run )( &mut call , &input.into() ).map_err( |error| as_failure( id , error ) )
	}

	fn run(
		&self ,
		id: Uuid ,
		sent: Sent ,
		request: &Request ,
		found: Option<&Registered> ,
	) -> Envelope {
		let caller = match self.admit( id , &sent , request , found.map( |found| &found.verb ) ) {
			Ok( caller ) => caller ,
			Err( failure ) => return Envelope::failed( id , failure ) ,
		};
		let Some( found ) = found else { return Envelope::failed( id , Failure::unknown_verb() ) };
		if let Err( error ) = self.callers.check_maintenance( &caller , &found.verb ) {
			return Envelope::failed( id , as_failure( id , error ) );
		}
		if request.deadline.is_some_and( |deadline| deadline <= Timestamp::now() ) {
			return Envelope::failed( id , Failure::timed_out() );
		}
		let mut call = Call {
			request_id: id ,
			action_id: request.action_id ,
			about: request.about.clone() ,
			caller ,
			site: sent.site ,
			cookie: sent.cookie ,
			origin: sent.origin ,
			handshake: sent.handshake ,
			browser: sent.browser ,
			visitor: sent.visitor ,
			deadline: request.deadline ,
			part: sent.part ,
			seat: sent.seat ,
			set_cookie: None ,
			held: Mutex::new( Held::of( Share::Answers ) ) ,
			retry: None ,
			came_beside: sent.beside ,
			gives_beside: None ,
			can_follow: sent.can_follow ,
			is_job: false ,
		};
		let outcome = self.run_once( &mut call , request , found );
		// A verb that failed gives no cookie.
		let set_cookie = call.set_cookie.filter( |_| outcome.is_ok() );
		let beside = call.gives_beside.filter( |_| outcome.is_ok() );
		let mut held = call.held.into_inner().unwrap_or_else( PoisonError::into_inner );
		let mut outcome = outcome;
		// What a change answers is small, and it has happened already.
		if let Caller::Page( reach ) | Caller::Visitor( reach ) | Caller::Key( reach ) = &call.caller
			&& !found.verb.changes
			&& !held.count_for( reach.asker() )
		{
			outcome = Err( Failure::no_room() );
		}
		self.callers.ended( id , &call.caller , outcome.as_ref().err() );
		let is_job = call.is_job;
		Envelope { request_id: id , outcome , set_cookie , held: Some( held ) , beside , is_job }
	}

	/// Runs the verb, unless the same request was done before.
	fn run_once(
		&self ,
		call: &mut Call ,
		request: &Request ,
		found: &Registered ,
	) -> Result<Json , Failure> {
		let id = call.request_id;
		// A repeat of one that only reads changes nothing.
		let key = request.idempotency_key.as_ref().filter( |_| found.verb.changes );
		// Nothing is kept of what came through a link.
		let key = key.filter( |_| call.caller.kind() != Kind::Visitor );
		if let Some( key ) = key {
			let ( Some( retries ) , Ok( reach ) ) = ( &self.retries , call.reach() ) else {
				let message = "Only pages, lambdas and API keys can send an idempotency key.";
				return Err( Failure::not_supported( message ) );
			};
			let begun = retries.begin( reach , found.verb.name , key , &request.input );
			match begun.map_err( |error| as_failure( id , error ) )? {
				Repeat::No( retry ) => call.retry = Some( retry ) ,
				Repeat::Done { result , held , is_job } => {
					let size = result.as_ref().map_or( 0 , Json::texts );
					call.keep( held , size )?;
					call.is_job = is_job;
					return result;
				}
			}
		}
		let outcome = ( found.run )( call , &request.input ).map_err( |error| as_failure( id , error ) );
		if let Some( retry ) = call.retry.take() {
			retry.finish( &outcome , call.is_job );
		}
		outcome
	}

	/// Decides whether this request may use this verb, and as whom.
	fn admit(
		&self ,
		id: Uuid ,
		sent: &Sent ,
		request: &Request ,
		verb: Option<&Verb> ,
	) -> Result<Caller , Failure> {
		// Another site is refused first, whatever it asks for and with what.
		// "null" is another site too: it is what a locked page has.
		let elsewhere = sent.origin.as_ref().filter( |origin| **origin != sent.site.address );
		let is_client = sent.site.app.is_none()
			&& elsewhere.is_some_and( |origin| self.has_client_at( origin ) );
		let is_asking = verb.is_some_and( |verb| FOR_CLIENTS.contains( &verb.name ) );
		if is_asking && sent.came == Came::Plain && sent.bearer.is_none() && request.key.is_none()
		{
			return self.admit_client( sent , elsewhere.is_none() || is_client );
		}
		// Out of an app elsewhere only the key of its own gets in, and never a cookie.
		// One that has ended gets that far too, so that the app learns why.
		let is_by_key = sent.came == Came::Script
			|| sent.came == Came::Keyed
			|| ( sent.came == Came::Plain && sent.bearer.is_some() );
		if elsewhere.is_some() && !( is_client && is_by_key && sent.cookie.is_empty() ) {
			return Err( Failure::wrong_origin() );
		}
		if sent.came == Came::Script {
			let ( Some( key ) , Some( keys ) ) = ( &request.key , &self.api_keys ) else {
				return Err( Failure::key_ended() );
			};
			return self.admit_api_key( id , sent , ( key , &**keys ) , request , verb );
		}
		// A link, a cookie or a page key that is sent openly has already been seen on
		// the way, so the host acts as if it were worth nothing.
		let shows_secret = !sent.cookie.is_empty()
			|| request.key.is_some()
			|| verb.is_some_and( |verb| verb.is_for( Kind::Anyone ) );
		let is_plain = matches!( sent.came , Came::Plain | Came::Keyed | Came::Claude( _ ) );
		if is_plain && shows_secret {
			// An API key is for exactly that. Nothing else may come with it.
			return match ( &sent.bearer , &self.api_keys , verb ) {
				( Some( key ) , Some( keys ) , verb )
					if sent.cookie.is_empty()
						&& self.callers.is_set_up()
						&& !verb.is_some_and( |verb| verb.is_for( Kind::Anyone ) ) =>
				{
					self.admit_api_key( id , sent , ( key , &**keys ) , request , verb )
				}
				_ => Err( Failure::not_sealed() ) ,
			};
		}
		let from_lambda = matches!( sent.came , Came::FromLambda( _ ) );
		let verb = verb.ok_or_else( Failure::unknown_verb )?;
		let for_anyone = verb.is_for( Kind::Anyone );
		let set_up = self.callers.is_set_up();
		if !set_up && !for_anyone && ( !verb.before_setup || request.key.is_some() ) {
			// The host itself checks lambdas before there is anybody.
			let key = request.key.as_ref().filter( |_| from_lambda && verb.is_for( Kind::Lambda ) );
			let caller = key.and_then( |key| self.callers.by_key( key , sent.came ).ok() );
			let is_trial = |caller: &Caller| matches!( caller , Caller::Lambda( reach ) if reach.trial.is_some() );
			return caller.filter( is_trial ).ok_or_else( Failure::not_set_up );
		}

		// A key beats a cookie: with one, the cookie is not looked at, so a page can
		// never reach a verb that is for the shell.
		if let Some( key ) = &request.key {
			let caller = self.callers.by_key( key , sent.came )?;
			let kind = caller.kind();
			if from_lambda && kind != Kind::Lambda {
				return Err( Failure::not_allowed( "Only a lambda can use this address." ) );
			}
			if !matches!( kind , Kind::Page | Kind::Lambda | Kind::Visitor ) || !verb.is_for( kind ) {
				return Err( Failure::not_allowed( "This key cannot use that verb." ) );
			}
			if let Caller::Lambda( reach ) = &caller
				&& reach.fetcher.is_some()
				&& !FOR_FETCHERS.contains( &verb.name )
			{
				let message = "A lambda that reaches every site cannot use that verb.";
				return Err( Failure::not_allowed( message ) );
			}
			// What lambdas ask for is limited by how many of them run.
			if let Caller::Page( reach ) = &caller {
				let wait = self.callers.take_request( reach );
				if let Some( wait ) = wait.map_err( |error| as_failure( id , error ) )? {
					return Err( Failure::too_many_requests( wait ) );
				}
			}
			if let Caller::Visitor( reach ) = &caller {
				let visit = reach.visit.as_ref().ok_or_else( Failure::key_expired )?;
				// In any other connection it is a copy.
				if visit.handshake != sent.handshake {
					return Err( Failure::key_expired() );
				}
				if let Some( wait ) = self.callers.take_visit( visit.link , &sent.visitor ) {
					return Err( Failure::too_many_requests( wait ) );
				}
			}
			if let Ok( reach ) = caller.reach() {
				let checked = self.callers.check_role( reach , verb.name , verb.changes );
				checked.map_err( |error| as_failure( id , error ) )?;
			}
			return Ok( caller );
		}
		if from_lambda || ( !for_anyone && !verb.is_for( Kind::Session ) ) {
			return Err( Failure::not_signed_in() );
		}
		let is_at_home = if sent.site.app.is_some() {
			AT_AN_APP.contains( &verb.name )
		} else {
			!ONLY_AT_AN_APP.contains( &verb.name )
		};
		if !is_at_home {
			return Err( Failure::not_allowed( "This cannot be done at this address." ) );
		}
		// A browser adds the cookie by itself, so it has to say where the request
		// came from.
		if sent.origin.is_none() {
			return Err( Failure::wrong_origin() );
		}
		if for_anyone
			// Nobody can sign in with those, so they do not use up any try at that.
			&& verb.name != "links.open"
			&& let Some( take_try ) = &sent.take_try
			&& let Some( wait ) = take_try()
		{
			return Err( Failure::too_many_requests( wait ) );
		}
		let found = self
			.callers
			.by_cookie( &sent.cookie , &sent.site )
			.map_err( |error| as_failure( id , error ) )?;
		if for_anyone {
			return Ok( Caller::Anyone( found ) );
		}
		let Some( signed_in ) = found else {
			return Err( if set_up { Failure::not_signed_in() } else { Failure::not_set_up() } );
		};
		if let Some( wait ) = self.callers.take_shell_request( &signed_in ) {
			return Err( Failure::too_many_requests( wait ) );
		}
		if verb.changes && !self.callers.good_csrf( &signed_in , &request.csrf ) {
			return Err( Failure::bad_csrf() );
		}
		let checked = self.callers.check_second( &signed_in , verb.name );
		checked.map_err( |error| as_failure( id , error ) )?;
		Ok( Caller::Session( signed_in ) )
	}

	/// The same for an app elsewhere that has no key yet. Whatever else came along counts for nothing.
	fn admit_client( &self , sent: &Sent , is_listed: bool ) -> Result<Caller , Failure> {
		if !is_listed || sent.site.app.is_some() {
			return Err( Failure::wrong_origin() );
		}
		if !self.callers.is_set_up() {
			return Err( Failure::not_set_up() );
		}
		Ok( Caller::Anyone( None ) )
	}

	/// The same for a request with an API key.
	fn admit_api_key(
		&self ,
		id: Uuid ,
		sent: &Sent ,
		( key , keys ): ( &str , &dyn ByApiKey ) ,
		request: &Request ,
		verb: Option<&Verb> ,
	) -> Result<Caller , Failure> {
		if keys.whose( key ).is_none() {
			// The key of a page is not for this way. Whoever has it learns nothing new.
			if sent.came != Came::Script && self.callers.by_key( key , sent.came ).is_ok() {
				return Err( Failure::not_sealed() );
			}
			let wait = sent.take_try.as_ref().and_then( |take_try| take_try() );
			return Err( wait.map_or_else( Failure::key_ended , Failure::too_many_requests ) );
		}
		let verb = verb.ok_or_else( Failure::unknown_verb )?;
		let is_owners = sent.came == Came::Claude( None ) && AS_OWNER.contains( &verb.name );
		if !is_owners && !verb.is_for( Kind::Key ) {
			return Err( Failure::key_not_allowed( "An API key cannot use that verb." ) );
		}
		let asked = AskedByKey {
			verb ,
			account: request.account ,
			input: &request.input ,
			came: sent.came ,
			origin: sent.origin.as_deref() ,
			is_own_origin: sent.origin.as_ref() == Some( &sent.site.address ) ,
		};
		let caller = keys.by_api_key( key , &asked ).map_err( |error| as_failure( id , error ) )?;
		if let Caller::Session( signed_in ) = &caller {
			let wait = self.callers.take_shell_request( signed_in );
			return wait.map_or( Ok( caller ) , |wait| Err( Failure::too_many_requests( wait ) ) );
		}
		let reach = caller.reach()?;
		let wait = self.callers.take_request( reach );
		if let Some( wait ) = wait.map_err( |error| as_failure( id , error ) )? {
			return Err( Failure::too_many_requests( wait ) );
		}
		let checked = self.callers.check_role( reach , verb.name , verb.changes );
		checked.map_err( |error| as_failure( id , error ) )?;
		Ok( caller )
	}
}

/// Turns any error into one the caller may see.
pub( crate ) fn as_failure( id: Uuid , error: anyhow::Error ) -> Failure {
	error.downcast().unwrap_or_else( |error| {
		log!( "[error] {id} {error:#}" );
		Failure::host_failed()
	})
}
