//! Signing in, ending devices, and what each of them leaves behind.

use std::collections::{ BTreeMap , BTreeSet };

use super::holders::{ Keys , Owner , SEALED , new_browser , signed };
use super::*;
use crate::encryption::SignKey;
use crate::json::Json;
use crate::keys::Ending;
use crate::owner::Change;
use crate::people::sessions::{ Entry , Session , Way , end_session };
use crate::store::{ HOLDERS , OWNER_LISTS };
use crate::wire::{ Input , Reach };

fn list( browser: &mut Browser , host: &Host ) -> Vec<Value> {
	let found = browser.send( host , "devices.list" , &json!( {} ) ).unwrap();
	found[ "devices" ].as_array().unwrap().clone()
}

fn end( browser: &mut Browser , host: &Host , input: &Value ) -> String {
	code( browser.send( host , "devices.end" , input ) )
}

/// Puts one more device on the owner's list.
fn add( owner: &mut Owner , host: &Host , holders: &[ &Keys ] , new: &Keys ) {
	let next = owner.next( holders );
	let input = signed( &owner.key , &next , &json!( [ new.record() ] ) , &json!( [] ) );
	assert_eq!( owner.save( host , &input ) , "" );
	owner.list = next;
}

#[ test ]
fn the_list_of_devices() {
	let folder = TempDir::new().unwrap();
	let host = Host::open( &folder );
	let mut owner = Owner::set_up( &host );
	host.pass( HALF_AN_HOUR );
	let ( mut phone , device ) = new_browser( &host , &host.link() );
	let found = list( &mut owner.browser , &host );
	let one = |id: &str , at: &str , opens_docs: bool , is_this: bool| {
		json!( {
			"id": id ,
			"name": "Test" ,
			"signed_in_at": at ,
			"used_at": at ,
			"opens_docs": opens_docs ,
			"is_this": is_this ,
		} )
	};
	let ( first , second ) = ( "2026-12-22T12:00:00Z" , "2026-12-22T12:30:00Z" );
	let want = [ one( &owner.device.id , first , true , true ) , one( &device.id , second , false , false ) ];
	assert_eq!( found , want );
	assert_eq!( list( &mut phone , &host )[ 0 ][ "id" ] , device.id );

	// The last use is noted often enough to be right to within 15 minutes, with pages
	// that ask for a new key every 10.
	for _ in 0..12 {
		host.pass( Duration::from_secs( 10 * 60 ) );
		phone.send( &host , "session.me" , &json!( {} ) ).unwrap();
		let used = list( &mut owner.browser , &host )[ 1 ][ "used_at" ].clone();
		let used: Timestamp = used.as_str().unwrap().parse().unwrap();
		let age = host.clock.lock().unwrap().duration_since( used );
		assert!( age <= jiff::SignedDuration::from_mins( 5 ) , "{age:?}" );
	}
}

#[ test ]
fn ending_devices() {
	let folder = TempDir::new().unwrap();
	let host = Host::open( &folder );
	let mut owner = Owner::set_up( &host );
	let me = json!( {} );
	let ( mut phone , phone_keys ) = new_browser( &host , &host.link() );
	let ( mut tablet , _ ) = new_browser( &host , &host.link() );
	for bad in [
		json!( {} ) ,
		json!( { "id": "x" } ) ,
		json!( { "others": false } ) ,
		json!( { "others": "yes" } ) ,
		json!( { "id": phone_keys.id , "others": true } ) ,
		json!( { "id": owner.device.id } ) ,
	] {
		assert_eq!( end( &mut owner.browser , &host , &bad ) , "bad_input" , "{bad}" );
	}
	assert_eq!( host.count( SESSIONS ) , 3 );

	// A link that the device made ends with it, and one of someone else does not.
	let link_of = |browser: &mut Browser| {
		let made = browser.send( &host , "session.new_link" , &me ).unwrap();
		json!( { "link": secret_of( made[ "link" ].as_str().unwrap() ) } )
	};
	let ( its_link , other_link ) = ( link_of( &mut phone ) , link_of( &mut tablet ) );
	let id = json!( { "id": phone_keys.id } );
	assert_eq!( end( &mut tablet , &host , &id ) , "" );
	assert_eq!( end( &mut tablet , &host , &id ) , "not_found" );
	for verb in [ "session.me" , "owner.read" , "devices.list" , "session.new_link" ] {
		assert_eq!( code( phone.send( &host , verb , &me ) ) , "not_signed_in" , "{verb}" );
	}
	assert_eq!( code( once( &host , "links.use" , &its_link ) ) , "not_found" );
	assert_eq!( code( once( &host , "links.look" , &other_link ) ) , "" );

	assert_eq!( end( &mut owner.browser , &host , &json!( { "others": true } ) ) , "" );
	assert_eq!( code( tablet.send( &host , "session.me" , &me ) ) , "not_signed_in" );
	assert_eq!( code( once( &host , "links.look" , &other_link ) ) , "not_found" );
	assert_eq!( list( &mut owner.browser , &host ).len() , 1 );
	// Nobody else is there, and that is fine.
	assert_eq!( end( &mut owner.browser , &host , &json!( { "others": true } ) ) , "" );
}

#[ test ]
fn only_ones_own_devices() {
	let folder = TempDir::new().unwrap();
	let host = Host::open( &folder );
	let mut owner = Owner::set_up( &host );
	let other = Uuid::random();
	let alex = Person { name: "Alex".to_owned() , setup_done: true , ..Person::default() };
	host.people.database.update( |tx| tx.put( PEOPLE , other.as_bytes() , &alex ) ).unwrap();
	let made = host.people.link_for( other );
	let mut browser = Browser::default();
	browser.send( &host , "links.use" , &json!( { "link": secret_of( &made.address ) } ) ).unwrap();
	browser.start( &host );
	let found = list( &mut browser , &host );
	assert_eq!( ( found.len() , &found[ 0 ][ "name" ] ) , ( 1 , &Value::Null ) );
	assert_eq!( end( &mut browser , &host , &json!( { "id": owner.device.id } ) ) , "not_found" );
	assert_eq!( end( &mut browser , &host , &json!( { "others": true } ) ) , "" );
	assert_eq!( list( &mut owner.browser , &host ).len() , 1 );
}

#[ test ]
fn an_ended_session_leaves_nothing_behind() {
	let folder = TempDir::new().unwrap();
	let host = Host::open( &folder );
	let mut owner = Owner::set_up( &host );
	let ( _ , other ) = new_browser( &host , &host.link() );
	let person = host.people.person_of( owner.device.id.parse().unwrap() ).unwrap().unwrap();
	let from = SignedIn { session: other.id.parse().unwrap() , person };
	assert!( host.people.new_link( Some( from ) , None , None ).is_ok() );
	let ending = Ending::default();
	let reach = Reach {
		instance: Uuid::random() ,
		account: Uuid::random() ,
		collections: BTreeMap::new() ,
		lambdas: BTreeSet::new() ,
		repo: String::new() ,
		keyed: None ,
		ending: ending.clone() ,
	};
	host.people.page_keys.add( from.session , reach , ( host.people.now )() );
	assert!( ending.hold().is_some() );
	assert_eq!( end( &mut owner.browser , &host , &json!( { "id": other.id } ) ) , "" );
	assert!( ending.hold().is_none() );
	let links = host.count( LINKS );

	// Its requests were let in before it ended, and got to write only now.
	let refused = |error: anyhow::Error| error.downcast::<Failure>().unwrap().code;
	let made = host.people.new_link( Some( from ) , None , None );
	assert_eq!( refused( made.map( drop ).unwrap_err() ) , "not_signed_in" );
	assert_eq!( host.count( LINKS ) , links );
	let next = owner.next( &[ &owner.recovery ] );
	let input = signed( &owner.key , &next , &json!( [] ) , &json!( [] ) );
	let Json::Object( input ) = Json::parse( input.to_string().as_bytes() ).unwrap() else { panic!() };
	let change = Change::read( &Input::from( input ) ).unwrap();
	assert_eq!( refused( host.people.change_owner( from , change ).unwrap_err() ) , "not_signed_in" );
}

#[ test ]
fn a_session_ends_with_its_parent() {
	let folder = TempDir::new().unwrap();
	let host = Host::open( &folder );
	let mut owner = Owner::set_up( &host );
	let ( _ , other ) = new_browser( &host , &host.link() );
	let database = &host.people.database;
	let [ child , grandchild ] = [ (); 2 ].map( |()| Uuid::random() );
	let parent: Uuid = owner.device.id.parse().unwrap();
	database
		.update( |tx| {
			let record: Option<Value> = tx.get( SESSIONS , parent.as_bytes() )?;
			for ( id , parent ) in [ ( child , parent ) , ( grandchild , child ) ] {
				let mut made = record.clone().unwrap();
				made[ "parent" ] = parent.to_string().into();
				tx.put( SESSIONS , id.as_bytes() , &made )?;
			}
			Ok( () )
		} )
		.unwrap();
	assert_eq!( host.count( SESSIONS ) , 4 );
	assert_eq!( list( &mut owner.browser , &host ).len() , 2 );

	// If it breaks before the end, all of them are still there.
	let broken = database.update( |tx| {
		end_session( tx , parent , Way::PutOut )?;
		Err::<() , _>( anyhow::anyhow!( "broken" ) )
	} );
	assert!( broken.is_err() );
	assert_eq!( host.count( SESSIONS ) , 4 );
	owner.browser.send( &host , "session.sign_out" , &json!( {} ) ).unwrap();
	let left: Vec<( Vec<u8> , Session )> = database.view( |tx| tx.all( SESSIONS ) ).unwrap();
	let other: Uuid = other.id.parse().unwrap();
	assert_eq!( left.iter().map( |( id , _ )| id.as_slice() ).collect::<Vec<_>>() , [ other.as_bytes() ] );
}

#[ test ]
fn a_device_that_is_gone_gets_no_new_secret() {
	let folder = TempDir::new().unwrap();
	let host = Host::open( &folder );
	let mut owner = Owner::set_up( &host );
	let ( mut phone , phone_keys ) = new_browser( &host , &host.link() );
	let device = std::mem::replace( &mut owner.device , Keys::new( "device" ) );
	let recovery = std::mem::replace( &mut owner.recovery , Keys::new( "recovery" ) );
	add( &mut owner , &host , &[ &device , &recovery , &phone_keys ] , &phone_keys );
	let gone = |owner: &mut Owner| {
		let found = owner.browser.send( &host , "owner.read" , &json!( {} ) ).unwrap();
		let gone = found[ "holders" ].as_array().unwrap().iter().filter( |one| one[ "gone" ] == true );
		gone.map( |one| one[ "id" ].as_str().unwrap().to_owned() ).collect::<Vec<_>>()
	};
	assert_eq!( gone( &mut owner ) , Vec::<String>::new() );
	let input = json!( { "id": Uuid::random().to_string() , "owner_key": SEALED } );
	let made = owner.browser.send( &host , "session.new_link" , &input ).unwrap();
	let link = json!( { "link": secret_of( made[ "link" ].as_str().unwrap() ) } );
	assert_eq!( end( &mut owner.browser , &host , &json!( { "id": phone_keys.id } ) ) , "" );
	assert_eq!( gone( &mut owner ) , [ phone_keys.id.as_str() ] );
	assert_eq!( code( phone.send( &host , "owner.read" , &json!( {} ) ) ) , "not_signed_in" );

	// It cannot just be taken off, because it has seen the secret.
	let next = owner.next( &[ &device , &recovery ] );
	let same_secret = signed( &owner.key , &next , &json!( [] ) , &json!( [] ) );
	assert_eq!( owner.save( &host , &same_secret ) , "bad_input" );
	assert_eq!( ( host.count( OWNER_LISTS ) , host.count( HOLDERS ) ) , ( 2 , 3 ) );

	// The recovery key is on paper, so what it knows the host by stays as it is. That
	// of another recovery key does not count.
	let mut record = recovery.record();
	record[ "anchor" ] = Value::Null;
	let key = SignKey::random();
	let mut other = Keys::new( "recovery" );
	other.id.clone_from( &recovery.id );
	let mut other_record = other.record();
	other_record[ "anchor" ] = Value::Null;
	let records = json!( [ device.record() , other_record ] );
	let ( _ , input ) = owner.renewed( &key , &[ &device , &other ] , &records );
	assert_eq!( owner.save( &host , &input ) , "bad_input" );
	let records = json!( [ device.record() , record ] );
	let ( _ , input ) = owner.renewed( &key , &[ &device , &recovery ] , &records );
	assert_eq!( owner.save( &host , &input ) , "" );
	assert_eq!( ( gone( &mut owner ) , host.count( HOLDERS ) ) , ( vec![] , 2 ) );
	let anchor: Vec<( Vec<u8> , Value )> = host.people.database.view( |tx| tx.all( HOLDERS ) ).unwrap();
	assert_eq!( anchor.iter().filter( |( _ , one )| one[ "anchor" ] == SEALED ).count() , 1 );
	// The link had the old secret in it.
	assert_eq!( code( once( &host , "links.use" , &link ) ) , "not_found" );
}

#[ test ]
fn new_keys_are_due_when_an_app_browser_is_put_out() {
	let folder = TempDir::new().unwrap();
	let host = Host::open( &folder );
	let mut owner = Owner::set_up( &host );
	let ( person , _ ) = host.people.database.view( find_owner ).unwrap().unwrap();
	let site = Site { address: "https://todo.example.com".to_owned() , app: Some( Uuid::random() ) };
	let enter_at = |site: Option<Site>| {
		let entry = Entry { person , browser: "" , site , device: None , holder: None , parent: None };
		host.people.database.update( |tx| host.people.new_session( tx , entry ) ).unwrap().0
	};
	let enter = || enter_at( Some( site.clone() ) );
	let is_due = |owner: &mut Owner| {
		let read = owner.browser.send( &host , "owner.read" , &json!( {} ) ).unwrap();
		read.get( "is_due" ).cloned()
	};

	// The browser leaves by itself, and has wiped what it had.
	let left = enter();
	host.people.database.update( |tx| end_session( tx , left , Way::Leaves ) ).unwrap();
	assert_eq!( is_due( &mut owner ) , None );

	let put_out = enter();
	assert_eq!( end( &mut owner.browser , &host , &json!( { "id": put_out.to_string() } ) ) , "" );
	assert_eq!( is_due( &mut owner ) , Some( json!( true ) ) );
	assert_eq!( host.count( SESSIONS ) , 1 );

	// A new owner key with the same holders is what settles it.
	let key = SignKey::random();
	let records = json!( [ owner.device.record() , owner.recovery.record() ] );
	let ( _ , input ) = owner.renewed( &key , &[ &owner.device , &owner.recovery ] , &records );
	assert_eq!( owner.save( &host , &input ) , "" );
	assert_eq!( is_due( &mut owner ) , None );
	// One at the host's own address can have opened the owner secret without being on the list.
	let again = enter_at( None );
	assert_eq!( end( &mut owner.browser , &host , &json!( { "id": again.to_string() } ) ) , "" );
	assert_eq!( is_due( &mut owner ) , Some( json!( true ) ) );
}
