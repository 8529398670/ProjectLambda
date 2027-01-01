//! The owner's list, as the host sees it. What is sealed in it is any text here, because
//! the host cannot open it.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

use super::*;
use crate::encryption::{ BoxKey , SignKey , Statement , hash_text };
use crate::store::{ ACCOUNT_KEYS , HOLDERS , OWNER_LISTS , SET_ASIDE };

pub( super ) const SEALED: &str = "c2VhbGVk";

/// The keys of a device, a passkey or a recovery key.
pub( super ) struct Keys {
	pub( super ) id: String ,
	kind: &'static str ,
	pub( super ) seal: BoxKey ,
	pub( super ) sign: SignKey ,
}

pub( super ) fn text_of( raw: &[ u8 ] ) -> String {
	URL_SAFE_NO_PAD.encode( raw )
}

impl Keys {
	pub( super ) fn new( kind: &'static str ) -> Self {
		let id = Uuid::random().to_string();
		Self { id , kind , seal: BoxKey::random() , sign: SignKey::random() }
	}

	pub( super ) fn device( &self ) -> Value {
		json!( {
			"box": text_of( self.seal.public().as_bytes() ) ,
			"sign": text_of( self.sign.public().as_bytes() ) ,
			"name": "Test" ,
		})
	}

	/// Its line on the list.
	pub( super ) fn line( &self ) -> Value {
		json!( {
			"id": self.id ,
			"kind": self.kind ,
			"name": "Test" ,
			"box": self.seal.public().fingerprint() ,
			"sign": text_of( self.sign.public().as_bytes() ) ,
			"added": "2026-12-23T17:00:00Z" ,
		})
	}

	/// What the host tells another holder about it.
	fn public( &self ) -> Value {
		let keys = self.device();
		json!( { "id": self.id , "box": keys[ "box" ] , "sign": keys[ "sign" ] , "gone": false } )
	}

	pub( super ) fn record( &self ) -> Value {
		let mut record = self.device();
		record[ "id" ] = self.id.as_str().into();
		record[ "key" ] = SEALED.into();
		if self.kind != "device" {
			record[ "anchor" ] = SEALED.into();
		}
		record
	}
}

/// An owner's browser with everything it knows.
pub( super ) struct Owner {
	pub( super ) browser: Browser ,
	pub( super ) key: SignKey ,
	pub( super ) account: String ,
	pub( super ) device: Keys ,
	pub( super ) recovery: Keys ,
	/// The newest list.
	pub( super ) list: Value ,
}

pub( super ) fn signed( key: &SignKey , list: &Value , holders: &Value , accounts: &Value ) -> Value {
	let text = list.to_string();
	let signature = text_of( &key.sign( &Statement::owner_list( &text ) ) );
	json!( { "list": text , "signature": signature , "holders": holders , "accounts": accounts } )
}

pub( super ) fn account( key: &SignKey , id: &str , number: u64 ) -> Value {
	let keys = Keys::new( "device" ).device();
	let public = json!( {
		"account": id , "number": number , "box": keys[ "box" ] , "sign": keys[ "sign" ] ,
	});
	let public = public.to_string();
	let signature = text_of( &key.sign( &Statement::account_public( &public ) ) );
	json!( { "id": id , "number": number , "key": SEALED , "public": public , "signature": signature } )
}

/// Signs in with a link, with keys of its own.
pub( super ) fn new_browser( host: &Host , link: &Value ) -> ( Browser , Keys ) {
	let ( mut browser , mut device ) = ( Browser::default() , Keys::new( "device" ) );
	let input = json!( { "link": link[ "link" ] , "device": device.device() } );
	browser.send( host , "links.use" , &input ).unwrap();
	browser.start( host );
	let found = browser.send( host , "owner.read" , &json!( {} ) ).unwrap();
	device.id = found[ "device" ].as_str().unwrap().to_owned();
	( browser , device )
}

impl Browser {
	pub( super ) fn start( &mut self , host: &Host ) {
		let me = self.send( host , "session.me" , &json!( {} ) ).unwrap();
		self.csrf = me[ "csrf" ].as_str().unwrap().to_owned();
	}
}

impl Owner {
	/// What setup sends, before it is sent.
	fn prepare( host: &Host ) -> ( Self , Value ) {
		let ( browser , device ) = new_browser( host , &host.link() );
		let ( key , recovery ) = ( SignKey::random() , Keys::new( "recovery" ) );
		let account_id = Uuid::random().to_string();
		let list = json!( {
			"number": 1 ,
			"previous": null ,
			"key_number": 1 ,
			"sign": text_of( key.public().as_bytes() ) ,
			"holders": [ device.line() , recovery.line() ] ,
		});
		let holders = json!( [ device.record() , recovery.record() ] );
		let input = signed( &key , &list , &holders , &json!( [ account( &key , &account_id , 1 ) ] ) );
		( Self { browser , key , account: account_id , device , recovery , list } , input )
	}

	pub( super ) fn set_up( host: &Host ) -> Self {
		let ( mut owner , input ) = Self::prepare( host );
		owner.finish( host , &input ).unwrap();
		owner
	}

	fn finish( &mut self , host: &Host , owner: &Value ) -> Result<Value , Failure> {
		let input = json!( { "name": "Sam" , "instance": "Home" , "owner": owner } );
		self.browser.send( host , "setup.finish" , &input )
	}

	/// The list that comes next, with these holders.
	pub( super ) fn next( &self , holders: &[ &Keys ] ) -> Value {
		let mut list = self.list.clone();
		list[ "number" ] = ( list[ "number" ].as_u64().unwrap() + 1 ).into();
		list[ "previous" ] = hash_text( &self.list.to_string() ).into();
		list[ "holders" ] = holders.iter().map( |keys| keys.line() ).collect();
		list
	}

	/// The next list with a new owner secret, and everything that has to come with it.
	pub( super ) fn renewed(
		&self ,
		key: &SignKey ,
		holders: &[ &Keys ] ,
		records: &Value ,
	) -> ( Value , Value ) {
		let mut list = self.next( holders );
		list[ "sign" ] = text_of( key.public().as_bytes() ).into();
		list[ "key_number" ] = ( list[ "key_number" ].as_u64().unwrap() + 1 ).into();
		let old = json!( { "id": self.account , "number": 1 , "key": SEALED } );
		let accounts = json!( [ old , account( key , &self.account , 2 ) ] );
		let input = signed( &self.key , &list , records , &accounts );
		( list , input )
	}

	pub( super ) fn save( &mut self , host: &Host , input: &Value ) -> String {
		code( self.browser.send( host , "owner.save" , input ) )
	}
}

fn sign_in( browser: &mut Browser , host: &Host , holder: &Keys , device: &Keys ) -> String {
	let statement = Statement::holder_sign_in(
		&browser.handshake.unwrap_or_default() ,
		&device.seal.public() ,
		&device.sign.public() ,
	);
	let signature = text_of( &holder.sign.sign( &statement ) );
	let input =
		json!( { "holder": holder.id , "signature": signature , "device": device.device() } );
	code( browser.send( host , "holders.sign_in" , &input ) )
}

#[ test ]
fn setup_saves_the_first_list() {
	let folder = TempDir::new().unwrap();
	let host = Host::open( &folder );
	let ( mut owner , good ) = Owner::prepare( &host );
	let stranger = Keys::new( "device" );

	// Nothing of a setup is kept if its list is not right.
	let with = |change: &dyn Fn( &mut Value )| {
		let mut list = owner.list.clone();
		change( &mut list );
		signed( &owner.key , &list , &good[ "holders" ] , &good[ "accounts" ] )
	};
	let changed = |name: &str , value: Value| {
		let mut input = good.clone();
		input[ name ] = value;
		input
	};
	let bad = [
		( with( &|list| list[ "number" ] = 2.into() ) , "bad_input" ) ,
		( with( &|list| list[ "previous" ] = "x".into() ) , "bad_input" ) ,
		( with( &|list| list[ "key_number" ] = 2.into() ) , "bad_input" ) ,
		( with( &|list| list[ "more" ] = 2.into() ) , "bad_input" ) ,
		( with( &|list| list[ "holders" ] = json!( [ owner.device.line() ] ) ) , "bad_input" ) ,
		( with( &|list| list[ "holders" ][ 0 ] = owner.recovery.line() ) , "bad_input" ) ,
		( with( &|list| list[ "holders" ][ 0 ] = stranger.line() ) , "bad_input" ) ,
		( with( &|list| list[ "sign" ] = stranger.device()[ "sign" ].clone() ) , "bad_signature" ) ,
		(
			changed(
				"signature" ,
				account( &stranger.sign , &owner.account , 1 )[ "signature" ].clone() ,
			) ,
			"bad_signature" ,
		) ,
		( changed( "holders" , json!( [ owner.device.record() ] ) ) , "bad_input" ) ,
		( changed( "accounts" , json!( [] ) ) , "bad_input" ) ,
		( changed( "accounts" , json!( [ account( &owner.key , &owner.account , 2 ) ] ) ) , "bad_input" ) ,
		(
			changed( "accounts" , json!( [ account( &stranger.sign , &owner.account , 1 ) ] ) ) ,
			"bad_signature" ,
		) ,
	];
	for ( at , ( input , want ) ) in bad.iter().enumerate() {
		assert_eq!( code( owner.finish( &host , input ) ) , *want , "{at}" );
		assert_eq!(
			host.count( INSTANCES ) + host.count( OWNER_LISTS ) + host.count( HOLDERS ) ,
			0 ,
			"{at}"
		);
	}
	// A device that is not signed in.
	let mut list = owner.list.clone();
	list[ "holders" ][ 0 ] = stranger.line();
	let holders = json!( [ stranger.record() , owner.recovery.record() ] );
	let input = signed( &owner.key , &list , &holders , &good[ "accounts" ] );
	assert_eq!( code( owner.finish( &host , &input ) ) , "bad_input" );

	owner.finish( &host , &good ).unwrap();
	let found = owner.browser.send( &host , "owner.read" , &json!( { "from": 1 } ) ).unwrap();
	let want = json!( {
		"device": owner.device.id ,
		"holder": { "id": owner.device.id , "key": SEALED , "anchor": null } ,
		"holders": found[ "holders" ] ,
		"versions": [ { "text": good[ "list" ] , "signature": good[ "signature" ] } ] ,
		"accounts": [ { "id": owner.account , "number": 1 , "key": SEALED } ] ,
		"owner_texts": [] ,
		"wraps": [] ,
		"pick": null ,
		"without_keys": [] ,
	});
	assert_eq!( found , want );
	let mut public: Vec<_> = [ &owner.device , &owner.recovery ].map( Keys::public ).into();
	public.sort_by_key( |keys| keys[ "id" ].to_string() );
	assert_eq!( found[ "holders" ] , json!( public ) );
	let id: Uuid = owner.account.parse().unwrap();
	let saved: Account =
		host.people.database.view( |tx| tx.get( ACCOUNTS , id.as_bytes() ) ).unwrap().unwrap();
	assert_eq!( good[ "accounts" ][ 0 ][ "public" ] , saved.public.unwrap().text );
}

#[ test ]
fn each_list_follows_the_one_before() {
	let folder = TempDir::new().unwrap();
	let host = Host::open( &folder );
	let mut owner = Owner::set_up( &host );
	let ( passkey , stranger ) = ( Keys::new( "passkey" ) , Keys::new( "device" ) );
	let ( _ , other ) = new_browser( &host , &host.link() );
	let nothing = json!( [] );
	let next = owner.next( &[ &owner.device , &owner.recovery , &passkey ] );
	let records = json!( [ passkey.record() ] );
	let with = |name: &str , value: Value| {
		let mut list = next.clone();
		list[ name ] = value;
		signed( &owner.key , &list , &records , &nothing )
	};
	let mut other_key = passkey.record();
	other_key[ "box" ] = stranger.device()[ "box" ].clone();
	let mut no_anchor = passkey.record();
	no_anchor[ "anchor" ] = Value::Null;
	let unknown = owner.next( &[ &owner.device , &owner.recovery , &stranger ] );
	let bad = [
		( with( "number" , 3.into() ) , "bad_input" ) ,
		( with( "number" , 1.into() ) , "changed" ) ,
		( with( "previous" , hash_text( "x" ).into() ) , "bad_input" ) ,
		( with( "key_number" , 2.into() ) , "bad_input" ) ,
		( with( "sign" , stranger.device()[ "sign" ].clone() ) , "bad_input" ) ,
		( signed( &stranger.sign , &next , &records , &nothing ) , "bad_signature" ) ,
		( signed( &owner.key , &next , &nothing , &nothing ) , "bad_input" ) ,
		( signed( &owner.key , &next , &json!( [ other_key ] ) , &nothing ) , "bad_input" ) ,
		( signed( &owner.key , &next , &json!( [ no_anchor ] ) , &nothing ) , "bad_input" ) ,
		( signed( &owner.key , &unknown , &json!( [ stranger.record() ] ) , &nothing ) , "bad_input" ) ,
		(
			signed(
				&owner.key ,
				&next ,
				&records ,
				&json!( [ account( &owner.key , &owner.account , 1 ) ] ) ,
			) ,
			"bad_input" ,
		) ,
		(
			signed( &owner.key , &next , &records , &json!( [ account( &owner.key , &other.id , 1 ) ] ) ) ,
			"bad_input" ,
		) ,
	];
	for ( at , ( input , want ) ) in bad.iter().enumerate() {
		assert_eq!( owner.save( &host , input ) , *want , "{at}" );
	}
	assert_eq!( ( host.count( OWNER_LISTS ) , host.count( HOLDERS ) ) , ( 1 , 2 ) );

	// The one that comes second has to start over.
	let input = signed( &owner.key , &next , &records , &nothing );
	assert_eq!( owner.save( &host , &input ) , "" );
	assert_eq!( owner.save( &host , &input ) , "changed" );
	owner.list = next;
	let next = owner.next( &[ &owner.device , &owner.recovery , &passkey , &other ] );
	let input = signed( &owner.key , &next , &json!( [ other.record() ] ) , &nothing );
	assert_eq!( owner.save( &host , &input ) , "" );
	owner.list = next;
	assert_eq!( ( host.count( OWNER_LISTS ) , host.count( HOLDERS ) ) , ( 3 , 4 ) );
	let read = |browser: &mut Browser , from: u64| {
		let found = browser.send( &host , "owner.read" , &json!( { "from": from } ) ).unwrap();
		found[ "versions" ].as_array().unwrap().len()
	};
	assert_eq!( [ 0 , 1 , 3 , 4 ].map( |from| read( &mut owner.browser , from ) ) , [ 3 , 3 , 1 , 0 ] );
}

#[ test ]
fn a_new_owner_secret_needs_everything_again() {
	let folder = TempDir::new().unwrap();
	let host = Host::open( &folder );
	let mut owner = Owner::set_up( &host );
	let key = SignKey::random();
	let mut next = owner.next( &[ &owner.device , &owner.recovery ] );
	next[ "sign" ] = text_of( key.public().as_bytes() ).into();
	next[ "key_number" ] = 2.into();
	let holders = json!( [ owner.device.record() , owner.recovery.record() ] );
	let old = json!( { "id": owner.account , "number": 1 , "key": SEALED } );
	let accounts = json!( [ old , account( &key , &owner.account , 2 ) ] );

	let all = |signer: &SignKey , holders: &Value , accounts: &Value| {
		signed( signer , &next , holders , accounts )
	};
	let one = json!( [ owner.device.record() ] );
	let only_new = json!( [ account( &key , &owner.account , 2 ) ] );
	let bad = [
		// The new key cannot bring itself in.
		( all( &key , &holders , &accounts ) , "bad_signature" ) ,
		( all( &owner.key , &one , &accounts ) , "bad_input" ) ,
		( all( &owner.key , &holders , &only_new ) , "bad_input" ) ,
		( all( &owner.key , &holders , &json!( [ old ] ) ) , "bad_input" ) ,
		( all( &owner.key , &holders , &json!( [] ) ) , "bad_input" ) ,
	];
	for ( at , ( input , want ) ) in bad.iter().enumerate() {
		assert_eq!( owner.save( &host , input ) , *want , "{at}" );
	}
	assert_eq!( host.count( ACCOUNT_KEYS ) , 1 );
	let good = all( &owner.key , &holders , &accounts );
	assert_eq!( owner.save( &host , &good ) , "" );
	assert_eq!( host.count( ACCOUNT_KEYS ) , 2 );
}

/// Two people can become one, whose next key then has a number that neither of them had.
#[ test ]
fn the_number_of_a_key_only_goes_up() {
	let folder = TempDir::new().unwrap();
	let host = Host::open( &folder );
	let mut owner = Owner::set_up( &host );
	let key = SignKey::random();
	let holders = json!( [ owner.device.record() , owner.recovery.record() ] );
	let with = |owner: &Owner , number: u64 , of_account: u64| {
		let mut next = owner.next( &[ &owner.device , &owner.recovery ] );
		next[ "sign" ] = text_of( key.public().as_bytes() ).into();
		next[ "key_number" ] = number.into();
		let old = json!( { "id": owner.account , "number": 1 , "key": SEALED } );
		let accounts = json!( [ old , account( &key , &owner.account , of_account ) ] );
		signed( &owner.key , &next , &holders , &accounts )
	};
	for ( number , of_account ) in [ ( 0 , 1 ) , ( 1 , 2 ) , ( 7 , 8 ) , ( 7 , 0 ) ] {
		let input = with( &owner , number , of_account );
		assert_eq!( owner.save( &host , &input ) , "bad_input" , "{number} {of_account}" );
	}
	let input = with( &owner , 7 , 7 );
	assert_eq!( owner.save( &host , &input ) , "" );
	assert_eq!( host.count( ACCOUNT_KEYS ) , 2 );
}

/// Each key of an account was signed by whoever had the account then.
#[ test ]
fn an_account_can_have_had_somebody_else() {
	let folder = TempDir::new().unwrap();
	let host = Host::open( &folder );
	let [ one , other , stranger , account_id ] = [ 1 , 2 , 3 , 4 ].map( |id| Uuid( [ id; 16 ] ) );
	let keys = [ one , other , stranger ].map( |person| ( person , SignKey::random() ) );
	let lists = keys.iter().map( |( id , key )| ( Whose::Person( *id ) , vec![ key.public() ] ) ).collect();
	let wrong = || {
		let mut found = Vec::new();
		let signed = host.people.database.view( |tx| {
			let now = |_| Ok( Whose::Person( other ) );
			crate::people::signers( tx , &lists , now , |problem| found.push( problem ) )
		});
		( signed.unwrap().len() , found.len() )
	};
	let save = |number: u64 , key: &SignKey| {
		let made = account( key , &account_id.to_string() , number );
		let part = |name: &str| made[ name ].as_str().unwrap().to_owned();
		let public = SignedText { text: part( "public" ) , signature: part( "signature" ) };
		let place = crate::owner::place_of( account_id , number );
		host.people
			.database
			.update( |tx| tx.put( crate::store::ACCOUNT_PUBLIC , &place , &public ) )
			.unwrap();
	};
	save( 1 , &keys[ 0 ].1 );
	save( 5 , &keys[ 1 ].1 );
	// The host cannot just say that somebody else had it.
	assert_eq!( wrong() , ( 1 , 1 ) );

	let text = json!( {
		"kind": "person" , "from": one , "to": other , "number": 1 , "previous": null ,
		"keys": { "from": "" , "to": "" } ,
	});
	let went = json!( {
		"text": text.to_string() ,
		"signatures": [ { "account": account_id , "key_number": 1 , "signature": "" } ] ,
	});
	let place = crate::carry::went::place_of( one , 1 );
	host.people.database.update( |tx| tx.put( crate::store::WENT , &place , &went ) ).unwrap();
	assert_eq!( wrong() , ( 2 , 0 ) );
	// Somebody whom no text names had nothing to do with it.
	save( 2 , &keys[ 2 ].1 );
	assert_eq!( wrong() , ( 2 , 1 ) );
}

#[ test ]
fn a_holder_signs_in() {
	let folder = TempDir::new().unwrap();
	let host = Host::open( &folder );
	let owner = Owner::set_up( &host );
	let device = Keys::new( "device" );
	let mut browser = Browser { handshake: Some( [ 5; 32 ] ) , ..Browser::default() };

	// Not on the list, someone else's signature, or a device.
	let forged = Keys { id: owner.recovery.id.clone() , ..Keys::new( "recovery" ) };
	for holder in [ &Keys::new( "recovery" ) , &forged , &owner.device ] {
		assert_eq!( sign_in( &mut browser , &host , holder , &device ) , "not_found" );
	}
	// A signature that was made on another connection, or for other keys.
	let statement =
		Statement::holder_sign_in( &[ 5; 32 ] , &device.seal.public() , &device.sign.public() );
	let signature = text_of( &owner.recovery.sign.sign( &statement ) );
	let input = json!( { "holder": owner.recovery.id , "signature": signature , "device": device.device() } );
	let mut elsewhere = Browser { handshake: Some( [ 6; 32 ] ) , ..Browser::default() };
	assert_eq!( code( elsewhere.send( &host , "holders.sign_in" , &input ) ) , "not_found" );
	let mut for_other = input.clone();
	for_other[ "device" ] = Keys::new( "device" ).device();
	assert_eq!( code( browser.send( &host , "holders.sign_in" , &for_other ) ) , "not_found" );
	assert_eq!( code( once( &host , "holders.sign_in" , &input ) ) , "not_sealed" );

	assert_eq!( browser.send( &host , "holders.sign_in" , &input ).unwrap() , json!( { "next": "/" } ) );
	browser.start( &host );
	// It gets what is sealed for the recovery key, until it is on the list itself.
	let found = browser.send( &host , "owner.read" , &json!( {} ) ).unwrap();
	let want = json!( { "id": owner.recovery.id , "key": SEALED , "anchor": SEALED } );
	assert_eq!( found[ "holder" ] , want );
	assert_eq!( found[ "versions" ] , json!( [] ) );
	let device = Keys { id: found[ "device" ].as_str().unwrap().to_owned() , ..device };
	let next = owner.next( &[ &owner.device , &owner.recovery , &device ] );
	let input = signed( &owner.key , &next , &json!( [ device.record() ] ) , &json!( [] ) );
	assert_eq!( code( browser.send( &host , "owner.save" , &input ) ) , "" );
	let found = browser.send( &host , "owner.read" , &json!( {} ) ).unwrap();
	assert_eq!( found[ "holder" ][ "id" ] , device.id );
}

#[ test ]
fn a_link_can_carry_the_owner_secret() {
	let folder = TempDir::new().unwrap();
	let host = Host::open( &folder );
	let mut owner = Owner::set_up( &host );
	let id = Uuid::random().to_string();
	let input = json!( { "id": id , "owner_key": SEALED } );
	let made = owner.browser.send( &host , "session.new_link" , &input ).unwrap();
	let secret = secret_of( made[ "link" ].as_str().unwrap() );
	assert!( secret.starts_with( &format!( "host.{id}." ) ) );
	assert_eq!( code( owner.browser.send( &host , "session.new_link" , &input ) ) , "bad_input" );
	for half in [ json!( { "id": id } ) , json!( { "owner_key": SEALED } ) ] {
		assert_eq!( code( owner.browser.send( &host , "session.new_link" , &half ) ) , "bad_input" );
	}

	let link = json!( { "link": secret } );
	assert_eq!( once( &host , "links.look" , &link ).unwrap()[ "opens_docs" ] , true );
	let used = once( &host , "links.use" , &link ).unwrap();
	assert_eq!( used , json!( { "next": "/" , "owner_key": SEALED } ) );
	let left: Vec<( Vec<u8> , Value )> = host.people.database.view( |tx| tx.all( LINKS ) ).unwrap();
	assert!( left.iter().all( |( _ , link )| link[ "sealed" ].is_null() ) );
	assert_eq!( code( once( &host , "links.use" , &link ) ) , "not_found" );
}

#[ test ]
fn only_the_owner_has_an_owner_key() {
	let folder = TempDir::new().unwrap();
	let host = Host::open( &folder );
	let mut owner = Owner::set_up( &host );
	let other = Uuid::random();
	let alex = Person { name: "Alex".to_owned() , setup_done: true , ..Person::default() };
	host.put_person( other , &alex );
	let made = host.people.link_for( other );
	let mut browser = Browser::default();
	browser.send( &host , "links.use" , &json!( { "link": secret_of( &made.address ) } ) ).unwrap();
	browser.start( &host );
	// The device takes itself off, which needs no new secret.
	let next = owner.next( &[ &owner.recovery ] );
	let input = signed( &owner.key , &next , &json!( [] ) , &json!( [] ) );
	assert_eq!( code( browser.send( &host , "owner.save" , &input ) ) , "bad_input" );
	assert_eq!( owner.save( &host , &input ) , "" );
}

#[ test ]
fn starting_over_and_back() {
	let folder = TempDir::new().unwrap();
	let host = Host::open( &folder );
	assert!( host.people.start_over( false ).unwrap().is_err() );
	let owner = Owner::set_up( &host );
	assert!( host.people.start_over( true ).unwrap().is_err() );
	let kept = |host: &Host| {
		[ OWNER_LISTS , HOLDERS , ACCOUNT_KEYS ]
			.map( |bucket| host.people.database.view( |tx| tx.all::<Value>( bucket ) ).unwrap() )
	};
	let before = kept( &host );
	host.people.start_over( false ).unwrap().unwrap();
	let sorting = host.people.sorting().unwrap().unwrap();
	assert_eq!( ( sorting.back , host.people.opened_keys().unwrap().len() ) , ( None , 0 ) );

	// Nobody is signed in, and nothing of the old list gets in.
	let gone = owner.browser.clone().send( &host , "session.me" , &json!( {} ) );
	assert_eq!( code( gone ) , "not_signed_in" );
	let shaken = || Browser { handshake: Some( [ 5; 32 ] ) , ..Browser::default() };
	let old = sign_in( &mut shaken() , &host , &owner.recovery , &Keys::new( "device" ) );
	assert_eq!( old , "not_found" );

	// The next link leads to a new list. Its keys go on far behind the old ones.
	let ( mut browser , device ) = new_browser( &host , &host.link() );
	let me = browser.send( &host , "session.me" , &json!( {} ) ).unwrap();
	assert_eq!( me[ "starts_over" ][ "accounts" ] , json!( [ owner.account ] ) );
	let first = me[ "starts_over" ][ "key_number" ].as_u64().unwrap();
	assert_eq!( first , 1001 );
	let ( key , recovery ) = ( SignKey::random() , Keys::new( "recovery" ) );
	let list = |number: u64| {
		json!( {
			"number": 1 ,
			"previous": null ,
			"key_number": number ,
			"sign": text_of( key.public().as_bytes() ) ,
			"holders": [ device.line() , recovery.line() ] ,
		})
	};
	let holders = json!( [ device.record() , recovery.record() ] );
	let good = json!( [ account( &key , &owner.account , first ) ] );
	for ( number , accounts ) in [
		( 1 , json!( [ account( &key , &owner.account , 1 ) ] ) ) ,
		( first , json!( [] ) ) ,
		( first , json!( [ account( &key , &owner.account , first + 1 ) ] ) ) ,
	] {
		let input = signed( &key , &list( number ) , &holders , &accounts );
		assert_eq!( code( browser.send( &host , "owner.save" , &input ) ) , "bad_input" , "{number}" );
	}
	let input = signed( &key , &list( first ) , &holders , &good );
	browser.send( &host , "owner.save" , &input ).unwrap();
	let me = browser.send( &host , "session.me" , &json!( {} ) ).unwrap();
	assert_eq!( me[ "starts_over" ] , Value::Null );
	host.people.database.view( crate::owner::check_lists ).unwrap();
	assert_eq!( host.people.opened_keys().unwrap()[ 0 ].1 , first );

	// The old one comes back as it was, and the new one is kept in its place.
	let new = kept( &host );
	host.pass( DAY );
	host.people.start_over( true ).unwrap().unwrap();
	assert_eq!( kept( &host ) , before );
	assert!( host.people.sorting().unwrap().unwrap().back.is_some() );
	assert_eq!( sign_in( &mut shaken() , &host , &owner.recovery , &Keys::new( "device" ) ) , "" );
	host.people.start_over( true ).unwrap().unwrap();
	assert_eq!( kept( &host ) , new );

	// Another time leaves more room, and after a month there is no way back.
	host.people.start_over( false ).unwrap().unwrap();
	let ( mut browser , _ ) = new_browser( &host , &host.link() );
	let me = browser.send( &host , "session.me" , &json!( {} ) ).unwrap();
	assert_eq!( me[ "starts_over" ][ "key_number" ] , 2001 );
	host.pass( 31 * DAY );
	host.people.forget_other_list( ( host.people.now )() ).unwrap();
	assert!( host.people.start_over( true ).unwrap().is_err() );
}

/// The sweep can come at the moment in which the owner starts over again.
#[ test ]
fn a_list_just_set_aside_stays() {
	let folder = TempDir::new().unwrap();
	let host = Host::open( &folder );
	let _owner = Owner::set_up( &host );
	host.people.start_over( false ).unwrap().unwrap();
	host.pass( 31 * DAY );
	let now = ( host.people.now )();
	let ( held , people ) = ( Barrier::new( 2 ) , &host.people );
	thread::scope( |scope| {
		scope.spawn( || {
			// What `start_over` saves: the list that was in use, set aside now.
			people
				.database
				.update( |tx| {
					held.wait();
					thread::sleep( std::time::Duration::from_millis( 300 ) );
					let mut other: Value = tx.get( SET_ASIDE , b"other" )?.unwrap();
					other[ "at" ] = serde_json::to_value( now )?;
					tx.put( SET_ASIDE , b"other" , &other )
				})
				.unwrap();
		});
		held.wait();
		people.forget_other_list( now ).unwrap();
	});
	let left: Option<Value> = people.database.view( |tx| tx.get( SET_ASIDE , b"other" ) ).unwrap();
	assert!( left.is_some() , "the list that was just set aside is gone" );
}
