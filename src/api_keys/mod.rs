//! Keys for scripts and for what runs elsewhere. A key belongs to a person or to a service
//! account, and what it reaches is looked up with each request: what was ticked for it, and of
//! that only what its account can do now.

pub( crate ) mod claude;
mod client;
mod opener;
pub mod rights;

use std::collections::{ BTreeMap , BTreeSet };
use std::sync::Arc;
use std::time::Duration;

use anyhow::{ Context as _ , Result };
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::{ SignedDuration , Timestamp };
use serde::{ Deserialize , Serialize };

use claude::Connector;
use client::Client;
pub use opener::Opener;

use crate::apps::{ Apps , Reached };
use crate::clients::Clients;
use crate::encryption::{ SecretHash , Uuid };
use crate::json::Json;
use crate::keys::{ Credential , Ending , HOST_SCOPE };
use crate::names;
use crate::notices::{ Notice , Thing };
use crate::people::{ Member , People };
use crate::pick::Reaches;
use crate::pieces::{ PieceKind , Pieces , full_name };
use crate::store::{ API_KEYS , Tx , WriteTx };
use crate::wire::{
	Access , AskedByKey , ByApiKey , Call , Caller , Came , Failure , Input , Kind , Reach , Registry ,
	SignedIn , Verb ,
};

/// How old the note of the last use gets before it is written again.
const NOTE_AFTER: SignedDuration = SignedDuration::from_mins( 10 );
/// How long the list still shows a key that has ended.
const SHOWN_FOR: SignedDuration = SignedDuration::from_hours( 30 * 24 );
/// How many days before its end a key is called one that ends soon.
const SOON: SignedDuration = SignedDuration::from_hours( 7 * 24 );
/// The most accounts, collections or lambdas in one key.
const MOST_NAMED: usize = 1000;
/// How many keys one member can have. What ended counts until it is forgotten.
const MOST_KEYS: usize = 100;
/// How long the name of a collection in a key can be, and how large all that is saved of one, in bytes.
const LONGEST_NAMED: usize = 200;
const LARGEST: usize = 64 * 1024;
/// The one verb of a key that only reads releases.
pub( crate ) const RELEASES: &str = "releases.list";
/// What the activity log says of this.
#[ cfg( test ) ]
pub( crate ) const NOTED: [ &str; 3 ] = [ "api_keys.extend" , "api_keys.make" , "api_keys.stop" ];

/// How long keys work.
#[ derive( Clone , Copy , Debug , PartialEq , Eq ) ]
pub struct Settings {
	/// If nobody picks a day.
	pub last: Duration ,
	/// One for an app elsewhere ends once it was not used for this long.
	pub unused: Duration ,
}

#[ derive( Clone , Copy , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
#[ serde( rename_all = "lowercase" ) ]
pub enum KeyKind {
	Api ,
	/// Of a service account.
	Service ,
}

impl KeyKind {
	fn as_str( self ) -> &'static str {
		match self {
			Self::Api => "api" ,
			Self::Service => "service" ,
		}
	}
}

/// What was ticked for a key. Without a list it is everything that its account reaches.
#[ derive( Clone , Debug , Default , PartialEq , Eq , Serialize , Deserialize ) ]
struct Opens {
	/// Whether it can write, by the name of the collection.
	#[ serde( default ) ]
	collections: Option<BTreeMap<String , bool>> ,
	/// The full names of lambdas.
	#[ serde( default ) ]
	lambdas: Option<BTreeSet<String>> ,
	/// The only app that it is for.
	#[ serde( default ) ]
	app: Option<Uuid> ,
}

#[ derive( Clone , Debug , Serialize , Deserialize ) ]
pub( crate ) struct Record {
	hash: SecretHash ,
	/// What it starts with.
	scope: String ,
	name: String ,
	kind: KeyKind ,
	/// Whoever has the accounts.
	person: Uuid ,
	accounts: BTreeSet<Uuid> ,
	opens: Opens ,
	/// Whether it can list the releases and do nothing else.
	#[ serde( default ) ]
	only_releases: bool ,
	/// For one that is only for Claude.
	#[ serde( default ) ]
	connector: Option<Connector> ,
	/// For one that is only for an app elsewhere.
	#[ serde( default ) ]
	client: Option<Client> ,
	/// The person who made it.
	made_by: Uuid ,
	made: Timestamp ,
	#[ serde( default ) ]
	ends: Option<Timestamp> ,
	/// Give or take a few minutes.
	#[ serde( default ) ]
	used: Option<Timestamp> ,
}

impl Record {
	fn is_over( &self , now: Timestamp ) -> bool {
		self.ends.is_some_and( |ends| ends <= now )
	}

	/// The start of the key itself.
	fn scope( &self ) -> &str {
		let connector = self.connector.as_ref().map( |connector| &connector.scope );
		let client = self.client.as_ref().map( |client| &client.scope );
		connector.or( client ).unwrap_or( &self.scope )
	}

	/// Whether it goes on for as long as somebody uses it.
	fn is_renewed( &self ) -> bool {
		self.connector.is_some() || self.client.is_some()
	}
}

/// Makes keys, and says what each reaches.
pub struct ApiKeys {
	people: Arc<People> ,
	apps: Arc<Apps> ,
	clients: Arc<Clients> ,
	settings: Settings ,
}

/// Whether a key is that of a connector for Claude.
pub( crate ) fn is_connector( tx: &Tx , id: Uuid ) -> Result<bool> {
	let found: Option<Record> = tx.get( API_KEYS , id.as_bytes() )?;
	Ok( found.is_some_and( |record| record.connector.is_some() ) )
}

/// Takes an account from every key. One that has none left goes too.
///
/// # Errors
///
/// Those of the disk.
pub( crate ) fn forget_account( tx: &WriteTx , account: Uuid ) -> Result<()> {
	for ( place , mut record ) in tx.all::<Record>( API_KEYS )? {
		if !record.accounts.remove( &account ) {
			continue;
		}
		if record.accounts.is_empty() {
			tx.delete( API_KEYS , &place )?;
		} else {
			tx.put( API_KEYS , &place , &record )?;
		}
	}
	Ok( () )
}

/// What people should know of their keys that end soon.
pub( crate ) fn ends_to_tell( people: &People , now: Timestamp ) -> Result<Vec<Thing>> {
	let mut found = Vec::new();
	for ( place , record ) in people.database().view( |tx| tx.all::<Record>( API_KEYS ) )? {
		// Some go on for as long as somebody uses them.
		let ends = record.ends.filter( |ends| *ends > now && ends.duration_since( now ) < SOON );
		let Some( ends ) = ends.filter( |_| !record.is_renewed() ) else { continue };
		// A service account hears nothing, but whoever made its key does.
		let person = if record.kind == KeyKind::Service { record.made_by } else { record.person };
		let names = [ ( "name" , record.name.as_str() ) ];
		found.push( Thing {
			person ,
			about: format!( "key {} {ends}" , Uuid::from_slice( &place )? ) ,
			notice: Notice::of_host( "told.key_ends" , &names , "/_host/keys" , now ) ,
		});
	}
	Ok( found )
}

/// Every key, for `names_for`.
pub( crate ) fn all( tx: &Tx ) -> Result<Vec<( Vec<u8> , Record )>> {
	tx.all( API_KEYS )
}

/// The names of the keys that somebody has for an account.
pub( crate ) fn names_for( all: &[ ( Vec<u8> , Record ) ] , account: Uuid , now: Timestamp ) -> Vec<String> {
	let own = all.iter().map( |( _ , record )| record ).filter( |record| {
		record.kind == KeyKind::Api
			&& !record.only_releases
			&& !record.is_over( now )
			&& record.accounts.contains( &account )
	});
	own.map( |record| record.name.clone() ).collect()
}

/// The keys of an account that did not end, by name and last use, for the page of its person.
pub( crate ) fn show_for( tx: &Tx , account: Uuid , now: Timestamp ) -> Result<Json> {
	let all = tx.all::<Record>( API_KEYS )?;
	let own = all.iter().filter( |( _ , one )| one.accounts.contains( &account ) && !one.is_over( now ) );
	let shown = own.map( |( _ , one )| {
		Json::object( [ ( "name" , one.name.as_str().into() ) , ( "used_at" , one.used.into() ) ] )
	});
	Ok( Json::List( shown.collect() ) )
}

/// Whether a key is there, did not end, and is for an account.
pub( crate ) fn is_good_for( tx: &Tx , key: Uuid , account: Uuid , now: Timestamp ) -> Result<bool> {
	let found: Option<Record> = tx.get( API_KEYS , key.as_bytes() )?;
	Ok( found.is_some_and( |one| !one.is_over( now ) && one.accounts.contains( &account ) ) )
}

/// The keys of an account that can open end-to-end docs: those that did not end, and that are not of
/// a service account.
pub( crate ) fn alive( tx: &Tx , account: Uuid , now: Timestamp ) -> Result<BTreeSet<Uuid>> {
	let mut found = BTreeSet::new();
	for ( place , record ) in tx.all::<Record>( API_KEYS )? {
		let is_good =
			record.kind == KeyKind::Api && !record.only_releases && !record.is_over( now );
		if is_good && record.accounts.contains( &account ) {
			found.insert( Uuid::from_slice( &place )? );
		}
	}
	Ok( found )
}

/// Saves a key as if somebody had made it, with nothing that would let it in.
#[ cfg( test ) ]
pub( crate ) fn put_test_key( tx: &crate::store::WriteTx , id: Uuid , account: Uuid ) -> Result<()> {
	let record = Record {
		hash: SecretHash::saved( [ 0; 32 ] ) ,
		scope: String::new() ,
		name: "Test".to_owned() ,
		kind: KeyKind::Api ,
		person: account ,
		accounts: [ account ].into() ,
		opens: Opens::default() ,
		only_releases: false ,
		connector: None ,
		client: None ,
		made_by: account ,
		made: Timestamp::UNIX_EPOCH ,
		ends: None ,
		used: None ,
	};
	tx.put( API_KEYS , id.as_bytes() , &record )
}

impl ApiKeys {
	#[ must_use ]
	pub fn new(
		people: Arc<People> ,
		apps: Arc<Apps> ,
		clients: Arc<Clients> ,
		settings: Settings ,
	) -> Arc<Self> {
		Arc::new( Self { people , apps , clients , settings } )
	}

	/// Adds the verbs of this module.
	pub fn register( self: &Arc<Self> , registry: &mut Registry ) {
		type Run = fn( &ApiKeys , &Call , &Input ) -> Result<Json>;
		let verbs: [ ( &'static str , bool , Run ); 6 ] = [
			( "api_keys.choices" , false , Self::choices ) ,
			( "api_keys.extend" , true , Self::extend ) ,
			( "api_keys.list" , false , Self::list ) ,
			( "api_keys.make" , true , Self::make ) ,
			( "api_keys.page" , false , Self::page ) ,
			( "api_keys.stop" , true , Self::stop ) ,
		];
		for ( name , changes , run ) in verbs {
			let keys = Arc::clone( self );
			let verb = Verb { name , callers: &[ Kind::Session ] , changes , before_setup: false };
			registry.add( verb , move |call , input| run( &keys , call , input ) );
		}
	}

	fn find( &self , key: &str ) -> Result<Option<( Uuid , Record )>> {
		let Some( credential ) = Credential::parse( key ) else { return Ok( None ) };
		let found: Option<Record> =
			self.people.database().view( |tx| tx.get( API_KEYS , credential.id.as_bytes() ) )?;
		let now = self.people.time();
		let good = found.filter( |record| {
			credential.matches( &record.hash )
				&& credential.scope == record.scope()
				&& !record.is_over( now )
		});
		Ok( good.map( |record| ( credential.id , record ) ) )
	}

	/// Notes that a key was used, if that was not noted a moment ago.
	fn note_use( &self , id: Uuid , record: &Record ) -> Result<()> {
		let now = self.people.time();
		if record.used.is_some_and( |used| now.duration_since( used ) < NOTE_AFTER ) {
			return Ok( () );
		}
		self.people.database().update( |tx| {
			// It can have been stopped since.
			let Some( record ) = tx.get::<Record>( API_KEYS , id.as_bytes() )? else { return Ok( () ) };
			// These end only once nobody used them for long.
			let ends = if record.is_renewed() {
				Some( now + SignedDuration::try_from( self.settings.unused )? )
			} else {
				record.ends
			};
			tx.put( API_KEYS , id.as_bytes() , &Record { used: Some( now ) , ends , ..record } )
		})
	}

	/// The account that a request acts in.
	fn account_for( record: &Record , wanted: Option<Uuid> ) -> Result<Uuid , Failure> {
		match ( wanted , record.accounts.len() ) {
			( Some( wanted ) , _ ) if record.accounts.contains( &wanted ) => Ok( wanted ) ,
			( Some( _ ) , _ ) => Err( Failure::key_not_allowed( "This key is not for that account." ) ) ,
			( None , 1 ) => record.accounts.first().copied().ok_or_else( Failure::key_ended ) ,
			( None , _ ) => Err( Failure::needs_account() ) ,
		}
	}

	/// What the owner picked that this key can open. That says nothing of service accounts.
	fn can_open( &self , record: &Record , member: &Member ) -> Reaches {
		let instance = self.people.instance( member.instance );
		match instance.filter( |_| record.kind == KeyKind::Api ) {
			Some( instance ) => instance.follows().keys_of( member.id ) ,
			None => Reaches::Chosen ,
		}
	}

	/// The apps of an account that a key reaches right now, each with only what was ticked.
	fn reached( &self , record: &Record , member: &Member ) -> Result<Vec<Reached>> {
		if self.can_open( record , member ) == Reaches::None {
			return Ok( Vec::new() );
		}
		let pieces = self.apps.pieces();
		let few = record.connector.as_ref().and_then( |connector| connector.apps.as_ref() );
		let all = match ( &record.client , record.opens.app ) {
			( Some( client ) , Some( app ) ) => {
				Vec::from_iter( self.apps.reached_by_client( member , app , &client.name )? )
			}
			_ => self.apps.reached_by( member )? ,
		};
		Ok( all
			.into_iter()
			.filter( |app| record.opens.app.is_none_or( |only| only == app.id ) )
			.filter( |app| few.is_none_or( |few| few.contains( &app.id ) ) )
			.map( |app| record.opens.limit( app , pieces ) )
			.collect() )
	}

	/// Whether a key can still call a lambda of an app. An app elsewhere can have been taken off the
	/// list, and whoever has a connector can have picked other apps for it.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn still_calls( &self , key: Uuid , account: Uuid , app: Uuid , lambda: &str ) -> Result<bool> {
		let found: Option<Record> =
			self.people.database().view( |tx| tx.get( API_KEYS , key.as_bytes() ) )?;
		let Some( record ) = found else { return Ok( false ) };
		let own = self.reached( &record , &self.people.member_in( account )? )?;
		Ok( own.iter().any( |one| one.id == app && one.lambdas.contains( lambda ) ) )
	}

	/// What a key reaches with an account right now, for a request.
	fn reach(
		&self ,
		id: Uuid ,
		record: &Record ,
		member: &Member ,
		asked: &AskedByKey<'_> ,
	) -> Result<Reach> {
		let input = asked.input;
		let mut own = self.reached( record , member )?;
		// Each tool is about one app, and what others list does not count there.
		if let Came::Claude( app ) = asked.came {
			own.retain( |one| Some( one.id ) == app );
		}
		let named = |field: &str| {
			input.value( field ).and_then( |value| match value {
				Json::Text( text ) => Some( text.as_str() ) ,
				_ => None ,
			})
		};
		let collection = named( "collection" );
		let lambda =
			named( "lambda" ).and_then( |written| full_name( written , PieceKind::Lambda , None ) );
		// What is called back belongs to the same app, or it would get what only that one has.
		let next = input.value( "callback" ).and_then( |callback| match callback {
			Json::Object( callback ) => match callback.get( "lambda" ) {
				Some( Json::Text( name ) ) => full_name( name , PieceKind::Lambda , None ) ,
				_ => None ,
			} ,
			_ => None ,
		});
		let has = |app: &&Reached| {
			// What a lambda gets belongs to its app, whatever else the input names.
			if input.value( "lambda" ).is_some() {
				lambda.as_ref().is_some_and( |name| app.lambdas.contains( name ) )
			} else {
				collection.is_some_and( |name| app.collections.contains_key( name ) )
			}
		};
		let has_both = |app: &&Reached| {
			has( app ) && next.as_ref().is_none_or( |name| app.lambdas.contains( name ) )
		};
		let app = own.iter().find( has_both ).or_else( || own.iter().find( has ) );
		let app = app.or_else( || own.first() ).map( |app| app.id );
		let mut collections = BTreeMap::<String , Access>::new();
		let mut lambdas = BTreeSet::new();
		for one in own {
			for ( name , access ) in one.collections {
				let had = collections.entry( name ).or_insert( access );
				*had = access.max( *had );
			}
			if input.value( "lambda" ).is_none() || app == Some( one.id ) {
				lambdas.extend( one.lambdas );
			}
		}
		Ok( Reach {
			instance: member.instance ,
			account: member.id ,
			// Without any it reaches nothing either.
			app: app.unwrap_or( id ) ,
			collections ,
			lambdas ,
			piece: id ,
			name: record.shown_name() ,
			repo: String::new() ,
			trial: None ,
			secrets: BTreeSet::new() ,
			accounts: BTreeMap::new() ,
			run: None ,
			is_keyed: false ,
			keyed: None ,
			ending: Ending::default() ,
			visit: None ,
			key: Some( id ) ,
			alone: None ,
			is_tight: record.opens.collections.is_some() ,
			opener: None ,
			fetcher: None ,
		})
	}
}

impl Opens {
	/// Leaves only what was ticked. Lambdas are there with each of their names.
	fn limit( &self , app: Reached , pieces: &Pieces ) -> Reached {
		let Reached { id , name , slug , mut collections , lambdas } = app;
		if let Some( ticked ) = &self.collections {
			collections.retain( |name , _| ticked.contains_key( name ) );
			for ( name , access ) in &mut collections {
				if !ticked[ name ] {
					*access = Access::Read;
				}
			}
		}
		let mut found = BTreeSet::new();
		for lambda in lambdas {
			let names = names_of( &lambda , pieces );
			let is_ticked =
				|ticked: &BTreeSet<String>| names.iter().any( |name| ticked.contains( name ) );
			if self.lambdas.as_ref().is_none_or( is_ticked ) {
				found.extend( names );
			}
		}
		Reached { id , name , slug , collections , lambdas: found }
	}
}

/// Every name that leads to a lambda now, with its UUID.
fn names_of( lambda: &str , pieces: &Pieces ) -> Vec<String> {
	let mut names = vec![ lambda.to_owned() ];
	if let Ok( piece ) = pieces.find( lambda , PieceKind::Lambda ) {
		names.push( piece.id.to_string() );
		names.extend( pieces.names_of( piece.id ) );
	}
	names
}

impl ByApiKey for ApiKeys {
	fn whose( &self , key: &str ) -> Option<SignedIn> {
		let ( id , record ) = self.find( key ).ok()??;
		Some( SignedIn { session: id , person: record.person } )
	}

	fn has_client_at( &self , origin: &str ) -> bool {
		self.apps.has_client_at( origin )
	}

	fn by_api_key( &self , key: &str , asked: &AskedByKey<'_> ) -> Result<Caller> {
		let ( id , record ) = self.find( key )?.ok_or_else( Failure::key_ended )?;
		if record.connector.is_some() != matches!( asked.came , Came::Claude( _ ) ) {
			let message = "This key is only for the address of its connector.";
			let other = "This key is not for a connector.";
			let is_connector = record.connector.is_some();
			let message = if is_connector { message } else { other };
			return Err( Failure::key_not_allowed( message ).into() );
		}
		self.check_origin( &record , asked )?;
		if record.only_releases != ( asked.verb.name == RELEASES ) {
			return Err( Failure::key_not_allowed( "This key cannot use that verb." ).into() );
		}
		if asked.came == Came::Claude( None ) {
			return self.as_owner( id , &record );
		}
		let account = Self::account_for( &record , asked.account )?;
		self.people.check_place( account )?;
		let member = self.people.member_in( account )?;
		// Whoever is not the owner any more has no part in the releases.
		if record.only_releases && !self.people.is_owner( record.person )? {
			return Err( Failure::key_ended().into() );
		}
		let mut reach = self.reach( id , &record , &member , asked )?;
		reach.ending = self.people.ending_of( id , &reach ).until( record.ends );
		// It can have been stopped before that was there to end.
		self.find( key )?.ok_or_else( Failure::key_ended )?;
		if record.kind == KeyKind::Api
			&& let Some( credential ) = Credential::parse( key )
		{
			let is_all = self.can_open( &record , &member ) == Reaches::All;
			reach.opener = Some( Arc::new( Opener::new( id , credential.api_secret() , is_all ) ) );
		}
		self.note_use( id , &record )?;
		Ok( Caller::Key( Arc::new( reach ) ) )
	}
}

/// Whose keys a request of the shell is about.
struct Whose {
	person: Uuid ,
	kind: KeyKind ,
	accounts: Vec<Member> ,
}

impl ApiKeys {
	/// Those of the caller, or of a service account that they manage.
	fn whose( &self , call: &Call , input: &Input ) -> Result<Whose> {
		let from = call.signed_in()?.person;
		let Some( account ) = input.optional_text( "service" )? else {
			let mut accounts = self.people.accounts_of( from )?;
			accounts.retain( |one| !one.is_over );
			return Ok( Whose { person: from , kind: KeyKind::Api , accounts } );
		};
		let none = || Failure::not_found( "There is no such service account." );
		let account: Uuid = account.parse().map_err( |_| none() )?;
		let person = self.people.service_to_manage( from , account )?;
		let accounts = vec![ self.people.member_in( account )? ];
		Ok( Whose { person , kind: KeyKind::Service , accounts } )
	}

	/// The key that a request names, if the caller may change it.
	fn own( &self , call: &Call , input: &Input ) -> Result<( Uuid , Record )> {
		let whose = self.whose( call , input )?;
		let none = || Failure::not_found( "There is no such key." );
		let id: Uuid = input.text( "id" )?.parse().map_err( |_| none() )?;
		let found: Option<Record> =
			self.people.database().view( |tx| tx.get( API_KEYS , id.as_bytes() ) )?;
		let found = found.filter( |record| record.person == whose.person );
		Ok( ( id , found.ok_or_else( none )? ) )
	}

	/// A key of a page to everything that an account of the caller can open. With it the browser signs
	/// what an API key can do there.
	fn page( &self , call: &Call , input: &Input ) -> Result<Json> {
		let signed_in = call.signed_in()?;
		let mut accounts = self.people.accounts_of( signed_in.person )?.into_iter();
		let wanted = input.text( "account" )?;
		let member = accounts.find( |one| !one.is_over && one.id.to_string() == wanted );
		let member = member.ok_or_else( || Failure::not_found( "There is no such account." ) )?;
		self.apps.open_all( signed_in.session , &member )
	}

	/// What can be ticked for a key.
	fn choices( &self , call: &Call , input: &Input ) -> Result<Json> {
		let is_owner = self.people.is_owner( call.signed_in()?.person )?;
		let whose = self.whose( call , input )?;
		let mut accounts = Vec::new();
		for member in whose.accounts {
			let Some( instance ) = self.people.instance( member.instance ) else { continue };
			let apps = self.apps.reached_by( &member )?.into_iter().map( |app| {
				let collections = app
					.collections
					.into_iter()
					.map( |( name , access )| ( name , Json::from( access == Access::Write ) ) );
				let lambdas = app.lambdas.into_iter().map( Json::from ).collect();
				Json::object( [
					( "id" , app.id.into() ) ,
					( "name" , app.name.into() ) ,
					( "slug" , app.slug.into() ) ,
					( "collections" , Json::Object( collections.collect() ) ) ,
					( "lambdas" , Json::List( lambdas ) ) ,
				])
			});
			accounts.push( Json::object( [
				( "id" , member.id.into() ) ,
				( "name" , member.name.into() ) ,
				( "instance" , instance.name().as_str().into() ) ,
				( "apps" , Json::List( apps.collect() ) ) ,
			]));
		}
		let days = self.settings.last.as_secs() / ( 24 * 60 * 60 );
		Ok( Json::object( [
			( "accounts" , Json::List( accounts ) ) ,
			( "days" , days.into() ) ,
			( "unused_days" , ( self.settings.unused.as_secs() / ( 24 * 60 * 60 ) ).into() ) ,
			( "is_owner" , is_owner.into() ) ,
		]))
	}

	fn list( &self , call: &Call , input: &Input ) -> Result<Json> {
		let person = self.whose( call , input )?.person;
		let now = self.people.time();
		let mut all = self.people.database().view( |tx| tx.all::<Record>( API_KEYS ) )?;
		all.retain( |( _ , record )| record.person == person );
		all.sort_by_key( |( _ , record )| record.name.to_lowercase() );
		let shown = all.into_iter().map( |( place , record )| {
			let ends_soon = record.ends.is_some_and( |ends| ends.duration_since( now ) < SOON );
			Ok( Json::object( [
				( "id" , Uuid::from_slice( &place )?.into() ) ,
				( "is_over" , record.is_over( now ).into() ) ,
				( "ends_soon" , ends_soon.into() ) ,
				( "name" , record.name.into() ) ,
				( "kind" , record.kind.as_str().into() ) ,
				( "accounts" , Json::List( record.accounts.into_iter().map( Json::from ).collect() ) ) ,
				( "only_releases" , record.only_releases.into() ) ,
				( "is_connector" , record.connector.is_some().into() ) ,
				( "as_owner" , record.connector.is_some_and( |one| one.as_owner ).into() ) ,
				( "is_client" , record.client.is_some().into() ) ,
				( "origin" , record.client.and_then( |one| one.origin ).into() ) ,
				( "made_at" , record.made.into() ) ,
				( "used_at" , record.used.into() ) ,
				( "ends_at" , record.ends.into() ) ,
			]))
		});
		Ok( Json::object( [ ( "items" , Json::List( shown.collect::<Result<_>>()? ) ) ] ) )
	}

	fn make( &self , call: &Call , input: &Input ) -> Result<Json> {
		let signed_in = call.signed_in()?;
		let whose = self.whose( call , input )?;
		if let Some( asked ) = input.optional_text( "client" )? {
			return self.make_for_client( call , input , &whose , asked );
		}
		let name = names::clean( input.text( "name" )? );
		let name = name.ok_or_else( || {
			Failure::bad_input( "name" , "Write a name of at most 80 characters." )
		})?;
		let accounts = read_accounts( input , &whose )?;
		let first = accounts.first().context( "a key without an account" )?.clone();
		let only_releases = input.flag( "only_releases" )?;
		if only_releases && !self.people.is_owner( whose.person )? {
			let message = "Only the owner can make a key that reads releases.";
			return Err( Failure::not_allowed( message ).into() );
		}
		let now = self.people.time();
		let scope =
			if accounts.len() == 1 { first.instance.to_string() } else { HOST_SCOPE.to_owned() };
		let ( credential , own ) = ( Credential::new( &scope ) , read_hash( input )? );
		let opens = read_opens( input )?;
		let connector = self.read_connector( input , &whose , ( &accounts , &opens ) , &scope )?;
		let ( ends , scope ) = match &connector {
			Some( _ ) => {
				( Some( now + SignedDuration::try_from( self.settings.unused )? ) , String::new() )
			}
			None => ( self.read_end( input , &first.time_zone , now )? , scope ) ,
		};
		let record = Record {
			hash: own.clone().unwrap_or_else( || credential.hash() ) ,
			scope ,
			name ,
			kind: whose.kind ,
			person: whose.person ,
			accounts: accounts.iter().map( |one| one.id ).collect() ,
			opens ,
			only_releases ,
			connector ,
			client: None ,
			made_by: signed_in.person ,
			made: now ,
			ends ,
			used: None ,
		};
		self.save_new( call , ( &credential , own.is_some() ) , &record )
	}

	/// Saves a new key, and gives it the only time that it can be seen. If a browser made the secret
	/// itself, it gets what the key starts with.
	fn save_new(
		&self ,
		call: &Call ,
		( credential , is_made_there ): ( &Credential , bool ) ,
		record: &Record ,
	) -> Result<Json> {
		if serde_json::to_vec( record )?.len() > LARGEST {
			let message = "That is too much for one key. Tick less, or everything.";
			return Err( Failure::not_possible( message ).into() );
		}
		let is_owner = self.people.is_owner( call.signed_in()?.person )?;
		self.people.update_signed_in( call.signed_in()?.session , |tx| {
			let own = sweep( tx , record.made , record.person )?;
			if own >= MOST_KEYS && !is_owner {
				let message = "You have as many keys as you can have. Stop one first.";
				return Err( Failure::not_possible( message ).into() );
			}
			for account in &record.accounts {
				// One can have been removed since it was looked at.
				self.people.is_there( tx , *account )?;
			}
			tx.put( API_KEYS , credential.id.as_bytes() , record )
		})?;
		self.people.note( call , "api_keys.make" , &record.name )?;
		Ok( Json::object( [
			( "id" , credential.id.into() ) ,
			if is_made_there {
				( "start" , credential.start().into() )
			} else {
				( "key" , credential.reveal().into() )
			} ,
			( "ends_at" , record.ends.into() ) ,
		]))
	}

	/// Reads the last day, `never`, or nothing for the usual time.
	fn read_end( &self , input: &Input , zone: &str , now: Timestamp ) -> Result<Option<Timestamp>> {
		let wrong = |why: &str| Failure::bad_input( "ends" , why );
		match input.optional_text( "ends" )? {
			None => Ok( Some( now + SignedDuration::try_from( self.settings.last )? ) ) ,
			Some( "never" ) => Ok( None ) ,
			Some( day ) => {
				let day: Date =
					day.parse().map_err( |_| wrong( "ends must be a day or never." ) )?;
				let zone = TimeZone::get( zone ).unwrap_or( TimeZone::UTC );
				let next = day.tomorrow().map_err( |_| wrong( "That day is too far away." ) )?;
				let ends = zone
					.to_timestamp( next.at( 0 , 0 , 0 , 0 ) )
					.map_err( |_| wrong( "That day is too far away." ) )?;
				if ends <= now {
					return Err( wrong( "That day is over." ).into() );
				}
				Ok( Some( ends ) )
			}
		}
	}

	/// Gives a key the usual time again, from now on.
	fn extend( &self , call: &Call , input: &Input ) -> Result<Json> {
		let ( id , record ) = self.own( call , input )?;
		let ends = self.people.time() + SignedDuration::try_from( self.settings.last )?;
		let ends = record.ends.map( |old| old.max( ends ) );
		self.people.update_signed_in( call.signed_in()?.session , |tx| {
			let found: Option<Record> = tx.get( API_KEYS , id.as_bytes() )?;
			let found = found.ok_or_else( || Failure::not_found( "There is no such key." ) )?;
			tx.put( API_KEYS , id.as_bytes() , &Record { ends , ..found } )
		})?;
		self.people.note( call , "api_keys.extend" , &record.name )?;
		Ok( Json::object( [ ( "ends_at" , ends.into() ) ] ) )
	}

	/// Stops a key, with everything that still runs for it.
	fn stop( &self , call: &Call , input: &Input ) -> Result<Json> {
		let ( id , record ) = self.own( call , input )?;
		self.people.update_signed_in( call.signed_in()?.session , |tx| {
			tx.delete( API_KEYS , id.as_bytes() )
		})?;
		self.people.end_key( id )?;
		for account in record.accounts {
			let member = self.people.member_in( account )?;
			if let Some( instance ) = self.people.instance( member.instance ) {
				self.people.close_keys( &instance )?;
			}
		}
		self.people.note( call , "api_keys.stop" , &record.name )?;
		Ok( Json::Null )
	}
}

/// Forgets the keys that ended long ago, and says how many this person still has.
fn sweep( tx: &WriteTx , now: Timestamp , person: Uuid ) -> Result<usize> {
	let mut own = 0;
	for ( place , record ) in tx.all::<Record>( API_KEYS )? {
		if record.ends.is_some_and( |ends| now.duration_since( ends ) > SHOWN_FOR ) {
			tx.delete( API_KEYS , &place )?;
		} else if record.person == person {
			own += 1;
		}
	}
	Ok( own )
}

fn read_accounts( input: &Input , whose: &Whose ) -> Result<Vec<Member>> {
	let none = || Failure::bad_input( "accounts" , "You have no such account." );
	let Some( wanted ) = input.optional_texts( "accounts" )? else {
		// With only one there is nothing to pick.
		let [ only ] = &whose.accounts[ .. ] else {
			return Err(
				Failure::bad_input( "accounts" , "Say which accounts the key is for." ).into()
			);
		};
		return Ok( vec![ only.clone() ] );
	};
	let mut found = BTreeMap::new();
	for text in wanted {
		let id: Uuid = text.parse().map_err( |_| none() )?;
		let one = whose.accounts.iter().find( |one| one.id == id ).ok_or_else( none )?;
		found.insert( id , one.clone() );
	}
	if found.is_empty() {
		return Err( Failure::bad_input( "accounts" , "Say which accounts the key is for." ).into() );
	}
	Ok( found.into_values().collect() )
}

/// Reads the hash of a secret that a browser made, so that the host gets to know the secret only with
/// the first request of the key.
fn read_hash( input: &Input ) -> Result<Option<SecretHash> , Failure> {
	let Some( text ) = input.optional_text( "hash" )? else { return Ok( None ) };
	let raw = URL_SAFE_NO_PAD.decode( text ).ok().and_then( |raw| raw.try_into().ok() );
	let raw =
		raw.ok_or_else( || Failure::bad_input( "hash" , "This is not the hash of a secret." ) )?;
	Ok( Some( SecretHash::saved( raw ) ) )
}

/// Reads what is ticked. A null or nothing is everything.
fn read_opens( input: &Input ) -> Result<Opens , Failure> {
	let too_many = |field: &str| Failure::bad_input( field , "These are too many." );
	let collections = match input.value( "collections" ) {
		None | Some( Json::Null ) => None ,
		Some( Json::Object( all ) ) if all.len() > MOST_NAMED => return Err( too_many( "collections" ) ) ,
		Some( Json::Object( all ) ) => {
			let mut found = BTreeMap::new();
			for ( name , value ) in all {
				if name.len() > LONGEST_NAMED {
					return Err( Failure::bad_input(
						"collections" ,
						"There is no such collection." ,
					));
				}
				let Json::Bool( writes ) = value else {
					let message = "Each collection must say true if the key can write to it.";
					return Err( Failure::bad_input( "collections" , message ) );
				};
				found.insert( name.clone() , *writes );
			}
			Some( found )
		}
		Some( _ ) => {
			return Err( Failure::bad_input( "collections" , "collections must be an object." ) );
		}
	};
	let lambdas = match input.value( "lambdas" ) {
		None | Some( Json::Null ) => None ,
		Some( _ ) => {
			let mut found = BTreeSet::new();
			for written in input.optional_texts( "lambdas" )?.unwrap_or_default() {
				let name = full_name( &written , PieceKind::Lambda , None ).ok_or_else( || {
					let message =
						"Each lambda must have a name such as tools/lambdas/add-card.";
					Failure::bad_input( "lambdas" , message )
				})?;
				found.insert( name );
			}
			if found.len() > MOST_NAMED {
				return Err( too_many( "lambdas" ) );
			}
			Some( found )
		}
	};
	let app = input.optional_text( "app" )?.map( str::parse::<Uuid> ).transpose();
	let app = app.map_err( |_| Failure::bad_input( "app" , "app must be the ID of an app." ) )?;
	Ok( Opens { collections , lambdas , app } )
}
