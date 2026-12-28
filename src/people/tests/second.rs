//! Codes, simple passkeys, passwords and PINs, and every way in with them and without.

use std::sync::atomic::Ordering;
use std::time::Instant;

use super::holders::{ Keys , Owner , text_of };
use super::joining::{ Somebody , invite_in , with_owner };
use super::*;
use crate::config::{ NeedsSecond , SigningIn };
use crate::encryption::{ CodeSecret , Statement , TestPasskey };
use crate::json::Json;
use crate::people::roles::Role;
use crate::store::{ PASSKEYS , PASSWORDS , SECONDS };

const MINUTE: Duration = Duration::from_secs( 60 );
const STEP: Duration = Duration::from_secs( 30 );
const PASSWORD: &str = "four words in a row";

fn open( folder: &TempDir , second: NeedsSecond ) -> Host {
	Host::open_with( folder , SigningIn { passwords: true , second , ..SigningIn::default() } )
}

/// The code that the app of this person shows now.
fn code_of( host: &Host , person: Uuid ) -> String {
	let found = host.people.database.view( |tx| tx.get::<Value>( SECONDS , person.as_bytes() ) );
	let found = found.unwrap().unwrap();
	let secret = if found[ "secret" ].is_null() { &found[ "pending" ] } else { &found[ "secret" ] };
	let secret: CodeSecret = serde_json::from_value( secret.clone() ).unwrap();
	secret.code_at( u64::try_from( host.clock.lock().unwrap().as_second() ).unwrap() )
}

/// A code that the app does not show.
fn wrong_code( host: &Host , person: Uuid ) -> String {
	let right: u32 = code_of( host , person ).parse().unwrap();
	format!( "{:06}" , ( right + 500_000 ) % 1_000_000 )
}

fn owner_id( host: &Host ) -> Uuid {
	host.people.database.view( find_owner ).unwrap().unwrap().0
}

/// What this person is told that others did for them.
fn told( host: &Host , person: &str ) -> Vec<Value> {
	let id: Uuid = person.parse().unwrap();
	let found = host.people.database.view( |tx| tx.get::<Value>( PEOPLE , id.as_bytes() ) );
	found.unwrap().unwrap()[ "helped" ].as_array().unwrap().clone()
}

/// Switches codes on, and gives the emergency codes.
fn switch_on( host: &Host , browser: &mut Browser , person: Uuid ) -> Vec<String> {
	browser.send( host , "second.begin" , &json!( {} ) ).unwrap();
	let code = json!( { "code": code_of( host , person ) } );
	let made = browser.send( host , "second.finish" , &code ).unwrap();
	host.pass( STEP );
	serde_json::from_value( made[ "codes" ].clone() ).unwrap()
}

fn with( mut input: Value , name: &str , value: &str ) -> Value {
	input[ name ] = value.into();
	input
}

fn device() -> Value {
	Keys::new( "device" ).device()
}

/// Joins with a group link, with a PIN.
fn join( host: &Host , invite: &str , hash: &str , name: &str , pin: &str ) -> Result<Somebody , Failure> {
	let ( mut one , input ) = Somebody::prepare( invite , hash );
	let input = with( with( input , "name" , name ) , "pin" , pin );
	one.browser.send( host , "invites.join" , &input )?;
	one.browser.start( host );
	Ok( one )
}

/// Makes a link for a group with the owner's browser.
fn group( host: &Host , owner: &mut Owner , places: u64 ) -> ( String , String ) {
	let input = json!( {
		"id": Uuid::random().to_string() , "account": owner.account , "role": "user" , "number": 1 ,
		"key": super::holders::SEALED , "places": places ,
	});
	let made = owner.browser.send( host , "invites.make" , &input ).unwrap();
	(
		invite_in( made[ "link" ].as_str().unwrap() ).to_owned() ,
		made[ "id" ].as_str().unwrap_or( input[ "id" ].as_str().unwrap() ).to_owned() ,
	)
}

/// A browser on a connection of its own.
fn on_line( number: u8 ) -> Browser {
	Browser { handshake: Some( [ number; 32 ] ) , ..Browser::default() }
}

/// What a browser sends of a new passkey.
fn made( passkey: &TestPasskey , handshake: &[ u8 ] ) -> Value {
	let [ client , data , _ ] = passkey.make( handshake );
	json!( { "client": text_of( &client ) , "data": text_of( &data ) , "name": "Passkey" } )
}

fn answer( passkey: &TestPasskey , parts: &[ Vec<u8>; 3 ] ) -> Value {
	let [ client , data , signature ] = parts;
	json!( {
		"passkey": text_of( &passkey.id ) , "client": text_of( client ) , "data": text_of( data ) ,
		"signature": text_of( signature ) , "device": device() ,
	})
}

fn add_passkey( host: &Host , browser: &mut Browser ) -> TestPasskey {
	browser.handshake = Some( [ 1; 32 ] );
	let passkey = TestPasskey::new( HOME );
	browser.send( host , "passkeys.add" , &made( &passkey , &[ 1; 32 ] ) ).unwrap();
	passkey
}

/// Makes what an icon on a home screen starts with, and gives it as `links.use` takes it.
fn icon_of( host: &Host , browser: &mut Browser ) -> Value {
	let picture = json!( { "picture": "iVBORw0KGgoAAAA=" } );
	let made = browser.send( host , "session.new_icon" , &picture ).unwrap();
	json!( { "link": made[ "start" ] , "device": device() } )
}

#[ test ]
fn an_icon_signs_in_once_and_only_where_nobody_is() {
	let folder = TempDir::new().unwrap();
	let host = open( &folder , NeedsSecond::Nobody );
	let mut owner = host.set_up();
	let start = icon_of( &host , &mut owner );
	// Nobody pressed a button for it, so it changes nothing for whoever is here.
	let mut here = host.signed_in();
	let cookie = here.cookie.clone();
	assert_eq!( code( here.send( &host , "links.use" , &start ) ) , "not_found" );
	assert_eq!( here.cookie , cookie );
	// It is not one to press either.
	assert_eq!( code( once( &host , "links.look" , &start ) ) , "not_found" );
	assert_eq!( code( once( &host , "links.use" , &start ) ) , "" );
	assert_eq!( code( once( &host , "links.use" , &start ) ) , "not_found" );

	// Only the newest counts, and it for half an hour.
	let [ old , new ] = [ (); 2 ].map( |()| icon_of( &host , &mut owner ) );
	assert_eq!( code( once( &host , "links.use" , &old ) ) , "not_found" );
	host.pass( 29 * MINUTE );
	assert_eq!( code( once( &host , "links.use" , &new ) ) , "" );
	let late = icon_of( &host , &mut owner );
	host.pass( 31 * MINUTE );
	assert_eq!( code( once( &host , "links.use" , &late ) ) , "not_found" );

	// Whoever carried the manifest has seen it, so it asks for a code too.
	let id = owner_id( &host );
	switch_on( &host , &mut owner , id );
	let start = icon_of( &host , &mut owner );
	assert_eq!( code( once( &host , "links.use" , &start ) ) , "second_needed" );
	let right = with( start , "code" , &code_of( &host , id ) );
	assert_eq!( code( once( &host , "links.use" , &right ) ) , "" );

	// It ends with the browser that made it.
	let start = icon_of( &host , &mut here );
	here.send( &host , "session.sign_out" , &json!( {} ) ).unwrap();
	assert_eq!( code( once( &host , "links.use" , &start ) ) , "not_found" );

	for bad in [ "" , "aGVsbG8=" , "no base64" , &"iVBORw0KGgoAAAA".repeat( 20_000 ) ] {
		let made = owner.send( &host , "session.new_icon" , &json!( { "picture": bad } ) );
		assert_eq!( code( made ) , "bad_input" );
	}
}

#[ test ]
fn a_code_counts_once_and_wrong_ones_wait() {
	let folder = TempDir::new().unwrap();
	let host = open( &folder , NeedsSecond::Nobody );
	let mut owner = host.set_up();
	let id = owner_id( &host );

	// It is on once the app has shown that it has the secret, and not before.
	owner.send( &host , "second.begin" , &json!( {} ) ).unwrap();
	let wrong = json!( { "code": wrong_code( &host , id ) } );
	assert_eq!( code( owner.send( &host , "second.finish" , &wrong ) ) , "bad_code" );
	host.signed_in();
	let codes = switch_on( &host , &mut owner , id );
	assert_eq!( codes.len() , 10 );

	// Nothing is used up while a code is asked for.
	let link = with( host.link() , "code" , "" );
	let link = json!( { "link": link[ "link" ] } );
	let refused = once( &host , "links.use" , &link ).unwrap_err();
	assert_eq!( ( refused.status , &*refused.code ) , ( 401 , "second_needed" ) );
	let details: Value =
		serde_json::from_str( &Json::Object( refused.details.clone() ).to_string() ).unwrap();
	assert_eq!( details , json!( { "codes": true , "passkey": false } ) );
	let right = code_of( &host , id );
	assert_eq!( code( once( &host , "links.use" , &with( link.clone() , "code" , &right ) ) ) , "" );
	assert_eq!( code( once( &host , "links.use" , &with( link , "code" , &right ) ) ) , "not_found" );
	// The same code again, and one from before it.
	let old = right;
	for time in [ Duration::ZERO , STEP ] {
		host.pass( time );
		assert_eq!( code( once( &host , "links.use" , &with( host.link() , "code" , &old ) ) ) , "bad_code" );
	}
	host.pass( 4 * STEP );
	assert_eq!( code( once( &host , "links.use" , &with( host.link() , "code" , &old ) ) ) , "bad_code" );

	// A right one begins the count anew. After the fifth wrong one not even that is looked at.
	let enter = |given: &str| code( once( &host , "links.use" , &with( host.link() , "code" , given ) ) );
	assert_eq!( enter( &code_of( &host , id ) ) , "" );
	host.pass( STEP );
	for _ in 0..5 {
		assert_eq!( enter( &wrong_code( &host , id ) ) , "bad_code" );
	}
	assert_eq!( enter( &wrong_code( &host , id ) ) , "codes_locked" );
	assert_eq!( enter( &code_of( &host , id ) ) , "codes_locked" );
	assert_eq!( enter( &codes[ 0 ] ) , "codes_locked" );
	let look = owner.send( &host , "second.look" , &json!( {} ) ).unwrap();
	assert_eq!( look[ "waits" ] , 15 * 60 );
	host.pass( 14 * MINUTE );
	assert_eq!( enter( &code_of( &host , id ) ) , "codes_locked" );
	host.pass( MINUTE );
	assert_eq!( enter( &wrong_code( &host , id ) ) , "bad_code" );
	assert_eq!( enter( &code_of( &host , id ) ) , "" );

	// Emergency codes, however they are typed, each once.
	assert_eq!( enter( &codes[ 1 ].to_uppercase().replace( '-' , " " ) ) , "" );
	assert_eq!( enter( &codes[ 1 ] ) , "bad_code" );
	let look = owner.send( &host , "second.look" , &json!( {} ) ).unwrap();
	assert_eq!( look[ "codes" ][ "left" ] , 9 );
	host.pass( STEP );

	// Whoever finds an open browser changes nothing without a code.
	for verb in [ "second.begin" , "second.new_codes" , "second.end" ] {
		assert_eq!( code( owner.send( &host , verb , &json!( {} ) ) ) , "second_needed" , "{verb}" );
	}
	let given = json!( { "code": code_of( &host , id ) } );
	owner.send( &host , "second.new_codes" , &given ).unwrap();
	assert_eq!( enter( &codes[ 2 ] ) , "bad_code" );
	host.pass( STEP );
	owner.send( &host , "second.end" , &json!( { "code": code_of( &host , id ) } ) ).unwrap();
	host.signed_in();

	// Nothing of a secret is in what the host stored in the clear.
	let look = owner.send( &host , "second.look" , &json!( {} ) ).unwrap();
	assert_eq!( look[ "codes" ] , Value::Null );
}

#[ test ]
fn a_simple_passkey_is_checked_in_every_part() {
	let folder = TempDir::new().unwrap();
	let host = open( &folder , NeedsSecond::Nobody );
	let mut owner = host.set_up();
	let id = owner_id( &host );
	owner.handshake = Some( [ 1; 32 ] );
	let passkey = TestPasskey::new( HOME );
	// One that was made for another connection or another address is not saved.
	assert_eq!( code( owner.send( &host , "passkeys.add" , &made( &passkey , &[ 2; 32 ] ) ) ) , "not_found" );
	let other = TestPasskey::new( "https://other.example.com" );
	assert_eq!( code( owner.send( &host , "passkeys.add" , &made( &other , &[ 1; 32 ] ) ) ) , "not_found" );
	owner.send( &host , "passkeys.add" , &made( &passkey , &[ 1; 32 ] ) ).unwrap();
	assert_eq!( code( owner.send( &host , "passkeys.add" , &made( &passkey , &[ 1; 32 ] ) ) ) , "not_possible" );
	switch_on( &host , &mut owner , id );

	let good = passkey.answer( &[ 5; 32 ] );
	let get = |challenge: &[ u8 ]| passkey.client( "webauthn.get" , challenge );
	let mut far = TestPasskey::new( "https://other.example.com" );
	far.id.clone_from( &passkey.id );
	let changed = |part: usize| {
		let mut parts = good.clone();
		*parts[ part ].last_mut().unwrap() ^= 1;
		parts
	};
	let bad = [
		( "another challenge" , passkey.answer( &[ 6; 32 ] ) ) ,
		( "another key and address" , far.answer( &[ 5; 32 ] ) ) ,
		( "another address" , {
			let client = far.client( "webauthn.get" , &[ 5; 32 ] );
			passkey.sign( client , passkey.data( 0x05 , &[] ) )
		}) ,
		( "another address in the data" , passkey.sign( get( &[ 5; 32 ] ) , far.data( 0x05 , &[] ) ) ) ,
		( "made and not used" , {
			passkey.sign( passkey.client( "webauthn.create" , &[ 5; 32 ] ) , passkey.data( 0x05 , &[] ) )
		}) ,
		( "the person was not asked" , passkey.sign( get( &[ 5; 32 ] ) , passkey.data( 0x01 , &[] ) ) ) ,
		( "nobody was there" , passkey.sign( get( &[ 5; 32 ] ) , passkey.data( 0x04 , &[] ) ) ) ,
		( "a changed client" , changed( 0 ) ) ,
		( "a changed data" , changed( 1 ) ) ,
		( "a changed signature" , changed( 2 ) ) ,
	];
	for ( what , parts ) in bad {
		let sent = on_line( 5 ).send( &host , "passkeys.sign_in" , &answer( &passkey , &parts ) );
		assert_eq!( code( sent ) , "not_found" , "{what}" );
	}
	let unknown = TestPasskey::new( HOME );
	let sent = answer( &unknown , &unknown.answer( &[ 5; 32 ] ) );
	assert_eq!( code( on_line( 5 ).send( &host , "passkeys.sign_in" , &sent ) ) , "not_found" );
	assert_eq!( code( once( &host , "passkeys.sign_in" , &answer( &passkey , &good ) ) ) , "not_sealed" );

	// It needs no code, and what is right on one connection is not on another.
	let mut browser = on_line( 5 );
	browser.send( &host , "passkeys.sign_in" , &answer( &passkey , &good ) ).unwrap();
	assert_eq!(
		code( on_line( 6 ).send( &host , "passkeys.sign_in" , &answer( &passkey , &good ) ) ) ,
		"not_found"
	);
	browser.start( &host );
	let look = browser.send( &host , "second.look" , &json!( {} ) ).unwrap();
	let one = look[ "passkeys" ][ 0 ].clone();
	assert!( one[ "used_at" ].is_string() , "{look}" );

	browser.send( &host , "passkeys.remove" , &json!( { "id": one[ "id" ] } ) ).unwrap();
	assert_eq!( host.count( PASSKEYS ) , 0 );
	assert_eq!(
		code( on_line( 5 ).send( &host , "passkeys.sign_in" , &answer( &passkey , &good ) ) ) ,
		"not_found"
	);
}

#[ test ]
fn a_wrong_name_and_a_wrong_password_look_the_same() {
	let folder = TempDir::new().unwrap();
	let host = open( &folder , NeedsSecond::Nobody );
	let mut owner = host.set_up();
	let set = |browser: &mut Browser , name: &str , password: &str| {
		let input = json!( { "name": name , "password": password } );
		code( browser.send( &host , "passwords.set" , &input ) )
	};
	assert_eq!( set( &mut owner , "Sam" , "eleven char" ) , "bad_input" );
	assert_eq!( set( &mut owner , "Sam" , &"a".repeat( 201 ) ) , "bad_input" );
	assert_eq!( set( &mut owner , "Sam" , PASSWORD ) , "" );
	let sign_in = |name: &str , password: &str| {
		let input = json!( { "name": name , "password": password , "device": device() } );
		once( &host , "passwords.sign_in" , &input )
	};
	for name in [ "Sam" , " sAM " , "\u{ff33}am" ] {
		assert_eq!( code( sign_in( name , PASSWORD ) ) , "" , "{name}" );
	}

	// Both are counted, and both end up waiting.
	for name in [ "Sam" , "Nobody" ] {
		let wrong = sign_in( name , "another four words" ).unwrap_err();
		assert_eq!(
			( wrong.status , &*wrong.code , &*wrong.message ) ,
			( 400 , "bad_password" , "That name does not go with that password or PIN." )
		);
		for _ in 0..4 {
			assert_eq!( code( sign_in( name , "another four words" ) ) , "bad_password" );
		}
		let waits = sign_in( name , PASSWORD ).unwrap_err();
		assert_eq!( ( waits.status , &*waits.code ) , ( 429 , "codes_locked" ) , "{name}" );
	}
	let look = owner.send( &host , "second.look" , &json!( {} ) ).unwrap();
	assert_eq!( look[ "waits" ] , 15 * 60 );
	host.pass( 15 * MINUTE );
	assert_eq!( code( sign_in( "Sam" , PASSWORD ) ) , "" );

	// They take as long, because the host makes one hash for each.
	let time = |name: &str| {
		let mut all: Vec<_> = ( 0..15 )
			.map( |_| {
				host.pass( 16 * MINUTE );
				let started = Instant::now();
				assert_eq!( code( sign_in( name , "another four words" ) ) , "bad_password" );
				started.elapsed()
			})
			.collect();
		all.sort();
		all[ 7 ]
	};
	let ( known , unknown ) = ( time( "Sam" ) , time( "Nobody" ) );
	assert!( known < 3 * unknown && unknown < 3 * known , "{known:?} and {unknown:?}" );

	// Nobody takes the name of somebody else.
	let kim = Uuid::random();
	host.put_person(
		kim ,
		&Person { name: "Kim".to_owned() , setup_done: true , ..Person::default() } ,
	);
	let link = host.people.link_for( kim ).address;
	let mut browser = Browser::default();
	browser.send( &host , "links.use" , &json!( { "link": secret_of( &link ) } ) ).unwrap();
	browser.start( &host );
	assert_eq!( set( &mut browser , "SAM" , PASSWORD ) , "bad_input" );
	assert_eq!( set( &mut browser , "Kim" , PASSWORD ) , "" );
	browser.send( &host , "passwords.remove" , &json!( {} ) ).unwrap();
	assert_eq!( code( sign_in( "Kim" , PASSWORD ) ) , "bad_password" );
	assert_eq!( host.count( PASSWORDS ) , 1 );

	// Once they are switched off, none counts, and it can still be removed.
	drop( host );
	let host = Host::open( &folder );
	let input = json!( { "name": "Sam" , "password": PASSWORD , "device": device() } );
	assert_eq!( code( once( &host , "passwords.sign_in" , &input ) ) , "not_possible" );
	assert_eq!( once( &host , "session.ways" , &json!( {} ) ).unwrap() , json!( { "passwords": false } ) );
	assert_eq!( code( owner.send( &host , "passwords.set" , &input ) ) , "not_possible" );
	owner.send( &host , "passwords.remove" , &json!( {} ) ).unwrap();
	assert_eq!( host.count( PASSWORDS ) , 0 );
}

#[ test ]
fn a_pin_lets_back_in_through_the_same_group_link() {
	let folder = TempDir::new().unwrap();
	let host = open( &folder , NeedsSecond::Nobody );
	let ( mut owner , hash ) = with_owner( &host );
	let ( link , link_id ) = group( &host , &mut owner , 2 );
	let ( other_link , _ ) = group( &host , &mut owner , 5 );
	assert_eq!( join( &host , &link , &hash , "Alex" , "12345" ).err().unwrap().code , "bad_input" );
	let mut alex = join( &host , &link , &hash , "Alex" , "123456" ).unwrap();
	// Two with one name could not be told apart, and nothing is left of the second.
	let before = host.count( PEOPLE );
	assert_eq!( join( &host , &link , &hash , "ALEX" , "999999" ).err().unwrap().code , "bad_input" );
	assert_eq!( host.count( PEOPLE ) , before );
	join( &host , &link , &hash , "Kim" , "123456" ).unwrap();

	// The link is full, and says so to those who can still use it.
	let look = once( &host , "invites.look" , &json!( { "invite": link } ) ).unwrap();
	assert_eq!( ( &look[ "is_group" ] , &look[ "is_full" ] ) , ( &json!( true ) , &json!( true ) ) );
	assert_eq!( join( &host , &link , &hash , "Lee" , "123456" ).err().unwrap().code , "not_found" );
	let back = |link: &str , name: &str , pin: &str| {
		let input = json!( { "invite": link , "name": name , "pin": pin , "device": device() } );
		let mut browser = Browser::default();
		let sent = browser.send( &host , "invites.return" , &input );
		if sent.is_ok() {
			browser.start( &host );
		}
		( code( sent ) , browser )
	};
	let ( said , mut again ) = back( &link , "alex" , "123456" );
	assert_eq!( said , "" );
	let me = again.send( &host , "session.me" , &json!( {} ) ).unwrap();
	assert_eq!( me[ "name" ] , "Alex" );
	assert_eq!( back( &other_link , "Alex" , "123456" ).0 , "bad_password" );
	assert_eq!( back( &link , "Lee" , "123456" ).0 , "bad_password" );
	for _ in 0..5 {
		assert_eq!( back( &link , "Alex" , "654321" ).0 , "bad_password" );
	}
	assert_eq!( back( &link , "Alex" , "123456" ).0 , "codes_locked" );
	assert_eq!( back( &link , "Kim" , "123456" ).0 , "" );

	// The owner ends the wait, and Alex is told who it was.
	let help = json!( { "account": alex.account } );
	let alex_id: Uuid = alex.person.parse().unwrap();
	let shown =
		|| host.people.database.view( |tx| host.people.show_second_of( tx , alex_id ) ).unwrap();
	let shown: Value = serde_json::from_str( &shown().to_string() ).unwrap();
	assert_eq!( shown[ "is_locked" ] , true );
	owner.browser.send( &host , "members.unlock" , &help ).unwrap();
	assert_eq!( back( &link , "Alex" , "123456" ).0 , "" );
	let last = told( &host , &alex.person ).pop().unwrap();
	assert_eq!( ( &last[ "what" ] , &last[ "by" ] ) , ( &json!( "unlock" ) , &json!( "Sam" ) ) );

	alex.browser.send( &host , "pins.set" , &json!( { "pin": "222222" } ) ).unwrap();
	assert_eq!( back( &link , "Alex" , "222222" ).0 , "" );
	assert_eq!(
		code( owner.browser.send( &host , "pins.set" , &json!( { "pin": "222222" } ) ) ) ,
		"not_possible"
	);

	// Whoever can do more than others needs a better way in.
	host.people.set_test_role( alex.account.parse().unwrap() , Role::Admin );
	assert_eq!( back( &link , "Alex" , "222222" ).0 , "bad_password" );
	host.people.set_test_role( alex.account.parse().unwrap() , Role::User );
	assert_eq!( back( &link , "Alex" , "222222" ).0 , "" );
	owner.browser.send( &host , "invites.cancel" , &json!( { "id": link_id } ) ).unwrap();
	assert_eq!( back( &link , "Alex" , "222222" ).0 , "not_found" );

	// A link that was cancelled since a backup could be back after a restore, so none counts then.
	join( &host , &other_link , &hash , "Lee" , "123456" ).unwrap();
	assert_eq!( back( &other_link , "Lee" , "123456" ).0 , "" );
	host.people.database.update( super::super::end_invites ).unwrap();
	assert_eq!( back( &other_link , "Lee" , "123456" ).0 , "not_found" );
}

/// Whether each way in gets somebody in who has codes, without one and with one.
#[ test ]
fn no_way_in_goes_around_the_second_step() {
	let folder = TempDir::new().unwrap();
	let host = open( &folder , NeedsSecond::Nobody );
	let ( mut owner , hash ) = with_owner( &host );
	let ( invite , _ ) = group( &host , &mut owner , 5 );
	let mut alex = join( &host , &invite , &hash , "Alex" , "123456" ).unwrap();
	let id: Uuid = alex.person.parse().unwrap();
	let set = json!( { "name": "Alex" , "password": PASSWORD } );
	alex.browser.send( &host , "passwords.set" , &set ).unwrap();
	let passkey = add_passkey( &host , &mut alex.browser );
	switch_on( &host , &mut alex.browser , id );

	let help = json!( { "account": alex.account } );
	let by_owner = owner.browser.send( &host , "members.make_link" , &help ).unwrap();
	let from_host = host.people.link_for( id ).address;
	let asks = [
		(
			"a link of an admin" ,
			"links.use" ,
			json!( { "link": secret_of( by_owner[ "link" ].as_str().unwrap() ) } ) ,
		) ,
		( "a link of the host" , "links.use" , json!( { "link": secret_of( &from_host ) } ) ) ,
		(
			"a password" ,
			"passwords.sign_in" ,
			json!( { "name": "Alex" , "password": PASSWORD , "device": device() } ) ,
		) ,
		(
			"a PIN" ,
			"invites.return" ,
			json!( { "invite": invite , "name": "Alex" , "pin": "123456" , "device": device() } ) ,
		) ,
	];
	for ( what , verb , input ) in asks {
		let refused = once( &host , verb , &input ).unwrap_err();
		assert_eq!( refused.code , "second_needed" , "{what}" );
		assert_eq!( refused.details[ "passkey" ] , Json::from( true ) , "{what}" );
		let wrong = with( input.clone() , "code" , &wrong_code( &host , id ) );
		let mut browser = Browser::default();
		assert_eq!( code( browser.send( &host , verb , &wrong ) ) , "bad_code" , "{what}" );
		assert_eq!( browser.cookie , "" , "{what}" );
		let right = with( input , "code" , &code_of( &host , id ) );
		assert_eq!( code( browser.send( &host , verb , &right ) ) , "" , "{what}" );
		assert_ne!( browser.cookie , "" , "{what}" );
		host.pass( STEP );
	}

	// These have shown enough: a link made on a device of their own, and a passkey.
	let own = alex.browser.send( &host , "session.new_link" , &json!( {} ) ).unwrap();
	let own = json!( { "link": secret_of( own[ "link" ].as_str().unwrap() ) } );
	assert_eq!( code( once( &host , "links.use" , &own ) ) , "" );
	let sent = answer( &passkey , &passkey.answer( &[ 5; 32 ] ) );
	assert_eq!( code( on_line( 5 ).send( &host , "passkeys.sign_in" , &sent ) ) , "" );

	// The recovery key and a passkey that opens docs, here of the owner.
	let sam = owner_id( &host );
	switch_on( &host , &mut owner.browser , sam );
	assert_eq!( code( once( &host , "links.use" , &host.link() ) ) , "second_needed" );
	let new = Keys::new( "device" );
	let told = new.device();
	let statement = Statement::holder_sign_in( &[ 7; 32 ] , &new.seal.public() , &new.sign.public() );
	let input = json!( {
		"holder": owner.recovery.id , "signature": text_of( &owner.recovery.sign.sign( &statement ) ) , "device": told ,
	});
	assert_eq!( code( on_line( 7 ).send( &host , "holders.sign_in" , &input ) ) , "" );
}

#[ test ]
fn an_admin_resets_what_is_lost() {
	let folder = TempDir::new().unwrap();
	let host = open( &folder , NeedsSecond::Everyone );
	let ( mut owner , hash ) = with_owner_who_has_codes( &host );
	let ( invite , _ ) = group( &host , &mut owner , 5 );
	let mut alex = join( &host , &invite , &hash , "Alex" , "123456" ).unwrap();
	let id: Uuid = alex.person.parse().unwrap();

	// Nothing else opens before there is a second way.
	let me = alex.browser.send( &host , "session.me" , &json!( {} ) ).unwrap();
	assert_eq!( me[ "needs_second" ] , true );
	for ( verb , input ) in [
		( "session.new_link" , json!( {} ) ) ,
		( "devices.list" , json!( {} ) ) ,
		( "accounts.list" , json!( {} ) ) ,
	] {
		let refused = alex.browser.send( &host , verb , &input ).unwrap_err();
		assert_eq!( ( refused.status , &*refused.code ) , ( 403 , "no_second" ) , "{verb}" );
	}
	// A passkey counts, and then it is what signs in.
	let passkey = add_passkey( &host , &mut alex.browser );
	assert_eq!( code( alex.browser.send( &host , "accounts.list" , &json!( {} ) ) ) , "" );
	let link = |owner: &mut Owner| {
		let made = owner
			.browser
			.send( &host , "members.make_link" , &json!( { "account": alex.account } ) )
			.unwrap();
		json!( { "link": secret_of( made[ "link" ].as_str().unwrap() ) } )
	};
	let given = link( &mut owner );
	let refused = once( &host , "links.use" , &given ).unwrap_err();
	assert_eq!(
		( &refused.details[ "codes" ] , &refused.details[ "passkey" ] ) ,
		( &Json::from( false ) , &Json::from( true ) )
	);
	switch_on( &host , &mut alex.browser , id );

	// After a reset, a link gets them as far as setting it up again.
	owner.browser
		.send( &host , "members.reset_second" , &json!( { "account": alex.account } ) )
		.unwrap();
	let mut browser = Browser::default();
	browser.send( &host , "links.use" , &given ).unwrap();
	browser.start( &host );
	assert_eq!( code( browser.send( &host , "accounts.list" , &json!( {} ) ) ) , "no_second" );
	assert_eq!( told( &host , &alex.person )[ 1 ][ "what" ] , "reset" );
	// The passkey was not lost, and counts again now.
	let sent = answer( &passkey , &passkey.answer( &[ 5; 32 ] ) );
	assert_eq!( code( on_line( 5 ).send( &host , "passkeys.sign_in" , &sent ) ) , "" );
	assert_eq!( code( browser.send( &host , "accounts.list" , &json!( {} ) ) ) , "" );

	// Whoever came with the link of somebody else and makes a way in, does not do so in secret.
	browser
		.send( &host , "passwords.set" , &json!( { "name": "Alex" , "password": PASSWORD } ) )
		.unwrap();
	assert_eq!( told( &host , &alex.person ).pop().unwrap()[ "what" ] , "added" );

	// That is not cleared by signing in with it, however often another one is made.
	for _ in 0..25 {
		let set = json!( { "name": "Alex" , "password": PASSWORD } );
		browser.send( &host , "passwords.set" , &set ).unwrap();
	}
	let made = told( &host , &alex.person );
	let count = |what: Value| made.iter().filter( |one| one[ "what" ] == what ).count();
	assert_eq!( ( count( "added".into() ) , count( Value::Null ) ) , ( 1 , 1 ) );
	let theirs = add_passkey( &host , &mut browser );
	let input = answer( &theirs , &theirs.answer( &[ 6; 32 ] ) );
	let mut with_passkey = on_line( 6 );
	with_passkey.send( &host , "passkeys.sign_in" , &input ).unwrap();
	let input = json!( { "name": "Alex" , "password": PASSWORD , "device": device() } );
	assert_eq!( code( once( &host , "passwords.sign_in" , &input ) ) , "second_needed" );
	let mut own = on_line( 5 );
	own.send( &host , "passkeys.sign_in" , &sent ).unwrap();
	let reads = |browser: &mut Browser| {
		browser.start( &host );
		browser.send( &host , "person.read_help" , &json!( {} ) ).unwrap();
		told( &host , &alex.person ).len()
	};
	assert_ne!( reads( &mut with_passkey ) , 0 );
	assert_eq!( reads( &mut own ) , 0 );

	// Somebody who is removed leaves nothing of it.
	let forget = |tx: &crate::store::WriteTx| super::super::passwords::forget_all_ways( tx , id );
	host.people.database.update( forget ).unwrap();
	assert_eq!( ( host.count( PASSKEYS ) , host.count( PASSWORDS ) , host.count( SECONDS ) ) , ( 0 , 0 , 1 ) );
	assert_eq!( code( on_line( 5 ).send( &host , "passkeys.sign_in" , &sent ) ) , "not_found" );
}

fn with_owner_who_has_codes( host: &Host ) -> ( Owner , String ) {
	let mut owner = Owner::set_up( host );
	let sam = owner_id( host );
	assert_eq!( code( owner.browser.send( host , "accounts.list" , &json!( {} ) ) ) , "no_second" );
	switch_on( host , &mut owner.browser , sam );
	let hash = super::joining::publish( host , &mut owner );
	( owner , hash )
}

#[ test ]
fn only_who_manages_people_has_to() {
	let folder = TempDir::new().unwrap();
	let host = open( &folder , NeedsSecond::Admins );
	let ( mut owner , hash ) = with_owner_who_has_codes( &host );
	let ( invite , _ ) = group( &host , &mut owner , 5 );
	let mut alex = join( &host , &invite , &hash , "Alex" , "123456" ).unwrap();
	assert_eq!( code( alex.browser.send( &host , "accounts.list" , &json!( {} ) ) ) , "" );
	host.people.set_test_role( alex.account.parse().unwrap() , Role::Admin );
	assert_eq!( code( alex.browser.send( &host , "accounts.list" , &json!( {} ) ) ) , "no_second" );

	// The owner lost the phone, and has the machine of the host.
	assert_eq!( code( once( &host , "links.use" , &host.link() ) ) , "second_needed" );
	host.people.reset_owner_second().unwrap();
	let mut again = host.signed_in();
	assert_eq!( code( again.send( &host , "accounts.list" , &json!( {} ) ) ) , "no_second" );
}

/// A right password is no way in if it was removed while the host was looking at it.
#[ test ]
fn a_password_that_ended_meanwhile() {
	let folder = TempDir::new().unwrap();
	let host = open( &folder , NeedsSecond::Nobody );
	let mut owner = host.set_up();
	let set = json!( { "name": "Sam" , "password": PASSWORD } );
	owner.send( &host , "passwords.set" , &set ).unwrap();
	let tried = || {
		let input = json!( { "name": "Sam" , "password": PASSWORD , "device": device() } );
		code( once( &host , "passwords.sign_in" , &input ) )
	};
	assert_eq!( tried() , "" );
	let tries = &host.people.tries;
	let said = std::thread::scope( |scope| {
		let trying = tries.in_turn( || {
			let trying = scope.spawn( tried );
			while tries.waiting.load( Ordering::Acquire ) < 2 {
				std::thread::sleep( Duration::from_millis( 1 ) );
			}
			owner.send( &host , "passwords.remove" , &json!( {} ) ).unwrap();
			trying
		});
		trying.unwrap().join().unwrap()
	});
	assert_eq!( said , "bad_password" );
}

/// A link of the owner that brings somebody back does not ask for the passkey that they lost, and
/// still for codes.
#[ test ]
fn a_link_that_brings_back_asks_for_codes_only() {
	let folder = TempDir::new().unwrap();
	let host = open( &folder , NeedsSecond::Everyone );
	let ( mut owner , hash ) = with_owner_who_has_codes( &host );
	let ( invite , _ ) = group( &host , &mut owner , 5 );
	let mut restore = |person: &str| {
		let ( id , now ) = ( Uuid::random() , ( host.people.now )().as_second() );
		let ends = u64::try_from( now ).unwrap() + 3600;
		let statement = Statement::person_restore( person.parse().unwrap() , id , b"sealed" , ends );
		let input = json!( {
			"person": person , "id": id.to_string() , "key": super::holders::SEALED , "ends": ends ,
			"signature": text_of( &owner.key.sign( &statement ) ) ,
		});
		let made = owner.browser.send( &host , "restores.make" , &input ).unwrap();
		json!( { "link": secret_of( made[ "link" ].as_str().unwrap() ) , "device": device() } )
	};
	let mut alex = join( &host , &invite , &hash , "Alex" , "123456" ).unwrap();
	add_passkey( &host , &mut alex.browser );
	assert_eq!( code( once( &host , "links.use" , &restore( &alex.person ) ) ) , "" );
	assert_eq!( host.count( PASSKEYS ) , 0 );

	let mut kim = join( &host , &invite , &hash , "Kim" , "123456" ).unwrap();
	add_passkey( &host , &mut kim.browser );
	let id: Uuid = kim.person.parse().unwrap();
	switch_on( &host , &mut kim.browser , id );
	let link = restore( &kim.person );
	let refused = once( &host , "links.use" , &link ).unwrap_err();
	assert_eq!(
		( &refused.details[ "codes" ] , &refused.details[ "passkey" ] ) ,
		( &Json::from( true ) , &Json::from( false ) )
	);
	let link = with( link , "code" , &code_of( &host , id ) );
	assert_eq!( code( once( &host , "links.use" , &link ) ) , "" );
}
