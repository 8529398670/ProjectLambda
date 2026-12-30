//! Invites, the lists of everybody who is not the owner, and links that bring somebody back.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

use super::holders::{ Keys , Owner , SEALED , account , text_of };
use super::*;
use crate::encryption::{ SignKey , Statement , hash_text };
use crate::store::{
	ACCOUNT_PUBLIC , INVITES , PERSON_HOLDERS , PERSON_LISTS , PERSON_RECOVERY , SESSIONS , VOUCHERS ,
	WriteTx ,
};

const NOTHING: Option<&str> = None;

/// The owner's text about a key.
fn owner_text( number: u64 , previous: Option<&str> , key: &SignKey , signer: &SignKey ) -> Value {
	let text = json!( {
		"number": number ,
		"previous": previous ,
		"sign": text_of( key.public().as_bytes() ) ,
		"box": Keys::new( "device" ).device()[ "box" ] ,
	});
	let text = text.to_string();
	let signature = text_of( &signer.sign( &Statement::owner_recovery( &text ) ) );
	json!( { "text": text , "signature": signature } )
}

fn hash_of( text: &Value ) -> String {
	hash_text( text[ "text" ].as_str().unwrap() )
}

/// Signs a list that is not the owner's.
fn signed( key: &SignKey , list: &Value , holders: &Value , accounts: &Value ) -> Value {
	let text = list.to_string();
	let signature = text_of( &key.sign( &Statement::person_list( &text ) ) );
	json!( { "list": text , "signature": signature , "holders": holders , "accounts": accounts } )
}

/// Somebody who is not the owner, in one browser.
pub( super ) struct Somebody {
	pub( super ) browser: Browser ,
	key: SignKey ,
	pub( super ) person: String ,
	pub( super ) account: String ,
	device: Keys ,
	list: Value ,
}

impl Somebody {
	/// What a browser sends to join, before it is sent.
	pub( super ) fn prepare( invite: &str , owner: &str ) -> ( Self , Value ) {
		let ( key , device ) = ( SignKey::random() , Keys::new( "device" ) );
		let ( person , account_id ) = ( Uuid::random().to_string() , Uuid::random().to_string() );
		let list = json!( {
			"person": person ,
			"owner": { "number": 1 , "hash": owner } ,
			"number": 1 ,
			"previous": null ,
			"key_number": 1 ,
			"sign": text_of( key.public().as_bytes() ) ,
			"holders": [ device.line() ] ,
		});
		let accounts = json!( [ account( &key , &account_id , 1 ) ] );
		let mut input = signed( &key , &list , &json!( [ device.record() ] ) , &accounts );
		input[ "invite" ] = invite.into();
		input[ "name" ] = "Alex".into();
		input[ "person" ] = person.as_str().into();
		input[ "session" ] = device.id.as_str().into();
		input[ "device" ] = device.device();
		input[ "wrap" ] = json!( { "number": 1 , "owner": 1 , "key": SEALED } );
		input[ "proof" ] = SEALED.into();
		let browser = Browser::default();
		( Self { browser , key , person , account: account_id , device , list } , input )
	}

	fn join( host: &Host , invite: &str , owner: &str ) -> Self {
		let ( mut one , input ) = Self::prepare( invite , owner );
		one.browser.send( host , "invites.join" , &input ).unwrap();
		one.browser.start( host );
		one
	}

	fn next( &self , holders: &[ &Keys ] ) -> Value {
		let mut list = self.list.clone();
		list[ "number" ] = ( list[ "number" ].as_u64().unwrap() + 1 ).into();
		list[ "previous" ] = hash_text( &self.list.to_string() ).into();
		list[ "holders" ] = holders.iter().map( |keys| keys.line() ).collect();
		list
	}

	fn save( &mut self , host: &Host , input: &Value ) -> String {
		code( self.browser.send( host , "owner.save" , input ) )
	}
}

/// A host whose owner has said which key is theirs.
pub( super ) fn with_owner( host: &Host ) -> ( Owner , String ) {
	let mut owner = Owner::set_up( host );
	let hash = publish( host , &mut owner );
	( owner , hash )
}

pub( super ) fn publish( host: &Host , owner: &mut Owner ) -> String {
	let text = owner_text( 1 , None , &owner.key , &owner.key );
	owner.browser.send( host , "owner.publish" , &text ).unwrap();
	hash_of( &text )
}

pub( super ) fn invite_in( address: &str ) -> &str {
	address.split_once( "/_host/join#invite=" ).unwrap().1.split_once( "&host=" ).unwrap().0
}

/// Makes an invite as a screen does.
fn invite( host: &Host , from: &mut Browser , account: &str , role: &str ) -> Result<String , Failure> {
	let input = json!( {
		"id": Uuid::random().to_string() ,
		"account": account ,
		"role": role ,
		"number": 1 ,
		"key": SEALED ,
	});
	let made = from.send( host , "invites.make" , &input )?;
	Ok( invite_in( made[ "link" ].as_str().unwrap() ).to_owned() )
}

fn account_of( host: &Host , device: &Keys ) -> String {
	let person = host.people.person_of( device.id.parse().unwrap() ).unwrap().unwrap();
	host.people.accounts_of( person ).unwrap()[ 0 ].id.to_string()
}

#[ test ]
fn an_invite_makes_one_person_with_keys() {
	let folder = TempDir::new().unwrap();
	let host = Host::open( &folder );
	let mut owner = Owner::set_up( &host );
	let refused = |instance: &str , role| {
		host.people.invite( instance , role ).unwrap_err().downcast::<Failure>().unwrap().code
	};
	// New people need to know the owner's key first.
	assert_eq!( refused( "home" , NOTHING ) , "not_allowed" );
	let text = owner_text( 1 , None , &owner.key , &owner.key );
	owner.browser.send( &host , "owner.publish" , &text ).unwrap();
	owner.browser.send( &host , "owner.publish" , &text ).unwrap();
	assert_eq!( refused( "elsewhere" , NOTHING ) , "not_found" );
	for role in [ "owner" , "root" , "" ] {
		assert_eq!( refused( "home" , Some( role ) ) , "bad_input" , "{role}" );
	}
	let hash = hash_of( &text );
	let link = host.people.invite( "Home" , Some( "viewer" ) ).unwrap().address;
	assert!( link.ends_with( &format!( "&owner={hash}" ) ) , "{link}" );
	let link = invite_in( &link );

	let looks = |link: &str| once( &host , "invites.look" , &json!( { "invite": link } ) );
	let shown = looks( link ).unwrap();
	assert_eq!( ( &shown[ "instance" ] , &shown[ "by" ] ) , ( &json!( "Home" ) , &Value::Null ) );
	assert_eq!( shown[ "owner_texts" ][ 0 ][ "text" ] , text[ "text" ] );

	// Nothing of a request that is not right is left behind.
	let before = [ PEOPLE , ACCOUNTS , SESSIONS , PERSON_LISTS , VOUCHERS ].map( |one| host.count( one ) );
	let ( _ , good ) = Somebody::prepare( link , &hash );
	let ( _ , other ) = Somebody::prepare( link , &hash );
	let mut bad = Vec::new();
	let mut change = |want , name: &str , value: Value| {
		let mut input = good.clone();
		input[ name ] = value;
		bad.push( ( want , name.to_owned() , input ) );
	};
	change( "not_found" , "invite" , "wrong".into() );
	change( "bad_input" , "name" , " ".into() );
	change( "bad_input" , "person" , other[ "person" ].clone() );
	change( "bad_input" , "session" , other[ "session" ].clone() );
	change( "bad_input" , "accounts" , json!( [] ) );
	change( "bad_signature" , "signature" , other[ "signature" ].clone() );
	change( "changed" , "wrap" , json!( { "number": 1 , "owner": 2 , "key": SEALED } ) );
	change( "bad_input" , "wrap" , json!( { "number": 1 , "owner": 1 , "key": "?" } ) );
	bad.push( ( "changed" , "owner".to_owned() , Somebody::prepare( link , &hash_text( "" ) ).1 ) );
	for ( want , name , input ) in bad {
		assert_eq!( code( once( &host , "invites.join" , &input ) ) , want , "{name}" );
	}
	let after = [ PEOPLE , ACCOUNTS , SESSIONS , PERSON_LISTS , VOUCHERS ].map( |one| host.count( one ) );
	assert_eq!( before , after );

	let mut alex = Somebody::join( &host , link , &hash );
	let me = alex.browser.send( &host , "session.me" , &json!( {} ) ).unwrap();
	assert_eq!( ( &me[ "name" ] , &me[ "needs_keys" ] ) , ( &json!( "Alex" ) , &json!( false ) ) );
	let own = host.people.accounts_of( alex.person.parse().unwrap() ).unwrap();
	assert_eq!( ( own[ 0 ].id.to_string() , own[ 0 ].role.as_str() ) , ( alex.account , "viewer" ) );
	// A browser that did not get the answer sends the same again, and nobody is there twice.
	let ( mut lost , sent ) = {
		let another = host.people.invite( "home" , NOTHING ).unwrap().address;
		Somebody::prepare( invite_in( &another ) , &hash )
	};
	once( &host , "invites.join" , &sent ).unwrap();
	let there = [ PEOPLE , ACCOUNTS , SESSIONS , PERSON_LISTS , VOUCHERS ].map( |one| host.count( one ) );
	let mut stolen = sent.clone();
	stolen[ "device" ] = other[ "device" ].clone();
	assert_eq!( code( once( &host , "invites.join" , &stolen ) ) , "not_found" );
	lost.browser.send( &host , "invites.join" , &sent ).unwrap();
	lost.browser.start( &host );
	let me = lost.browser.send( &host , "session.me" , &json!( {} ) ).unwrap();
	assert_eq!( me[ "person" ] , json!( lost.person ) );
	let now = [ PEOPLE , ACCOUNTS , SESSIONS , PERSON_LISTS , VOUCHERS ].map( |one| host.count( one ) );
	assert_eq!( there , now );
	host.pass( Duration::from_secs( 2 * 60 * 60 ) );
	assert_eq!( code( once( &host , "invites.join" , &sent ) ) , "not_found" );

	for used in [ looks( link ) , once( &host , "invites.join" , &other ) ] {
		assert_eq!( code( used ) , "not_found" );
	}
	host.people.database.view( crate::owner::check_lists ).unwrap();

	// One that nobody uses ends, and so do all of them after a restore.
	let late = host.people.invite( "home" , NOTHING ).unwrap().address;
	assert!( looks( invite_in( &late ) ).is_ok() );
	host.pass( 7 * DAY );
	assert_eq!( code( looks( invite_in( &late ) ) ) , "not_found" );
	let restored = host.people.invite( "home" , NOTHING ).unwrap().address;
	host.people.database.update( super::super::end_invites ).unwrap();
	assert_eq!( code( looks( invite_in( &restored ) ) ) , "not_found" );
	host.pass( 380 * DAY );
	host.people.invite( "home" , NOTHING ).unwrap();
	assert_eq!( host.count( INVITES ) , 1 );
}

#[ test ]
fn everybody_has_a_list_of_their_own() {
	let folder = TempDir::new().unwrap();
	let host = Host::open( &folder );
	let ( mut owner , hash ) = with_owner( &host );
	let join = || {
		let link = host.people.invite( "home" , NOTHING ).unwrap().address;
		Somebody::join( &host , invite_in( &link ) , &hash )
	};
	let ( mut alex , mut kim ) = ( join() , join() );
	let read = |one: &mut Browser| one.send( &host , "owner.read" , &json!( { "from": 1 } ) ).unwrap();
	let found = read( &mut alex.browser );
	assert_eq!( found[ "person" ] , alex.person.as_str() );
	assert_eq!( found[ "wrap" ][ "owner" ] , 1 );
	assert!( found.get( "wraps" ).is_none() );
	assert_eq!( found[ "versions" ].as_array().unwrap().len() , 1 );
	assert_eq!( read( &mut owner.browser )[ "wraps" ].as_array().unwrap().len() , 2 );

	// Nobody writes the list of somebody else, or takes theirs for it.
	let recovery = Keys::new( "recovery" );
	let list = alex.next( &[ &alex.device , &recovery ] );
	let good = signed( &alex.key , &list , &json!( [ recovery.record() ] ) , &json!( [] ) );
	assert_eq!( kim.save( &host , &good ) , "bad_input" );
	assert_eq!( owner.save( &host , &good ) , "bad_input" );
	let as_owner =
		super::holders::signed( &alex.key , &list , &json!( [ recovery.record() ] ) , &json!( [] ) );
	assert_eq!( alex.save( &host , &as_owner ) , "bad_signature" );
	let of_kim = json!( [ account( &alex.key , &kim.account , 1 ) ] );
	let other = signed( &alex.key , &list , &json!( [ recovery.record() ] ) , &of_kim );
	assert_ne!( alex.save( &host , &other ) , "" );
	assert_eq!( alex.save( &host , &good ) , "" );
	alex.list = list;

	// What opens the docs of one person signs in nobody else.
	let list = kim.next( &[ &kim.device , &recovery ] );
	let input = signed( &kim.key , &list , &json!( [ recovery.record() ] ) , &json!( [] ) );
	assert_eq!( kim.save( &host , &input ) , "bad_input" );
	let list = owner.next( &[ &owner.device , &owner.recovery , &recovery ] );
	let input = super::holders::signed( &owner.key , &list , &json!( [ recovery.record() ] ) , &json!( [] ) );
	assert_eq!( owner.save( &host , &input ) , "bad_input" );
	let list = kim.next( &[ &kim.device , &owner.recovery ] );
	let input = signed( &kim.key , &list , &json!( [ owner.recovery.record() ] ) , &json!( [] ) );
	assert_eq!( kim.save( &host , &input ) , "bad_input" );

	// Only one recovery key, and what is taken off needs a new secret.
	let second = Keys::new( "recovery" );
	let list = alex.next( &[ &alex.device , &recovery , &second ] );
	let input = signed( &alex.key , &list , &json!( [ second.record() ] ) , &json!( [] ) );
	assert_eq!( alex.save( &host , &input ) , "bad_input" );
	let mut list = alex.next( &[ &alex.device ] );
	let input = signed( &alex.key , &list , &json!( [] ) , &json!( [] ) );
	assert_eq!( alex.save( &host , &input ) , "bad_input" );
	let key = SignKey::random();
	list[ "sign" ] = text_of( key.public().as_bytes() ).into();
	list[ "key_number" ] = 2.into();
	let old = json!( { "id": alex.account , "number": 1 , "key": SEALED } );
	let accounts = json!( [ old , account( &key , &alex.account , 2 ) ] );
	let mut input = signed( &alex.key , &list , &json!( [ alex.device.record() ] ) , &accounts );
	input[ "wrap" ] = json!( { "number": 1 , "owner": 1 , "key": SEALED } );
	assert_eq!( alex.save( &host , &input ) , "changed" );
	input[ "wrap" ][ "number" ] = 2.into();
	assert_eq!( alex.save( &host , &input ) , "" );
	( alex.key , alex.list ) = ( key , list );
	assert_eq!( host.count( PERSON_HOLDERS ) , 2 );

	// A new key of the owner comes with the text about it, and with what is sealed for it.
	let next = SignKey::random();
	let all = json!( [ owner.device.record() , owner.recovery.record() ] );
	let ( _ , mut input ) = owner.renewed( &next , &[ &owner.device , &owner.recovery ] , &all );
	input[ "wraps" ] = json!( [
		{ "person": alex.person , "number": 2 , "owner": 2 , "key": SEALED } ,
		// They have made a new one meanwhile.
		{ "person": kim.person , "number": 7 , "owner": 2 , "key": SEALED } ,
	]);
	let mut unsigned = input.clone();
	unsigned[ "owner_text" ] = owner_text( 2 , Some( &hash ) , &next , &next );
	assert_eq!( owner.save( &host , &unsigned ) , "bad_signature" );
	input[ "owner_text" ] = owner_text( 2 , Some( &hash ) , &next , &owner.key );
	assert_eq!( owner.save( &host , &input ) , "" );
	assert_eq!( read( &mut alex.browser )[ "wrap" ][ "owner" ] , 2 );
	assert_eq!( read( &mut kim.browser )[ "wrap" ][ "owner" ] , 1 );
	assert_eq!( read( &mut kim.browser )[ "owner_texts" ].as_array().unwrap().len() , 2 );
	host.people.database.view( crate::owner::check_lists ).unwrap();

	// The owner starts over, and everybody else stays as they are.
	host.people.start_over( false ).unwrap().unwrap();
	let gone = owner.browser.clone().send( &host , "session.me" , &json!( {} ) );
	assert_eq!( code( gone ) , "not_signed_in" );
	assert_eq!( read( &mut alex.browser )[ "versions" ].as_array().unwrap().len() , 3 );
	let refused = host.people.invite( "home" , NOTHING ).unwrap_err();
	assert_eq!( refused.downcast::<Failure>().unwrap().code , "not_allowed" );
}

#[ test ]
fn whoever_invited_vouches() {
	let folder = TempDir::new().unwrap();
	let host = Host::open( &folder );
	let ( mut owner , hash ) = with_owner( &host );
	let home = account_of( &host , &owner.device );
	let link = invite( &host , &mut owner.browser , &home , "admin" ).unwrap();
	let looks = once( &host , "invites.look" , &json!( { "invite": link } ) ).unwrap();
	assert_eq!( looks[ "by" ] , "Sam" );
	let mut alex = Somebody::join( &host , &link , &hash );

	// An admin invites nobody with a higher role, and only into an instance of theirs.
	let own = alex.account.clone();
	for ( account , role , want ) in [
		( own.as_str() , "instance-admin" , "role_too_low" ) ,
		( own.as_str() , "owner" , "bad_input" ) ,
		( home.as_str() , "user" , "not_found" ) ,
	] {
		let made = invite( &host , &mut alex.browser , account , role );
		assert_eq!( made.unwrap_err().code , want , "{role}" );
	}
	let link = invite( &host , &mut alex.browser , &own , "user" ).unwrap();
	let mut kim = Somebody::join( &host , &link , &hash );
	let made = invite( &host , &mut kim.browser , &kim.account.clone() , "viewer" );
	assert_eq!( made.unwrap_err().code , "role_too_low" );

	let waiting = |one: &mut Browser| {
		one.send( &host , "invites.waiting" , &json!( {} ) ).unwrap()[ "items" ].clone()
	};
	assert_eq!( waiting( &mut kim.browser ) , json!( [] ) );
	let of_alex = waiting( &mut alex.browser );
	let first = hash_text( &kim.list.to_string() );
	assert_eq!( ( &of_alex[ 0 ][ "person" ] , &of_alex[ 0 ][ "first" ] ) , ( &json!( kim.person ) , &json!( first ) ) );
	assert_eq!( waiting( &mut owner.browser )[ 0 ][ "person" ] , alex.person.as_str() );

	let raw: [ u8; 32 ] = { URL_SAFE_NO_PAD.decode( &first ).unwrap().try_into().unwrap() };
	// The keys of accounts in these tests are not known, so one is put there that is.
	let key = SignKey::random();
	let public = json!( {
		"account": own ,
		"number": 2 ,
		"box": Keys::new( "device" ).device()[ "box" ] ,
		"sign": text_of( key.public().as_bytes() ) ,
	});
	let public = json!( { "text": public.to_string() , "signature": "" } );
	let place = crate::owner::place_of( own.parse().unwrap() , 2 );
	host.people.database.update( |tx| tx.put( ACCOUNT_PUBLIC , &place , &public ) ).unwrap();
	let voucher = |person: &str , signer: &SignKey| {
		let statement = Statement::person_voucher( person.parse().unwrap() , &raw );
		json!( { "person": person , "account": own , "number": 2 , "signature": text_of( &signer.sign( &statement ) ) } )
	};
	let vouch =
		|browser: &mut Browser , input: &Value| code( browser.send( &host , "person.vouch" , input ) );
	assert_eq!( vouch( &mut kim.browser , &voucher( &kim.person , &key ) ) , "not_found" );
	assert_eq!( vouch( &mut alex.browser , &voucher( &alex.person , &key ) ) , "not_found" );
	let wrong = voucher( &kim.person , &SignKey::random() );
	assert_eq!( vouch( &mut alex.browser , &wrong ) , "bad_signature" );
	assert_eq!( vouch( &mut alex.browser , &voucher( &kim.person , &key ) ) , "" );
	assert_eq!( waiting( &mut alex.browser ) , json!( [] ) );
}

#[ test ]
fn a_link_of_the_owner_brings_somebody_back() {
	let folder = TempDir::new().unwrap();
	let host = Host::open( &folder );
	let ( mut owner , hash ) = with_owner( &host );
	let link = host.people.invite( "home" , NOTHING ).unwrap().address;
	let mut alex = Somebody::join( &host , invite_in( &link ) , &hash );
	let person: Uuid = alex.person.parse().unwrap();
	let read = |browser: &mut Browser , person: &str| {
		browser.send( &host , "restores.read" , &json!( { "person": person } ) )
	};
	let found = read( &mut owner.browser , &alex.person ).unwrap();
	assert_eq!( ( &found[ "wrap" ][ "key" ] , &found[ "name" ] ) , ( &json!( SEALED ) , &json!( "Alex" ) ) );
	assert_eq!( code( read( &mut alex.browser , &alex.person ) ) , "not_allowed" );
	let me = host.people.person_of( owner.device.id.parse().unwrap() ).unwrap().unwrap();
	for unknown in [ me , Uuid::random() ] {
		assert_eq!( code( read( &mut owner.browser , &unknown.to_string() ) ) , "not_found" );
	}

	let now = u64::try_from( ( host.people.now )().as_second() ).unwrap();
	let made = |id: Uuid , ends: u64 , signer: &SignKey| {
		let signature = signer.sign( &Statement::person_restore( person , id , b"sealed" , ends ) );
		json!( { "person": alex.person , "id": id.to_string() , "key": SEALED , "ends": ends , "signature": text_of( &signature ) } )
	};
	let id = Uuid::random();
	let good = made( id , now + 3600 , &owner.key );
	let mut later = good.clone();
	later[ "ends" ] = ( now + 7200 ).into();
	for ( want , input ) in [
		( "bad_signature" , made( id , now + 3600 , &alex.key ) ) ,
		( "bad_signature" , later ) ,
		( "bad_input" , made( id , now , &owner.key ) ) ,
		( "bad_input" , made( id , now + 2 * 24 * 3600 , &owner.key ) ) ,
	] {
		assert_eq!( code( owner.browser.send( &host , "restores.make" , &input ) ) , want );
	}
	assert_eq!( code( alex.browser.send( &host , "restores.make" , &good ) ) , "not_allowed" );
	let answer = owner.browser.send( &host , "restores.make" , &good ).unwrap();
	let link = secret_of( answer[ "link" ].as_str().unwrap() ).to_owned();
	let looks = once( &host , "links.look" , &json!( { "link": link } ) ).unwrap();
	assert_eq!( looks[ "restores" ] , true );

	// Whoever has the old device is out as soon as it is used, and it works once.
	let ( mut back , device ) = ( Browser::default() , Keys::new( "device" ) );
	let input = json!( { "link": link , "device": device.device() } );
	let used = back.send( &host , "links.use" , &input ).unwrap();
	assert_eq!( used[ "restores" ][ "person" ] , alex.person.as_str() );
	assert_eq!( used[ "restores" ][ "ends" ] , now + 3600 );
	assert_eq!( used[ "restores" ][ "signature" ] , good[ "signature" ] );
	assert_eq!( code( alex.browser.send( &host , "session.me" , &json!( {} ) ) ) , "not_signed_in" );
	assert_eq!( code( once( &host , "links.use" , &input ) ) , "not_found" );
	back.start( &host );
	assert_eq!( host.count( PERSON_RECOVERY ) , 1 );
}

/// Makes an invite and gives what it was asked for with its ID and what the link has.
fn invite_with( host: &Host , from: &mut Browser , more: &Value ) -> Result<( String , String ) , Failure> {
	let id = Uuid::random().to_string();
	let mut input = json!( { "id": id , "number": 1 , "key": SEALED } );
	input.as_object_mut().unwrap().extend( more.as_object().unwrap().clone() );
	let made = from.send( host , "invites.make" , &input )?;
	Ok( ( id , invite_in( made[ "link" ].as_str().unwrap() ).to_owned() ) )
}

#[ test ]
fn four_people_and_three_places() {
	let folder = TempDir::new().unwrap();
	let host = Host::open( &folder );
	let ( mut owner , hash ) = with_owner( &host );
	let home = account_of( &host , &owner.device );
	for ( more , want ) in [
		( json!( { "places": 0 } ) , "bad_input" ) ,
		( json!( { "places": 1001 } ) , "bad_input" ) ,
		( json!( { "places": 3 , "role": "admin" } ) , "bad_input" ) ,
		( json!( { "days": 366 } ) , "bad_input" ) ,
	] {
		let mut more = more;
		more[ "account" ] = home.as_str().into();
		assert_eq!( invite_with( &host , &mut owner.browser , &more ).unwrap_err().code , want );
	}
	let more = json!( { "account": home , "places": 3 , "role": "viewer" } );
	let ( id , link ) = invite_with( &host , &mut owner.browser , &more ).unwrap();
	let barrier = Barrier::new( 4 );
	let codes: Vec<_> = thread::scope( |scope| {
		let all: Vec<_> = ( 0..4 )
			.map( |_| {
				scope.spawn( || {
					let ( _ , input ) = Somebody::prepare( &link , &hash );
					barrier.wait();
					code( once( &host , "invites.join" , &input ) )
				})
			})
			.collect();
		all.into_iter().map( |one| one.join().unwrap() ).collect()
	});
	assert_eq!( codes.iter().filter( |code| code.is_empty() ).count() , 3 , "{codes:?}" );
	assert_eq!( codes.iter().filter( |code| *code == "not_found" ).count() , 1 , "{codes:?}" );
	let instance = host.people.instances()[ 0 ].id;
	let listed =
		owner.browser.send( &host , "invites.list" , &json!( { "instance": instance.to_string() } ) );
	let listed = listed.unwrap()[ "items" ][ 0 ].take();
	assert_eq!( ( &listed[ "id" ] , &listed[ "state" ] ) , ( &json!( id ) , &json!( "full" ) ) );
	assert_eq!( ( &listed[ "count" ] , &listed[ "places" ] ) , ( &json!( 3 ) , &json!( 3 ) ) );
	assert_eq!( listed[ "joined" ] , json!( [ "Alex" , "Alex" , "Alex" ] ) );
}

#[ test ]
fn an_invite_ends_in_several_ways() {
	let folder = TempDir::new().unwrap();
	let host = Host::open( &folder );
	let ( mut owner , hash ) = with_owner( &host );
	let home = account_of( &host , &owner.device );
	let look = |link: &str| code( once( &host , "invites.look" , &json!( { "invite": link } ) ) );
	let own = json!( { "account": home , "role": "admin" , "name": "Kim" } );

	// It is cancelled, or another one takes its place.
	let ( first , old ) = invite_with( &host , &mut owner.browser , &own ).unwrap();
	let again = json!( { "account": home , "role": "admin" , "instead": first } );
	let ( second , link ) = invite_with( &host , &mut owner.browser , &again ).unwrap();
	assert_eq!( ( look( &old ) , look( &link ) ) , ( "not_found".to_owned() , String::new() ) );
	let id = |id: &str| json!( { "id": id } );
	owner.browser.send( &host , "invites.cancel" , &id( &second ) ).unwrap();
	assert_eq!( look( &link ) , "not_found" );
	let days = json!( { "id": second , "days": 3 } );
	assert_eq!( code( owner.browser.send( &host , "invites.extend" , &days ) ) , "not_possible" );

	// Its time is over, and it can still be made longer.
	let ( third , link ) = invite_with( &host , &mut owner.browser , &own ).unwrap();
	host.pass( Duration::from_secs( 8 * 24 * 60 * 60 ) );
	assert_eq!( look( &link ) , "not_found" );
	owner.browser.send( &host , "invites.extend" , &json!( { "id": third , "days": 3 } ) ).unwrap();
	assert_eq!( look( &link ) , "" );

	// Whoever made it loses the role that it takes, and gets it back.
	let mut alex = Somebody::join( &host , &link , &hash );
	let more = json!( { "account": alex.account , "role": "user" } );
	let ( fourth , link ) = invite_with( &host , &mut alex.browser , &more ).unwrap();
	let role = |role: &str| json!( { "account": alex.account , "role": role } );
	owner.browser.send( &host , "members.set_role" , &role( "user" ) ).unwrap();
	assert_eq!( look( &link ) , "not_found" );
	assert_eq!( code( alex.browser.send( &host , "invites.cancel" , &id( &fourth ) ) ) , "role_too_low" );
	owner.browser.send( &host , "members.set_role" , &role( "admin" ) ).unwrap();
	assert_eq!( look( &link ) , "" );
	// An admin is not changed by an admin, and nobody changes themselves.
	assert_eq!( code( alex.browser.send( &host , "members.set_role" , &role( "user" ) ) ) , "role_too_low" );
}

/// Somebody who is signed in already gets one more account, and no other sign-in.
#[ test ]
fn an_invite_for_somebody_who_is_there() {
	let folder = TempDir::new().unwrap();
	let host = Host::open( &folder );
	let ( mut owner , hash ) = with_owner( &host );
	let home = account_of( &host , &owner.device );
	let link = invite( &host , &mut owner.browser , &home , "user" ).unwrap();
	let mut alex = Somebody::join( &host , &link , &hash );
	let accept = |alex: &mut Somebody , link: &str| {
		let mut input = account( &alex.key , &Uuid::random().to_string() , 1 );
		input[ "invite" ] = link.into();
		alex.browser.send( &host , "invites.accept" , &input )
	};
	let link = invite( &host , &mut owner.browser , &home , "user" ).unwrap();
	assert_eq!( code( accept( &mut alex , &link ) ) , "not_possible" );
	assert_eq!( host.count( PEOPLE ) , 2 );
	let looks = alex.browser.send( &host , "invites.look" , &json!( { "invite": link } ) ).unwrap();
	assert_eq!( ( &looks[ "is_there" ] , &looks[ "signed_in_as" ] ) , ( &json!( true ) , &json!( "Alex" ) ) );

	let far = host.people.add_test_instance().id;
	let link =
		host.people.invite( &host.people.instance( far ).unwrap().short_name() , Some( "viewer" ) );
	let link = link.unwrap().address;
	accept( &mut alex , invite_in( &link ) ).unwrap();
	let person = host.people.person_of( alex.device.id.parse().unwrap() ).unwrap().unwrap();
	assert_eq!( host.people.accounts_of( person ).unwrap().len() , 2 );
	assert_eq!( ( host.count( PEOPLE ) , host.count( SESSIONS ) ) , ( 2 , 2 ) );
	assert_eq!( code( accept( &mut alex , invite_in( &link ) ) ) , "not_found" );
}

/// Docs can wait for the keys of somebody who was removed, in one instance or in all of them.
#[ test ]
fn the_keys_of_somebody_who_was_removed() {
	let folder = TempDir::new().unwrap();
	let host = Host::open( &folder );
	let ( mut owner , hash ) = with_owner( &host );
	let home = account_of( &host , &owner.device );
	let link = invite( &host , &mut owner.browser , &home , "user" ).unwrap();
	let mut alex = Somebody::join( &host , &link , &hash );
	let far = host.people.add_test_instance().id;
	let short = host.people.instance( far ).unwrap().short_name();
	let link = host.people.invite( &short , NOTHING ).unwrap().address;
	let second = Uuid::random().to_string();
	let mut input = account( &alex.key , &second , 1 );
	input[ "invite" ] = invite_in( &link ).into();
	alex.browser.send( &host , "invites.accept" , &input ).unwrap();
	let remove = |id: &str| {
		let id: Uuid = id.parse().unwrap();
		let take = |tx: &WriteTx| {
			let found: Account = tx.get( ACCOUNTS , id.as_bytes() )?.unwrap();
			host.people.take_away( tx , id , found )
		};
		host.people.database.update( take ).unwrap();
	};
	let first = alex.account.clone();
	remove( &first );

	// Nobody becomes that account again.
	let link = invite( &host , &mut owner.browser , &home , "user" ).unwrap();
	let ( mut other , mut input ) = Somebody::prepare( &link , &hash );
	input[ "accounts" ] = json!( [ account( &other.key , &first , 1 ) ] );
	assert_eq!( code( other.browser.send( &host , "invites.join" , &input ) ) , "bad_input" );
	let mut input = account( &alex.key , &first , 1 );
	input[ "invite" ] = link.as_str().into();
	assert_eq!( code( alex.browser.send( &host , "invites.accept" , &input ) ) , "bad_input" );

	// A new secret takes the keys along that are only kept for docs.
	let key = SignKey::random();
	let mut list = alex.next( &[ &alex.device ] );
	list[ "sign" ] = text_of( key.public().as_bytes() ).into();
	list[ "key_number" ] = 2.into();
	let of =
		|id: &str| [ json!( { "id": id , "number": 1 , "key": SEALED } ) , account( &key , id , 2 ) ];
	let accounts = Value::from( [ of( &first ) , of( &second ) ].concat() );
	let mut input = signed( &alex.key , &list , &json!( [ alex.device.record() ] ) , &accounts );
	input[ "wrap" ] = json!( { "number": 2 , "owner": 1 , "key": SEALED } );
	assert_eq!( alex.save( &host , &input ) , "" );

	// What opens them goes with the last ones.
	remove( &second );
	let left = || ( host.count( PERSON_HOLDERS ) , host.count( PERSON_RECOVERY ) );
	host.people.forget_gone( second.parse().unwrap() ).unwrap();
	assert_eq!( left() , ( 1 , 1 ) );
	host.people.forget_gone( first.parse().unwrap() ).unwrap();
	assert_eq!( left() , ( 0 , 0 ) );
}

/// What a person says about their key.
fn person_text(
	person: &str ,
	number: u64 ,
	before: Option<&Value> ,
	key: &SignKey ,
	signer: &SignKey ,
) -> Value {
	let text = json!( {
		"person": person ,
		"number": number ,
		"previous": before.map( hash_of ) ,
		"sign": text_of( key.public().as_bytes() ) ,
	});
	let text = text.to_string();
	let signature = text_of( &signer.sign( &Statement::person_public( &text ) ) );
	json!( { "text": text , "signature": signature } )
}

/// Everybody can follow from the first key of a person to the newest, and nobody can leave one out.
#[ test ]
fn what_a_person_says_about_their_key() {
	let folder = TempDir::new().unwrap();
	let host = Host::open( &folder );
	let ( mut owner , hash ) = with_owner( &host );
	let from = account_of( &host , &owner.device );
	let link = invite( &host , &mut owner.browser , &from , "user" ).unwrap();
	let ( mut one , mut input ) = Somebody::prepare( &link , &hash );
	let other = SignKey::random();
	// Somebody else's key, or for somebody else.
	for wrong in [
		person_text( &one.person , 1 , None , &other , &other ) ,
		person_text( &from , 1 , None , &one.key , &one.key ) ,
		person_text( &one.person , 1 , None , &one.key , &other ) ,
	] {
		input[ "public_text" ] = wrong;
		assert_ne!( code( one.browser.send( &host , "invites.join" , &input ) ) , "" );
	}
	let first = person_text( &one.person , 1 , None , &one.key , &one.key );
	input[ "public_text" ] = first.clone();
	one.browser.send( &host , "invites.join" , &input ).unwrap();
	one.browser.start( &host );
	let read = one.browser.send( &host , "owner.read" , &json!( {} ) ).unwrap();
	assert_eq!( read[ "public_texts" ] , json!( [ first ] ) );
	assert_eq!( code( one.browser.send( &host , "person.publish" , &first ) ) , "" );
	assert_eq!( code( owner.browser.send( &host , "person.publish" , &first ) ) , "not_allowed" );

	// The owner knows them by it, with a signature that holds.
	let raw: [ u8; 32 ] = URL_SAFE_NO_PAD.decode( hash_of( &first ) ).unwrap().try_into().unwrap();
	let person: Uuid = one.person.parse().unwrap();
	let mut trust = json!( {
		"person": one.person , "account": from , "number": 1 , "hash": hash_of( &first ) ,
		"signature": text_of( &other.sign( &Statement::person_known( person , &raw ) ) ) ,
	});
	assert_eq!( code( owner.browser.send( &host , "people.trust" , &trust ) ) , "bad_signature" );
	assert_eq!( code( one.browser.send( &host , "people.trust" , &trust ) ) , "not_found" );
	trust[ "hash" ] = hash.as_str().into();
	assert_eq!( code( owner.browser.send( &host , "people.trust" , &trust ) ) , "changed" );

	// A new key comes with its text, signed by the one before.
	let new = SignKey::random();
	let mut list = one.next( &[ &one.device ] );
	list[ "key_number" ] = 2.into();
	list[ "sign" ] = text_of( new.public().as_bytes() ).into();
	let accounts = json!( [
		{ "id": one.account , "number": 1 , "key": SEALED } ,
		account( &new , &one.account , 2 ) ,
	]);
	let mut change = signed( &one.key , &list , &json!( [ one.device.record() ] ) , &accounts );
	change[ "wrap" ] = json!( { "number": 2 , "owner": 1 , "key": SEALED } );
	assert_eq!( one.save( &host , &change ) , "bad_input" );
	change[ "public_text" ] = person_text( &one.person , 2 , None , &new , &new );
	assert_eq!( one.save( &host , &change ) , "bad_input" );
	change[ "public_text" ] = person_text( &one.person , 2 , Some( &first ) , &new , &new );
	assert_eq!( one.save( &host , &change ) , "bad_signature" );
	change[ "public_text" ] = person_text( &one.person , 2 , Some( &first ) , &new , &one.key );
	assert_eq!( one.save( &host , &change ) , "" );
	let read = one.browser.send( &host , "owner.read" , &json!( {} ) ).unwrap();
	assert_eq!( read[ "public_texts" ] , json!( [ first , change[ "public_text" ] ] ) );
}
