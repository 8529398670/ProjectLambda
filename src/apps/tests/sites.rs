//! Apps with an address of their own.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

use super::*;
use crate::encryption::{ BoxKey , SignKey };

const TODO: &str = "https://todo.example.com";
const OWN: &str = "name: Todo\naddress: https://todo.example.com\npages: {/: test/pages/start, /reports: test/pages/reports}\n";
const NOTES: &str =
	"name: Notes\naddress: https://notes.example.org\npages: {/: test/pages/reports}\n";

/// A browser at one address.
struct Visitor<'a> {
	host: &'a Host ,
	site: Site ,
	cookie: String ,
	csrf: String ,
	/// What it signs in with.
	device: Value ,
}

impl<'a> Visitor<'a> {
	fn new( host: &'a Host , address: &str ) -> Self {
		let site = host.apps.site_at( address ).unwrap_or_else( main );
		let encoded = |bytes: &[ u8 ]| URL_SAFE_NO_PAD.encode( bytes );
		let device = json!( {
			"box": encoded( BoxKey::random().public().as_bytes() ) ,
			"sign": encoded( SignKey::random().public().as_bytes() ) ,
			"name": "Test" ,
		});
		Self { host , site , cookie: String::new() , csrf: String::new() , device }
	}

	fn send(
		&self ,
		key: Option<&str> ,
		verb: &str ,
		input: &Value ,
	) -> ( String , Result<Value , String> ) {
		self.host.send_at( self.site.clone() , ( &self.cookie , &self.csrf ) , key , verb , input )
	}

	fn shell( &self , verb: &str , input: &Value ) -> Result<Value , String> {
		self.send( None , verb , input ).1
	}

	/// Uses a pass or a link, and remembers the session if it was good.
	fn enter( &mut self , verb: &str , name: &str , secret: &str ) -> Result<Value , String> {
		let ( cookie , answer ) =
			self.send( None , verb , &json!( { name: secret , "device": self.device } ) );
		let answer = answer?;
		self.cookie = cookie;
		let me = self.shell( "session.me" , &json!( {} ) ).unwrap();
		me[ "csrf" ].as_str().unwrap().clone_into( &mut self.csrf );
		Ok( answer )
	}

	/// Asks for a pass at the host's own address.
	fn pass( &self ) -> String {
		let input = json!( { "address": self.site.address , "sign": self.device[ "sign" ] } );
		let answer = self.host.shell( "session.new_pass" , &input ).unwrap();
		answer[ "pass" ].as_str().unwrap().to_owned()
	}

	fn enter_with_pass( &mut self ) -> Value {
		let pass = self.pass();
		self.enter( "passes.use" , "pass" , &pass ).unwrap()
	}

	fn open( &self , path: &str ) -> Result<Value , String> {
		self.shell( "session.open_page" , &json!( { "path": path } ) )
	}

	fn is_in( &self ) -> bool {
		self.shell( "session.me" , &json!( {} ) ).is_ok()
	}
}

/// The secret in a link, and the address that it goes to.
fn read_link( answer: &Value ) -> ( String , String ) {
	let link = answer[ "link" ].as_str().unwrap();
	let ( address , rest ) = link.split_once( "/_host/sign-in#link=" ).unwrap();
	( address.to_owned() , rest.split_once( "&host=" ).unwrap().0.to_owned() )
}

#[ test ]
fn which_addresses_an_app_can_have() {
	let folder = TempDir::new().unwrap();
	let host = Host::open( &folder );
	host.add( OWN ).unwrap();
	for ( address , want ) in [
		( "https://lambda.example.com" , "is the host's own" ) ,
		( "https://LAMBDA.example.com" , "is the host's own" ) ,
		( "https://todo.example.com" , "is that of the app todo" ) ,
		( "https://notes.example.com/" , "must be an address" ) ,
		( "https://notes.example.com:8443" , "must be an address" ) ,
		( "http://notes.example.com" , "must be an address" ) ,
		( "http://localhost:7363" , "must be an address" ) ,
		( "notes.example.com" , "must be an address" ) ,
		( "" , "must be an address" ) ,
	] {
		let text =
			format!( "name: Notes\naddress: \"{address}\"\npages: {{/: test/pages/reports}}\n" );
		let problem = host.add( &text ).unwrap_err();
		assert!( problem.contains( want ) , "{address}: {problem}" );
	}
	host.add( &NOTES.replace( "notes.example.org" , "Notes.Example.org" ) ).unwrap();
	assert!( host.apps.site_at( "https://notes.example.org" ).is_some() );
	// The same app again is no conflict with itself.
	assert_eq!( host.add( OWN ).unwrap().address.as_deref() , Some( TODO ) );
}

#[ test ]
fn the_main_address_only_points_there() {
	let folder = TempDir::new().unwrap();
	let host = Host::open( &folder );
	host.add( OWN ).unwrap();
	for ( path , want ) in [
		( "/todo" , "https://todo.example.com/" ) ,
		( "/todo/" , "https://todo.example.com/" ) ,
		( "/todo/reports/k7" , "https://todo.example.com/reports/k7" ) ,
		( "/todo/~home/k7" , "https://todo.example.com/~home/k7" ) ,
	] {
		assert_eq!( host.open_path( path ) , Ok( json!( { "address": want } ) ) , "{path}" );
	}
	for path in [ "/todo/~nobody" , "/notes" ] {
		assert_eq!( code( host.open_path( path ) ) , "not_found" , "{path}" );
	}
	let items = host.shell( "apps.list" , &json!( {} ) ).unwrap()[ "items" ].clone();
	assert_eq!( items[ 0 ][ "address" ] , TODO );
	assert_eq!( items[ 0 ][ "accounts" ][ 0 ][ "collections" ].as_array().unwrap().len() , 2 );
}

#[ test ]
fn a_pass_lets_one_browser_in_once() {
	let folder = TempDir::new().unwrap();
	let host = Host::open( &folder );
	host.add( OWN ).unwrap();
	host.add( NOTES ).unwrap();
	let mut here = Visitor::new( &host , TODO );
	let pass = here.pass();

	// Each of these uses it up, because it was seen where it should not be.
	let mut other = Visitor::new( &host , TODO );
	assert_eq!( code( other.enter( "passes.use" , "pass" , &pass ) ) , "not_found" );
	assert_eq!( code( here.enter( "passes.use" , "pass" , &pass ) ) , "not_found" );
	let pass = here.pass();
	let mut notes = Visitor::new( &host , "https://notes.example.org" );
	notes.device = here.device.clone();
	assert_eq!( code( notes.enter( "passes.use" , "pass" , &pass ) ) , "not_found" );
	assert_eq!( code( here.enter( "passes.use" , "pass" , &pass ) ) , "not_found" );

	// A wrong secret does not.
	let pass = here.pass();
	let wrong = format!( "{}{}" , &pass[ ..pass.len() - 4 ] , "AAAA" );
	assert_eq!( code( here.enter( "passes.use" , "pass" , &wrong ) ) , "not_found" );
	let answer = here.enter( "passes.use" , "pass" , &pass ).unwrap();
	assert_eq!( answer[ "app" ] , json!( here.site.app.unwrap().to_string() ) );
	assert_eq!( code( here.enter( "passes.use" , "pass" , &pass ) ) , "not_found" );

	// Paths have no slug there, and lead to the same views.
	let page = here.open( "/reports/k7" ).unwrap();
	assert_eq!( ( &page[ "base" ] , &page[ "view" ] ) , ( &json!( "" ) , &json!( "/k7" ) ) );
	assert_eq!( here.open( "/" ).unwrap()[ "page" ] , "/" );
	assert_eq!( here.open( "/todo" ).unwrap()[ "view" ] , "/todo" );

	// For an address without an app nothing is made.
	for address in [ "https://evil.example.com" , HOME , "https://todo.example.com/" ] {
		let input = json!( { "address": address , "sign": here.device[ "sign" ] } );
		assert_eq!( code( host.shell( "session.new_pass" , &input ) ) , "not_found" , "{address}" );
	}
	// One that was made before the browser signed out is worth nothing after.
	let pass = here.pass();
	host.shell( "session.sign_out" , &json!( {} ) ).unwrap();
	assert_eq!( code( here.enter( "passes.use" , "pass" , &pass ) ) , "not_found" );
	assert!( !here.is_in() , "it ends with the one it came from" );
}

#[ test ]
fn what_a_session_of_one_app_may_do() {
	let folder = TempDir::new().unwrap();
	let host = Host::open( &folder );
	host.add( OWN ).unwrap();
	host.add( NOTES ).unwrap();
	let mut here = Visitor::new( &host , TODO );
	here.enter_with_pass();

	let mine = [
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
	let mut checked = 0;
	for verb in host.dispatcher.names() {
		let answer = code( here.shell( &verb , &json!( {} ) ) );
		let only_with_a_key = answer == "not_signed_in";
		assert_eq!(
			answer == "not_allowed" || only_with_a_key ,
			!mine.contains( &verb.as_str() ) ,
			"{verb}: {answer}"
		);
		checked += 1;
	}
	assert!( checked > 25 , "{checked}" );
	for verb in [ "app_keys.read" , "app_keys.save" , "passes.use" ] {
		assert_eq!( code( host.shell( verb , &json!( {} ) ) ) , "not_allowed" , "{verb}" );
	}

	// Its cookie is worth nothing elsewhere, and no other is worth anything here.
	let mut moved = Visitor::new( &host , "https://notes.example.org" );
	( moved.cookie , moved.csrf ) = ( here.cookie.clone() , here.csrf.clone() );
	assert!( !moved.is_in() );
	moved.site = main();
	assert!( !moved.is_in() );
	let mut home = Visitor::new( &host , TODO );
	( home.cookie , home.csrf ) = ( host.cookie.clone() , host.csrf.clone() );
	assert!( !home.is_in() );

	// Files open only at the address they are for.
	let page = here.open( "/" ).unwrap();
	let secret = page[ "files" ].as_str().unwrap().rsplit( '/' ).nth( 1 ).unwrap().to_owned();
	let opens = |site: &Site| host.apps.page_of_secret( &secret , site ).unwrap().is_some();
	assert!( opens( &here.site ) );
	assert!( !opens( &main() ) );
	assert!( !opens( &host.apps.site_at( "https://notes.example.org" ).unwrap() ) );

	// The page's key reaches what the page lists, as at the host's own address.
	let key = page[ "key" ].as_str().unwrap();
	let list = |name| here.send( Some( key ) , "docs.list" , &json!( { "collection": name } ) ).1;
	assert_eq!( code( list( "cards" ) ) , "" );
	assert_eq!( code( list( "secrets" ) ) , "not_listed" );
}

#[ test ]
fn app_keys_belong_to_one_session() {
	let folder = TempDir::new().unwrap();
	let host = Host::open( &folder );
	host.add( OWN ).unwrap();
	let mut here = Visitor::new( &host , TODO );
	let session = here.enter_with_pass()[ "session" ].clone();
	let app = json!( here.site.app.unwrap().to_string() );
	let empty = json!( { "app": app , "session": session , "app_keys": null } );
	assert_eq!( here.shell( "app_keys.read" , &json!( {} ) ) , Ok( empty.clone() ) );
	for bad in [ "" , "a b" , &"A".repeat( 100_004 ) ] {
		let saved = here.shell( "app_keys.save" , &json!( { "app_keys": bad } ) );
		assert_eq!( code( saved ) , "bad_input" );
	}
	here.shell( "app_keys.save" , &json!( { "app_keys": "c2VhbGVk" } ) ).unwrap();
	let full = here.shell( "app_keys.read" , &json!( {} ) ).unwrap();
	assert_eq!( full[ "app_keys" ] , "c2VhbGVk" );

	let mut other = Visitor::new( &host , TODO );
	other.enter_with_pass();
	assert_eq!( other.shell( "app_keys.read" , &json!( {} ) ).unwrap()[ "app_keys" ] , Value::Null );
}

#[ test ]
fn a_link_for_one_app() {
	let folder = TempDir::new().unwrap();
	let host = Host::open( &folder );
	host.add( OWN ).unwrap();
	host.add( NOTES ).unwrap();
	let id = Uuid::random().to_string();
	let input = json!( { "address": TODO , "id": id , "app_keys": "c2VhbGVk" } );
	let made = host.shell( "session.new_app_link" , &input ).unwrap();
	let ( address , link ) = read_link( &made );
	assert_eq!( address , TODO );
	assert_eq!( code( host.shell( "session.new_app_link" , &input ) ) , "bad_input" );

	// At the host's own address it only says where it belongs.
	let looked = host.shell( "links.look" , &json!( { "link": link } ) ).unwrap();
	assert_eq!( looked[ "address" ] , TODO );
	assert_eq!( code( host.shell( "links.use" , &json!( { "link": link } ) ) ) , "not_found" );
	let mut notes = Visitor::new( &host , "https://notes.example.org" );
	assert_eq!( code( notes.shell( "links.look" , &json!( { "link": link } ) ) ) , "not_found" );
	assert_eq!( code( notes.enter( "links.use" , "link" , &link ) ) , "not_found" );

	let mut here = Visitor::new( &host , TODO );
	let looked = here.shell( "links.look" , &json!( { "link": link } ) ).unwrap();
	assert_eq!( ( &looked[ "opens_docs" ] , &looked[ "address" ] ) , ( &json!( true ) , &Value::Null ) );
	let answer = here.enter( "links.use" , "link" , &link ).unwrap();
	assert_eq!( ( &answer[ "app_keys" ] , &answer[ "next" ] ) , ( &json!( "c2VhbGVk" ) , &json!( "/" ) ) );
	assert_eq!( answer.get( "owner_key" ) , None );
	assert!( here.open( "/" ).is_ok() );
	assert_eq!( code( here.enter( "links.use" , "link" , &link ) ) , "not_found" );

	// A link for everything does not work there.
	let made = host.shell( "session.new_link" , &json!( {} ) ).unwrap();
	let ( address , link ) = read_link( &made );
	assert_eq!( address , HOME );
	assert_eq!( code( here.shell( "links.look" , &json!( { "link": link } ) ) ) , "not_found" );
	assert_eq!( code( here.enter( "links.use" , "link" , &link ) ) , "not_found" );

	// It is a device by itself, and one that came with a pass is under its parent.
	let mut under = Visitor::new( &host , TODO );
	under.enter_with_pass();
	let devices = host.shell( "devices.list" , &json!( {} ) ).unwrap()[ "devices" ].clone();
	assert_eq!( devices.as_array().unwrap().len() , 2 );
	assert_eq!( ( &devices[ 0 ][ "sites" ] , &devices[ 0 ][ "site" ] ) , ( &json!( [ TODO ] ) , &Value::Null ) );
	assert_eq!( devices[ 1 ][ "site" ] , TODO );
	host.shell( "devices.end" , &json!( { "id": devices[ 1 ][ "id" ] } ) ).unwrap();
	assert!( !here.is_in() );
	assert!( under.is_in() );
}

#[ test ]
fn a_new_address_ends_what_led_to_the_old_one() {
	let folder = TempDir::new().unwrap();
	let host = Host::open( &folder );
	host.add( OWN ).unwrap();
	let mut here = Visitor::new( &host , TODO );
	here.enter_with_pass();
	let made = host.shell( "session.new_app_link" , &json!( { "address": TODO } ) ).unwrap();
	let ( link , pass ) = ( read_link( &made ).1 , here.pass() );
	host.add( OWN ).unwrap();
	assert!( here.is_in() , "nothing has changed" );

	host.add( &OWN.replace( "todo.example.com" , "tasks.example.com" ) ).unwrap();
	assert_eq!( host.apps.site_at( TODO ) , None );
	// Another app gets the old one, and then the first app gets it back.
	host.add( &NOTES.replace( "notes.example.org" , "todo.example.com" ) ).unwrap();
	for back in [ false , true ] {
		if back {
			host.add( NOTES ).unwrap();
			host.add( OWN ).unwrap();
		}
		here.site = host.apps.site_at( TODO ).unwrap();
		assert!( !here.is_in() );
		assert_eq!( code( here.enter( "links.use" , "link" , &link ) ) , "not_found" );
		assert_eq!( code( here.enter( "passes.use" , "pass" , &pass ) ) , "not_found" );
	}
	// Without an address of its own, it is at the host's.
	host.add( APP ).unwrap();
	assert_eq!( host.open_path( "/todo/k7" ).unwrap()[ "base" ] , "/todo" );
}
