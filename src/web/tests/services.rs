//! Outside services that somebody connects, with a small one that signs in as the large ones do.

use std::collections::BTreeMap;
use std::fs;
use std::io::{ Read as _ , Write as _ };
use std::net::{ TcpListener , TcpStream };
use std::os::unix::fs::PermissionsExt as _;
use std::sync::{ Arc , Mutex , MutexGuard };
use std::thread::{ self , sleep };
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::{ Value , json };
use tempfile::TempDir;

use super::line::with_key;
use super::sign_in::{ Browser , finish , link , secret_of };
use super::{ HOME , Host , Setup };
use crate::config::{ Given , Hidden , KEY , KeyService , Service , ServiceKind , SignIn };
use crate::encryption::sha256;
use crate::outside::Hosts;
use crate::store::SERVICE_COUNTS;

const MAIN: &str = include_str!( "../../../tests/browser/repo/lambdas/docs/main" );

/// What the small service knows.
#[ derive( Default ) ]
struct Known {
	/// The codes that it gave out, each with the challenge and what was allowed.
	codes: BTreeMap<String , ( String , String )> ,
	/// The one token for renewing that still works.
	renews: String ,
	/// How many tokens it has given out.
	given: usize ,
	lasts: u64 ,
	is_away: bool ,
	/// Answers only after a long time.
	is_slow: bool ,
	asked: usize ,
	revoked: Vec<String> ,
	/// What was wrong with a request.
	wrong: Vec<String> ,
}

struct Mail {
	address: String ,
	known: Arc<Mutex<Known>> ,
}

fn decoded( text: &str ) -> String {
	let mut out = Vec::new();
	let mut rest = text.bytes();
	while let Some( byte ) = rest.next() {
		out.push( match byte {
			b'%' => {
				let digits = [ rest.next().unwrap() , rest.next().unwrap() ];
				u8::from_str_radix( std::str::from_utf8( &digits ).unwrap() , 16 ).unwrap()
			}
			b'+' => b' ' ,
			byte => byte ,
		});
	}
	String::from_utf8( out ).unwrap()
}

fn fields( query: &str ) -> BTreeMap<String , String> {
	let parts = query.split( '&' ).filter_map( |part| part.split_once( '=' ) );
	parts.map( |( name , value )| ( decoded( name ) , decoded( value ) ) ).collect()
}

impl Mail {
	fn start() -> Self {
		let listener = TcpListener::bind( "127.0.0.1:0" ).unwrap();
		let address = format!( "http://{}" , listener.local_addr().unwrap() );
		let known = Arc::new( Mutex::new( Known { lasts: 3600 , ..Known::default() } ) );
		let own = Arc::clone( &known );
		thread::spawn( move || {
			for stream in listener.incoming() {
				let known = Arc::clone( &own );
				thread::spawn( move || answer( stream.unwrap() , &known ) );
			}
		});
		Self { address , known }
	}

	fn known( &self ) -> MutexGuard<'_ , Known> {
		self.known.lock().unwrap()
	}

	/// Says yes there, to all or a part of it, and gives the code.
	fn allow( &self , asked: &BTreeMap<String , String> , scope: &str ) -> String {
		let mut known = self.known();
		let code = format!( "code/{}+" , known.codes.len() );
		known.codes.insert( code.clone() , ( asked[ "code_challenge" ].clone() , scope.to_owned() ) );
		code
	}
}

fn answer( mut stream: TcpStream , known: &Mutex<Known> ) {
	let mut got = Vec::new();
	let mut part = [ 0; 4096 ];
	let ( path , body ) = loop {
		let count = stream.read( &mut part ).unwrap();
		if count == 0 {
			return;
		}
		got.extend_from_slice( &part[ ..count ] );
		let text = String::from_utf8_lossy( &got ).into_owned();
		let Some( ( head , body ) ) = text.split_once( "\r\n\r\n" ) else { continue };
		let lower = head.to_lowercase();
		let size = lower.split( "content-length: " ).nth( 1 ).and_then( |rest| rest.lines().next() );
		if body.len() >= size.map_or( 0 , |size| size.trim().parse().unwrap() ) {
			break ( head.split( ' ' ).nth( 1 ).unwrap().to_owned() , fields( body ) );
		}
	};
	{
		let mut known = known.lock().unwrap();
		known.asked += 1;
		if known.is_slow {
			drop( known );
			sleep( Duration::from_secs( 6 ) );
		}
	}
	// So that ten at once really are at once.
	sleep( Duration::from_millis( 50 ) );
	let mut known = known.lock().unwrap();
	let field = |name: &str| body.get( name ).cloned().unwrap_or_default();
	if ( field( "client_id" ) , field( "client_secret" ) ) != ( "host-id".into() , "host \"secret\"".into() )
	{
		known.wrong.push( format!( "{body:?}" ) );
	}
	let refused = ( 400 , json!( { "error": "invalid_grant" , "error_description": "<private>" } ) );
	let ( status , said ) = if path == "/revoke" {
		known.revoked.push( field( "token" ) );
		( 200 , json!( {} ) )
	} else if known.is_away {
		( 500 , json!( "sorry" ) )
	} else {
		let scope = match field( "grant_type" ).as_str() {
			// A code works once.
			"authorization_code" => {
				known.codes.remove( &field( "code" ) ).and_then( |( challenge , scope )| {
					let proof =
						URL_SAFE_NO_PAD.encode( sha256( field( "code_verifier" ).as_bytes() ) );
					let is_good = proof == challenge
						&& field( "redirect_uri" ) == format!( "{HOME}/_host/connected" );
					is_good.then_some( Some( scope ) )
				})
			}
			_ => ( field( "refresh_token" ) == known.renews ).then_some( None ) ,
		};
		match scope {
			None => {
				// As some do: whoever comes with an old one ends the new one too.
				known.renews = "ended".to_owned();
				refused
			}
			Some( scope ) => {
				known.given += 1;
				known.renews = format!( "renews-{}" , known.given );
				let mut said = json!( {
					"access_token": format!( "access-{}" , known.given ) ,
					"refresh_token": known.renews ,
					"expires_in": known.lasts ,
				});
				if let Some( scope ) = scope {
					said[ "scope" ] = scope.into();
				}
				( 200 , said )
			}
		}
	};
	let said = said.to_string();
	let head = format!(
		"HTTP/1.1 {status} x\r\nContent-Length: {}\r\nConnection: close\r\n\r\n" ,
		said.len()
	);
	let _ = stream.write_all( format!( "{head}{said}" ).as_bytes() );
}

fn repo() -> TempDir {
	let folder = TempDir::new().unwrap();
	let write = |name: &str , file: &str , text: &str| {
		let place = folder.path().join( name );
		fs::create_dir_all( &place ).unwrap();
		fs::write( place.join( file ) , text ).unwrap();
	};
	write( "pages/start" , "index.html" , "<!doctype html>" );
	let config = "collections: {c: write}\nlambdas: [lambdas/post, lambdas/plain]\n";
	write( "pages/start" , "config.yaml" , config );
	write( "pages/other" , "index.html" , "<!doctype html>" );
	write( "pages/other" , "config.yaml" , "lambdas: [lambdas/post2]\n" );
	for ( name , config ) in [
		(
			"post" ,
			"accounts: {mail: [send, read], letters: key}\nallowed_hosts: [other.example.org]\n" ,
		) ,
		( "plain" , "" ) ,
		( "post2" , "accounts: {mail: [send, read]}\n" ) ,
	] {
		let place = format!( "lambdas/{name}" );
		write( &place , "config.yaml" , &format!( "{config}timeout: 30s\n" ) );
		write( &place , "main" , MAIN );
		let main = folder.path().join( place ).join( "main" );
		fs::set_permissions( main , fs::Permissions::from_mode( 0o755 ) ).unwrap();
	}
	folder
}

fn hosts( name: &str ) -> Hosts {
	let mut hosts = Hosts::default();
	hosts.add( name ).unwrap();
	hosts
}

fn key_of( value: &str , a_day: Option<u64> ) -> Given {
	Given { values: [ ( KEY.to_owned() , Hidden::new( value.to_owned() ) ) ].into() , a_day }
}

struct Page {
	host: Host ,
	browser: Browser ,
	mail: Mail ,
	account: String ,
	_repo: TempDir ,
}

fn code( answer: &Value ) -> &str {
	answer[ "error" ][ "code" ].as_str().unwrap_or_default()
}

impl Page {
	fn open() -> Self {
		let ( mail , repo ) = ( Mail::start() , repo() );
		let sign_in = SignIn {
			address: "https://mail.example.org/go?x=1".to_owned() ,
			tokens: format!( "{}/tokens" , mail.address ) ,
			revoke: Some( format!( "{}/revoke" , mail.address ) ) ,
			client_id: "host-id".to_owned() ,
			client_secret: Hidden::new( "host \"secret\"".to_owned() ) ,
			more: vec![ ( "prompt".to_owned() , "consent".to_owned() ) ] ,
		};
		let letters = KeyService {
			get_it_at: Some( "https://letters.example.org/keys".to_owned() ) ,
			fields: vec![ ( KEY.to_owned() , String::new() ) ] ,
			own: Some( key_of( "key-of-the-host" , Some( 2 ) ) ) ,
		};
		let host = Host::start_from( Setup::WithLambdas , repo.path() , |settings| {
			for ( name , title , kind ) in [
				( "mail" , "Example Mail" , ServiceKind::SignIn( sign_in ) ) ,
				( "letters" , "Letters" , ServiceKind::Key( letters ) ) ,
			] {
				let hosts = hosts( &format!( "api.{name}.example.org" ) );
				let service = Service { title: title.to_owned() , hosts , kind };
				settings.services.insert( name.to_owned() , service );
			}
		});
		let host = finish( host );
		for slug in [ "one" , "two" ] {
			let app = format!(
				"name: {slug}\nslug: {slug}\nicon: check\npages: {{/: test/pages/start}}\n"
			);
			host.apps.add( &app ).unwrap().unwrap();
		}
		let browser = Browser::signed_in( &host );
		let mut page = Self { host , browser , mail , account: String::new() , _repo: repo };
		page.account = page.opened( &page.browser , "one" )[ "me" ][ "id" ].as_str().unwrap().to_owned();
		page
	}

	fn opened( &self , browser: &Browser , app: &str ) -> Value {
		let path = json!( { "path": format!( "/{app}" ) } );
		browser.send( &self.host , HOME , "session.open_page" , &path ).envelope()[ "result" ].take()
	}

	fn screen( &self , verb: &str , more: &Value ) -> Value {
		self.screen_of( &self.browser , &self.account , verb , more )
	}

	fn screen_of( &self , browser: &Browser , account: &str , verb: &str , more: &Value ) -> Value {
		let mut input = json!( { "account": account , "service": "mail" } );
		if verb.ends_with( "finish" ) || verb.ends_with( "list" ) {
			input = json!( {} );
		}
		input.as_object_mut().unwrap().extend( more.as_object().unwrap().clone() );
		browser.send( &self.host , HOME , verb , &input ).envelope()
	}

	fn app( &self , slug: &str ) -> String {
		self.opened( &self.browser , slug )[ "app" ][ "id" ].as_str().unwrap().to_owned()
	}

	fn page( &self , browser: &Browser , app: &str , request: &Value ) -> Value {
		let key = self.opened( browser , app )[ "key" ].as_str().unwrap().to_owned();
		let body = with_key( &request.to_string() , &key );
		browser.ask( &self.host , &[ ( "Origin" , HOME ) ] , &body ).envelope()
	}

	fn call( &self , browser: &Browser , app: &str , lambda: &str , requests: &Value ) -> Vec<Value> {
		let input =
			json!( { "lambda": lambda , "input": { "requests": requests , "say": true } } );
		let answer =
			self.page( browser , app , &json!( { "verb": "lambdas.call" , "input": input } ) );
		answer[ "result" ][ "answers" ].as_array().unwrap_or_else( || panic!( "{answer}" ) ).clone()
	}

	/// What a lambda gets that asks for a token.
	fn token( &self , app: &str ) -> Value {
		self.call( &self.browser , app , "lambdas/post" , &json!( [ ask( "token" , "mail" ) ] ) ).remove( 0 )
	}

	fn letters( &self , browser: &Browser , app: &str ) -> Value {
		self.call( browser , app , "lambdas/post" , &json!( [ ask( "key" , "letters" ) ] ) ).remove( 0 )
	}

	/// Goes to the service, and gives what the address there says.
	fn begin( &self , app: Option<&str> ) -> BTreeMap<String , String> {
		let mut more = json!( { "view": "/one/list?x=1" } );
		if let Some( app ) = app {
			more[ "app" ] = self.app( app ).into();
		}
		let answer = self.screen( "connected.begin" , &more );
		assert_eq!( code( &answer ) , "" , "{answer}" );
		let address = answer[ "result" ][ "address" ].as_str().unwrap();
		fields( address.strip_prefix( "https://mail.example.org/go?" ).unwrap() )
	}

	fn finish( &self , asked: &BTreeMap<String , String> , scope: &str ) -> Value {
		let code = self.mail.allow( asked , scope );
		self.screen( "connected.finish" , &json!( { "state": asked[ "state" ] , "code": code } ) )
	}

	fn connect( &self , app: &str ) {
		let done = self.finish( &self.begin( Some( app ) ) , "read send" );
		assert_eq!( done[ "result" ][ "is_connected" ] , true , "{done}" );
	}

	fn one( &self , service: &str ) -> Value {
		let all = self.screen( "connected.list" , &json!( {} ) );
		let all = all[ "result" ][ "items" ].as_array().unwrap_or_else( || panic!( "{all}" ) );
		all.iter().find( |one| one[ "service" ] == service ).unwrap().clone()
	}
}

fn ask( what: &str , service: &str ) -> Value {
	json!( { "verb": format!( "services.{what}" ) , "input": { "service": service } } )
}

#[ test ]
fn a_yes_a_no_and_less_than_was_asked() {
	let page = Page::open();
	let none = page.token( "one" );
	assert_eq!(
		( code( &none ) , &none[ "error" ][ "details" ] ) ,
		( "needs_connect" , &json!( { "service": "mail" , "missing": [ "read" , "send" ] } ) )
	);

	let asked = page.begin( Some( "one" ) );
	for ( name , value ) in [
		( "x" , "1" ) ,
		( "response_type" , "code" ) ,
		( "client_id" , "host-id" ) ,
		( "redirect_uri" , &format!( "{HOME}/_host/connected" ) ) ,
		( "scope" , "read send" ) ,
		( "code_challenge_method" , "S256" ) ,
		( "prompt" , "consent" ) ,
	] {
		assert_eq!( asked[ name ] , value , "{name}" );
	}

	// They say no there.
	let no = page.screen( "connected.finish" , &json!( { "state": asked[ "state" ] } ) );
	assert_eq!(
		no[ "result" ] ,
		json!( { "view": "/one/list?x=1" , "name": "Example Mail" , "is_connected": false , "missing": [] } )
	);
	assert_eq!( code( &page.token( "one" ) ) , "needs_connect" );

	// They allow a part.
	let less = page.finish( &page.begin( Some( "one" ) ) , "read" );
	assert_eq!( less[ "result" ][ "missing" ] , json!( [ "send" ] ) );
	assert_eq!( page.token( "one" )[ "error" ][ "details" ][ "missing" ] , json!( [ "send" ] ) );
	let listed =
		page.page( &page.browser , "one" , &json!( { "verb": "services.list" , "input": {} } ) );
	let mail = &listed[ "result" ][ "items" ][ 1 ];
	assert_eq!( ( &mail[ "is_connected" ] , &mail[ "missing" ] ) , ( &json!( false ) , &json!( [ "send" ] ) ) );
	assert_eq!( mail[ "hosts" ] , json!( [ "api.mail.example.org" , "other.example.org" ] ) );

	// And then all of it.
	page.connect( "one" );
	let token = page.token( "one" );
	assert_eq!( token[ "result" ][ "token" ] , "access-2" , "{token}" );
	assert!( token[ "result" ][ "ends_at" ].is_string() );

	// The other app asks again, and nobody has to go to the service for it.
	let other = page.token( "two" );
	assert_eq!( other[ "error" ][ "details" ][ "missing" ] , json!( [] ) , "{other}" );
	let two = page.app( "two" );
	assert_eq!( code( &page.screen( "connected.allow" , &json!( { "app": two } ) ) ) , "" );
	assert_eq!( page.token( "two" )[ "result" ][ "token" ] , "access-2" );

	// Taken from one app, it stays with the other. Taken away, it is gone there too.
	assert_eq!( code( &page.screen( "connected.remove" , &json!( { "app": two } ) ) ) , "" );
	assert_eq!( code( &page.token( "two" ) ) , "needs_connect" );
	assert_eq!( code( &page.token( "one" ) ) , "" );
	assert_eq!( code( &page.screen( "connected.remove" , &json!( {} ) ) ) , "" );
	assert_eq!( code( &page.token( "one" ) ) , "needs_connect" );
	assert_eq!( page.mail.known().revoked , [ "renews-2" ] );
	assert!( page.mail.known().wrong.is_empty() , "{:?}" , page.mail.known().wrong );
}

#[ test ]
fn a_state_is_good_once_here_and_now() {
	let page = Page::open();
	let other = Browser::signed_in_with( &page.host , &link( &page.host ) );
	let finish = |browser: &Browser , asked: &BTreeMap<String , String>| {
		let given = json!( { "state": asked[ "state" ] , "code": page.mail.allow( asked , "read send" ) } );
		let answer = page.screen_of( browser , "" , "connected.finish" , &given );
		code( &answer ).to_owned()
	};
	// Another browser cannot use it, and does not end it either.
	let asked = page.begin( Some( "one" ) );
	assert_eq!( finish( &other , &asked ) , "not_found" );
	assert_eq!( finish( &page.browser , &asked ) , "" );
	assert_eq!( finish( &page.browser , &asked ) , "not_found" );
	// After ten minutes it is over.
	let asked = page.begin( Some( "one" ) );
	page.host.services.end_all();
	assert_eq!( finish( &page.browser , &asked ) , "not_found" );
	// Whoever begins again has left the first one.
	let ( first , second ) = ( page.begin( Some( "one" ) ) , page.begin( Some( "one" ) ) );
	assert_eq!( finish( &page.browser , &first ) , "not_found" );
	assert_eq!( finish( &page.browser , &second ) , "" );
	// A code of another time has another proof.
	let ( one , code_of_one ) = ( page.begin( Some( "one" ) ) , page.mail.allow( &second , "read send" ) );
	let mixed = json!( { "state": one[ "state" ] , "code": code_of_one } );
	assert_eq!( code( &page.screen( "connected.finish" , &mixed ) ) , "service_failed" );

	// Nothing leads away from the host.
	for view in [
		"https://evil.example/" ,
		"//evil.example" ,
		"/\\evil.example" ,
		"evil" ,
		"javascript:x" ,
		"/a b" ,
	] {
		let more = json!( { "view": view , "app": page.app( "one" ) } );
		assert_eq!( code( &page.screen( "connected.begin" , &more ) ) , "bad_input" , "{view}" );
	}
	for view in [ "/" , &format!( "{HOME}/one" ) ] {
		let more = json!( { "view": view , "app": page.app( "one" ) } );
		assert_eq!( code( &page.screen( "connected.begin" , &more ) ) , "" , "{view}" );
	}
}

#[ test ]
fn ten_calls_renew_once() {
	let page = Page::open();
	page.mail.known().lasts = 1;
	page.connect( "one" );
	page.mail.known().lasts = 3600;
	let tokens: Vec<_> = thread::scope( |scope| {
		let calls: Vec<_> = ( 0..10 ).map( |_| scope.spawn( || page.token( "one" ) ) ).collect();
		calls.into_iter().map( |call| call.join().unwrap() ).collect()
	});
	for token in tokens {
		assert_eq!( token[ "result" ][ "token" ] , "access-2" , "{token}" );
	}
	assert_eq!( page.mail.known().given , 2 );
}

#[ test ]
fn one_that_is_away_and_one_that_is_over() {
	let page = Page::open();
	page.mail.known().lasts = 1;
	page.connect( "one" );
	page.mail.known().is_away = true;
	assert_eq!( code( &page.token( "one" ) ) , "service_failed" );
	page.mail.known().is_away = false;
	assert_eq!( code( &page.token( "one" ) ) , "" );

	page.mail.known().renews = "ended".to_owned();
	for _ in 0..3 {
		assert_eq!( code( &page.token( "one" ) ) , "needs_connect" );
	}
	assert_eq!( page.one( "mail" )[ "is_broken" ] , true );
	let told = page.browser.send( &page.host , HOME , "notices.list" , &json!( {} ) ).envelope();
	let told = told[ "result" ][ "items" ].as_array().unwrap_or_else( || panic!( "{told}" ) ).clone();
	let about: Vec<_> = told
		.iter()
		.filter( |one| one.to_string().contains( "does not take your sign-in" ) )
		.collect();
	assert_eq!( about.len() , 1 , "{told:?}" );
	page.connect( "one" );
	assert_eq!( code( &page.token( "one" ) ) , "" );
}

#[ test ]
fn the_nearest_key_counts() {
	let page = Page::open();
	let instance = page.host.people.instance_names().into_values().next().unwrap();
	let kim = page.host.people.add_test_person( instance , "Kim" );
	let kim = Browser::signed_in_with( &page.host , secret_of( &kim.address ) );
	let got = |answer: Value| {
		let result = &answer[ "result" ];
		if code( &answer ).is_empty() {
			format!(
				"{} {}" ,
				result[ "level" ].as_str().unwrap() ,
				result[ "values" ][ KEY ].as_str().unwrap()
			)
		} else {
			code( &answer ).to_owned()
		}
	};
	// Everybody together has two a day with that of the host.
	assert_eq!( got( page.letters( &page.browser , "one" ) ) , "host key-of-the-host" );
	assert_eq!( got( page.letters( &kim , "two" ) ) , "host key-of-the-host" );
	let late = page.letters( &page.browser , "one" );
	assert_eq!( got( late.clone() ) , "service_limit" );
	let wait = late[ "error" ][ "retry_after" ].as_u64().unwrap();
	assert!( ( 1..=86_400 ).contains( &wait ) , "{late}" );

	// One's own comes first, and has its own count.
	let mine = |more: Value| {
		let mut input = json!( { "service": "letters" , "app": page.app( "one" ) } );
		input.as_object_mut().unwrap().extend( more.as_object().unwrap().clone() );
		code( &page.screen( "connected.save_key" , &input ) ).to_owned()
	};
	for bad in [
		json!( {} ) ,
		json!( { "key": "" } ) ,
		json!( { "key": "a\nb" } ) ,
		json!( { "other": "x" } ) ,
		json!( { "key": 1 } ) ,
	] {
		assert_eq!( mine( json!( { "values": bad } ) ) , "bad_input" , "{bad}" );
	}
	assert_eq!( mine( json!( { "values": { "key": " my-own-key " } , "a_day": 1 } ) ) , "" );
	assert_eq!( got( page.letters( &page.browser , "one" ) ) , "own my-own-key" );
	assert_eq!( got( page.letters( &page.browser , "one" ) ) , "service_limit" );
	assert_eq!( got( page.letters( &page.browser , "two" ) ) , "needs_connect" );
	assert_eq!( got( page.letters( &kim , "one" ) ) , "service_limit" );

	// The next day it goes on.
	page.host
		.people
		.database()
		.update( |tx| {
			for ( place , mut count ) in tx.all::<Value>( SERVICE_COUNTS )? {
				count[ "day" ] = "2026-01-01".into();
				tx.put( SERVICE_COUNTS , &place , &count )?;
			}
			Ok( () )
		})
		.unwrap();
	assert_eq!( got( page.letters( &page.browser , "one" ) ) , "own my-own-key" );
	assert_eq!( got( page.letters( &kim , "one" ) ) , "host key-of-the-host" );

	// Nobody sees a key again, and nobody has that of somebody else.
	let shown = page.screen( "connected.list" , &json!( {} ) ).to_string();
	assert!( !shown.contains( "my-own-key" ) && !shown.contains( "key-of-the-host" ) , "{shown}" );
	let foreign = page.screen_of(
		&kim ,
		&page.account ,
		"connected.remove" ,
		&json!( { "service": "letters" } ) ,
	);
	assert_eq!( code( &foreign ) , "not_found" );
	assert_eq!( page.one( "letters" )[ "level" ] , "own" );
}

#[ test ]
fn only_a_lambda_that_lists_it() {
	let page = Page::open();
	page.connect( "one" );
	for ( what , service , want ) in
		[ ( "token" , "mail" , "not_allowed" ) , ( "key" , "letters" , "not_allowed" ) ]
	{
		let answers =
			page.call( &page.browser , "one" , "lambdas/plain" , &json!( [ ask( what , service ) ] ) );
		assert_eq!( code( &answers[ 0 ] ) , want );
	}
	let mixed = json!( [ ask( "key" , "mail" ) , ask( "token" , "letters" ) , ask( "token" , "none" ) ] );
	let answers = page.call( &page.browser , "one" , "lambdas/post" , &mixed );
	let codes: Vec<_> = answers.iter().map( code ).collect();
	assert_eq!( codes , [ "not_supported" , "not_supported" , "not_allowed" ] );
	for what in [ "token" , "key" ] {
		let answer = page.page( &page.browser , "one" , &ask( what , "mail" ) );
		assert_eq!( code( &answer ) , "not_allowed" , "{answer}" );
	}
}

#[ test ]
fn a_token_is_in_no_log_and_goes_with_the_account() {
	let page = Page::open();
	page.connect( "one" );
	let write = json!( { "verb": "logs.write" , "input": { "message": "It is access-1 and key-of-the-host" } } );
	let requests = json!( [ ask( "token" , "mail" ) , ask( "key" , "letters" ) , write ] );
	page.call( &page.browser , "one" , "lambdas/post" , &requests );
	let lines = format!( "{:?}" , page.host.logs.all() );
	assert!( lines.contains( "[secret]" ) , "{lines}" );
	let host = crate::log::tests::LINES.lock().unwrap().join( "\n" );
	let shown = page.screen( "connected.list" , &json!( {} ) ).to_string();
	for private in [ "access-1" , "renews-1" , "key-of-the-host" , "host \"secret\"" ] {
		for ( place , text ) in [ ( "lines" , &lines ) , ( "host" , &host ) , ( "shown" , &shown ) ] {
			assert!( !text.contains( private ) , "{private} is in {place}" );
		}
	}
	assert!(
		page.host
			.people
			.database()
			.view( |tx| tx.all::<Value>( crate::store::CONNECTED ) )
			.unwrap()
			.len() == 1
	);
	let account = page.account.parse().unwrap();
	page.host.people.database().update( |tx| crate::services::forget_account( tx , account ) ).unwrap();
	assert_eq!( code( &page.token( "one" ) ) , "needs_connect" );
}

/// A key says with which collection it calls, and that is one of another app.
#[ test ]
fn a_key_cannot_say_for_which_app_a_lambda_is() {
	let page = Page::open();
	let zed = "name: zed\nslug: zed\nicon: check\npages: {/: test/pages/other}\n";
	page.host.apps.add( zed ).unwrap().unwrap();
	page.connect( "one" );
	let input = json!( { "name": "Script" , "accounts": [ page.account ] } );
	let made = page.browser.send( &page.host , HOME , "api_keys.make" , &input ).envelope();
	let bearer = format!( "Bearer {}" , made[ "result" ][ "key" ].as_str().unwrap() );
	for more in [ json!( {} ) , json!( { "collection": "c" } ) ] {
		let mut input = json!( {
			"lambda": "test/lambdas/post2" , "input": { "requests": [ ask( "token" , "mail" ) ] } ,
		});
		input.as_object_mut().unwrap().extend( more.as_object().unwrap().clone() );
		let body = json!( { "verb": "lambdas.call" , "input": input } ).to_string();
		let headers = [ ( "Content-Type" , "application/json" ) , ( "Authorization" , &*bearer ) ];
		let answer =
			super::client::send( &page.host , "POST" , "/_host/api" , &headers , body.as_bytes() );
		let answer = answer.envelope();
		assert_eq!( code( &answer[ "result" ][ "answers" ][ 0 ] ) , "needs_connect" , "{answer}" );
	}
	// Nor does what is called back get what only the other app has.
	for ( name , is_good ) in [ ( "post" , true ) , ( "post2" , false ) ] {
		let input = json!( {
			"lambda": "test/lambdas/plain" ,
			"input": { "requests": [] } ,
			"callback": { "lambda": format!( "test/lambdas/{name}" ) } ,
		});
		let body = json!( { "verb": "lambdas.start" , "input": input } ).to_string();
		let headers = [ ( "Content-Type" , "application/json" ) , ( "Authorization" , &*bearer ) ];
		let answer =
			super::client::send( &page.host , "POST" , "/_host/api" , &headers , body.as_bytes() );
		assert_eq!( code( &answer.envelope() ).is_empty() , is_good , "{name}" );
	}
}

#[ test ]
fn a_slow_service_is_not_in_the_way() {
	let page = Page::open();
	page.mail.known().lasts = 1;
	page.connect( "one" );
	let before = page.mail.known().asked;
	( page.mail.known().is_slow , page.mail.known().is_away ) = ( true , true );
	thread::scope( |scope| {
		let calls: Vec<_> = ( 0..4 ).map( |_| scope.spawn( || page.token( "one" ) ) ).collect();
		sleep( Duration::from_secs( 2 ) );
		let start = std::time::Instant::now();
		let own = page.browser.send( &page.host , HOME , "notices.list" , &json!( {} ) ).envelope();
		assert!( own[ "error" ].is_null() , "{own}" );
		assert!( start.elapsed() < Duration::from_secs( 2 ) );
		for call in calls {
			assert_eq!( code( &call.join().unwrap() ) , "service_failed" );
		}
	});
	// All of them got what came of the one try.
	assert_eq!( page.mail.known().asked , before + 1 );
}
