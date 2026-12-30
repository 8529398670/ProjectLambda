//! Public sites, up to the folder that the site server reads. That server has tests of its own in
//! `crates/sites`, and `tests/sites.js` tries both together.

use std::collections::{ BTreeMap , BTreeSet };
use std::fs;
use std::os::unix::fs::PermissionsExt as _;
use std::sync::Arc;
use std::thread::sleep;
use std::time::{ Duration , Instant };

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use jiff::{ SignedDuration , Timestamp };
use serde_json::{ Value , json };
use tempfile::TempDir;

use super::backups::{ Place , save_keys };
use super::line::with_key;
use super::sign_in::{ Browser , finish };
use super::standing::put_back;
use super::{ HOME , Host , Setup };
use crate::apps::Goal;
use crate::encryption::Uuid;
use crate::sites::{ all_kept , kept_folder };
use crate::store::{ Database , SITE_MANIFESTS , SITE_UPDATES , is_in_use };

const MAIN: &str = include_str!( "../../../tests/browser/repo/lambdas/docs/main" );

fn repo() -> TempDir {
	let folder = TempDir::new().unwrap();
	let write = |name: &str , file: &str , text: &str| {
		let place = folder.path().join( name );
		fs::create_dir_all( &place ).unwrap();
		fs::write( place.join( file ) , text ).unwrap();
	};
	write( "pages/start" , "index.html" , "<!doctype html>" );
	write(
		"pages/start" ,
		"config.yaml" ,
		"lambdas: [lambdas/writer, lambdas/caller, lambdas/other]\n" ,
	);
	for ( name , config ) in
		[ ( "writer" , "" ) , ( "other" , "" ) , ( "caller" , "lambdas: [lambdas/writer]\n" ) ]
	{
		let place = format!( "lambdas/{name}" );
		write( &place , "config.yaml" , &format!( "{config}timeout: 30s\n" ) );
		write( &place , "main" , MAIN );
		let main = folder.path().join( place ).join( "main" );
		fs::set_permissions( main , fs::Permissions::from_mode( 0o755 ) ).unwrap();
	}
	folder
}

struct Blog {
	host: Host ,
	owner: Browser ,
	app: String ,
	_repo: TempDir ,
}

fn code( answer: &Value ) -> &str {
	answer[ "error" ][ "code" ].as_str().unwrap_or_default()
}

fn result( answer: &Value ) -> &Value {
	assert_eq!( code( answer ) , "" , "{answer}" );
	&answer[ "result" ]
}

const APP: &str = "name: Blog\nslug: blog\nicon: check\npages: {/: test/pages/start}\n";
const SITE: &str = "sites:\n  main:\n    address: https://blog.example.org\n    published_by: [test/lambdas/writer]\n";

impl Blog {
	fn open() -> Self {
		Self::open_with( |_| {} )
	}

	fn open_with( change: impl FnOnce( &mut crate::config::Settings ) ) -> Self {
		let repo = repo();
		let host = finish( Host::start_from( Setup::WithLambdas , repo.path() , change ) );
		host.apps.add( &format!( "{APP}{SITE}" ) ).unwrap().unwrap();
		let owner = Browser::signed_in( &host );
		let mut blog = Self { host , owner , app: String::new() , _repo: repo };
		blog.app = blog.opened()[ "app" ][ "id" ].as_str().unwrap().to_owned();
		blog
	}

	/// And the owner has said yes.
	fn allowed() -> Self {
		let blog = Self::open();
		blog.allow();
		blog
	}

	fn opened( &self ) -> Value {
		let path = json!( { "path": "/blog" } );
		self.owner.send( &self.host , HOME , "session.open_page" , &path ).envelope()[ "result" ].take()
	}

	fn screen( &self , verb: &str , more: &Value ) -> Value {
		let mut input = json!( { "app": self.app , "name": "main" } );
		if verb.ends_with( "settings" ) {
			input = json!( {} );
		}
		input.as_object_mut().unwrap().extend( more.as_object().unwrap().clone() );
		self.owner.send( &self.host , HOME , verb , &input ).envelope()
	}

	fn settings( &self ) -> Value {
		result( &self.screen( "sites.settings" , &json!( {} ) ) )[ "items" ][ 0 ].clone()
	}

	fn allow( &self ) {
		let sum = self.settings()[ "sum" ].clone();
		result( &self.screen( "sites.allow" , &json!( { "sum": sum } ) ) );
	}

	fn call( &self , lambda: &str , requests: &Value ) -> Vec<Value> {
		let input = json!( { "lambda": lambda , "input": { "requests": requests } } );
		let request = json!( { "verb": "lambdas.call" , "input": input } );
		let key = self.opened()[ "key" ].as_str().unwrap().to_owned();
		let body = with_key( &request.to_string() , &key );
		let answer = self.owner.ask( &self.host , &[ ( "Origin" , HOME ) ] , &body ).envelope();
		answer[ "result" ][ "answers" ].as_array().unwrap_or_else( || panic!( "{answer}" ) ).clone()
	}

	fn ask( &self , verb: &str , input: &Value ) -> Value {
		let verb = format!( "sites.{verb}" );
		self.call( "lambdas/writer" , &json!( [ { "verb": verb , "input": input } ] ) ).remove( 0 )
	}

	fn begin( &self ) -> String {
		self.begin_in_place_of( &[] )
	}

	fn begin_in_place_of( &self , others: &[ &str ] ) -> String {
		let made = self.ask( "begin" , &json!( { "site": "main" , "replace": others } ) );
		result( &made )[ "update" ].as_str().unwrap().to_owned()
	}

	/// Puts texts in: paths, and parts if they begin with a `!`.
	fn put( &self , update: &str , items: &[ ( &str , &str ) ] ) -> Value {
		let items = items.iter().map( |( name , text )| match name.strip_prefix( '!' ) {
			Some( part ) => json!( { "part": part , "text": text } ) ,
			None => json!( { "path": name , "text": text } ) ,
		});
		self.ask( "put" , &json!( { "update": update , "items": items.collect::<Vec<_>>() } ) )
	}

	fn publish( &self , items: &[ ( &str , &str ) ] , gone: &[ &str ] ) {
		let update = self.begin();
		if !items.is_empty() {
			result( &self.put( &update , items ) );
		}
		if !gone.is_empty() {
			result( &self.ask( "remove" , &json!( { "update": update , "paths": gone } ) ) );
		}
		result( &self.ask( "finish" , &json!( { "update": update } ) ) );
	}

	/// What the site server reads.
	fn live( &self ) -> Value {
		let folder = self.host.settings.data_dir.join( "sites/live" );
		match fs::read( folder.join( "blog.example.org.json" ) ) {
			Ok( text ) => serde_json::from_slice( &text ).unwrap() ,
			Err( _ ) => Value::Null ,
		}
	}

	/// The paths that everybody can open, with what is in them.
	fn pages( &self ) -> Vec<( String , String )> {
		let live = self.live();
		let files = live[ "files" ].as_object().unwrap();
		files.iter().map( |( path , file )| ( path.clone() , self.text_of( &file[ "file" ] ) ) ).collect()
	}

	fn text_of( &self , hash: &Value ) -> String {
		let files = self.host.settings.data_dir.join( "sites/live/files" );
		fs::read_to_string( files.join( hash.as_str().unwrap() ) ).unwrap()
	}

	fn wait( &self , what: &str , is_done: impl Fn() -> bool ) {
		let started = Instant::now();
		while !is_done() {
			assert!( started.elapsed() < Duration::from_secs( 20 ) , "{what}" );
			sleep( Duration::from_millis( 50 ) );
		}
	}
}

fn pairs( all: &[ ( &str , &str ) ] ) -> Vec<( String , String )> {
	all.iter().map( |( a , b )| ( ( *a ).to_owned() , ( *b ).to_owned() ) ).collect()
}

#[ test ]
fn nothing_is_public_before_the_owner_says_so() {
	let blog = Blog::open();
	assert_eq!( code( &blog.ask( "begin" , &json!( { "site": "main" } ) ) ) , "not_a_publisher" );
	assert_eq!( blog.live() , Value::Null );
	let shown = blog.settings();
	assert_eq!( shown[ "allowed" ] , Value::Null );
	assert_eq!( shown[ "wanted" ][ "published_by" ] , json!( [ "test/lambdas/writer" ] ) );
	let waits = blog.owner.send( &blog.host , HOME , "attention.list" , &json!( {} ) ).envelope();
	assert!( waits.to_string().contains( "site_waits" ) , "{waits}" );
	// Something else than what the screen shows cannot be allowed by mistake.
	assert_eq!( code( &blog.screen( "sites.allow" , &json!( { "sum": "other" } ) ) ) , "changed" );
	blog.allow();
	assert_eq!( blog.live()[ "files" ] , json!( {} ) );
	blog.publish( &[ ( "index.html" , "Hello" ) ] , &[] );
	assert_eq!( blog.pages() , pairs( &[ ( "index.html" , "Hello" ) ] ) );

	// Only the lambda that is listed, and not through its name for another site.
	for ( lambda , site ) in [ ( "lambdas/other" , "main" ) , ( "lambdas/writer" , "second" ) ] {
		let begin = json!( [ { "verb": "sites.begin" , "input": { "site": site } } ] );
		assert_eq!( code( &blog.call( lambda , &begin )[ 0 ] ) , "not_a_publisher" , "{lambda} {site}" );
	}
	// The page is told what can become public, also through a lambda that another one calls.
	let lambdas = blog.opened()[ "lambdas" ].as_array().unwrap().clone();
	let publishes = |name: &str| {
		let one = lambdas.iter().find( |one| one[ "name" ] == format!( "test/lambdas/{name}" ) );
		one.unwrap().get( "publishes" ).cloned()
	};
	let address = Some( json!( [ "https://blog.example.org" ] ) );
	assert_eq!( ( publishes( "writer" ) , publishes( "caller" ) ) , ( address.clone() , address ) );
	assert_eq!( publishes( "other" ) , None );
}

#[ test ]
fn all_of_an_update_or_nothing() {
	let blog = Blog::allowed();
	blog.publish( &[ ( "index.html" , "one" ) , ( "a/old.txt" , "old" ) ] , &[] );
	let before = blog.live();
	let update = blog.begin();
	result( &blog.put( &update , &[ ( "index.html" , "two" ) , ( "new.txt" , "new" ) ] ) );
	result( &blog.ask( "remove" , &json!( { "update": update , "paths": [ "a/old.txt" ] } ) ) );
	let to = json!( { "update": update , "from": "/a/old.txt" , "to": "/new.txt" } );
	result( &blog.ask( "redirect" , &to ) );
	sleep( Duration::from_millis( 2500 ) );
	assert_eq!( blog.live() , before , "it shows before it is finished" );
	let done = blog.ask( "finish" , &json!( { "update": update } ) );
	assert_eq!( result( &done )[ "version" ] , 2 );
	assert_eq!( blog.pages() , pairs( &[ ( "index.html" , "two" ) , ( "new.txt" , "new" ) ] ) );
	assert_eq!( blog.live()[ "redirects" ] , json!( { "a/old.txt": "/new.txt" } ) );

	// One that is given up, and one that nobody finishes.
	let update = blog.begin();
	result( &blog.put( &update , &[ ( "index.html" , "three" ) ] ) );
	result( &blog.ask( "cancel" , &json!( { "update": update } ) ) );
	assert_eq!( code( &blog.ask( "finish" , &json!( { "update": update } ) ) ) , "not_found" );
	let left = blog.begin();
	assert_eq!( code( &blog.ask( "begin" , &json!( { "site": "main" } ) ) ) , "update_running" );
	blog.host
		.people
		.database()
		.update( |tx| {
			let id: crate::encryption::Uuid = left.parse()?;
			let mut update: Value = tx.get( SITE_UPDATES , id.as_bytes() )?.unwrap();
			update[ "touched" ] = json!( Timestamp::now() - SignedDuration::from_mins( 16 ) );
			tx.put( SITE_UPDATES , id.as_bytes() , &update )
		})
		.unwrap();
	assert_eq!( code( &blog.put( &left , &[ ( "index.html" , "late" ) ] ) ) , "not_found" );
	blog.publish( &[ ( "index.html" , "four" ) ] , &[] );
	assert_eq!( blog.pages()[ 0 ].1 , "four" );
	// What nobody needs any more goes.
	let kept = || fs::read_dir( kept_folder( &blog.host.settings.data_dir ) ).unwrap().count();
	assert!( kept() >= 4 );
}

#[ test ]
fn one_waits_for_the_other() {
	let blog = Blog::allowed();
	let first = blog.begin();
	std::thread::scope( |scope| {
		let second = scope.spawn( || blog.ask( "begin" , &json!( { "site": "main" , "wait": 15 } ) ) );
		sleep( Duration::from_millis( 1500 ) );
		assert!( !second.is_finished() );
		result( &blog.put( &first , &[ ( "index.html" , "first" ) ] ) );
		result( &blog.ask( "finish" , &json!( { "update": first } ) ) );
		let second = second.join().unwrap();
		// It began after the first one was live, so it does not go by what was before.
		assert_eq!( result( &second )[ "live" ] , 1 );
	});
}

#[ test ]
fn what_can_be_in_a_site() {
	let blog = Blog::allowed();
	let update = blog.begin();
	for path in [ "../x" , "a/../x" , "/x" , ".well-known/x" , "_live/x" , "a%2e" , "a\\b" , "" ] {
		let said = blog.put( &update , &[ ( path , "x" ) ] );
		assert_eq!( code( &said ) , "bad_input" , "{path}" );
	}
	for to in [ "javascript:alert(1)" , "//evil.example" , "/a\r\nSet-Cookie: a=b" ] {
		let input = json!( { "update": update , "from": "/a" , "to": to } );
		assert_eq!( code( &blog.ask( "redirect" , &input ) ) , "bad_input" , "{to}" );
	}
	let data = STANDARD.encode( [ 0 , 159 , 146 , 150 ] );
	let items = json!( [
		{ "path": "a.png" , "data": data } ,
		{ "path": "tool.exe" , "text": "MZ" } ,
		{ "path": "secret-page.html" , "text": "x" , "unlisted": true } ,
	]);
	result( &blog.ask( "put" , &json!( { "update": update , "items": items } ) ) );
	let long = "text ".repeat( 1000 );
	result( &blog.put(
		&update ,
		&[ ( "page.html" , "<!--part:menu--> and <!--part:menu-->" ) , ( "long.css" , &long ) ] ,
	));
	// A part that is not there is no hole in a page.
	let refused = blog.ask( "finish" , &json!( { "update": update } ) );
	assert_eq!( code( &refused ) , "bad_input" , "{refused}" );
	assert!( refused.to_string().contains( "menu" ) );
	result( &blog.put( &update , &[ ( "!menu" , "<nav></nav>" ) ] ) );
	result( &blog.ask( "finish" , &json!( { "update": update } ) ) );

	let live = blog.live();
	let file = |path: &str| live[ "files" ][ path ].clone();
	assert_eq!( file( "a.png" )[ "kind" ] , "image/png" );
	assert_eq!( file( "tool.exe" )[ "download" ] , true );
	assert_eq!( file( "secret-page.html" )[ "unlisted" ] , true );
	assert_eq!( file( "page.html" )[ "marks" ] , json!( [ [ 0 , 16 , "menu" ] , [ 21 , 37 , "menu" ] ] ) );
	assert!( file( "long.css" )[ "zipped" ].as_u64().unwrap() < 200 );
	assert_eq!( blog.text_of( &live[ "parts" ][ "menu" ][ "file" ] ) , "<nav></nav>" );
	let policy = live[ "policy" ].as_str().unwrap();
	assert!( policy.contains( "script-src 'self';" ) && policy.contains( "frame-ancestors 'self';" ) );

	// Taking the part away while a page needs it does not go either.
	let update = blog.begin();
	result( &blog.ask( "remove" , &json!( { "update": update , "parts": [ "menu" ] } ) ) );
	assert_eq!( code( &blog.ask( "finish" , &json!( { "update": update } ) ) ) , "bad_input" );
	let listed = blog.ask( "list" , &json!( { "site": "main" , "prefix": "s" } ) );
	assert_eq!( result( &listed )[ "items" ][ 0 ][ "path" ] , "secret-page.html" );
	assert_eq!( listed[ "result" ][ "parts" ] , json!( [ "menu" ] ) );
}

#[ test ]
fn a_new_menu_is_one_file() {
	let blog = Blog::allowed();
	let update = blog.begin();
	let count = 10_000;
	for from in ( 0..count ).step_by( 500 ) {
		let items = ( from..from + 500 ).map( |at| {
			json!( { "path": format!( "post/{at}.html" ) , "text": format!( "<!--part:menu-->{at}" ) } )
		});
		let input = json!( { "update": update , "items": items.collect::<Vec<_>>() } );
		result( &blog.ask( "put" , &input ) );
	}
	result( &blog.put( &update , &[ ( "!menu" , "one" ) ] ) );
	result( &blog.ask( "finish" , &json!( { "update": update } ) ) );
	let files = blog.host.settings.data_dir.join( "sites/live/files" );
	let names = || {
		let all = fs::read_dir( &files ).unwrap();
		all.map( |one| one.unwrap().file_name() ).collect::<BTreeSet<_>>()
	};
	let ( before , tag ) = ( names() , blog.live()[ "files" ][ "post/7.html" ][ "tag" ].clone() );
	assert_eq!( before.len() , count + 1 );
	let started = Instant::now();
	blog.publish( &[ ( "!menu" , "two" ) ] , &[] );
	println!( "a new menu on {count} pages: {} ms" , started.elapsed().as_millis() );
	assert_eq!( names().difference( &before ).count() , 1 );
	assert_eq!( blog.text_of( &blog.live()[ "parts" ][ "menu" ][ "file" ] ) , "two" );
	// And browsers know that the pages are new.
	assert_ne!( blog.live()[ "files" ][ "post/7.html" ][ "tag" ] , tag );
}

#[ test ]
fn an_update_that_waits_for_its_time() {
	let blog = Blog::allowed();
	blog.publish( &[ ( "index.html" , "now" ) , ( "!foot" , "foot" ) ] , &[] );
	let finish = |update: &str , seconds: i64| {
		let at = Timestamp::now() + SignedDuration::from_secs( seconds );
		blog.ask( "finish" , &json!( { "update": update , "at": at.to_string() } ) )
	};
	let later = blog.begin();
	result( &blog.put( &later , &[ ( "index.html" , "later" ) , ( "post.html" , "Surprise" ) ] ) );
	assert_eq!( result( &finish( &later , 3600 ) )[ "version" ] , Value::Null );
	assert_eq!( blog.pages().len() , 1 );
	assert_eq!( blog.settings()[ "times" ].as_array().unwrap().len() , 1 );
	// Neither the site server's folder nor the kept files say what comes.
	for folder in [ "sites/live/files" , "sites/kept" ] {
		for one in fs::read_dir( blog.host.settings.data_dir.join( folder ) ).unwrap() {
			let bytes = fs::read( one.unwrap().path() ).unwrap();
			assert!( !bytes.windows( 8 ).any( |some| some == b"Surprise" ) );
		}
	}

	// Another one can go live meanwhile, but not with the same files.
	blog.publish( &[ ( "about.html" , "About" ) ] , &[] );
	let update = blog.begin();
	let refused = blog.put( &update , &[ ( "index.html" , "between" ) ] );
	assert_eq!( code( &refused ) , "update_waits" );
	assert_eq!( refused[ "error" ][ "details" ] , json!( { "update": later , "path": "index.html" } ) );
	result( &blog.ask( "cancel" , &json!( { "update": update } ) ) );
	// Unless it takes the place of the one that waits.
	let update = blog.begin_in_place_of( &[ &later ] );
	result( &blog.put( &update , &[ ( "index.html" , "soon" ) ] ) );
	result( &finish( &update , 2 ) );
	assert_eq!( blog.pages()[ 1 ].1 , "now" );
	blog.wait( "it does not go live" , || blog.pages()[ 1 ].1 == "soon" );
	assert_eq!( blog.pages() , pairs( &[ ( "about.html" , "About" ) , ( "index.html" , "soon" ) ] ) );
	assert_eq!( blog.settings()[ "times" ] , json!( [] ) );

	// One that does not fit any more when its time comes changes nothing, and the owner hears it.
	let update = blog.begin();
	result( &blog.put( &update , &[ ( "foot.html" , "<!--part:foot-->" ) ] ) );
	result( &finish( &update , 3 ) );
	let other = blog.begin();
	result( &blog.ask( "remove" , &json!( { "update": other , "parts": [ "foot" ] } ) ) );
	result( &blog.ask( "finish" , &json!( { "update": other } ) ) );
	blog.wait( "nobody hears it" , || blog.settings()[ "problem" ].is_string() );
	assert_eq!( blog.pages().len() , 2 );
	let waits = blog.owner.send( &blog.host , HOME , "attention.list" , &json!( {} ) ).envelope();
	assert!( waits.to_string().contains( "site_problem" ) , "{waits}" );
	blog.publish( &[ ( "x.txt" , "x" ) ] , &[] );
	assert_eq!( blog.settings()[ "problem" ] , Value::Null );
}

#[ test ]
fn back_to_a_version_from_before() {
	let blog = Blog::open_with( |settings| settings.sites.kept.versions = 3 );
	blog.allow();
	blog.publish( &[ ( "index.html" , "one" ) , ( "wrong.html" , "taken down" ) ] , &[] );
	blog.publish( &[ ( "index.html" , "two" ) ] , &[ "wrong.html" ] );
	let versions = |blog: &Blog| {
		let all = blog.screen( "sites.versions" , &json!( {} ) );
		result( &all )[ "items" ].as_array().unwrap().clone()
	};
	let all = versions( &blog );
	assert_eq!( ( all.len() , &all[ 0 ][ "is_live" ] ) , ( 2 , &json!( true ) ) );
	assert_eq!( ( &all[ 1 ][ "returns" ] , &all[ 1 ][ "paths" ] ) , ( &json!( 1 ) , &json!( [ "wrong.html" ] ) ) );
	result( &blog.screen( "sites.go_back" , &json!( { "version": 1 } ) ) );
	assert_eq!( blog.pages() , pairs( &[ ( "index.html" , "one" ) , ( "wrong.html" , "taken down" ) ] ) );

	// Whoever takes a page down can have it out of the older ones too.
	let gone = json!( { "site": "main" , "paths": [ "wrong.html" ] } );
	assert_eq!( code( &blog.ask( "forget" , &gone ) ) , "not_possible" );
	blog.publish( &[] , &[ "wrong.html" ] );
	assert!( versions( &blog ).iter().any( |one| one[ "returns" ] == 1 ) );
	let before = blog.host.people.database().view( all_kept ).unwrap().len();
	result( &blog.ask( "forget" , &gone ) );
	assert!( versions( &blog ).iter().all( |one| one[ "returns" ] != 1 ) );
	assert_eq!( blog.host.people.database().view( all_kept ).unwrap().len() , before - 1 );
	// Only so many are kept.
	assert_eq!( versions( &blog ).len() , 3 );
	assert_eq!( code( &blog.screen( "sites.go_back" , &json!( { "version": 1 } ) ) ) , "not_found" );
}

#[ test ]
fn the_file_of_the_app_decides_what_can_be() {
	let blog = Blog::allowed();
	blog.publish( &[ ( "index.html" , "one" ) ] , &[] );
	let try_to_save = |text: &str| blog.host.apps.save( text , Goal::Slug ).unwrap();
	let save = |text: &str| drop( try_to_save( text ).unwrap() );
	// A change counts once the owner has seen it.
	let framed = SITE
		.replace( "    published" , "    framed_by: [https://other.example.org]\n    published" );
	save( &format!( "{APP}{framed}" ) );
	assert!( !blog.live()[ "policy" ].as_str().unwrap().contains( "other.example.org" ) );
	blog.publish( &[ ( "index.html" , "two" ) ] , &[] );
	blog.allow();
	assert!( blog.live()[ "policy" ].as_str().unwrap().contains( "'self' https://other.example.org" ) );
	// Without it in the file, there is no site.
	save( APP );
	blog.wait( "it is still there" , || blog.live() == Value::Null );
	assert_eq!( code( &blog.ask( "begin" , &json!( { "site": "main" } ) ) ) , "not_a_publisher" );

	// Addresses that are something else already.
	for ( from , to ) in [
		( "https://blog.example.org" , HOME ) ,
		( "https://blog.example.org" , "https://blog.example.org/path" ) ,
		( "https://blog.example.org" , "http://blog.example.org" ) ,
		( "test/lambdas/writer" , "test/lambdas/none" ) ,
		( "main:" , "../main:" ) ,
	] {
		let text = format!( "{APP}{}" , SITE.replace( from , to ) );
		assert!( try_to_save( &text ).is_err() , "{text}" );
	}
}

/// The disk does not take an update, and then the site leaves the file of its app.
#[ test ]
fn one_that_is_gone_is_not_tried_again() {
	let blog = Blog::allowed();
	blog.publish( &[ ( "index.html" , "one" ) ] , &[] );
	let files = blog.host.settings.data_dir.join( "sites/live/files" );
	fs::set_permissions( &files , fs::Permissions::from_mode( 0o500 ) ).unwrap();
	let update = blog.begin();
	result( &blog.put( &update , &[ ( "index.html" , "two" ) ] ) );
	let done = blog.ask( "finish" , &json!( { "update": update } ) );
	assert_eq!( done[ "result" ][ "is_visible" ] , false );
	assert!( blog.host.sites.is_behind() );
	blog.host.apps.add( APP ).unwrap().unwrap();
	fs::set_permissions( &files , fs::Permissions::from_mode( 0o700 ) ).unwrap();
	let started = std::time::Instant::now();
	while blog.host.sites.is_behind() {
		assert!( started.elapsed() < Duration::from_secs( 30 ) );
		sleep( Duration::from_millis( 200 ) );
	}
}

/// What is live on the disk of a host.
fn live_in( data_dir: &std::path::Path ) -> Vec<String> {
	let text = fs::read( data_dir.join( "sites/live/blog.example.org.json" ) ).unwrap_or_default();
	let all: Value = serde_json::from_slice( &text ).unwrap_or_default();
	all[ "files" ].as_object().map( |all| all.keys().cloned().collect() ).unwrap_or_default()
}

fn wait_for_live( data_dir: &std::path::Path , wanted: &[ &str ] ) {
	let started = Instant::now();
	while live_in( data_dir ) != wanted {
		assert!( started.elapsed() < Duration::from_secs( 20 ) , "{:?}" , live_in( data_dir ) );
		sleep( Duration::from_millis( 50 ) );
	}
}

/// Every path that a version of a site has, each with how many have it.
fn in_versions( database: &Database ) -> BTreeMap<String , usize> {
	let all = database.view( |tx| tx.all::<Value>( SITE_MANIFESTS ) ).unwrap();
	let mut found = BTreeMap::new();
	for ( _ , manifest ) in all {
		for path in manifest[ "files" ].as_object().unwrap().keys() {
			*found.entry( path.clone() ).or_default() += 1;
		}
	}
	found
}

/// What was taken off a site after the backup does not come back, nor does an update that was cancelled.
#[ test ]
fn what_was_taken_down_stays_so_after_a_restore() {
	let blog = Blog::open_with( |settings| settings.backups.to = "drive".to_owned() );
	blog.allow();
	blog.publish(
		&[ ( "index.html" , "home" ) , ( "old.html" , "old" ) , ( "secret.html" , "taken down" ) ] ,
		&[] ,
	);
	let wait = |name: &str| {
		let id = blog.begin();
		result( &blog.put( &id , &[ ( name , "later" ) ] ) );
		let at = Timestamp::now() + SignedDuration::from_hours( 1 );
		result( &blog.ask( "finish" , &json!( { "update": id , "at": at.to_string() } ) ) );
		id
	};
	let ( stays , goes ) = ( wait( "later.html" ) , wait( "surprise.html" ) );
	let saved = save_keys( &blog.host );
	let mut place = Place::default();
	place.run( &blog.host.backups ).unwrap();

	result( &blog.ask( "cancel" , &json!( { "update": goes } ) ) );
	blog.publish( &[ ( "index.html" , "newer" ) ] , &[ "old.html" , "secret.html" ] );
	result( &blog.ask( "forget" , &json!( { "site": "main" , "paths": [ "secret.html" ] } ) ) );
	place.run( &blog.host.backups ).unwrap();

	let ground = Arc::new( TempDir::new().unwrap() );
	assert_eq!( put_back( &saved , &place , &ground ).applied.ended , 3 );
	let mut settings = blog.host.settings.clone();
	settings.data_dir = ground.path().join( "new/data" );
	settings.file = ground.path().join( "new/config/config.yaml" );
	let ( data , key ) = ( settings.data_dir.clone() , blog.host.key.clone() );
	let repo = blog._repo.path();
	let next = Host::start_in( Arc::clone( &ground ) , settings , key , Setup::WithLambdas , repo );
	wait_for_live( &data , &[ "index.html" ] );
	let database = next.people.database();
	let waiting = database.view( |tx| tx.places( SITE_UPDATES , &[] , None , 9 ) ).unwrap();
	assert_eq!( waiting , [ stays.parse::<Uuid>().unwrap().as_bytes().to_vec() ] );
	// Going back can still give the one that was only taken off, and not the one to forget.
	let kept = in_versions( database );
	assert!( kept.contains_key( "old.html" ) && !kept.contains_key( "secret.html" ) , "{kept:?}" );
}

/// The same with the copy from before an update.
#[ test ]
fn what_was_taken_down_stays_so_after_going_back() {
	let blog = Blog::allowed();
	blog.publish( &[ ( "index.html" , "home" ) , ( "secret.html" , "taken down" ) ] , &[] );
	blog.host.backups.local( Duration::from_secs( 30 ) ).unwrap();
	blog.publish( &[] , &[ "secret.html" ] );
	result( &blog.ask( "forget" , &json!( { "site": "main" , "paths": [ "secret.html" ] } ) ) );
	let Blog { mut host , owner , _repo: repo , .. } = blog;
	drop( owner );
	let folder = Arc::clone( &host.folder );
	let ( settings , key ) = ( host.settings.clone() , host.key.clone() );
	let people = Arc::downgrade( &host.people );
	host.stop();
	drop( host );
	while people.strong_count() > 0 || is_in_use( &settings.data_dir ) {
		sleep( Duration::from_millis( 20 ) );
	}
	crate::restore::local( &settings.data_dir , key.clone() ).unwrap();
	let data = settings.data_dir.clone();
	let next = Host::start_in( folder , settings , key , Setup::WithLambdas , repo.path() );
	wait_for_live( &data , &[ "index.html" ] );
	let kept = in_versions( next.people.database() );
	assert!( !kept.contains_key( "secret.html" ) , "{kept:?}" );
}

/// A page can also be gone because a redirect took its place.
#[ test ]
fn a_page_that_a_redirect_took_down_stays_so_after_a_restore() {
	let blog = Blog::open_with( |settings| settings.backups.to = "drive".to_owned() );
	blog.allow();
	blog.publish( &[ ( "index.html" , "home" ) , ( "secret.html" , "private by mistake" ) ] , &[] );
	let saved = save_keys( &blog.host );
	let mut place = Place::default();
	place.run( &blog.host.backups ).unwrap();
	let update = blog.begin();
	let to = json!( { "update": update , "from": "/secret.html" , "to": "/" } );
	result( &blog.ask( "redirect" , &to ) );
	result( &blog.ask( "finish" , &json!( { "update": update } ) ) );
	result( &blog.ask( "forget" , &json!( { "site": "main" , "paths": [ "secret.html" ] } ) ) );
	assert_eq!( blog.pages() , pairs( &[ ( "index.html" , "home" ) ] ) );
	assert!( !in_versions( blog.host.people.database() ).contains_key( "secret.html" ) );
	place.run( &blog.host.backups ).unwrap();

	let ground = Arc::new( TempDir::new().unwrap() );
	assert_eq!( put_back( &saved , &place , &ground ).applied.ended , 1 );
	let mut settings = blog.host.settings.clone();
	settings.data_dir = ground.path().join( "new/data" );
	settings.file = ground.path().join( "new/config/config.yaml" );
	let ( data , key ) = ( settings.data_dir.clone() , blog.host.key.clone() );
	let repo = blog._repo.path();
	let next = Host::start_in( Arc::clone( &ground ) , settings , key , Setup::WithLambdas , repo );
	wait_for_live( &data , &[ "index.html" ] );
	assert!( !in_versions( next.people.database() ).contains_key( "secret.html" ) );
}
