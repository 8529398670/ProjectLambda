mod devices;
mod holders;
mod joining;
mod second;

use std::fs;
use std::path::Path;
use std::sync::Barrier;
use std::thread;

use serde_json::{ Value , json };
use tempfile::TempDir;

use super::*;
use crate::encryption::Key;
use crate::store::{ ACCOUNTS , Bucket , INSTANCES , LINKS };
use crate::wire::{ Dispatcher , Registry , Sent };

const HOME: &str = "https://lambda.example.com";
const HALF_AN_HOUR: Duration = Duration::from_secs( 30 * 60 );
const DAY: Duration = Duration::from_secs( 24 * 60 * 60 );

fn keys() -> HostKeys {
	HostKeys::new( Key::from_hex( &"07".repeat( 32 ) ).unwrap() )
}

fn open_people( folder: &Path ) -> Result<People> {
	open_with( folder , SigningIn::default() )
}

fn open_with( folder: &Path , signing_in: SigningIn ) -> Result<People> {
	let settings = Settings {
		address: HOME.to_owned() ,
		data_dir: folder.to_owned() ,
		link_lasts: HALF_AN_HOUR ,
		signing_in ,
		invite_lasts: std::time::Duration::from_secs( 7 * 24 * 60 * 60 ) ,
		links: Default::default() ,
		limits: Default::default() ,
		has_backups: true ,
		pack: None ,
	};
	People::open( settings , Database::open_host( folder , &keys() )? , keys() )
}

/// A host with a clock that a test can turn.
struct Host {
	people: Arc<People> ,
	dispatcher: Dispatcher ,
	clock: Arc<Mutex<Timestamp>> ,
}

impl Host {
	fn open( folder: &TempDir ) -> Self {
		Self::open_with( folder , SigningIn::default() )
	}

	fn open_with( folder: &TempDir , signing_in: SigningIn ) -> Self {
		let clock = Arc::new( Mutex::new( "2026-12-22T12:00:00Z".parse().unwrap() ) );
		let mut people = open_with( folder.path() , signing_in ).unwrap();
		let shown = Arc::clone( &clock );
		people.now = Box::new( move || *shown.lock().unwrap() );
		let people = Arc::new( people );
		let mut registry = Registry::default();
		people.register( &mut registry );
		let dispatcher = Dispatcher::new( registry , people.clone() );
		Self { people , dispatcher , clock }
	}

	fn pass( &self , time: Duration ) {
		*self.clock.lock().unwrap() += time;
	}

	fn link( &self ) -> Value {
		json!( { "link": secret_of( &self.people.owner_link().unwrap().address ) } )
	}

	fn signed_in( &self ) -> Browser {
		let mut browser = Browser::default();
		browser.send( self , "links.use" , &self.link() ).unwrap();
		let me = browser.send( self , "session.me" , &json!( {} ) ).unwrap();
		browser.csrf = me[ "csrf" ].as_str().unwrap().to_owned();
		browser
	}

	fn set_up( &self ) -> Browser {
		let mut owner = self.signed_in();
		owner.send( self , "setup.finish" , &json!( { "name": " Sam " , "instance": "Café Lab" } ) )
			.unwrap();
		owner
	}

	/// Somebody who is there without an invite.
	fn put_person( &self , id: Uuid , person: &Person ) {
		let instance = self.people.instances()[ 0 ].id;
		let account = Account::new( id , instance , person.name.clone() , "user".to_owned() );
		let save = |tx: &crate::store::WriteTx| {
			tx.put( PEOPLE , id.as_bytes() , person )?;
			tx.put( ACCOUNTS , Uuid::random().as_bytes() , &account )
		};
		self.people.database.update( save ).unwrap();
	}

	fn count( &self , bucket: Bucket ) -> usize {
		self.people.database.view( |tx| tx.all::<Value>( bucket ) ).unwrap().len()
	}
}

fn secret_of( address: &str ) -> &str {
	address.split_once( "/_host/sign-in#link=" ).unwrap().1.split_once( "&host=" ).unwrap().0
}

#[ derive( Clone , Default ) ]
struct Browser {
	cookie: String ,
	csrf: String ,
	/// Of the connection it is on, if a test needs one.
	handshake: Option<[ u8; 32 ]> ,
}

impl Browser {
	fn send( &mut self , host: &Host , verb: &str , input: &Value ) -> Result<Value , Failure> {
		let body = json!( { "verb": verb , "input": input , "csrf": self.csrf } );
		let envelope = host.dispatcher.answer( Sent {
			body: body.to_string().into() ,
			origin: Some( HOME.to_owned() ) ,
			cookie: self.cookie.clone() ,
			handshake: self.handshake ,
			browser: "test".to_owned() ,
			..Sent::default()
		});
		if let Some( cookie ) = envelope.set_cookie {
			self.cookie = cookie.value;
		}
		envelope.outcome.map( |result| serde_json::from_str( &result.to_string() ).unwrap() )
	}
}

fn once( host: &Host , verb: &str , input: &Value ) -> Result<Value , Failure> {
	Browser::default().send( host , verb , input )
}

fn code( outcome: Result<Value , Failure> ) -> String {
	outcome.map_or_else( |failure| failure.code.into_owned() , |_| String::new() )
}

#[ test ]
fn from_the_first_link_to_a_restart() {
	let folder = TempDir::new().unwrap();
	let host = Host::open( &folder );
	let none = json!( {} );
	assert_eq!( code( once( &host , "session.me" , &none ) ) , "not_set_up" );
	let link = host.link();
	for _ in 0..3 {
		let found = once( &host , "links.look" , &link ).unwrap();
		assert_eq!( found , json!( { "kind": "setup" , "name": null , "signed_in_as": null } ) );
	}
	assert_eq!( once( &host , "links.use" , &link ).unwrap() , json!( { "next": "/_host/setup" } ) );

	// The browser is closed before setup is finished. A new link carries on.
	let mut owner = host.set_up();
	let me = owner.send( &host , "session.me" , &none ).unwrap();
	let look = json!( { "theme": "" , "themes": [] , "of_host": {} } );
	let want = json!( { "person": me[ "person" ] , "name": "Sam" , "role": "owner" , "setup_done": true , "needs_keys": true , "needs_second": false , "only_app": null , "starts_over": null , "restored": null , "look": look , "notes": [] , "maintenance": null , "csrf": owner.csrf } );
	assert_eq!( me , want );
	assert!( me[ "person" ].as_str().unwrap().parse::<Uuid>().is_ok() );
	assert_eq!( [ PEOPLE , ACCOUNTS , INSTANCES ].map( |bucket| host.count( bucket ) ) , [ 1 , 1 , 1 ] );

	drop( host );
	let host = Host::open( &folder );
	assert_eq!( owner.send( &host , "session.me" , &none ).unwrap()[ "name" ] , "Sam" );
	let instances: Vec<_> = host.people.instances.read().unwrap().values().cloned().collect();
	assert_eq!( instances.len() , 1 );
	let names = ( instances[ 0 ].name() , instances[ 0 ].short_name() );
	assert_eq!( names , ( "Café Lab".to_owned() , "cafe-lab".to_owned() ) );
	assert!( host.people.instance( instances[ 0 ].id ).is_some() );
	assert!( host.people.instance( Uuid::random() ).is_none() );
	assert_eq!( once( &host , "links.use" , &host.link() ).unwrap() , json!( { "next": "/" } ) );
	assert_eq!( host.count( PEOPLE ) , 1 );
}

/// Uses links at the same moment, each from a browser of its own, and counts how
/// many worked.
fn at_once( host: &Host , links: &[ &Value ] ) -> usize {
	let barrier = Barrier::new( links.len() );
	thread::scope( |scope| {
		let use_link = |link| {
			barrier.wait();
			code( once( host , "links.use" , link ) )
		};
		let threads: Vec<_> =
			links.iter().map( |link| scope.spawn( move || use_link( link ) ) ).collect();
		let codes: Vec<_> = threads.into_iter().map( |thread| thread.join().unwrap() ).collect();
		assert!( codes.iter().all( |code| matches!( code.as_str() , "" | "not_found" ) ) , "{codes:?}" );
		codes.iter().filter( |code| code.is_empty() ).count()
	})
}

#[ test ]
fn one_link_used_by_many_at_once() {
	let folder = TempDir::new().unwrap();
	let host = Host::open( &folder );
	let link = host.link();
	assert_eq!( at_once( &host , &[ &link; 20 ] ) , 1 );
	assert_eq!( ( host.count( PEOPLE ) , host.count( SESSIONS ) ) , ( 1 , 1 ) );
}

/// Printing a link ends the one before, so two that work at once are put there by
/// hand.
#[ test ]
fn two_setup_links_give_one_owner() {
	for together in [ true , false ] {
		let folder = TempDir::new().unwrap();
		let host = Host::open( &folder );
		let first = host.link();
		let database = &host.people.database;
		let ( place , kept ) =
			database.view( |tx| tx.all::<links::Record>( LINKS ) ).unwrap().pop().unwrap();
		let second = host.link();
		assert_eq!( code( once( &host , "links.look" , &first ) ) , "not_found" );
		database.update( |tx| tx.put( LINKS , &place , &kept ) ).unwrap();
		let worked = if together {
			at_once( &host , &[ &first , &second ] )
		} else {
			at_once( &host , &[ &first ] ) + at_once( &host , &[ &second ] )
		};
		assert_eq!( ( worked , host.count( PEOPLE ) ) , ( 2 , 1 ) );
	}
}

#[ test ]
fn every_bad_link_gets_one_answer() {
	let folder = TempDir::new().unwrap();
	let host = Host::open( &folder );
	let owner = host.set_up();
	let text = |link: &Value| link[ "link" ].as_str().unwrap().to_owned();
	let used = host.link();
	once( &host , "links.use" , &used ).unwrap();
	let expired = host.link();
	host.pass( HALF_AN_HOUR );
	let good = text( &host.link() );
	let [ scope , id , secret ] = good.split( '.' ).collect::<Vec<_>>().try_into().unwrap();
	let other = "0b8e7c9e-5a43-4a39-9f0c-0a4b6f1f2c11";
	for bad in [
		text( &used ) ,
		text( &expired ) ,
		String::new() ,
		"hello".to_owned() ,
		owner.cookie.clone() ,
		format!( "{scope}.{other}.{secret}" ) ,
		format!( "{scope}.{id}.{}" , "A".repeat( 43 ) ) ,
		format!( "{other}.{id}.{secret}" ) ,
		good[ ..good.len() - 4 ].to_owned() ,
		format!( "{good}." ) ,
		format!( "{good}\n" ) ,
		good.replace( id , &id.to_uppercase() ) ,
	] {
		for verb in [ "links.look" , "links.use" ] {
			let outcome = once( &host , verb , &json!( { "link": bad } ) );
			assert_eq!( outcome , Err( links::bad_link() ) , "{verb} {bad:?}" );
		}
	}
	once( &host , "links.use" , &json!( { "link": good } ) ).unwrap();
}

#[ test ]
fn a_link_lasts_half_an_hour() {
	let folder = TempDir::new().unwrap();
	let host = Host::open( &folder );
	host.set_up();
	let link = host.link();
	host.pass( HALF_AN_HOUR - Duration::from_secs( 1 ) );
	once( &host , "links.look" , &link ).unwrap();
	host.pass( Duration::from_secs( 1 ) );
	assert_eq!( code( once( &host , "links.use" , &link ) ) , "not_found" );
	// Links that are over do not pile up.
	host.link();
	assert_eq!( host.count( LINKS ) , 1 );
}

#[ test ]
fn another_device() {
	let folder = TempDir::new().unwrap();
	let host = Host::open( &folder );
	let none = json!( {} );
	let mut computer = host.set_up();
	let made = computer.send( &host , "session.new_link" , &none ).unwrap();
	assert_eq!( made[ "expires_at" ] , "2026-12-22T12:30:00Z" );
	// Printing a link in the terminal does not end this one.
	host.link();
	let mut phone = Browser::default();
	let link = json!( { "link": secret_of( made[ "link" ].as_str().unwrap() ) } );
	let found = phone.send( &host , "links.look" , &link ).unwrap();
	assert_eq!( found , json!( { "kind": "sign_in" , "name": "Sam" , "signed_in_as": null } ) );
	let same = computer.send( &host , "links.look" , &link ).unwrap();
	assert_eq!( same[ "signed_in_as" ] , Value::Null );
	phone.send( &host , "links.use" , &link ).unwrap();
	for device in [ &mut computer , &mut phone ] {
		device.send( &host , "session.me" , &none ).unwrap();
	}

	computer.send( &host , "session.sign_out" , &none ).unwrap();
	assert_eq!( computer.cookie , "" );
	assert_eq!( code( computer.send( &host , "session.me" , &none ) ) , "not_signed_in" );
	phone.send( &host , "session.me" , &none ).unwrap();
}

#[ test ]
fn signing_in_again_ends_the_old_session() {
	let folder = TempDir::new().unwrap();
	let host = Host::open( &folder );
	let mut owner = host.set_up();
	let mut old = owner.clone();
	owner.send( &host , "links.use" , &host.link() ).unwrap();
	assert_ne!( owner.cookie , old.cookie );
	assert_eq!( code( old.send( &host , "session.me" , &json!( {} ) ) ) , "not_signed_in" );
	assert_eq!( host.count( SESSIONS ) , 1 );
}

#[ test ]
fn switching_people_is_said() {
	let folder = TempDir::new().unwrap();
	let host = Host::open( &folder );
	let mut owner = host.set_up();
	let other = Uuid::random();
	let alex = Person { name: "Alex".to_owned() , setup_done: true , ..Person::default() };
	host.put_person( other , &alex );
	let made = host.people.link_for( other );
	let link = json!( { "link": secret_of( &made.address ) } );
	let found = owner.send( &host , "links.look" , &link ).unwrap();
	assert_eq!( ( &found[ "name" ] , &found[ "signed_in_as" ] ) , ( &json!( "Alex" ) , &json!( "Sam" ) ) );
	owner.send( &host , "links.use" , &link ).unwrap();
	assert_eq!( owner.send( &host , "session.me" , &json!( {} ) ).unwrap()[ "name" ] , "Alex" );
}

#[ test ]
fn the_cookie_is_sent_again_once_a_day() {
	let folder = TempDir::new().unwrap();
	let host = Host::open( &folder );
	let mut owner = host.set_up();
	let again = || {
		let sent = Sent {
			body: br#"{"verb":"session.me"}"#.to_vec() ,
			origin: Some( HOME.to_owned() ) ,
			cookie: owner.cookie.clone() ,
			..Sent::default()
		};
		host.dispatcher.answer( sent ).set_cookie.map( |cookie| ( cookie.value , cookie.stays ) )
	};
	assert_eq!( again() , None );
	host.pass( DAY );
	assert_eq!( again() , Some( ( owner.cookie.clone() , true ) ) );
	assert_eq!( again() , None );
	// It has no end of its own.
	host.pass( 3650 * DAY );
	owner.send( &host , "session.me" , &json!( {} ) ).unwrap();
}

#[ test ]
fn setup_at_once_makes_one_instance() {
	let folder = TempDir::new().unwrap();
	let host = Host::open( &folder );
	let owner = host.signed_in();
	let input = json!( { "name": "Sam" , "instance": "Home" } );
	let codes: Vec<_> = thread::scope( |scope| {
		let finish = || code( owner.clone().send( &host , "setup.finish" , &input ) );
		let threads: Vec<_> = ( 0..8 ).map( |_| scope.spawn( finish ) ).collect();
		threads.into_iter().map( |thread| thread.join().unwrap() ).collect()
	});
	assert_eq!( codes.iter().filter( |code| code.is_empty() ).count() , 1 );
	assert_eq!( codes.iter().filter( |code| **code == "not_allowed" ).count() , 7 );
	let folders = folder.path().join( "instances" ).read_dir().unwrap().count();
	assert_eq!( ( folders , host.count( ACCOUNTS ) ) , ( 1 , 1 ) );
}

#[ test ]
fn setup_names() {
	let folder = TempDir::new().unwrap();
	let host = Host::open( &folder );
	let mut owner = host.signed_in();
	for ( field , input ) in [
		( "name" , json!( { "name": "a\nb" , "instance": "Home" } ) ) ,
		( "instance" , json!( { "name": "Sam" , "instance": "a".repeat( 81 ) } ) ) ,
	] {
		let failure = owner.send( &host , "setup.finish" , &input ).unwrap_err();
		assert_eq!( ( &*failure.code , &failure.details[ "field" ] ) , ( "bad_input" , &field.into() ) );
	}
	assert!( !host.people.is_set_up() && host.count( INSTANCES ) == 0 );

	// A setup that cannot be saved leaves nothing behind and can be done again.
	assert!( host.people.finish_setup( Uuid::random() , "Sam" , "Home" , None ).is_err() );
	assert_eq!( folder.path().join( "instances" ).read_dir().unwrap().count() , 0 );
	let odd = json!( { "name": "Sam" , "instance": "\"a\": #b \\ 'c' 李" } );
	owner.send( &host , "setup.finish" , &odd ).unwrap();
	drop( host );
	let host = Host::open( &folder );
	let names: Vec<_> =
		host.people.instances.read().unwrap().values().map( |one| one.name() ).collect();
	assert_eq!( names , [ odd[ "instance" ].as_str().unwrap() ] );
}

/// A copy of the data without secret.key shows no name, link or cookie. The names
/// of instances are in their config.yaml on purpose.
#[ test ]
fn the_databases_show_nothing() {
	let folder = TempDir::new().unwrap();
	let host = Host::open( &folder );
	let mut owner = host.signed_in();
	let input = json!( { "name": "Marker Person" , "instance": "Marker Instance" } );
	owner.send( &host , "setup.finish" , &input ).unwrap();
	let link = host.link()[ "link" ].as_str().unwrap().to_owned();
	let id = *host.people.instances.read().unwrap().keys().next().unwrap();
	let paths = [
		folder.path().join( crate::store::HOST_FILE ) ,
		host.people.instance_file( id ).with_file_name( "instance.db" ) ,
	];
	drop( host );
	for path in paths {
		let raw = fs::read( &path ).unwrap();
		for secret in [ "Marker" , "marker" , &link[ 42.. ] , &owner.cookie[ 42.. ] , "\"browser\"" ] {
			let shown = raw.windows( secret.len() ).any( |part| part == secret.as_bytes() );
			assert!( !shown , "{} has {secret}" , path.display() );
		}
	}
}

#[ test ]
fn a_broken_instance_stops_the_start() {
	let folder = TempDir::new().unwrap();
	let host = Host::open( &folder );
	host.set_up();
	let id = *host.people.instances.read().unwrap().keys().next().unwrap();
	let path = host.people.instance_file( id );
	drop( host );
	for text in [ "name: \"\"\n" , "name: [\n" , "" , "name: Lab\nshort_name: Not Good\n" ] {
		fs::write( &path , text ).unwrap();
		let error = open_people( folder.path() ).err().expect( text );
		assert!( format!( "{error:#}" ).contains( path.to_str().unwrap() ) , "{error:#}" );
	}
	fs::write( &path , "name: Lab\n" ).unwrap();
	let host = Host::open( &folder );
	assert_eq!( host.people.instance( id ).unwrap().short_name() , "lab" );
	let record: Option<instances::Record> =
		host.people.database.view( |tx| tx.get( INSTANCES , id.as_bytes() ) ).unwrap();
	assert_eq!( record.unwrap().short_name , "lab" );
}

#[ test ]
fn a_look_is_there_on_every_device() {
	let folder = TempDir::new().unwrap();
	let host = Host::open( &folder );
	let mut first = host.set_up();
	let theme = json!( {
		"id": "mine" , "name": "Mine" , "mode": "dark" , "accent": "#8c7cff" , "second": "#ffb86b" ,
	});
	first.send( &host , "look.save" , &json!( { "theme": "mine" , "themes": [ theme ] } ) ).unwrap();
	let app = Uuid::random();
	let shortcut = |id: &str , keys: Option<&str>| json!( { "app": app.to_string() , "id": id , "keys": keys } );
	first.send( &host , "shortcuts.save" , &shortcut( "new" , Some( "n" ) ) ).unwrap();
	first.send( &host , "shortcuts.save" , &shortcut( "find" , Some( "" ) ) ).unwrap();
	first.send( &host , "shortcuts.save" , &shortcut( "new" , None ) ).unwrap();
	first.send( &host , "shortcuts.save" , &json!( { "id": "list" , "keys": "Mod+k" } ) ).unwrap();

	let mut second = host.signed_in();
	let look = second.send( &host , "session.me" , &json!( {} ) ).unwrap()[ "look" ].clone();
	assert_eq!( look[ "theme" ] , "mine" );
	assert_eq!( look[ "themes" ][ 0 ][ "accent" ] , "#8c7cff" );
	assert_eq!( look[ "of_host" ] , json!( { "list": "Mod+k" } ) );
	let instance = host.people.instances().into_iter().next().unwrap();
	let owner = host.people.database.view( |tx| Ok( find_owner( tx )?.unwrap().0 ) ).unwrap();
	let account = host.people.member( owner , instance.id , None ).unwrap().unwrap().id;
	let look = host.people.look_of( account , Some( app ) ).unwrap().to_string();
	assert!( look.contains( r#""of_app":{"find":""}"# ) , "{look}" );

	let many = ( 0..41 ).map( |at| json!( { "id": format!( "t{at}" ) , "name": "T" , "mode": "light" , "accent": "#000000" , "second": "#000000" } ) );
	let many = json!( { "themes": many.collect::<Vec<_>>() } );
	assert_eq!( code( first.send( &host , "look.save" , &many ) ) , "bad_input" );
}
