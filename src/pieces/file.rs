//! The `config.yaml` in the folder of a page or a lambda.

use std::collections::{ BTreeMap , BTreeSet };
use std::time::Duration;

use super::PieceKind;
use crate::config::reader::Reader;
use crate::config::units::{ DAY , GB , MB };
use crate::names;
use crate::outside::Hosts;
use crate::wire::Access;
use crate::yaml::{ self , Problem };

/// Every setting of a page or a lambda that this host does not have yet. Whoever
/// wrote one counts on it, so it is a mistake and not a warning.
const NOT_YET: [ &str; 18 ] = [
	"shared" ,
	"browser" ,
	"wasm" ,
	"alias" ,
	"pin" ,
	"accounts" ,
	"jobs_only" ,
	"undo" ,
	"max_run" ,
	"runner" ,
	"runs_on" ,
	"computer" ,
	"wait_for_computer" ,
	"input" ,
	"output" ,
	"health" ,
	"rebuild" ,
	"keep_results" ,
];

/// The longest a call may take. Cloudflare waits only a little longer.
pub( crate ) const LONGEST_CALL: Duration = Duration::from_secs( 100 );

/// What a page or a lambda says about itself.
#[ derive( Debug , PartialEq , Eq ) ]
pub( super ) struct Declared {
	pub collections: BTreeMap<String , Access> ,
	/// By their full names.
	pub lambdas: BTreeSet<String> ,
	/// The other sites it can reach.
	pub allowed_hosts: Hosts ,
	/// The names of the secrets that a lambda uses.
	pub secrets: BTreeSet<String> ,
	/// How many times a call that failed runs again.
	pub retries: u32 ,
	pub timeout: Duration ,
	/// How long what it wrote to the logs is kept.
	pub keep_logs: Duration ,
	pub needs: Needs ,
}

/// What a lambda says about its sandboxes.
#[ derive( Clone , Copy , Debug , PartialEq , Eq ) ]
pub struct Needs {
	/// Whether a sandbox takes one call after the other.
	pub is_warm: bool ,
	/// In bytes, if it is not the usual amount.
	pub memory: Option<u64> ,
	/// Whole processors, if it is not the usual number.
	pub cpu: Option<u8> ,
	/// The size of the folder `/scratch`, in bytes. 0 is for none.
	pub scratch: u64 ,
	pub ready: Ready ,
}

/// Whether some of a lambda's sandboxes are started before they are needed.
#[ derive( Clone , Copy , Debug , Default , PartialEq , Eq ) ]
pub enum Ready {
	/// As the calls so far say.
	#[ default ]
	Auto ,
	/// At least one.
	Always ,
	Never ,
}

impl Default for Needs {
	fn default() -> Self {
		Self { is_warm: false , memory: None , cpu: None , scratch: 0 , ready: Ready::Auto }
	}
}

/// Reads the file, and gives the warnings about it too. `repo` is the one it is in,
/// for the short names of lambdas.
///
/// # Errors
///
/// With everything that is wrong in the file.
pub( super ) fn parse(
	text: &str ,
	kind: PieceKind ,
	repo: &str ,
) -> Result<( Declared , Vec<Problem> ) , Vec<Problem>> {
	let node = yaml::parse( text ).map_err( |problem| vec![ problem ] )?;
	let reader = Reader::default();
	let top = reader.open( "" , Some( &node ) );
	for ( key , _ ) in top.keys() {
		if NOT_YET.contains( &key ) {
			top.wrong( key , "is not supported yet" );
		}
	}

	let section = top.child( "collections" );
	let mut collections = BTreeMap::new();
	for ( name , _ ) in section.keys() {
		let access = match section.text( name , "" ).as_str() {
			"read" => Access::Read ,
			"write" => Access::Write ,
			other => {
				section.wrong( name , &format!( "must be read or write, not {other:?}" ) );
				continue;
			}
		};
		if !names::is_plain( name ) {
			section.wrong(
				name ,
				"is not the name of a collection: only a-z, 0-9, - and _ can be in it" ,
			);
		}
		collections.insert( name.to_owned() , access );
	}

	let mut lambdas = BTreeSet::new();
	for ( written , line ) in top.list( "lambdas" ).unwrap_or_default() {
		match full_name( &written , PieceKind::Lambda , Some( repo ) ) {
			Some( name ) => drop( lambdas.insert( name ) ) ,
			None => reader.add( Problem {
				line ,
				message: format!(
					"lambdas must hold names such as lambdas/add-card, not {written:?}"
				) ,
			} ) ,
		}
	}

	let mut allowed_hosts = Hosts::default();
	for ( written , line ) in top.list( "allowed_hosts" ).unwrap_or_default() {
		if let Err( wrong ) = allowed_hosts.add( &written ) {
			let message = format!( "allowed_hosts: {written:?} {wrong}" );
			reader.add( Problem { line , message } );
		}
	}

	let keep_logs = top.duration( "keep_logs" , 30 * DAY , DAY , 3650 * DAY );
	let mut secrets = BTreeSet::new();
	let mut retries = 0;
	let mut timeout = LONGEST_CALL;
	let mut needs = Needs::default();
	match kind {
		PieceKind::Page => {
			for key in [ "secrets" , "retries" ] {
				if top.has( key ) {
					top.wrong( key , "is only for lambdas" );
				}
			}
		}
		PieceKind::Lambda => {
			for ( name , line ) in top.list( "secrets" ).unwrap_or_default() {
				if names::is_plain( &name ) {
					secrets.insert( name );
				} else {
					reader.add( Problem {
						line ,
						message: format!(
							"secrets must hold names such as mail_password, not {name:?}"
						) ,
					} );
				}
			}
			retries = u32::try_from( top.number( "retries" , 0 , 0 , 10 ) ).unwrap_or( 0 );
			let run = top.text( "run" , "fresh" );
			match run.as_str() {
				"fresh" => {}
				"warm" => needs.is_warm = true ,
				"always" => top.wrong( "run" , "always is not supported yet" ) ,
				_ => top.wrong( "run" , &format!( "must be fresh or warm, not {run:?}" ) ) ,
			}
			if top.has( "memory" ) {
				needs.memory = Some( top.size( "memory" , 0 , 128 * MB , 1000 * GB ) );
			}
			if top.has( "cpu" ) {
				needs.cpu = u8::try_from( top.number( "cpu" , 1 , 1 , 32 ) ).ok();
			}
			if top.has( "scratch" ) {
				needs.scratch = top.size( "scratch" , 0 , MB , 1000 * GB );
			}
			needs.ready = match top.text( "ready" , "auto" ).as_str() {
				"auto" => Ready::Auto ,
				"always" => Ready::Always ,
				"never" => Ready::Never ,
				other => {
					top.wrong(
						"ready" ,
						&format!( "must be auto, always or never, not {other:?}" ) ,
					);
					Ready::Auto
				}
			};
			timeout =
				top.duration( "timeout" , LONGEST_CALL , Duration::from_secs( 1 ) , LONGEST_CALL );
		}
	}
	top.finish();
	let ( warnings , problems ) = reader.finish();
	if problems.is_empty() {
		Ok( (
			Declared {
				collections ,
				lambdas ,
				allowed_hosts ,
				secrets ,
				retries ,
				timeout ,
				keep_logs ,
				needs ,
			} ,
			warnings ,
		) )
	} else {
		Err( problems )
	}
}

/// Reads the name of a page or a lambda, such as `tools/lambdas/add-card`. Without
/// the repo in front it is one in `repo`, if there is one here.
pub( crate ) fn full_name( written: &str , kind: PieceKind , repo: Option<&str> ) -> Option<String> {
	let parts: Vec<_> = written.split( '/' ).collect();
	let ( repo , parent , name ) = match ( parts.as_slice() , repo ) {
		( &[ repo , parent , name ] , _ ) | ( &[ parent , name ] , Some( repo ) ) => ( repo , parent , name ) ,
		_ => return None ,
	};
	let good = parent == kind.parent() && names::is_plain( repo ) && names::is_plain( name );
	good.then( || format!( "{repo}/{parent}/{name}" ) )
}

#[ cfg( test ) ]
mod tests {
	use super::*;

	#[ test ]
	fn good_files() {
		let text = "lambdas: [lambdas/add, tools/lambdas/send, test/lambdas/add]\n\
                         collections: {cards: write, reports: read}\nother: 1\n";
		let ( page , warnings ) = parse( text , PieceKind::Page , "test" ).unwrap();
		let lambdas: Vec<_> = page.lambdas.iter().map( String::as_str ).collect();
		assert_eq!( lambdas , [ "test/lambdas/add" , "tools/lambdas/send" ] );
		let collections = [ ( "cards" , Access::Write ) , ( "reports" , Access::Read ) ]
			.map( |( a , b )| ( a.to_owned() , b ) );
		assert_eq!( page.collections , collections.into() );
		assert_eq!( warnings.iter().map( |one| one.line ).collect::<Vec<_>>() , [ 3 ] );

		let ( lambda , _ ) = parse( "run: fresh\ntimeout: 30s" , PieceKind::Lambda , "test" ).unwrap();
		assert_eq!( lambda.timeout , Duration::from_secs( 30 ) );
		let text = "run: warm\nmemory: 1GB\ncpu: 2\nscratch: 50MB\nready: never";
		let ( lambda , warnings ) = parse( text , PieceKind::Lambda , "test" ).unwrap();
		let want = Needs {
			is_warm: true ,
			memory: Some( GB ) ,
			cpu: Some( 2 ) ,
			scratch: 50 * MB ,
			ready: Ready::Never ,
		};
		assert_eq!( ( lambda.needs , warnings.len() ) , ( want , 0 ) );
		let text = "lambdas: [lambdas/add]\nsecrets: [mail_password]\nretries: 3";
		let ( lambda , warnings ) = parse( text , PieceKind::Lambda , "test" ).unwrap();
		assert!(
			lambda.lambdas.contains( "test/lambdas/add" )
				&& lambda.secrets.contains( "mail_password" )
		);
		assert_eq!( ( lambda.retries , warnings.len() ) , ( 3 , 0 ) );
		for kind in [ PieceKind::Page , PieceKind::Lambda ] {
			let ( piece , warnings ) =
				parse( "allowed_hosts: ['*.example.com']" , kind , "test" ).unwrap();
			assert!( piece.allowed_hosts.have( "a.example.com" , 443 ) && warnings.is_empty() );
		}
		let ( empty , warnings ) = parse( "" , PieceKind::Lambda , "test" ).unwrap();
		assert_eq!( ( empty.timeout , warnings.len() ) , ( LONGEST_CALL , 0 ) );
		assert_eq!( empty.needs , Needs::default() );
	}

	#[ test ]
	fn every_mistake_names_its_line() {
		use PieceKind::{ Lambda , Page };
		for ( kind , text , line , says ) in [
			( Page , "collections: {cards: all}" , 1 , "collections.cards must be read or write" ) ,
			( Page , "collections:\n  cards:" , 2 , "collections.cards must be read or write" ) ,
			( Page , "collections:\n  My Cards: read" , 2 , "is not the name of a collection" ) ,
			( Page , "collections: [cards]" , 1 , "must have keys and values" ) ,
			( Page , "lambdas: lambdas/add" , 1 , "must be a list" ) ,
			( Page , "lambdas:\n  - lambdas/add\n  - pages/add" , 3 , "not \"pages/add\"" ) ,
			( Page , "lambdas: [add]" , 1 , "not \"add\"" ) ,
			( Page , "lambdas: [lambdas/../x]" , 1 , "must hold names" ) ,
			( Page , "\nshared: [shared/cards]" , 2 , "shared is not supported yet" ) ,
			( Page , "allowed_hosts: example.com" , 1 , "must be a list" ) ,
			( Page , "allowed_hosts:\n  - example.com\n  - https://a.com" , 3 , "without https://" ) ,
			( Lambda , "allowed_hosts: [192.168.1.1]" , 1 , "is an address" ) ,
			( Page , "browser: [camera]" , 1 , "browser is not supported yet" ) ,
			( Page , "wasm: true" , 1 , "wasm is not supported yet" ) ,
			( Page , "a: 1\na: 2" , 2 , "twice" ) ,
			( Page , "- a" , 1 , "the file must have keys" ) ,
			( Page , "secrets: [a]" , 1 , "secrets is only for lambdas" ) ,
			( Page , "retries: 2" , 1 , "retries is only for lambdas" ) ,
			( Lambda , "secrets:\n  - a\n  - A key" , 3 , "not \"A key\"" ) ,
			( Lambda , "lambdas: [pages/add]" , 1 , "must hold names" ) ,
			( Lambda , "retries: 11" , 1 , "retries must be" ) ,
			( Lambda , "run: always" , 1 , "run always is not supported yet" ) ,
			( Lambda , "run: often" , 1 , "must be fresh or warm" ) ,
			( Lambda , "memory: 100MB" , 1 , "memory must be from" ) ,
			( Lambda , "cpu: 0" , 1 , "from 1 to 32" ) ,
			( Lambda , "cpu: 1.5" , 1 , "cpu must be" ) ,
			( Lambda , "scratch: 10" , 1 , "scratch must be" ) ,
			( Lambda , "ready: often" , 1 , "must be auto, always or never" ) ,
			( Lambda , "timeout: 101s" , 1 , "timeout must be from" ) ,
			( Lambda , "timeout: 0s" , 1 , "timeout must be from" ) ,
		] {
			let problems = parse( text , kind , "test" ).unwrap_err();
			let found =
				problems.iter().any( |one| one.line == line && one.message.contains( says ) );
			assert!( found , "{text}: {problems:?}" );
		}
	}
}
