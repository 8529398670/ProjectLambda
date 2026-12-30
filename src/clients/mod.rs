//! Apps that run elsewhere, such as in a browser extension: how one asks for a key, and how the
//! person who sits in front of it says yes.
//!
//! The client makes a pair of keys for this one time. Its ID is the short name of the public half,
//! and the client itself puts that into the address that it opens. So nobody on the way can have
//! the browser seal the key for somebody else.

use std::collections::BTreeMap;
use std::sync::{ Arc , Mutex , MutexGuard , PoisonError };

use anyhow::Result;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use jiff::{ SignedDuration , Timestamp };

use crate::apps::{ Apps , Reached };
use crate::encryption::{ BoxPublicKey , Uuid };
use crate::json::Json;
use crate::people::{ Member , People };
use crate::wire::{ Access , Call , Failure , Input , Kind , Registry , Verb };

/// How long somebody can take to say yes, and the client to take its key.
const LASTS: SignedDuration = SignedDuration::from_mins( 10 );
/// How many can wait at once, for the whole host.
const MOST_WAITING: usize = 500;
/// How many of them can come from one place, so that nobody takes all of these.
const MOST_FROM_ONE: usize = 10;
/// The longest sealed key, as text.
const LONGEST_BOX: usize = 8192;

/// What a client asked for.
#[ derive( Clone , Debug ) ]
pub( crate ) struct Asked {
	pub app: Uuid ,
	/// As the app lists it.
	pub name: String ,
	/// Where it runs, as its browser says. A program says nothing.
	pub origin: Option<String> ,
	/// The only instance that it is for, if it named one.
	instance: Option<Uuid> ,
	/// What the key is sealed to.
	public: String ,
	/// Where the request came from.
	visitor: String ,
	until: Timestamp ,
	state: State ,
}

#[ derive( Clone , Debug , PartialEq , Eq ) ]
enum State {
	Waiting ,
	/// This person said yes, and their browser seals the key.
	Allowed( Uuid ) ,
	/// The sealed key.
	Given( String ) ,
	Refused ,
}

/// The clients that wait for a yes. They are only in memory, so after a restart one asks again.
pub struct Clients {
	people: Arc<People> ,
	apps: Arc<Apps> ,
	waiting: Mutex<BTreeMap<String , Asked>> ,
}

fn nobody() -> Failure {
	Failure::not_found( "Nothing waits for this. Start again in the app that asked." )
}

impl Clients {
	#[ must_use ]
	pub fn new( people: Arc<People> , apps: Arc<Apps> ) -> Arc<Self> {
		Arc::new( Self { people , apps , waiting: Mutex::default() } )
	}

	/// Adds the verbs of this module.
	pub fn register( self: &Arc<Self> , registry: &mut Registry ) {
		type Run = fn( &Clients , &Call , &Input ) -> Result<Json>;
		let verbs: [ ( &'static str , &'static [ Kind ] , bool , Run ); 5 ] = [
			( "clients.ask" , &[ Kind::Anyone ] , false , Self::ask ) ,
			( "clients.give" , &[ Kind::Session ] , true , Self::give ) ,
			( "clients.look" , &[ Kind::Session ] , false , Self::look ) ,
			( "clients.refuse" , &[ Kind::Session ] , true , Self::refuse ) ,
			( "clients.take" , &[ Kind::Anyone ] , false , Self::take ) ,
		];
		for ( name , callers , changes , run ) in verbs {
			let clients = Arc::clone( self );
			let verb = Verb { name , callers , changes , before_setup: false };
			registry.add( verb , move |call , input| run( &clients , call , input ) );
		}
	}

	/// As if ten minutes went by.
	#[ cfg( test ) ]
	pub( crate ) fn end_all( &self ) {
		let now = self.people.time();
		self.waiting().values_mut().for_each( |one| one.until = now );
	}

	/// Those that wait and are not over.
	fn waiting( &self ) -> MutexGuard<'_ , BTreeMap<String , Asked>> {
		let now = self.people.time();
		let mut waiting = self.waiting.lock().unwrap_or_else( PoisonError::into_inner );
		waiting.retain( |_ , one| one.until > now );
		waiting
	}

	fn ask( &self , call: &Call , input: &Input ) -> Result<Json> {
		// The same for all, so that nobody finds out here which apps there are.
		let none = || Failure::not_found( "This host has no such client." );
		let public = input.text( "public" )?;
		let wrong = || Failure::bad_input( "public" , "public must be a public key." );
		let raw = URL_SAFE_NO_PAD.decode( public ).map_err( |_| wrong() )?;
		let key = BoxPublicKey::read( &raw ).map_err( |_| wrong() )?;
		let name = input.text( "client" )?.to_owned();
		let ( app , origins ) = self.apps.client_at( input.text( "app" )? , &name ).ok_or_else( none )?;
		if !is_from( &origins , call.origin.as_deref() ) {
			return Err( none().into() );
		}
		let instance = input.optional_text( "instance" )?.map( |wanted| {
			let names = self.people.instance_names();
			names.get( wanted ).copied().filter( |id| self.apps.is_in( app , *id ) )
		});
		let instance = match instance {
			Some( None ) => return Err( none().into() ) ,
			found => found.flatten() ,
		};
		let id = key.fingerprint();
		let until = self.people.time() + LASTS;
		let origin = call.origin.clone();
		let asked = Asked {
			app ,
			name ,
			origin ,
			instance ,
			public: public.to_owned() ,
			visitor: call.visitor.clone() ,
			until ,
			state: State::Waiting ,
		};
		let mut waiting = self.waiting();
		// A repeat, if the answer did not arrive. Nobody else has a key with this name.
		if !waiting.contains_key( &id ) {
			let from_here = waiting.values().filter( |one| one.visitor == call.visitor ).count();
			if waiting.len() >= MOST_WAITING || from_here >= MOST_FROM_ONE {
				return Err(
					Failure::too_many_requests( std::time::Duration::from_secs( 60 ) ).into()
				);
			}
			waiting.insert( id.clone() , asked );
		}
		Ok( Json::object( [ ( "id" , id.into() ) , ( "until" , until.into() ) ] ) )
	}

	/// Gives a client what was decided. The key is sealed for it, so it can come again if the answer
	/// was lost.
	fn take( &self , call: &Call , input: &Input ) -> Result<Json> {
		let waiting = self.waiting();
		let found = waiting.get( input.text( "id" )? ).filter( |one| one.origin == call.origin );
		let ( state , sealed ) = match &found.ok_or_else( nobody )?.state {
			State::Waiting | State::Allowed( _ ) => ( "waiting" , None ) ,
			State::Given( sealed ) => ( "allowed" , Some( sealed.clone() ) ) ,
			State::Refused => ( "refused" , None ) ,
		};
		Ok( Json::object( [ ( "state" , state.into() ) , ( "sealed" , sealed.into() ) ] ) )
	}

	/// What a client asked for, and with which accounts whoever is here could say yes.
	fn look( &self , call: &Call , input: &Input ) -> Result<Json> {
		let asked = self.find( input )?;
		let mut accounts = Vec::new();
		for ( member , reached ) in self.accounts( call.signed_in()?.person , &asked )? {
			let instance = self.people.instance( member.instance );
			let collections = reached.collections.into_iter();
			let collections =
				collections.map( |( name , access )| ( name , Json::from( access == Access::Write ) ) );
			let lambdas = reached.lambdas.into_iter().map( Json::from ).collect();
			let app = Json::object( [
				( "id" , asked.app.into() ) ,
				( "collections" , Json::Object( collections.collect() ) ) ,
				( "lambdas" , Json::List( lambdas ) ) ,
			]);
			accounts.push( Json::object( [
				( "id" , member.id.into() ) ,
				( "name" , member.name.into() ) ,
				( "instance" , instance.map( |one| one.name().clone() ).into() ) ,
				( "apps" , Json::List( vec![ app ] ) ) ,
			]));
		}
		Ok( Json::object( [
			( "name" , asked.name.into() ) ,
			( "app" , self.apps.name_of( asked.app ).into() ) ,
			( "origin" , asked.origin.into() ) ,
			( "public" , asked.public.into() ) ,
			( "accounts" , Json::List( accounts ) ) ,
		]))
	}

	/// The accounts of a person that can give a client what it asked for, with what that is.
	fn accounts( &self , person: Uuid , asked: &Asked ) -> Result<Vec<( Member , Reached )>> {
		let mut found = Vec::new();
		for member in self.people.accounts_of( person )? {
			if member.is_over || asked.instance.is_some_and( |only| only != member.instance ) {
				continue;
			}
			if let Some( reached ) =
				self.apps.reached_by_client( &member , asked.app , &asked.name )?
			{
				found.push( ( member , reached ) );
			}
		}
		Ok( found )
	}

	/// One that waits for a yes.
	fn find( &self , input: &Input ) -> Result<Asked , Failure> {
		let waiting = self.waiting();
		let found = waiting.get( input.text( "id" )? );
		found.filter( |one| one.state == State::Waiting ).cloned().ok_or_else( nobody )
	}

	/// Begins a yes, for which there is only one chance.
	pub( crate ) fn allow( &self , id: &str , person: Uuid , account: Uuid ) -> Result<Asked> {
		let mut waiting = self.waiting();
		let asked = waiting.get_mut( id ).filter( |one| one.state == State::Waiting );
		let asked = asked.ok_or_else( nobody )?;
		if !self.accounts( person , asked )?.iter().any( |( member , _ )| member.id == account ) {
			let message = "This account cannot open that app.";
			return Err( Failure::bad_input( "accounts" , message ).into() );
		}
		asked.state = State::Allowed( person );
		Ok( asked.clone() )
	}

	/// Keeps the sealed key until the client takes it.
	fn give( &self , call: &Call , input: &Input ) -> Result<Json> {
		let person = call.signed_in()?.person;
		let sealed = input.text( "sealed" )?;
		if sealed.len() > LONGEST_BOX || URL_SAFE_NO_PAD.decode( sealed ).is_err() {
			return Err( Failure::bad_input( "sealed" , "This is no sealed key." ).into() );
		}
		let mut waiting = self.waiting();
		let found = waiting.get_mut( input.text( "id" )? );
		let found = found.filter( |one| one.state == State::Allowed( person ) );
		found.ok_or_else( nobody )?.state = State::Given( sealed.to_owned() );
		Ok( Json::Null )
	}

	fn refuse( &self , _: &Call , input: &Input ) -> Result<Json> {
		let mut waiting = self.waiting();
		let found = waiting.get_mut( input.text( "id" )? );
		let found = found.filter( |one| one.state == State::Waiting );
		found.ok_or_else( nobody )?.state = State::Refused;
		Ok( Json::Null )
	}
}

/// A program that is in no browser, and an extension of Firefox, which has another address in every
/// browser.
pub( crate ) const PROGRAM: &str = "program";
pub( crate ) const FIREFOX: &str = "moz-extension";

/// Whether what a browser says about where a request came from is on a list. Without a browser
/// nobody says anything.
pub( crate ) fn is_from( listed: &[ String ] , origin: Option<&str> ) -> bool {
	let Some( origin ) = origin else { return listed.iter().any( |one| one == PROGRAM ) };
	listed.iter().any( |one| match one.as_str() {
		PROGRAM => false ,
		FIREFOX => {
			let id = origin.strip_prefix( "moz-extension://" );
			id.is_some_and( |id| id.parse::<Uuid>().is_ok() )
		}
		one => one == origin ,
	})
}

/// Whether an app can list this as a place where a client runs.
pub( crate ) fn is_place( written: &str , main: &str ) -> bool {
	if [ PROGRAM , FIREFOX ].contains( &written ) {
		return true;
	}
	if let Some( id ) = written.strip_prefix( "chrome-extension://" ) {
		return id.len() == 32 && id.bytes().all( |letter| ( b'a'..=b'p' ).contains( &letter ) );
	}
	// A site without HTTPS is only for a host that has none either.
	crate::config::clean_address( written ).is_some_and( |address| {
		address == written
			&& address != main
			&& ( address.starts_with( "https://" ) || main.starts_with( "http://" ) )
	})
}

#[ cfg( test ) ]
mod tests {
	use super::*;

	#[ test ]
	fn only_what_is_listed_comes_in() {
		let chrome = format!( "chrome-extension://{}" , "abcdefghijklmnop".repeat( 2 ) );
		let listed = [ chrome.clone() , FIREFOX.to_owned() , "https://add.example.org".to_owned() ];
		let firefox = "moz-extension://2c127fa4-62c7-7e4f-90e5-472b45eecfdc";
		for good in [ &chrome , firefox , "https://add.example.org" ] {
			assert!( is_from( &listed , Some( good ) ) , "{good}" );
		}
		for bad in [
			"moz-extension" ,
			"moz-extension://" ,
			"moz-extension://evil.example.org" ,
			"program" ,
			"null" ,
			"" ,
			"http://add.example.org" ,
			"https://add.example.org:8443" ,
			"https://add.example.org.evil.example" ,
		] {
			assert!( !is_from( &listed , Some( bad ) ) , "{bad}" );
		}
		assert!( !is_from( &listed , None ) );
		assert!( is_from( &[ PROGRAM.to_owned() ] , None ) );
		assert!( !is_from( &[ PROGRAM.to_owned() ] , Some( "program" ) ) );
	}

	#[ test ]
	fn an_app_can_list_only_real_places() {
		let main = "https://lambda.example.com";
		let chrome = format!( "chrome-extension://{}" , "abcdefghijklmnop".repeat( 2 ) );
		for good in [ PROGRAM , FIREFOX , &chrome , "https://add.example.org" ] {
			assert!( is_place( good , main ) , "{good}" );
		}
		for bad in [
			main ,
			"*" ,
			"null" ,
			"https://*.example.org" ,
			"https://add.example.org/" ,
			"https://Add.example.org" ,
			"http://127.0.0.1:8000" ,
			"chrome-extension://abc" ,
			"chrome-extension://*" ,
			"moz-extension://2c127fa4-62c7-7e4f-90e5-472b45eecfdc" ,
		] {
			assert!( !is_place( bad , main ) , "{bad}" );
		}
		assert!( is_place( "http://127.0.0.1:8000" , "http://127.0.0.1:7363" ) );
	}
}
