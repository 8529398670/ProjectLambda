//! The `config.yaml` in the folder of a page or a lambda.

use std::collections::{ BTreeMap , BTreeSet };
use std::time::Duration;

use super::note::{ Note , Notes , Place };
use super::{ PieceKind , SHARED };
use crate::config::reader::{ Reader , Section };
use crate::config::units::{ DAY , GB , MB };
use crate::encryption::Uuid;
use crate::json::{ Json , Object };
use crate::names;
use crate::outside::{ ANY , Hosts };
use crate::schema::Schema;
use crate::wire::Access;
use crate::yaml::{ self , Problem , Value };

/// Every setting of a page or a lambda that this host does not have yet. Whoever
/// wrote one counts on it, so it is a mistake and not a warning.
const NOT_YET: [ &str; 3 ] = [ "runs_on" , "computer" , "wait_for_computer" ];

/// The most memory that WebAssembly can have, in bytes.
const MOST_WASM: u64 = 4 * GB;

/// What a page can ask the browser of a person for.
const IN_BROWSER: [ &str; 6 ] =
	[ "camera" , "microphone" , "location" , "follow_location" , "keep_awake" , "clipboard" ];

/// The longest a call may take. Cloudflare waits only a little longer.
pub( crate ) const LONGEST_CALL: Duration = Duration::from_secs( 100 );

/// How much a lambda can say about what it does, in characters.
const LONGEST_DESCRIPTION: usize = 2000;

/// The most collections that one of them can list.
const MOST_COLLECTIONS: usize = 100;

/// How long a job may run if its lambda says nothing.
const USUAL_JOB: Duration = Duration::from_secs( 15 * 60 );

/// What a lambda cannot have that reaches every site.
const NOT_WITH_ANY: [ &str; 5 ] = [ "collections" , "secrets" , "accounts" , "lambdas" , "undo" ];

/// What one that always runs cannot have, because nobody calls it.
const ONLY_CALLED: [ &str; 10 ] = [
	"retries" ,
	"ready" ,
	"timeout" ,
	"health" ,
	"jobs_only" ,
	"undo" ,
	"max_run" ,
	"keep_results" ,
	"input" ,
	"output" ,
];

/// What only a lambda can have. The defaults of a repo can have it for its lambdas.
const FOR_LAMBDAS: [ &str; 18 ] = [
	"accounts" ,
	"secrets" ,
	"retries" ,
	"run" ,
	"memory" ,
	"cpu" ,
	"scratch" ,
	"ready" ,
	"timeout" ,
	"health" ,
	"rebuild" ,
	"jobs_only" ,
	"undo" ,
	"max_run" ,
	"keep_results" ,
	"description" ,
	"input" ,
	"output" ,
];

/// The outside services that a lambda uses for whoever it runs for, each with what it has to be
/// allowed there, or nothing for one that gives out a key.
pub type Accounts = BTreeMap<String , Option<BTreeSet<String>>>;

/// What a page or a lambda says about itself.
#[ derive( Debug , PartialEq , Eq ) ]
pub( crate ) struct Declared {
	pub collections: BTreeMap<String , Access> ,
	/// By their full names.
	pub lambdas: BTreeSet<String> ,
	/// The other sites it can reach.
	pub allowed_hosts: Hosts ,
	/// The names of the secrets that a lambda uses.
	pub secrets: BTreeSet<String> ,
	pub accounts: Accounts ,
	/// How many times a call that failed runs again.
	pub retries: u32 ,
	pub timeout: Duration ,
	/// Whether every call is a job.
	pub jobs_only: bool ,
	/// How long one job may run.
	pub max_run: Duration ,
	/// How long the result of a job is kept.
	pub keep_results: Duration ,
	/// How long what it wrote to the logs is kept.
	pub keep_logs: Duration ,
	/// The full name of the lambda that takes back what this one did outside.
	pub undo: Option<String> ,
	pub needs: Needs ,
	/// The full names of the shared folders it uses, such as `tools/shared/dates`, by the last
	/// part of them.
	pub shared: BTreeMap<String , String> ,
	/// A full name in place of the one that its folder gives it.
	pub alias: Option<String> ,
	/// The commit it stays on.
	pub pin: Option<String> ,
	/// The input for the check of a new version.
	pub health: Option<Object> ,
	/// What a lambda does.
	pub description: Option<String> ,
	/// What it takes, and what it gives.
	pub input: Option<Schema> ,
	pub output: Option<Schema> ,
	/// Whether its image is built again every now and then.
	pub rebuild: bool ,
	/// The file of a page that says what its collections hold, and where it is named.
	pub guide: Option<( String , usize )> ,
	/// Whether a page can run WebAssembly.
	pub wasm: bool ,
	/// What a page can ask the browser of a person for.
	pub browser: BTreeSet<String> ,
}

/// What a lambda says about its sandboxes.
#[ derive( Clone , Copy , Debug , PartialEq , Eq ) ]
pub struct Needs {
	/// Whether a sandbox takes one call after the other.
	pub is_warm: bool ,
	/// Whether it never ends and takes no calls.
	pub is_always: bool ,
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
		Self {
			is_warm: false ,
			is_always: false ,
			memory: None ,
			cpu: None ,
			scratch: 0 ,
			ready: Ready::Auto ,
		}
	}
}

fn read_accounts( top: &Section ) -> Accounts {
	let ( all , mut accounts ) = ( top.child( "accounts" ) , Accounts::new() );
	for ( name , _ ) in all.keys() {
		if !names::is_plain( name ) {
			all.wrong( name , "is not the name of a service, such as google" );
		}
		let wants = if matches!( all.node( name ).map( |node| &node.value ) , Some( Value::Text( text ) ) if text == "key" )
		{
			None
		} else {
			let wants: BTreeSet<_> = all.texts( name , &[] ).into_iter().collect();
			let is_scope = |scope: &String| {
				!scope.is_empty()
					&& scope
						.bytes()
						.all( |byte| byte.is_ascii_graphic() && !b"\"\\".contains( &byte ) )
			};
			if wants.is_empty() || !wants.iter().all( is_scope ) {
				all.wrong(
					name ,
					"must be key, or a list of what the lambda has to be allowed there" ,
				);
			}
			Some( wants )
		};
		accounts.insert( name.to_owned() , wants );
	}
	all.finish();
	accounts
}

/// Reads the file, and gives the warnings about it too. `defaults` is the file of the whole
/// repo, or empty, and `repo` the name of that, for the short names of lambdas. `is_wasm` is for a
/// lambda that is a `main.wasm` or a `main.js`.
///
/// # Errors
///
/// With everything that is wrong in the file.
pub( super ) fn parse(
	text: &str ,
	defaults: &str ,
	( kind , is_wasm ): ( PieceKind , bool ) ,
	repo: &str ,
) -> Result<( Declared , Vec<Note> ) , Notes> {
	let show = |problems: Vec<Problem>| -> Vec<Note> {
		problems.into_iter().map( Note::of_settings ).collect()
	};
	let node = yaml::parse( text ).map_err( Note::of_settings )?;
	let defaults = yaml::parse( defaults )
		.map_err( |problem| Note::new( Place::Defaults , problem.line , problem.message ) )?;
	// What the repo says for all of them is only for those that it can be for.
	let counts = |key: &str| match kind {
		PieceKind::Lambda => key != "wasm" && !( is_wasm && matches!( key , "cpu" | "scratch" ) ) ,
		PieceKind::Page => !FOR_LAMBDAS.contains( &key ) ,
	};
	let node = yaml::with_defaults( node , defaults , counts );
	let reader = Reader::default();
	let top = reader.open( "" , Some( &node ) );
	for ( key , _ ) in top.keys() {
		if NOT_YET.contains( &key ) {
			top.wrong( key , "is not supported yet" );
		}
	}

	let collections = read_collections( &top );
	let mut lambdas = BTreeSet::new();
	for ( written , line ) in top.list( "lambdas" ).unwrap_or_default() {
		match full_name( &written , PieceKind::Lambda , Some( repo ) ) {
			Some( name ) => drop( lambdas.insert( name ) ) ,
			None => reader.add( Problem {
				line ,
				message: format!(
					"lambdas must hold names such as lambdas/add-card, not {written:?}"
				) ,
			}) ,
		}
	}

	// It is one that the lambda lists, so that everything that looks for those finds it too.
	let mut undo = None;
	if kind == PieceKind::Page && top.has( "undo" ) {
		top.wrong( "undo" , "is only for lambdas" );
	} else if top.has( "undo" ) {
		let written = top.text( "undo" , "" );
		undo = full_name( &written , PieceKind::Lambda , Some( repo ) );
		if undo.is_none() {
			let help =
				format!( "must be the name of a lambda such as lambdas/unsend, not {written:?}" );
			top.wrong( "undo" , &help );
		}
		lambdas.extend( undo.clone() );
	}

	let mut allowed_hosts = Hosts::default();
	let written = top.node( "allowed_hosts" ).map( |node| &node.value );
	let is_any = matches!( written , Some( Value::Text( text ) ) if text == ANY );
	if is_any {
		allowed_hosts = Hosts::any();
		if kind == PieceKind::Page {
			top.wrong(
				"allowed_hosts" ,
				"can be any only for lambdas, because a page can read docs" ,
			);
		}
		// Whatever it reached could be carried out.
		for key in NOT_WITH_ANY.into_iter().filter( |key| top.has( key ) ) {
			let help =
				"cannot be there together with allowed_hosts: any, which reaches every site";
			top.wrong( key , help );
		}
	}
	let named = if is_any { None } else { top.list( "allowed_hosts" ) };
	for ( written , line ) in named.unwrap_or_default() {
		if let Err( wrong ) = allowed_hosts.add( &written ) {
			let message = format!( "allowed_hosts: {written:?} {wrong}" );
			reader.add( Problem { line , message } );
		}
	}

	let mut shared = BTreeMap::new();
	for ( written , line ) in top.list( SHARED ).unwrap_or_default() {
		let Some( name ) = name_in( &written , SHARED , Some( repo ) ) else {
			let message =
				format!( "shared must hold names such as shared/cards, not {written:?}" );
			reader.add( Problem { line , message } );
			continue;
		};
		let last = name.rsplit( '/' ).next().unwrap_or_default().to_owned();
		if let Some( other ) = shared.insert( last , name.clone() ) {
			let message =
				format!( "shared has both {other} and {name}, which would be one folder" );
			reader.add( Problem { line , message } );
		}
	}
	let alias = top.has( "alias" ).then( || top.text( "alias" , "" ) );
	// Never one in another repo, or that one could not have it.
	let named = alias.as_ref().filter( |alias| alias.split( '/' ).count() == 2 );
	let named = named.and_then( |alias| name_in( alias , kind.parent() , Some( repo ) ) );
	if let Some( alias ) = &alias
		&& named.is_none()
	{
		let help = format!(
			"must be a name in the same repo such as {}/new, not {alias:?}" ,
			kind.parent()
		);
		top.wrong( "alias" , &help );
	}
	let alias = named;
	let pin = top.has( "pin" ).then( || top.text( "pin" , "" ).to_ascii_lowercase() );
	if let Some( pin ) = &pin
		&& !( ( 7..=64 ).contains( &pin.len() ) && pin.bytes().all( |byte| byte.is_ascii_hexdigit() ) )
	{
		top.wrong( "pin" , &format!( "must be at least 7 signs of a commit in quotes, not {pin:?}" ) );
	}
	let mut health = None;
	let ( mut description , mut input , mut output ) = ( None , None , None );
	let rebuild = top.flag( "rebuild" , true );
	let mut guide = None;
	let wasm = top.flag( "wasm" , false );
	let mut browser = BTreeSet::new();
	for ( name , line ) in top.list( "browser" ).unwrap_or_default() {
		if IN_BROWSER.contains( &name.as_str() ) {
			browser.insert( name );
		} else {
			let message = format!( "browser can have {}, not {name:?}" , IN_BROWSER.join( ", " ) );
			reader.add( Problem { line , message } );
		}
	}

	let keep_logs = top.duration( "keep_logs" , 30 * DAY , DAY , 3650 * DAY );
	let mut secrets = BTreeSet::new();
	let mut accounts = Accounts::new();
	let mut retries = 0;
	let mut timeout = LONGEST_CALL;
	let ( mut jobs_only , mut max_run , mut keep_results ) = ( false , USUAL_JOB , 7 * DAY );
	let mut needs = Needs::default();
	match kind {
		PieceKind::Page => {
			for key in [
				"secrets" ,
				"accounts" ,
				"retries" ,
				"health" ,
				"rebuild" ,
				"description" ,
				"input" ,
				"output" ,
			] {
				if top.has( key ) {
					top.wrong( key , "is only for lambdas" );
				}
			}
			if top.has( "guide" ) {
				guide = Some( ( top.text( "guide" , "" ) , top.line( "guide" ) ) );
			}
		}
		PieceKind::Lambda => {
			for key in [ "guide" , "browser" ] {
				if top.has( key ) {
					top.wrong( key , "is only for pages" );
				}
			}
			if top.has( "wasm" ) {
				top.wrong(
					"wasm" ,
					"is only for pages. A lambda that is WebAssembly is a main.wasm" ,
				);
			}
			for ( name , line ) in top.list( "secrets" ).unwrap_or_default() {
				if names::is_plain( &name ) {
					secrets.insert( name );
				} else {
					reader.add( Problem {
						line ,
						message: format!(
							"secrets must hold names such as mail_password, not {name:?}"
						) ,
					});
				}
			}
			accounts = read_accounts( &top );
			retries = u32::try_from( top.number( "retries" , 0 , 0 , 10 ) ).unwrap_or( 0 );
			let run = top.text( "run" , "fresh" );
			match run.as_str() {
				"fresh" => {}
				"warm" => needs.is_warm = true ,
				"always" => {
					needs.is_always = true;
					for name in ONLY_CALLED.iter().filter( |name| top.has( name ) ) {
						top.wrong(
							name ,
							"is about calls, and one with run: always takes none" ,
						);
					}
				}
				_ => top.wrong( "run" , &format!( "must be fresh, warm or always, not {run:?}" ) ) ,
			}
			if top.has( "memory" ) {
				let ( least , most ) =
					if is_wasm { ( 64 * MB , MOST_WASM ) } else { ( 128 * MB , 1000 * GB ) };
				needs.memory = Some( top.size( "memory" , 0 , least , most ) );
			}
			if top.has( "cpu" ) {
				needs.cpu = u8::try_from( top.number( "cpu" , 1 , 1 , 32 ) ).ok();
			}
			if top.has( "scratch" ) {
				needs.scratch = top.size( "scratch" , 0 , MB , 1000 * GB );
			}
			if is_wasm && needs.scratch > 0 {
				top.wrong(
					"scratch" ,
					"cannot be there, because a main.wasm or main.js has no disk" ,
				);
			}
			if is_wasm && needs.cpu.is_some_and( |cpu| cpu > 1 ) {
				top.wrong(
					"cpu" ,
					"can only be 1, because a main.wasm or main.js has one thread" ,
				);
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
			if let Some( node ) = top.node( "health" ) {
				match node.to_json() {
					Json::Object( sample ) => health = Some( sample ) ,
					_ => top.wrong( "health" , "must have keys and values under it, or be {}" ) ,
				}
			}
			if top.has( "description" ) {
				let text = top.text( "description" , "" );
				if text.chars().count() > LONGEST_DESCRIPTION {
					let help = format!( "can have at most {LONGEST_DESCRIPTION} characters" );
					top.wrong( "description" , &help );
				}
				description = Some( text );
			}
			input = top.node( "input" ).and_then( |node| read_schema( &top , "input" , node ) );
			output = top.node( "output" ).and_then( |node| read_schema( &top , "output" , node ) );
			timeout =
				top.duration( "timeout" , LONGEST_CALL , Duration::from_secs( 1 ) , LONGEST_CALL );
			jobs_only = top.flag( "jobs_only" , false );
			// The host has a limit of its own, which can be less.
			max_run = top.duration( "max_run" , USUAL_JOB , Duration::from_secs( 1 ) , 7 * DAY );
			keep_results =
				top.duration( "keep_results" , 7 * DAY , Duration::from_secs( 60 ) , 3650 * DAY );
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
				accounts ,
				retries ,
				timeout ,
				jobs_only ,
				max_run ,
				keep_results ,
				keep_logs ,
				undo ,
				needs ,
				shared ,
				alias ,
				pin ,
				health ,
				description ,
				input ,
				output ,
				rebuild ,
				guide ,
				wasm ,
				browser ,
			} ,
			show( warnings ) ,
		))
	} else {
		Err( Notes( show( problems ) ) )
	}
}

/// Reads which collections something can use, and how.
pub( crate ) fn read_collections( top: &Section ) -> BTreeMap<String , Access> {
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
		if collections.len() == MOST_COLLECTIONS {
			section.wrong(
				name ,
				&format!( "is one more than the {MOST_COLLECTIONS} that there can be" ) ,
			);
			break;
		}
		if !names::is_plain( name ) {
			section.wrong(
				name ,
				"is not the name of a collection: only a-z, 0-9, - and _ can be in it" ,
			);
		}
		collections.insert( name.to_owned() , access );
	}
	collections
}

/// Reads the name of a page or a lambda, such as `tools/lambdas/add-card`. Without
/// the repo in front it is one in `repo`, if there is one here.
pub( crate ) fn full_name( written: &str , kind: PieceKind , repo: Option<&str> ) -> Option<String> {
	// Something without an alias has only its UUID.
	if written.parse::<Uuid>().is_ok() {
		return Some( written.to_owned() );
	}
	name_in( written , kind.parent() , repo )
}

/// The same for any of the folders of a repo.
fn name_in( written: &str , folder: &str , repo: Option<&str> ) -> Option<String> {
	let parts: Vec<_> = written.split( '/' ).collect();
	let ( repo , parent , name ) = match ( parts.as_slice() , repo ) {
		( &[ repo , parent , name ] , _ ) | ( &[ parent , name ] , Some( repo ) ) => ( repo , parent , name ) ,
		_ => return None ,
	};
	let good = parent == folder && names::is_plain( repo ) && names::is_plain( name );
	good.then( || format!( "{repo}/{parent}/{name}" ) )
}

/// Reads what a lambda takes or gives.
fn read_schema( top: &Section<'_> , key: &str , node: &yaml::Node ) -> Option<Schema> {
	match Schema::read( &node.to_json() ) {
		Ok( read ) => Some( read ) ,
		Err( problem ) => {
			top.wrong( key , &problem );
			None
		}
	}
}

#[ cfg( test ) ]
mod tests {
	use super::*;

	/// As for a page, or a lambda with a program of its own.
	fn parse(
		text: &str ,
		defaults: &str ,
		kind: PieceKind ,
		repo: &str ,
	) -> Result<( Declared , Vec<Note> ) , Notes> {
		super::parse( text , defaults , ( kind , false ) , repo )
	}

	#[ test ]
	fn a_lambda_that_is_webassembly() {
		let read = |text: &str , defaults: &str| {
			super::parse( text , defaults , ( PieceKind::Lambda , true ) , "test" )
				.map( |( declared , warnings )| ( declared.needs , warnings.len() ) )
		};
		let all = "memory: 200MB\ncpu: 4\nscratch: 1GB\nwasm: true";
		let needs = Needs { memory: Some( 200 * MB ) , ..Needs::default() };
		assert_eq!( read( "" , all ).unwrap() , ( needs , 0 ) );
		let needs = Needs { memory: Some( 64 * MB ) , cpu: Some( 1 ) , ..Needs::default() };
		assert_eq!( read( "memory: 64MB\ncpu: 1" , all ).unwrap() , ( needs , 0 ) );
		for ( text , says ) in [
			( "scratch: 1GB" , "scratch cannot be there" ) ,
			( "cpu: 2" , "cpu can only be 1" ) ,
			( "memory: 5GB" , "memory must be from" ) ,
		] {
			let said = read( text , "" ).unwrap_err().0[ 0 ].to_string();
			assert!( said.contains( says ) , "{text}: {said}" );
		}
	}

	#[ test ]
	fn good_files() {
		let text = "lambdas: [lambdas/add, tools/lambdas/send, test/lambdas/add]\n\
                         collections: {cards: write, reports: read}\nother: 1\n";
		let ( page , warnings ) = parse( text , "" , PieceKind::Page , "test" ).unwrap();
		let lambdas: Vec<_> = page.lambdas.iter().map( String::as_str ).collect();
		assert_eq!( lambdas , [ "test/lambdas/add" , "tools/lambdas/send" ] );
		let collections = [ ( "cards" , Access::Write ) , ( "reports" , Access::Read ) ]
			.map( |( a , b )| ( a.to_owned() , b ) );
		assert_eq!( page.collections , collections.into() );
		assert!(
			warnings.len() == 1
				&& warnings[ 0 ].to_string().starts_with( "config.yaml: line 3: other" )
		);

		let ( lambda , _ ) =
			parse( "run: fresh\ntimeout: 30s" , "" , PieceKind::Lambda , "test" ).unwrap();
		assert_eq!( lambda.timeout , Duration::from_secs( 30 ) );
		let text = "run: warm\nmemory: 1GB\ncpu: 2\nscratch: 50MB\nready: never";
		let ( lambda , warnings ) = parse( text , "" , PieceKind::Lambda , "test" ).unwrap();
		let want = Needs {
			is_warm: true ,
			is_always: false ,
			memory: Some( GB ) ,
			cpu: Some( 2 ) ,
			scratch: 50 * MB ,
			ready: Ready::Never ,
		};
		assert_eq!( ( lambda.needs , warnings.len() ) , ( want , 0 ) );
		let text = "lambdas: [lambdas/add]\nsecrets: [mail_password]\nretries: 3";
		let ( lambda , warnings ) = parse( text , "" , PieceKind::Lambda , "test" ).unwrap();
		assert!(
			lambda.lambdas.contains( "test/lambdas/add" )
				&& lambda.secrets.contains( "mail_password" )
		);
		assert_eq!( ( lambda.retries , warnings.len() ) , ( 3 , 0 ) );
		let text = "description: Adds a card\ninput: {type: object, required: [title]}\noutput: {type: string}";
		let ( lambda , warnings ) = parse( text , "" , PieceKind::Lambda , "test" ).unwrap();
		assert_eq!( ( lambda.description.as_deref() , warnings.len() ) , ( Some( "Adds a card" ) , 0 ) );
		assert!( lambda.input.unwrap().check( &Json::Object( Object::new() ) ).is_err() );
		assert!( lambda.output.unwrap().check( &"x".into() ).is_ok() );
		for ( text , wrong ) in [
			( "input: {type: thing}" , "line 1: input" ) ,
			( "output: [1]" , "line 1: output" ) ,
			( "output: {$ref: '#/a'}" , "line 1: output" ) ,
		] {
			let problems = parse( text , "" , PieceKind::Lambda , "test" ).unwrap_err();
			let said: Vec<_> = problems.0.iter().map( ToString::to_string ).collect();
			assert!( said.len() == 1 && said[ 0 ].contains( wrong ) , "{said:?}" );
		}
		for kind in [ PieceKind::Page , PieceKind::Lambda ] {
			let ( piece , warnings ) =
				parse( "allowed_hosts: ['*.example.com']" , "" , kind , "test" ).unwrap();
			assert!( piece.allowed_hosts.have( "a.example.com" , 443 ) && warnings.is_empty() );
		}
		let ( empty , warnings ) = parse( "" , "" , PieceKind::Lambda , "test" ).unwrap();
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
			( Page , "\nshared: [lambdas/cards]" , 2 , "not \"lambdas/cards\"" ) ,
			( Page , "shared:\n  - shared/a\n  - other/shared/a" , 3 , "would be one folder" ) ,
			( Page , "alias: tools/pages/a" , 1 , "such as pages/new" ) ,
			( Page , "health: {}" , 1 , "health is only for lambdas" ) ,
			( Lambda , "alias: add" , 1 , "such as lambdas/new" ) ,
			( Lambda , "pin: main" , 1 , "pin must be at least" ) ,
			( Lambda , "health: 5" , 1 , "health must have keys" ) ,
			( Lambda , "rebuild: often" , 1 , "rebuild must be" ) ,
			( Page , "allowed_hosts: example.com" , 1 , "must be a list" ) ,
			( Page , "allowed_hosts:\n  - example.com\n  - https://a.com" , 3 , "without https://" ) ,
			( Lambda , "allowed_hosts: [192.168.1.1]" , 1 , "is an address" ) ,
			( Page , "allowed_hosts: any" , 1 , "can be any only for lambdas" ) ,
			( Lambda , "allowed_hosts: any\nsecrets: [a]" , 2 , "secrets cannot be there" ) ,
			( Lambda , "allowed_hosts: any\nlambdas: [lambdas/a]" , 2 , "lambdas cannot be there" ) ,
			( Lambda , "allowed_hosts: any\ncollections: {a: read}" , 2 , "collections cannot be" ) ,
			( Lambda , "allowed_hosts: any\nundo: lambdas/a" , 2 , "undo cannot be there" ) ,
			( Lambda , "allowed_hosts: [any]" , 1 , "is not the name of a site" ) ,
			( Page , "browser: [camera, usb]" , 1 , "browser can have camera" ) ,
			( Lambda , "browser: [camera]" , 1 , "browser is only for pages" ) ,
			( Page , "runs_on: computer" , 1 , "runs_on is not supported yet" ) ,
			( Page , "wasm: maybe" , 1 , "wasm must be" ) ,
			( Lambda , "wasm: true" , 1 , "wasm is only for pages" ) ,
			( Page , "a: 1\na: 2" , 2 , "twice" ) ,
			( Page , "- a" , 1 , "the file must have keys" ) ,
			( Page , "secrets: [a]" , 1 , "secrets is only for lambdas" ) ,
			( Page , "retries: 2" , 1 , "retries is only for lambdas" ) ,
			( Lambda , "secrets:\n  - a\n  - A key" , 3 , "not \"A key\"" ) ,
			( Lambda , "lambdas: [pages/add]" , 1 , "must hold names" ) ,
			( Lambda , "retries: 11" , 1 , "retries must be" ) ,
			( Lambda , "run: always\ntimeout: 5s" , 2 , "timeout is about calls" ) ,
			( Lambda , "run: often" , 1 , "must be fresh, warm or always" ) ,
			( Lambda , "memory: 100MB" , 1 , "memory must be from" ) ,
			( Lambda , "cpu: 0" , 1 , "from 1 to 32" ) ,
			( Lambda , "cpu: 1.5" , 1 , "cpu must be" ) ,
			( Lambda , "scratch: 10" , 1 , "scratch must be" ) ,
			( Lambda , "ready: often" , 1 , "must be auto, always or never" ) ,
			( Lambda , "timeout: 101s" , 1 , "timeout must be from" ) ,
			( Lambda , "timeout: 0s" , 1 , "timeout must be from" ) ,
		] {
			let problems = parse( text , "" , kind , "test" ).unwrap_err();
			let start = format!( "config.yaml: line {line}: " );
			let found = problems.0.iter().any( |one| {
				let one = one.to_string();
				one.starts_with( &start ) && one.contains( says )
			});
			assert!( found , "{text}: {problems:?}" );
		}
	}

	#[ test ]
	fn what_belongs_to_releases() {
		let text = "shared: [shared/cards, tools/shared/dates]\nalias: lambdas/send\n\
			pin: \"0123abcD\"\nrebuild: false\nhealth: {title: Test, count: 5, code: \"5\", of: [true]}";
		let ( lambda , warnings ) = parse( text , "" , PieceKind::Lambda , "test" ).unwrap();
		let shared = [ ( "cards" , "test/shared/cards" ) , ( "dates" , "tools/shared/dates" ) ];
		assert_eq!( lambda.shared , shared.map( |( a , b )| ( a.to_owned() , b.to_owned() ) ).into() );
		assert_eq!( lambda.alias.as_deref() , Some( "test/lambdas/send" ) );
		assert_eq!( ( lambda.pin.as_deref() , lambda.rebuild ) , ( Some( "0123abcd" ) , false ) );
		let sample = Json::Object( lambda.health.unwrap() ).to_string();
		assert_eq!( sample , r#"{"code":"5","count":5,"of":[true],"title":"Test"}"# );
		assert_eq!( warnings , Vec::<Note>::new() );
	}

	#[ test ]
	fn the_defaults_of_a_repo() {
		let defaults = "timeout: 5s\nkeep_logs: 3d\nretries: 2\nother: 1";
		let ( lambda , warnings ) =
			parse( "timeout: 9s" , defaults , PieceKind::Lambda , "test" ).unwrap();
		assert_eq!( ( lambda.timeout , lambda.retries ) , ( Duration::from_secs( 9 ) , 2 ) );
		assert_eq!( lambda.keep_logs , 3 * DAY );
		assert!(
			warnings[ 0 ].to_string().starts_with( "config.yaml of the repo: line 4: other" ) ,
			"{warnings:?}"
		);
		// What is only for lambdas is no mistake for a page.
		let ( page , _ ) = parse( "" , defaults , PieceKind::Page , "test" ).unwrap();
		assert_eq!( ( page.keep_logs , page.retries ) , ( 3 * DAY , 0 ) );
		for ( defaults , says ) in [
			( "a: [" , "config.yaml of the repo: line" ) ,
			( "a: 1\ntimeout: 5" , "config.yaml of the repo: line 2: timeout" ) ,
		] {
			let problems = parse( "" , defaults , PieceKind::Lambda , "test" ).unwrap_err();
			assert!( problems.to_string().starts_with( says ) , "{problems:?}" );
		}
	}
}
