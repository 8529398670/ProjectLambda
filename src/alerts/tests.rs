use std::time::Duration;

use tempfile::TempDir;

use super::*;
use crate::activity;
use crate::config::Hidden;
use crate::encryption::{ HostKeys , Key };
use crate::people;
use crate::store::Database;

/// Takes every message, unless a test says something else.
#[ derive( Clone , Default ) ]
pub( crate ) struct Phone {
	got: Arc<Mutex<Vec<( String , Message )>>> ,
	says: Arc<Mutex<Option<Sent>>> ,
}

impl Phone {
	fn say( &self , sent: Option<Sent> ) {
		*lock( &self.says ) = sent;
	}

	/// The texts since the last time.
	fn heard( &self ) -> Vec<String> {
		lock( &self.got ).drain( .. ).map( |( _ , message )| message.text ).collect()
	}
}

impl Post for Phone {
	fn send( &self , to: &config::Sender , message: &Message ) -> Sent {
		if let Some( sent ) = &*lock( &self.says ) {
			return sent.clone();
		}
		lock( &self.got ).push( ( to.kind.clone() , message.clone() ) );
		Sent::Taken
	}
}

struct Host {
	alerts: Arc<Alerts> ,
	phone: Phone ,
	now: Timestamp ,
	_folder: TempDir ,
}

impl Host {
	fn new( kinds: &[ &str ] ) -> Self {
		let ( folder , keys ) = ( TempDir::new().unwrap() , HostKeys::new( Key::random() ) );
		let settings = people::Settings {
			address: "https://lambda.example.com".to_owned() ,
			data_dir: folder.path().to_owned() ,
			link_lasts: Duration::from_secs( 60 ) ,
			signing_in: Default::default() ,
			invite_lasts: std::time::Duration::from_secs( 7 * 24 * 60 * 60 ) ,
			links: Default::default() ,
			limits: Default::default() ,
			has_backups: false ,
			pack: None ,
		};
		let database = Database::open_host( folder.path() , &keys ).unwrap();
		let people = Arc::new( People::open( settings , database , keys ).unwrap() );
		let sender = |kind: &&str| config::Sender {
			kind: ( *kind ).to_owned() ,
			address: "https://sender.example.com".to_owned() ,
			token: Hidden::new( "token".to_owned() ) ,
			user: Hidden::new( "user".to_owned() ) ,
		};
		let to = kinds.iter().map( sender ).collect();
		let settings = config::Alerts { to , watched_by: String::new() };
		let phone = Phone::default();
		let texts = crate::web::own_texts().unwrap();
		let alerts = Alerts::new( settings , people , texts , Box::new( phone.clone() ) );
		Self { alerts , phone , now: Timestamp::now() , _folder: folder }
	}

	/// What the phone gets when these are the problems, some minutes later.
	fn look( &mut self , all: &[ Entry ] , minutes: i64 ) -> Vec<String> {
		self.now += SignedDuration::from_mins( minutes );
		self.alerts.look( all , self.now ).unwrap();
		self.alerts.send( self.now ).unwrap();
		self.phone.heard()
	}
}

fn entry( kind: &'static str , name: &str , level: u8 ) -> Entry {
	Entry { kind , name: name.to_owned() , reason: Some( "Quillwort".to_owned() ) , level }
}

#[ test ]
fn each_problem_is_told_once() {
	for kind in TOLD {
		let mut host = Host::new( &[ "pushover" , "ipb" ] );
		let one = [ entry( kind , "tools/lambdas/film" , 0 ) ];
		let texts = host.look( &one , 1 );
		// Both senders get it, and it has a text of its own.
		assert_eq!( texts.len() , 2 , "{kind}" );
		assert_eq!( texts[ 0 ] , texts[ 1 ] );
		assert_ne!( texts[ 0 ] , kind );
		// What is said on the screen can have something of a lambda in it.
		assert!( !texts[ 0 ].contains( "Quillwort" ) );
		assert_eq!( host.look( &one , 1 ).len() , 0 , "{kind}" );

		// It gets worse, and then a little better.
		let worse = [ entry( kind , "tools/lambdas/film" , 1 ) ];
		assert_eq!( host.look( &worse , 1 ).len() , 2 , "{kind}" );
		assert_eq!( host.look( &one , 1 ).len() , 0 , "{kind}" );

		// It is gone, and comes again.
		assert_eq!( host.look( &[] , 1 ).len() , 0 , "{kind}" );
		assert_eq!( host.look( &one , 1 ).len() , 2 , "{kind}" );
	}
}

#[ test ]
fn others_are_only_on_the_screen() {
	let mut host = Host::new( &[ "pushover" ] );
	let all = [ entry( "slow" , "tools/lambdas/film" , 0 ) , entry( "senders" , "" , 0 ) ];
	assert_eq!( host.look( &all , 1 ).len() , 0 );
	// Two of one kind are two problems.
	let two = [ entry( "lambda" , "a/lambdas/b" , 0 ) , entry( "lambda" , "a/lambdas/c" , 0 ) ];
	let mut texts = host.look( &two , 1 );
	texts.sort();
	assert!( texts[ 0 ].contains( "a/lambdas/b" ) && texts[ 1 ].contains( "a/lambdas/c" ) , "{texts:?}" );
}

#[ test ]
fn a_failed_message_is_tried_for_a_day() {
	let mut host = Host::new( &[ "pushover" ] );
	let one = [ entry( "disk" , "" , 0 ) ];
	host.phone.say( Some( Sent::NotNow( "it cannot be reached".to_owned() ) ) );
	assert_eq!( host.look( &one , 1 ).len() , 0 );
	let needs = host.alerts.needs();
	assert!( needs.iter().any( |need| need.kind == "sender_failed" && need.name == "pushover" ) );
	assert_eq!( host.look( &one , 60 ).len() , 0 );
	host.phone.say( None );
	// The next try comes within an hour.
	assert_eq!( host.look( &one , 60 ).len() , 1 );
	assert!( !host.alerts.needs().iter().any( |need| need.kind == "sender_failed" ) );
	assert_eq!( host.look( &one , 60 ).len() , 0 );

	// After a day it is given up, and so is one that is refused.
	for ( says , wait ) in [ ( Sent::NotNow( String::new() ) , 25 * 60 ) , ( Sent::Refused( String::new() ) , 0 ) ]
	{
		assert_eq!( host.look( &[] , 1 ).len() , 0 );
		host.phone.say( Some( says ) );
		assert_eq!( host.look( &one , 1 ).len() , 0 );
		assert_eq!( host.look( &one , wait ).len() , 0 );
		host.phone.say( None );
		assert_eq!( host.look( &one , 120 ).len() , 0 );
	}
}

#[ test ]
fn what_is_put_off_comes_back() {
	let mut host = Host::new( &[ "pushover" ] );
	let one = entry( "disk" , "" , 0 );
	let all = std::slice::from_ref( &one );
	assert_eq!( host.look( all , 1 ).len() , 1 );
	let shown = |host: &Host , all: &[ Entry ]| {
		let database = host.alerts.people.database();
		let ( left , later ) =
			database.view( |tx| Alerts::without_later( tx , all.to_vec() , host.now ) ).unwrap();
		( left.len() , later )
	};
	host.alerts.put_off( &one , SignedDuration::from_hours( 24 ) , host.now ).unwrap();
	assert_eq!( shown( &host , all ) , ( 0 , 1 ) );
	assert_eq!( host.look( all , 60 ).len() , 0 );
	assert_eq!( shown( &host , all ) , ( 0 , 1 ) );

	// It is told again after a day, and once.
	assert_eq!( host.look( all , 24 * 60 ).len() , 1 );
	assert_eq!( shown( &host , all ) , ( 1 , 0 ) );
	assert_eq!( host.look( all , 1 ).len() , 0 );

	// One that gets worse is back at once.
	host.alerts.put_off( &one , SignedDuration::from_hours( 24 ) , host.now ).unwrap();
	let worse = [ entry( "disk" , "" , 1 ) ];
	assert_eq!( shown( &host , &worse ) , ( 1 , 0 ) );
	assert_eq!( host.look( &worse , 1 ).len() , 1 );
}

#[ test ]
fn a_test_says_what_is_wrong() {
	let host = Host::new( &[ "pushover" , "ipb" ] );
	assert!( !host.alerts.test().to_string().contains( "answered" ) );
	assert_eq!( host.phone.heard().len() , 2 );
	host.phone.say( Some( Sent::Refused( "it answered with 400".to_owned() ) ) );
	assert!( host.alerts.test().to_string().contains( "answered with 400" ) );
	assert!( host.alerts.show().to_string().contains( "answered with 400" ) );
	for ( kind , what ) in
		[ ( "owner_link" , "link" ) , ( "start_over" , "start" ) , ( "new_secret_key" , "secret.key" ) ]
	{
		host.phone.say( None );
		host.alerts.tell( kind ).unwrap();
		host.alerts.send( Timestamp::now() ).unwrap();
		let texts = host.phone.heard();
		assert!( texts.len() == 2 && texts[ 0 ].contains( what ) , "{texts:?}" );
	}
}

#[ test ]
fn the_activity_log_keeps_a_year() {
	let host = Host::new( &[] );
	let database = host.alerts.people.database();
	let now = host.now;
	let day = SignedDuration::from_hours( 24 );
	let texts = |most| {
		let read = database.view( |tx| activity::read( tx , None , most , |_| Some( String::new() ) ) );
		read.unwrap()
	};
	database
		.update( |tx| {
			for ( days , about ) in [ ( 400 , "old" ) , ( 300 , "kept" ) , ( 0 , "new" ) ] {
				activity::note( tx , now - day * days , activity::By::Machine , "build" , about )?;
			}
			Ok( () )
		} )
		.unwrap();
	let all = format!( "{:?}" , texts( 10 ) );
	assert!( !all.contains( "\"old\"" ) , "{all}" );
	assert!( all.find( "\"new\"" ).unwrap() < all.find( "\"kept\"" ).unwrap() , "{all}" );
}
