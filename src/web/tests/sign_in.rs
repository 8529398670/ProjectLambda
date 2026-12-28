use std::sync::{ Arc , OnceLock };

use regex::Regex;
use serde_json::{ Value , json };

use super::client::Answer;
use super::line::{ Line , new_device , opening };
use super::{ HOME , Host , Setup };
use crate::encryption::SignKey;
use crate::log::tests::LINES;
use crate::web::api::write_cookie;
use crate::wire::Cookie;

#[ derive( Clone , Default ) ]
pub struct Browser {
	pub cookie: String ,
	pub csrf: String ,
	device: Option<Arc<SignKey>> ,
	/// Its connection, once it has one.
	line: OnceLock<Arc<Line>> ,
}

impl Browser {
	pub fn send( &self , host: &Host , origin: &str , verb: &str , input: &Value ) -> Answer {
		let body = json!( { "verb": verb , "input": input , "csrf": self.csrf } ).to_string();
		self.ask( host , &[ ( "Origin" , origin ) ] , &body )
	}

	/// Sends the text of a request on the browser's connection.
	pub fn ask( &self , host: &Host , headers: &[ ( &str , &str ) ] , body: &str ) -> Answer {
		let cookie = self.cookie_header();
		let line = self
			.line
			.get_or_init( || Arc::new( Line::open( host , &cookie , self.device.as_deref() ) ) );
		let mut all = vec![ ( "User-Agent" , "test browser" ) , ( "Cookie" , &*cookie ) ];
		all.extend( headers );
		line.ask( host , &all , body )
	}

	/// The same one, before it has a connection.
	pub fn without_line( &self ) -> Self {
		Self { line: OnceLock::new() , ..self.clone() }
	}

	pub fn cookie_header( &self ) -> String {
		if self.cookie.is_empty() {
			return String::new();
		}
		format!( "other=1; __Host-lambda={}" , self.cookie )
	}

	pub fn device( &self ) -> &SignKey {
		self.device.as_deref().unwrap()
	}

	pub fn signed_in( host: &Host ) -> Self {
		Self::signed_in_with( host , &link( host ) )
	}

	pub fn signed_in_with( host: &Host , link: &str ) -> Self {
		let ( device , told ) = new_device();
		let input = json!( { "link": link , "device": told } );
		let answer = Self::default().send( host , HOME , "links.use" , &input );
		let cookie = given_cookie( &answer ).unwrap();
		let mut browser = Self { cookie , device: Some( device ) , ..Self::default() };
		let me = browser.send( host , HOME , "session.me" , &json!( {} ) ).envelope();
		me[ "result" ][ "csrf" ].as_str().unwrap().clone_into( &mut browser.csrf );
		browser
	}
}

/// The cookie, if the header is right in every part.
fn given_cookie( answer: &Answer ) -> Option<String> {
	let shape = r"^__Host-lambda=(host\.[0-9a-f-]{36}\.[A-Za-z0-9_-]{43}); Path=/; Secure; HttpOnly; SameSite=Lax; Max-Age=34560000$";
	let found = Regex::new( shape ).unwrap().captures( answer.header( "Set-Cookie" ) )?[ 1 ].to_owned();
	Some( found )
}

pub fn link( host: &Host ) -> String {
	secret_of( &host.people.owner_link().unwrap().address ).to_owned()
}

pub fn secret_of( address: &str ) -> &str {
	address.split_once( "#link=" ).unwrap().1.split_once( "&host=" ).unwrap().0
}

pub fn set_up() -> Host {
	finish( Host::start( Setup::New ) )
}

pub fn finish( host: Host ) -> Host {
	let input = json!( { "name": "Sam" , "instance": "Home" } );
	let answer = Browser::signed_in( &host ).send( &host , HOME , "setup.finish" , &input );
	assert_eq!( answer.code() , "" );
	host
}

/// As `set_up`, and with the app of the browser tests at /test. The host can read its
/// collections.
pub fn with_app() -> Host {
	with_app_and( |_| {} )
}

/// The same with other settings.
pub fn with_app_and( change: impl FnOnce( &mut crate::config::Settings ) ) -> Host {
	let host = finish( Host::start_with( Setup::WithLambdas , change ) );
	let id = *host.people.instance_names().values().next().unwrap();
	let instance = host.people.instance( id ).unwrap();
	for name in [ "cards" , "notes" , "reports" ] {
		let text = format!( "name: {name}\nnew_docs: {{encryption: host-readable}}\n" );
		instance.collections.add( &text , &instance.database ).unwrap();
	}
	let app = include_str!( "../../../tests/browser/app.yaml" );
	host.apps.add( app ).unwrap().unwrap();
	host
}

#[ test ]
fn cookies_come_and_go() {
	let host = set_up();
	let nobody = Browser::default();
	let link = json!( { "link": link( &host ) } );
	let looked = nobody.send( &host , HOME , "links.look" , &link );
	assert_eq!( ( looked.status , looked.header( "Set-Cookie" ) ) , ( 200 , "" ) );
	assert!( given_cookie( &nobody.send( &host , HOME , "links.use" , &link ) ).is_some() );
	let again = nobody.send( &host , HOME , "links.use" , &link );
	assert_eq!( ( again.code().as_str() , again.header( "Set-Cookie" ) ) , ( "not_found" , "" ) );

	let owner = Browser::signed_in( &host );
	let out = owner.send( &host , HOME , "session.sign_out" , &json!( {} ) );
	let removed = "__Host-lambda=; Path=/; Secure; HttpOnly; SameSite=Lax; Max-Age=0";
	assert_eq!( ( out.status , out.header( "Set-Cookie" ) ) , ( 200 , removed ) );
	assert_eq!(
		owner.without_line().send( &host , HOME , "session.me" , &json!( {} ) ).code() ,
		"not_signed_in"
	);

	let development = "lambda=a.b.c; Path=/; HttpOnly; SameSite=Lax; Max-Age=34560000";
	let cookie = |stays| Cookie { value: "a.b.c".to_owned() , stays };
	assert_eq!( write_cookie( false , &cookie( true ) ) , development );
	// On a shared computer it goes with the browser.
	let shared = "lambda=a.b.c; Path=/; HttpOnly; SameSite=Lax";
	assert_eq!( write_cookie( false , &cookie( false ) ) , shared );
}

#[ test ]
fn every_cookie_verb_needs_the_origin_and_the_token() {
	let ( ready , fresh ) = ( with_app() , Host::start( Setup::New ) );
	let ( owner , first ) = ( Browser::signed_in( &ready ) , Browser::signed_in( &fresh ) );
	let input = json!( { "name": "Sam" , "instance": "Home" , "path": "/test" } );
	for ( host , browser , other , verb , changes ) in [
		( &ready , &owner , &first , "session.me" , false ) ,
		( &ready , &owner , &first , "session.new_link" , true ) ,
		( &ready , &owner , &first , "session.open_page" , false ) ,
		( &ready , &owner , &first , "apps.list" , false ) ,
		( &ready , &owner , &first , "owner.read" , false ) ,
		( &ready , &owner , &first , "owner.save" , true ) ,
		( &ready , &owner , &first , "session.sign_out" , true ) ,
		( &fresh , &first , &owner , "setup.finish" , true ) ,
	] {
		let near = [ "http://lambda.example.com" , "https://lambda.example.com.example.com" ];
		for origin in [ "" , "null" , "https://example.com" , near[ 0 ] , near[ 1 ] ] {
			let code = browser.send( host , origin , verb , &input ).code();
			assert_eq!( code , "wrong_origin" , "{verb} from {origin}" );
		}
		for token in [ "" , "wrong" , &other.csrf , &format!( "{}a" , browser.csrf ) ] {
			let wrong = Browser { csrf: token.to_owned() , ..browser.clone() };
			let want = if changes { "bad_csrf" } else { "" };
			assert_eq!( wrong.send( host , HOME , verb , &input ).code() , want , "{verb} with {token}" );
		}
	}
}

#[ test ]
fn tries_at_links() {
	let host = set_up();
	let owner = Browser::signed_in( &host );
	let wrong = || owner.send( &host , HOME , "links.look" , &json!( { "link": "wrong" } ) );
	// Signing in above has used up two of the 60.
	for _ in 0..58 {
		assert_eq!( wrong().code() , "not_found" );
	}
	let refused = wrong();
	assert_eq!( refused.code() , "too_many_requests" );
	assert!( refused.envelope()[ "error" ][ "retry_after" ].is_number() );
	assert_eq!( owner.send( &host , HOME , "session.me" , &json!( {} ) ).code() , "" );
}

#[ test ]
fn no_link_cookie_or_name_in_the_log() {
	let host = set_up();
	let link = link( &host );
	Browser::default().send( &host , HOME , "links.look" , &json!( { "link": link } ) );
	let owner = Browser::signed_in( &host );
	let made = owner.send( &host , HOME , "session.new_link" , &json!( {} ) ).envelope();
	let made = made[ "result" ][ "link" ].as_str().unwrap();
	assert!( made.starts_with( "https://lambda.example.com/_host/sign-in#link=host." ) );
	let secret = secret_of( made );
	let lines = LINES.lock().unwrap();
	for private in [ &link , &owner.cookie , &owner.csrf , secret , "Sam" , "test browser" , "#link" ] {
		assert!( !lines.iter().any( |line| line.contains( private ) ) , "the log has {private}" );
	}
	assert!( lines.iter().any( |line| line.contains( " session.new_link 200 " ) ) );
}

/// What the host says to a browser that opens a connection with a signature of `device`.
fn opened( host: &Host , cookie: &str , device: &SignKey ) -> Value {
	let line = Line::connect( host );
	let input = json!( { "signature": line.sign( device ) } );
	line.ask( host , &[ ( "Cookie" , cookie ) ] , &opening( &input ) ).envelope()
}

#[ test ]
fn only_a_removed_browser_hears_of_it() {
	let host = set_up();
	let ( owner , phone , left ) =
		( Browser::signed_in( &host ) , Browser::signed_in( &host ) , Browser::signed_in( &host ) );
	let is_told = |cookie: &Browser , device: &Browser| {
		let envelope = opened( &host , &cookie.cookie_header() , device.device() );
		envelope[ "result" ][ "removed" ] == json!( true )
	};
	assert!( !is_told( &phone , &phone ) );
	// Whoever signs out by themself was not removed.
	left.send( &host , HOME , "session.sign_out" , &json!( {} ) );
	assert!( !is_told( &left , &left ) );
	let ended = owner.send( &host , HOME , "devices.end" , &json!( { "others": true } ) );
	assert_eq!( ended.code() , "" );
	for _ in 0..2 {
		assert!( is_told( &phone , &phone ) );
	}
	// The cookie alone is not enough, and neither is the key.
	assert!( !is_told( &phone , &owner ) );
	assert!( !is_told( &Browser::default() , &phone ) );
	assert!( !is_told( &owner , &owner ) );
}

#[ test ]
fn a_shared_computer_keeps_no_cookie() {
	let host = set_up();
	let sign_in = |shared: &Value| {
		let ( device , mut told ) = new_device();
		told[ "shared" ] = shared.clone();
		let input = json!( { "link": link( &host ) , "device": told } );
		( Browser::default().send( &host , HOME , "links.use" , &input ) , device )
	};
	let ( answer , _ ) = sign_in( &json!( true ) );
	assert!( answer.header( "Set-Cookie" ).ends_with( "; SameSite=Lax" ) );
	let ( answer , _ ) = sign_in( &json!( false ) );
	assert!( given_cookie( &answer ).is_some() );
	assert_eq!( sign_in( &json!( "yes" ) ).0.code() , "bad_input" );
}
