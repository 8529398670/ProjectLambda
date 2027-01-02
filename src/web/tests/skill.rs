//! The skill for building apps in `skill/host-app/`. Its lists of verbs and codes are made here, and
//! what it says about settings has to have every key that the host knows, and no other.

use std::collections::{ BTreeMap , BTreeSet };
use std::fmt::Write as _;
use std::fs;
use std::path::{ Path , PathBuf };
use std::process::Command;

use regex::Regex;
use serde_json::{ Value , json };

use super::{ Host , Setup };

const FAILURES: &str = include_str!( "../../wire/failure.rs" );
const PIECE_KEYS: &str = include_str!( "../../pieces/file.rs" );
const APP_KEYS: &str = include_str!( "../../apps/file.rs" );

/// What the shell adds to the codes of the host.
const BY_SHELL: &[ &str ] = &[
	include_str!( "../../../shell/js/docs.js" ) ,
	include_str!( "../../../shell/js/files.js" ) ,
	include_str!( "../../../shell/js/shortcuts.js" ) ,
	include_str!( "../../../shell/js/transport.js" ) ,
	include_str!( "../../../shell/js/connection.js" ) ,
	include_str!( "../../../shell/js/uses.js" ) ,
	include_str!( "../../../shell/js/camera.js" ) ,
	include_str!( "../../../shell/js/place.js" ) ,
	include_str!( "../../../shell/js/awake.js" ) ,
];

/// The skill's folder. It is not in the image of the tests that run in containers.
fn skill() -> PathBuf {
	Path::new( env!( "CARGO_MANIFEST_DIR" ) ).join( "skill/host-app" )
}

fn all( pattern: &str , text: &str ) -> BTreeSet<String> {
	let pattern = Regex::new( pattern ).unwrap();
	pattern.captures_iter( text ).map( |found| found[ 1 ].to_owned() ).collect()
}

/// The verbs that a page and a lambda can use.
fn verbs() -> [ BTreeSet<String>; 2 ] {
	let host = Host::start( Setup::Pretended );
	let request = json!( { "verb": "host.describe" } ).to_string();
	let names = |answer: &Value| -> BTreeSet<String> {
		let names = answer[ "result" ][ "verbs" ].as_array().unwrap().iter();
		names.map( |name| name.as_str().unwrap().to_owned() ).collect()
	};
	let bearer = [ ( "Authorization" , "Bearer lambda-key" ) , ( "Content-Type" , "application/json" ) ];
	let lambda = host.send_as_lambda( "POST" , "/_host/api" , &bearer , request.as_bytes() ).envelope();
	// The shell answers some itself, and does others in more than one step.
	let page = include_str!( "../../../shell/js/page.js" );
	let list = page.split_once( "new Set( [" ).unwrap().1.split_once( ']' ).unwrap().0;
	let mut for_pages = all( r#""([a-z_]+\.[a-z_]+)""# , list );
	for_pages.insert( "page.go".to_owned() );
	[ for_pages , names( &lambda ) ]
}

/// The codes with their status and an example of the message.
fn codes() -> BTreeMap<String , ( String , String )> {
	let made = Regex::new( r#"(?:new|failure|failed)\(\s*([0-9]{3}) , "([a-z_]+)""# ).unwrap();
	let object =
		Regex::new( r#"new HostError\( ([0-9]{3}) , \{ code: "([a-z_]+)" , message: "([^"]+)""# )
			.unwrap();
	let text = Regex::new( r#""([A-Z][^"]+\.)""# ).unwrap();
	let mut codes = BTreeMap::new();
	let mut add = |code: &str , status: &str , message: Option<&str>| {
		let message = message.unwrap_or_default().to_owned();
		codes.entry( code.to_owned() ).or_insert_with( || ( status.to_owned() , message ) );
	};
	for part in FAILURES.split( "\n\tpub fn " ) {
		let message = text.captures( part ).map( |found| found.get( 1 ).unwrap().as_str() );
		for found in made.captures_iter( part ) {
			add( &found[ 2 ] , &found[ 1 ] , message );
		}
		if part.starts_with( "too_busy" ) {
			add( "too_busy" , "429" , message );
		}
	}
	for script in BY_SHELL {
		for line in script.lines() {
			let message = text.captures( line ).map( |found| found.get( 1 ).unwrap().as_str() );
			for found in made.captures_iter( line ) {
				add( &found[ 2 ] , &found[ 1 ] , message );
			}
			for found in object.captures_iter( line ) {
				add( &found[ 2 ] , &found[ 1 ] , Some( &found[ 3 ] ) );
			}
		}
	}
	codes
}

fn lists() -> String {
	let [ page , lambda ] = verbs();
	let mut out =
		"# Verbs and error codes\n\nMade from the host\u{2019}s code by its tests. Do not \
		change it by hand.\n\n## Verbs\n\nA page uses the functions of `host`, or `host.send( verb , \
		input )` for a verb that has none.\n\n| Verb | Page | Lambda |\n| --- | --- | --- |\n"
			.to_owned();
	for verb in page.union( &lambda ) {
		let mark = |list: &BTreeSet<String>| if list.contains( verb ) { "Yes" } else { "" };
		let line = format!( "| `{verb}` | {} | {} |" , mark( &page ) , mark( &lambda ) );
		writeln!( out , "{}" , line.replace( "|  |" , "| |" ) ).unwrap();
	}
	out.push_str(
		"\n## Error codes\n\nA lambda can give codes of its own besides these. `offline` means that there \
		was no answer at all, and `unreachable` that it did not come from the host.\n\n\
		| Code | Status | Message |\n| --- | --- | --- |\n" ,
	);
	// What stands for a name in Rust says nothing here.
	let names = Regex::new( r"\{[a-z_]+\}" ).unwrap();
	for ( code , ( status , message ) ) in codes() {
		let message = names.replace_all( &message , "\u{2026}" ).into_owned();
		writeln!( out , "| `{code}` | {status} | {message} |" ).unwrap();
	}
	out
}

#[ test ]
fn the_lists_are_those_of_the_host() {
	let file = skill().join( "references/lists.md" );
	let lists = lists();
	for name in [
		"| `docs.query` | Yes | Yes |" ,
		"| `run.save` | | Yes |" ,
		"| `page.ask` | Yes | |" ,
		"| `too_busy` | 429 |" ,
		"| `mode_not_allowed` | 403 |" ,
	] {
		assert!( lists.contains( name ) , "{name} is missing in {lists}" );
	}
	if fs::read_to_string( &file ).unwrap_or_default() != lists {
		fs::write( &file , lists ).unwrap();
		panic!( "{} was old and has been made again. Run the test once more" , file.display() );
	}
}

#[ test ]
fn every_key_is_explained() {
	let keys = fs::read_to_string( skill().join( "references/config.md" ) ).unwrap();
	let ( pieces , apps ) = keys.split_once( "## `setup/" ).unwrap();
	let not_yet = |text: &str| {
		// Only some have such a list.
		let list = text.split_once( "const NOT_YET" ).and_then( |( _ , rest )| rest.split_once( "];" ) );
		list.map_or_else( BTreeSet::new , |( list , _ )| all( r#""([a-z_]+)""# , list ) )
	};
	for ( name , code , text ) in [ ( "a piece" , PIECE_KEYS , pieces ) , ( "an app" , APP_KEYS , apps ) ] {
		let code = code.split( "#[ cfg( test ) ]" ).next().unwrap();
		let mut known = all(
			r#"top\s*\.(?:text|flag|number|size|duration|list|child|node|line)\(\s*"([a-z_]+)""# ,
			code ,
		);
		known.extend( all( r#"(?:read_look|Offline::read)\(\s*&top ,\s*"([a-z_]+)""# , code ) );
		if code.contains( "top.list( SHARED )" ) {
			known.insert( "shared".to_owned() );
		}
		let known: BTreeSet<_> = known.difference( &not_yet( code ) ).cloned().collect();
		let rows: String = text
			.lines()
			.filter( |line| line.starts_with( "| `" ) )
			.map( |line| format!( "{}\n" , line.split( " | " ).next().unwrap() ) )
			.collect();
		assert_eq!( all( "`([a-z_]+)`" , &rows ) , known , "the keys of {name}" );
	}
}

#[ test ]
fn the_example_can_be_released() {
	let example = skill().join( "example" );
	let mut out = Vec::new();
	crate::check::run( &example , false , None , &mut out ).unwrap();
	let said = String::from_utf8( out ).unwrap();
	assert!( said.contains( "with 0 warnings" ) , "{said}" );
}

/// The values are those that Standard Webhooks and GitHub have in their documentation.
#[ test ]
fn the_signatures_are_checked() {
	const TRIED: &str = r#"
time.time = lambda: 1614265330
body = b'{"test": 2432232314}'
secret = "whsec_MfKQ9r8GKYqrTwjUPD8ILPZIo2LaLaSw"
good = "v1,g0hM9SsE+OTPJTGt/tmIKtSyZlE3uFJELVlNIOLJ1OE="
headers = { "webhook-id": "msg_p5jXN8AQM9LWM0D4loKWxJek" , "webhook-timestamp": "1614265330" }
assert is_standard( secret , headers | { "webhook-signature": "v1,AAAA " + good } , body )
assert not is_standard( secret , headers | { "webhook-signature": good } , body + b" " )
assert not is_standard( secret , headers | { "webhook-signature": "\u00e9" } , body )
assert not is_standard( secret , headers , body )
time.time = lambda: 1614265330 + 301
assert not is_standard( secret , headers | { "webhook-signature": good } , body )
secret , body = "It's a Secret to Everybody" , b"Hello, World!"
good = "sha256=757107ea0eb2509fc211221cce984b8a37570b6d7586c22c46f4379c8b043e17"
assert is_github( secret , { "x-hub-signature-256": good } , body )
assert not is_github( secret , { "x-hub-signature-256": good } , body + b" " )
assert not is_github( secret , {} , body )
"#;
	let text = fs::read_to_string( skill().join( "references/lambdas.md" ) ).unwrap();
	let code = text.split_once( "```python\n" ).unwrap().1.split_once( "```" ).unwrap().0;
	let run = Command::new( "python3" ).args( [ "-I" , "-c" , &format!( "{code}{TRIED}" ) ] ).output();
	let run = run.unwrap();
	assert!( run.status.success() , "{}" , String::from_utf8_lossy( &run.stderr ) );
}
