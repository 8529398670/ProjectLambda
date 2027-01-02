//! ProjectLambda's host. This file only reads the command and puts the parts
//! together. Everything of substance is in the library.

use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::io::{ self , Write };
use std::net::Ipv4Addr;
use std::path::Path;
use std::process::{ Command as Program , ExitCode , exit };
use std::sync::Arc;
use std::thread::sleep;
use std::time::Duration;

use anyhow::{ Context as _ , Result , bail , ensure };
use jiff::Timestamp;
use jiff::tz::TimeZone;
use link::Pass;
use projectlambda::activity::By;
use projectlambda::alerts::{ Alerts , Curl };
use projectlambda::always::{ self , Always };
use projectlambda::api_keys::ApiKeys;
use projectlambda::apps::Apps;
use projectlambda::asking::Asking;
use projectlambda::attached::{ self , Attached };
use projectlambda::backup::keys::Saved;
use projectlambda::backup::{ Backups , Next };
use projectlambda::carry::Carrying;
use projectlambda::clients::Clients;
use projectlambda::config::{ Hidden , RunnerKind };
use projectlambda::control::{ Command , RepoStatus , Status , Step };
use projectlambda::disk::Space;
use projectlambda::docs::{ self , Docs };
use projectlambda::encryption::HostKeys;
use projectlambda::export::{ Moving , Wanted };
use projectlambda::far::{ self , Far };
use projectlambda::hooks::{ self , Incoming , Webhooks };
use projectlambda::jobs::{ self , Jobs };
use projectlambda::json::Json;
use projectlambda::keeping::Keeping;
use projectlambda::lambdas::{ self , Lambdas };
use projectlambda::links::Links;
use projectlambda::live::Live;
use projectlambda::locks::{ LockVerbs , MOST_WAITING };
use projectlambda::logs::Logs;
use projectlambda::manage::Manage;
use projectlambda::mcp::Mcp;
use projectlambda::notes::Notes;
use projectlambda::notices::{ self , Notices , Told };
use projectlambda::outside::{ Home , MOST_LOOKUPS , Outside };
use projectlambda::packed::{ Made , Pack };
use projectlambda::people::{ self , People };
use projectlambda::pieces::{ PieceKind , Pieces };
use projectlambda::releases::{ self , Engine , Host , Images };
use projectlambda::reports::Reports;
use projectlambda::restore::{ self , Order , Part };
use projectlambda::retries::{ self , Retries };
use projectlambda::runner::{ FirecrackerRunner , ProcessRunner , Runner };
use projectlambda::sandboxes::Sandboxes;
use projectlambda::schedules::{ self , Schedules };
use projectlambda::services::{ self , Services };
use projectlambda::sites::{ self , Sites };
use projectlambda::store::Database;
use projectlambda::update::{ Door , Update };
use projectlambda::usage::Usage;
use projectlambda::web::{
	Files , ForLambdas , OWN_FILES , Server , THREADS , check_health , own_texts , script_library ,
	serve_lambdas ,
};
use projectlambda::wire::{ Callers as _ , Dispatcher , Failure , Limits , Registry };
use projectlambda::{ COMMIT , check , config , control , log , reseal };
use tokio::net::TcpListener;
use tokio::signal::unix::{ Signal , SignalKind , signal };
use tokio::sync::oneshot;
use zeroize::Zeroizing;

const EXAMPLE_SETTINGS: &str = include_str!( "../config/config.example.yaml" );

const ONLY_APP: &str = "this host has only the app that it came with";

/// How long a stop waits for work that nobody waits for any more.
const LAST_WAIT: Duration = Duration::from_secs( 2 );

/// How long `host backup local` waits while a new version of a lambda is checked.
const BACKUP_PATIENCE: Duration = Duration::from_secs( 10 * 60 );

/// How often `host releases --wait` asks.
const LOOK_AGAIN: Duration = Duration::from_millis( 300 );

fn main() -> ExitCode {
	let arguments: Vec<String> = env::args().skip( 1 ).collect();
	let arguments: Vec<&str> = arguments.iter().map( String::as_str ).collect();
	match run( &arguments ) {
		Ok( () ) => ExitCode::SUCCESS ,
		Err( error ) => {
			eprintln!( "error: {error:#}" );
			ExitCode::FAILURE
		}
	}
}

fn run( arguments: &[ &str ] ) -> Result<()> {
	let out = &mut io::stdout();
	match arguments {
		[ "config" , rest @ .. ] => config::run( rest , EXAMPLE_SETTINGS , out ) ,
		[ "serve" ] => serve( None , None ) ,
		[ "serve" , "--closed" , name ] => serve( None , Some( ( *name ).to_owned() ) ) ,
		[ "serve" , "--alone" , port ] => serve( Some( port.parse().context( "the port" )? ) , None ) ,
		// The process of one lambda, which the runner for development starts.
		#[ cfg( feature = "wasm" ) ]
		[ wasm::WORD , words @ .. ] => wasm::main( words ) ,
		[ "stop-soon" ] => update( &Step::StopSoon , out ) ,
		[ "close" ] => update( &Step::Close , out ) ,
		[ "try-live" ] => update( &Step::TryLive , out ) ,
		[ "open" ] => update( &Step::Open , out ) ,
		[ "went-back" ] => {
			let why = io::read_to_string( io::stdin() ).context( "why it went back" )?;
			update( &Step::WentBack( why ) , out )
		}
		[ "health" ] => check_health( config::load()?.0.port ) ,
		[ "owner-link" , with @ .. ] => owner_link( with ) ,
		[ "invite" , instance ] => invite( instance , None ) ,
		[ "invite" , instance , "--role" , role ] => invite( instance , Some( role ) ) ,
		[ "maintenance" , "end" ] => end_maintenance( out ) ,
		[ "carry" , "list" ] => carry_list( out ) ,
		[ "start-over" ] => start_over( false , out ) ,
		[ "start-over" , "--back" ] => start_over( true , out ) ,
		#[ cfg( feature = "portal" ) ]
		[ "portal-connect" , rest @ .. ] => portal_connect( rest , out ) ,
		[ "new-secret-key" ] => new_secret_key( out ) ,
		[ "add-app" , file ] => add_app( file , out ) ,
		[ "build" , lambda ] => build( lambda , false , out ) ,
		[ "build" , lambda , "--fresh" ] => build( lambda , true , out ) ,
		[ "releases" ] => releases( false , out ) ,
		[ "releases" , "--wait" ] => releases( true , out ) ,
		[ "releases" , "--wait" , "--with" , file ] => wait_far( file , None , out ) ,
		[ "releases" , "--wait" , commit , "--with" , file ] => wait_far( file , Some( commit ) , out ) ,
		[ "call" , verb , "--with" , file ] => {
			far::call( &Far::read( Path::new( file ) )? , verb , None , out )
		}
		[ "call" , verb , "--with" , file , "--account" , account ] => {
			far::call( &Far::read( Path::new( file ) )? , verb , Some( account ) , out )
		}
		[ "script-library" ] => Ok( out.write_all( script_library()?.as_bytes() )? ) ,
		[ "add-repo" , name , address ] => add_repo( name , address , false , out ) ,
		[ "add-repo" , name , address , "--token" ] => add_repo( name , address , true , out ) ,
		[ "go-back" , name ] => go_back( name , None , out ) ,
		[ "go-back" , name , commit ] => go_back( name , Some( commit ) , out ) ,
		[ "follow" , name ] => follow( name , out ) ,
		[ "save-keys" ] => save_keys( out ) ,
		[ "backups" ] => backups( out ) ,
		[ "export" , wanted @ .. ] if !wanted.is_empty() => export( wanted , out ) ,
		[ "pack" , app ] => control::pack( &config::load()?.0.control_dir , app , out ) ,
		[ "import" , rest @ .. ] => import( rest , out ) ,
		[ "backup" , rest @ .. ] => backup( rest , out ) ,
		[ "restore" , "local" ] => restore_local( out ) ,
		[ "restore" , "names" , folder , rest @ .. ] => restore_names( folder , rest , out ) ,
		[ "restore" , "settings" , folder , rest @ .. ] => restore_settings( folder , rest , out ) ,
		[ "restore" , folder , rest @ .. ] if rest.contains( &"--only" ) => {
			restore_part( folder , rest , out )
		}
		[ "restore" , folder , rest @ .. ] => restore( folder , rest , out ) ,
		[ "try-data" ] => try_data( out ) ,
		[ "test-backup" , folder ] => test_backup( folder , 0 , out ) ,
		[ "test-backup" , folder , "--took" , seconds ] => {
			test_backup( folder , seconds.parse().context( "the seconds" )? , out )
		}
		[ "check" , rest @ .. , "--with" , file ] => {
			let names = Far::read( Path::new( file ) )?.lambdas()?;
			check_repo( rest , Some( &names ) , out )
		}
		[ "check" , rest @ .. ] => check_repo( rest , None , out ) ,
		[ "call" , folder , lambda ] => check::call( Path::new( folder ) , lambda , out ) ,
		[ "built-from" , folder , lambda ] => check::built_from( Path::new( folder ) , lambda , out ) ,
		[ "version" ] => Ok( writeln!( out , "{COMMIT}" )? ) ,
		[ "help" | "-h" | "--help" ] => usage( out ) ,
		// A mistyped command must not start the host by accident.
		_ => {
			usage( &mut io::stderr() )?;
			bail!( "there is no such command" );
		}
	}
}

fn usage( out: &mut dyn Write ) -> Result<()> {
	write!(
		out ,
		"Usage:
  host serve                   run the host
  host health                  check that the host on this machine is up
  host owner-link [--sign-out] [--reset-2fa]
                               print a sign-in link for the owner; --sign-out also signs out every
                               browser, and --reset-2fa takes away the owner's codes, for a phone
                               that is lost; the host has to be running
  host invite <instance> [--role user]
                               print a link that gives somebody new an account in an instance; it
                               works once, for 7 days; a role is viewer, user, admin or
                               instance-admin; the host has to be running
  host start-over [--back]     for an owner who has lost every device, passkey and the recovery key:
                               the next owner-link leads to new ones; docs that only the old ones
                               open go to the trash; --back undoes it within 30 days, if the
                               recovery key turned up; the host has to be running
  host maintenance end         end the planned maintenance, or call it off; the host has to be running
  host carry list              show who is being moved to another instance, and how far that is; the
                               host has to be running
  host new-secret-key          give the host another secret.key, if someone may have seen it; the
                               host must not be running, so use docker/host.sh new-secret-key
  host add-app <file>          add an app, or replace the one with the same slug; - reads it from
                               stdin; the host has to be running
  host build <lambda> [--fresh]
                               build the image of a lambda such as tools/lambdas/send-report from
                               its Dockerfile once more, or try again what has failed; --fresh
                               downloads everything again; the host has to be running
  host add-repo <name> <address> [--token]
                               add a Git repo with pages and lambdas, such as
                               https://github.com/owner/repo; --token asks for the token that a
                               private one needs
  host releases [--wait]       show how far every page and lambda is; --wait looks for new commits
                               first, waits until all of it is done, and fails if any did
  host releases --wait [commit] --with <file>
                               do that for a host elsewhere and one commit, which is the newest one
                               of this folder if none is given; <file> has an API key that reads
                               releases
  host call <verb> --with <file> [--account <id>]
                               ask a host elsewhere with an API key; the input is JSON on stdin, and
                               the result goes to stdout; <file> is the one that the screen for a new
                               key gives, and only you may be able to read it
  host script-library          print the library with which scripts in Node or a browser do the same
  host go-back <name> [commit] go back to the version before, or to that of a commit, and stay there
  host follow <name>           let one that went back take new commits again
  host save-keys               print new keys that open backups, for the owner to save; the code at
                               the end is typed in on the host's own screen
  host backups                 show what is backed up
  host export <what>...        write an export to stdout; <what> is the slug of an app,
                               collection:<name> or doc:<collection>/<id>, and the first line of
                               stdin is a passphrase for it; docker/host.sh asks for that
  host pack <app>              write the app with this slug to stdout as a folder in a tar file, with
                               its code and no docs; docker/pack.sh makes a container of it
  host import -                bring an export from stdin, after a line with its passphrase, show
                               what is in it, and print an ID
  host import --take <id> [--data-only | --replace | --as <slug>]
                               take it in: without the app, in the place of the one with its slug, or
                               under another slug
  host import --drop <id>      forget it
  host backup next|read|done|listed|failed|local
                               what docker/backup.sh uses to send backups
  host serve --closed <name>   run it, but let nobody in before host open; the name is that of this
                               start, and once it was opened it is open after each restart
  host stop-soon|close|try-live|open|went-back
                               what docker/run.sh uses to put a new version in the place of the old
  host restore <folder> [--from <day>] [--without-missing]
                               put a backup back into this empty folder; it reads the keys that were
                               saved from stdin, and <folder> is laid out like the backups are;
                               docker/restore.sh does all of it
  host restore <folder> --only <what> --to <file> [--from <day>] [--without-missing]
                               make an export of a part of a backup, for the host to import; <what>
                               is app:<slug>, collection:<name> or doc:<collection>/<id>, and can be
                               given more than once; a line with a passphrase comes before the keys
  host restore local           put the records back that this host copied before its last update; the
                               host must not be running, so use docker/restore.sh local
  host restore names <folder> [--from <day>]
                               print which files a backup needs; the keys come from stdin too
  host restore settings <folder> [--from <day>]
                               put only config.yaml and secret.key back
  host try-data                look if every record, doc and file here can be opened and is right;
                               the host must not be running
  host test-backup <folder> [--took <seconds>]
                               put the newest backup back for a moment, look at all of it, and print
                               the signed report; the keys come from stdin, and the seconds are what
                               getting the backup took
  host check [folder] [--run] [--with <file>]
                               say what is wrong with a repo of pages and lambdas before it is pushed;
                               --run also calls the lambdas that changed since the last push with
                               their samples, on this machine and without a sandbox; --with asks a
                               host elsewhere whether it has the lambdas of other repos, with an API
                               key that reads releases
  host call <folder> lambdas/<name>
                               give a lambda of that repo the call on stdin, on this machine and
                               without a sandbox, and print its answer
  host built-from <folder> lambdas/<name>
                               print the hash of the files that a main.wasm was built from, for
                               main.wasm.from; scripts/wasm.sh of a repo does that
{}  host version                 print the commit it was built from
" ,
		config::USAGE
	)?;
	#[ cfg( feature = "portal" ) ]
	write!(
		out ,
		"  host portal-connect [--days <days>] [--sign-me-in]
                               print a new key for ProjectPortal, which takes the place of the one
                               before; it works for 365 days if --days does not say less;
                               --sign-me-in lets the portal sign the owner in, without the docs
"
	)?;
	Ok( () )
}

/// What the host says when there is nothing to say.
fn good() -> Json {
	Json::object( [ ( "problem" , Json::Null ) ] )
}

/// Why something did not work, as an answer.
fn problem_of( error: &anyhow::Error ) -> Json {
	Json::object( [ ( "problem" , format!( "{error:#}" ).into() ) ] )
}

/// The first line of stdin.
fn read_phrase() -> Result<Zeroizing<String>> {
	let mut line = Zeroizing::new( String::new() );
	io::stdin().read_line( &mut line ).context( "the passphrase" )?;
	Ok( Zeroizing::new( line.trim_end_matches( [ '\r' , '\n' ] ).to_owned() ) )
}

fn export( wanted: &[ &str ] , out: &mut dyn Write ) -> Result<()> {
	control::export( &config::load()?.0.control_dir , wanted , &read_phrase()? , out )
}

/// What docker/host.sh import does, in steps: it asks the owner between them.
fn import( arguments: &[ &str ] , out: &mut dyn Write ) -> Result<()> {
	let folder = config::load()?.0.control_dir;
	match arguments {
		[ "-" ] => {
			let phrase = read_phrase()?;
			let ( id , said ) = control::import( &folder , &phrase , &mut io::stdin() )?;
			eprintln!( "{said}" );
			writeln!( out , "{id}" )?;
		}
		[ "--drop" , id ] => control::drop_import( &folder , id )? ,
		[ "--take" , id , rest @ .. ] => {
			let ( app , slug ) = match rest {
				[] => ( None , None ) ,
				[ "--data-only" ] => ( Some( "skip" ) , None ) ,
				[ "--replace" ] => ( Some( "replace" ) , None ) ,
				[ "--as" , slug ] => ( Some( "add" ) , Some( *slug ) ) ,
				_ => bail!( "an import takes --data-only, --replace or --as <slug>" ) ,
			};
			writeln!( out , "{}" , control::take_import( &folder , id , app , slug )? )?;
		}
		_ => bail!( "there is no such command. See host help" ) ,
	}
	Ok( () )
}

/// Makes the keys here and not in the running host, which never sees the private halves.
fn save_keys( out: &mut dyn Write ) -> Result<()> {
	let ( settings , _ ) = config::load()?;
	let ( secret , made ) = config::load_secret( &settings )?;
	if made {
		bail!( "there was no secret.key, so the host was never started. Start it first" );
	}
	let saved = Saved::new( secret );
	control::new_keys( &settings.control_dir , &saved.public() )?;
	let day = Timestamp::now().to_zoned_datetime( TimeZone::system() ).date().to_string();
	write!( out , "{}" , *saved.to_text( &settings.address , &day ) )?;
	out.flush()?;
	eprintln!(
		"\nSave all of it where only you can get to it, such as in a password manager, and not on this \
		machine. The host does not have it. Then type the code of the last line on the host's own \
		screen. Until then these keys do not count."
	);
	Ok( () )
}

/// The host's part of an update.
fn update( step: &Step , out: &mut dyn Write ) -> Result<()> {
	let said = control::update( &config::load()?.0.control_dir , step )?;
	Ok( writeln!( out , "{said}" )? )
}

fn backups( out: &mut dyn Write ) -> Result<()> {
	let shown = control::backups( &config::load()?.0.control_dir )?;
	let shown: serde_json::Value = serde_json::from_str( &shown.to_string() )?;
	let text = |value: &serde_json::Value| value.as_str().unwrap_or_default().to_owned();
	let megabytes = |value: &serde_json::Value| value.as_u64().unwrap_or( 0 ).div_ceil( 1_000_000 );
	if shown[ "keys_since" ].is_null() {
		writeln!( out , "There are none yet, because the keys are not saved: host save-keys" )?;
		return Ok( () );
	}
	if text( &shown[ "to" ] ).is_empty() {
		writeln!(
			out ,
			"There are none, because backups.to in config.yaml does not say where they go"
		)?;
		return Ok( () );
	}
	for item in shown[ "items" ].as_array().into_iter().flatten() {
		let lost = if item[ "is_there" ] == true { "" } else { ", lost" };
		writeln!(
			out ,
			"{}  {} files, {} MB{lost}" ,
			text( &item[ "at" ] ) ,
			item[ "files" ] ,
			megabytes( &item[ "bytes" ] )
		)?;
	}
	writeln!( out , "{} MB in {}" , megabytes( &shown[ "bytes" ] ) , text( &shown[ "to" ] ) )?;
	if !shown[ "problem" ].is_null() {
		bail!( "{}" , text( &shown[ "problem" ] ) );
	}
	Ok( () )
}

/// What docker/backup.sh asks and says. What rclone said comes from stdin.
fn backup( arguments: &[ &str ] , out: &mut dyn Write ) -> Result<()> {
	let folder = config::load()?.0.control_dir;
	let said = || io::read_to_string( io::stdin() ).context( "what rclone said" );
	match arguments {
		[ "next" ] => {
			let ( next , to ) = control::backup_next( &folder )?;
			// The place is last, because it can have spaces.
			match next {
				Next::Nothing => writeln!( out , "nothing" )? ,
				Next::Send( name , size ) => writeln!( out , "send {name} {size} {to}" )? ,
				Next::Delete( name ) => writeln!( out , "delete {name} 0 {to}" )? ,
				Next::List => writeln!( out , "list all 0 {to}" )? ,
			}
			Ok( () )
		}
		[ "read" , name ] => control::backup_read( &folder , name , out ) ,
		[ "done" , name ] => control::backup_done( &folder , name , &said()? ) ,
		[ "listed" ] => control::backup_listed( &folder , &said()? ) ,
		[ "failed" ] => control::backup_failed( &folder , &said()? ) ,
		[ "local" ] => {
			let size = control::backup_local( &folder )?.div_ceil( 1_000_000 );
			Ok( writeln!( out , "A copy of {size} MB is on this disk" )? )
		}
		_ => bail!( "there is no such command. See host help" ) ,
	}
}

/// The keys that the owner saved. They are only in memory here.
fn read_saved_keys() -> Result<Vec<Saved>> {
	let text = Zeroizing::new( io::read_to_string( io::stdin() ).context( "the saved keys" )? );
	restore::read_keys( &text )
}

/// What `host restore` can be told: the day, and whether to go on without what is missing.
fn restore_options<'a>( mut rest: &[ &'a str ] ) -> Result<( Option<&'a str> , bool )> {
	let ( mut day , mut without_missing ) = ( None , false );
	loop {
		rest = match rest {
			[] => return Ok( ( day , without_missing ) ) ,
			[ "--from" , from , rest @ .. ] => {
				let _: jiff::civil::Date =
					from.parse().context( "--from takes a day like 2027-01-31" )?;
				day = Some( *from );
				rest
			}
			[ "--without-missing" , rest @ .. ] => {
				without_missing = true;
				rest
			}
			[ other , .. ] => bail!( "{other} is unknown. See host help" ) ,
		};
	}
}

fn restore_names( folder: &str , rest: &[ &str ] , out: &mut dyn Write ) -> Result<()> {
	let ( day , _ ) = restore_options( rest )?;
	for name in restore::needed( Path::new( folder ) , &read_saved_keys()? , day )? {
		writeln!( out , "{name}" )?;
	}
	Ok( () )
}

fn restore_settings( folder: &str , rest: &[ &str ] , out: &mut dyn Write ) -> Result<()> {
	let ( day , _ ) = restore_options( rest )?;
	let file = config::usual_file()?;
	restore::settings( Path::new( folder ) , &read_saved_keys()? , day , &file )?;
	writeln!( out , "Put back {} and its secret.key" , file.display() )?;
	Ok( () )
}

fn restore( folder: &str , rest: &[ &str ] , out: &mut dyn Write ) -> Result<()> {
	let ( day , without_missing ) = restore_options( rest )?;
	let keys = read_saved_keys()?;
	let order = Order {
		from: Path::new( folder ) ,
		keys: &keys ,
		config_file: &config::usual_file()? ,
		data_dir: None ,
		day ,
		without_missing ,
		with_deleted: false ,
	};
	let done = restore::restore( &order , out )?;
	for missing in &done.missing {
		writeln!( out , "Left out: {missing}" )?;
	}
	let moment = done.at.to_zoned_datetime( TimeZone::system() ).strftime( "%Y-%m-%d %H:%M" );
	writeln!( out , "Everything is as it was at {moment}, in {}" , done.data_dir.display() )?;
	writeln!(
		out ,
		"{} files, and {} things that were deleted for good since then are gone" ,
		done.files , done.applied.gone
	)?;
	let restore::Applied { schedules , messages , ended , .. } = done.applied;
	if ended > 0 {
		writeln!(
			out ,
			"{ended} webhooks, drop boxes, connected services or public sites were removed or changed \
			since then, so they do not work as they did. Look at them on their screens"
		)?;
	}
	if schedules > 0 {
		writeln!(
			out ,
			"{schedules} schedules had a run that was due since then. It is not made up for"
		)?;
	}
	if messages > 0 {
		writeln!( out , "{messages} messages to webhooks waited then. They are not sent again" )?;
	}
	writeln!( out , "Everyone has to sign in again. The owner can use the recovery key" )?;
	Ok( () )
}

fn restore_local( out: &mut dyn Write ) -> Result<()> {
	let ( settings , _ ) = config::load()?;
	let ( secret , made ) = config::load_secret( &settings )?;
	ensure!( !made , "there was no secret.key" );
	let done = restore::local( &settings.data_dir , secret )?;
	let Some( at ) = done.at else {
		return Ok( writeln!( out , "What was ended in the middle is done now" )? );
	};
	let moment = at.to_zoned_datetime( TimeZone::system() ).strftime( "%Y-%m-%d %H:%M" );
	writeln!( out , "Everything is as it was at {moment}. What was there is in backups/replaced" )?;
	if !done.stays_signed_in {
		writeln!(
			out ,
			"What was there did not say who may get in, so everyone has to sign in again. The owner \
			can use the recovery key"
		)?;
	}
	Ok( () )
}

/// Makes an export of a part of a backup. The first line of stdin is a passphrase for it, and after
/// that come the keys.
fn restore_part( folder: &str , rest: &[ &str ] , out: &mut dyn Write ) -> Result<()> {
	let ( mut only , mut to , mut others ) = ( Vec::new() , None , Vec::new() );
	let mut rest = rest.iter().copied();
	while let Some( one ) = rest.next() {
		match one {
			"--only" => only.push( rest.next().context( "--only takes app:<slug> or the like" )? ) ,
			"--to" => to = Some( rest.next().context( "--to takes a file" )? ) ,
			_ => others.push( one ) ,
		}
	}
	let ( day , without_missing ) = restore_options( &others )?;
	let ( wanted , to ) = ( Wanted::read( only )? , to.context( "--to <file> says where it goes" )? );
	let phrase = read_phrase()?;
	let keys = read_saved_keys()?;
	let part = Part {
		from: Path::new( folder ) ,
		keys: &keys ,
		day ,
		without_missing ,
		wanted: &wanted ,
		phrase: &phrase ,
		to: Path::new( to ) ,
	};
	let size = restore::take_part( &part , &env::current_dir()?.join( "opened" ) , out )?;
	writeln!( out , "Wrote {to}, {} MB. Import it on the host" , size.div_ceil( 1_000_000 ) )?;
	Ok( () )
}

fn try_data( out: &mut dyn Write ) -> Result<()> {
	let ( settings , _ ) = config::load()?;
	let ( secret , made ) = config::load_secret( &settings )?;
	ensure!( !made , "there was no secret.key" );
	let found = restore::try_data( &settings.data_dir , secret )?;
	writeln!(
		out ,
		"{} records, {} docs, {} copies, {} notes, {} files, {} versions, {} files of sites and {} lists" ,
		found.records ,
		found.docs ,
		found.copies ,
		found.notes ,
		found.files ,
		found.versions ,
		found.sites ,
		found.lists
	)?;
	if found.unknown > 0 {
		writeln!(
			out ,
			"{} of these have nothing that they could be compared with" ,
			found.unknown
		)?;
	}
	for wrong in &found.wrong {
		writeln!( out , "{wrong}" )?;
	}
	ensure!( found.wrong.is_empty() , "{} things are not right" , found.wrong.len() );
	writeln!( out , "All of it is right" )?;
	Ok( () )
}

/// Runs in an empty folder, and leaves nothing there that is open.
fn test_backup( folder: &str , took: u64 , out: &mut dyn Write ) -> Result<()> {
	let keys = read_saved_keys()?;
	let before = Duration::from_secs( took );
	let ( report , is_good ) = restore::test( Path::new( folder ) , &keys , before , &mut io::stderr() )?;
	writeln!( out , "{report}" )?;
	ensure!( is_good , "the backup is not good" );
	Ok( () )
}

fn owner_link( with: &[ &str ] ) -> Result<()> {
	let ( mut signs_out , mut resets ) = ( false , false );
	for argument in with {
		match *argument {
			"--sign-out" => signs_out = true ,
			"--reset-2fa" => resets = true ,
			_ => bail!( "owner-link takes --sign-out and --reset-2fa" ) ,
		}
	}
	let ( settings , _ ) = config::load()?;
	let link = control::owner_link( &settings.control_dir , signs_out , resets )?;
	println!( "{}" , link.address );
	let ends = link.ends.to_zoned_datetime( TimeZone::system() );
	eprintln!(
		"\nOpen it and press the button. It works once, until {}, and earlier ones that were not \
           used have ended." ,
		ends.strftime( "%H:%M on %-d %B" )
	);
	Ok( () )
}

fn invite( instance: &str , role: Option<&str> ) -> Result<()> {
	let link = control::invite( &config::load()?.0.control_dir , instance , role )?;
	println!( "{}" , link.address );
	let ends = link.ends.to_zoned_datetime( TimeZone::system() );
	eprintln!(
		"\nWhoever opens it gets an account of their own. It works once, until {}." ,
		ends.strftime( "%H:%M on %-d %B" )
	);
	Ok( () )
}

fn end_maintenance( out: &mut dyn Write ) -> Result<()> {
	let was_there = control::end_maintenance( &config::load()?.0.control_dir )?;
	let said = if was_there {
		"The maintenance is over"
	} else {
		"There was no maintenance, now or planned"
	};
	Ok( writeln!( out , "{said}" )? )
}

fn carry_list( out: &mut dyn Write ) -> Result<()> {
	for one in control::carries( &config::load()?.0.control_dir )? {
		writeln!( out , "{one}" )?;
	}
	Ok( () )
}

fn start_over( is_back: bool , out: &mut dyn Write ) -> Result<()> {
	control::start_over( &config::load()?.0.control_dir , is_back )?;
	let next = if is_back {
		"The older owner list is back, with its docs. Sign in with the older recovery key"
	} else {
		"The owner is signed out everywhere. Get a link with host owner-link, which leads to a new recovery key.\n\
		If the old one turns up within 30 days: host start-over --back"
	};
	Ok( writeln!( out , "{next}" )? )
}

#[ cfg( feature = "portal" ) ]
fn portal_connect( arguments: &[ &str ] , out: &mut dyn Write ) -> Result<()> {
	let ( mut days , mut lets_in ) = ( 365 , false );
	let mut rest = arguments.iter();
	while let Some( argument ) = rest.next() {
		match *argument {
			"--days" => {
				let given = rest.next().context( "say how many days, such as --days 90" )?;
				days = given.parse().context( "the days" )?;
			}
			"--sign-me-in" => lets_in = true ,
			_ => bail!( "portal-connect takes --days <days> and --sign-me-in" ) ,
		}
	}
	let ( settings , _ ) = config::load()?;
	let key = control::portal_connect( &settings.control_dir , days , lets_in )?;
	writeln!( out , "{key}" )?;
	out.flush()?;
	eprintln!(
		"\nIt is shown only now. Add this app in ProjectPortal with the address {} and this key. The \
		one before does not work any more." ,
		settings.address
	);
	Ok( () )
}

fn new_secret_key( out: &mut dyn Write ) -> Result<()> {
	let fingerprint = reseal::run( &config::load()?.0 )?;
	writeln!(
		out ,
		"The host has a new secret.key, and with it another fingerprint: {fingerprint}\n\
		The old key is beside it, because older backups need it.\n\
		Everyone has to sign in again, first with a link from host owner-link.\n\
		There are no new backups until the keys are saved again: host save-keys"
	)?;
	Ok( () )
}

fn add_app( file: &str , out: &mut dyn Write ) -> Result<()> {
	let ( settings , _ ) = config::load()?;
	// In a container, a file of the machine can only come in this way.
	let text = if file == "-" {
		io::read_to_string( io::stdin() ).context( "stdin" )?
	} else {
		fs::read_to_string( file ).with_context( || file.to_owned() )?
	};
	let added = control::add_app( &settings.control_dir , &text )?;
	let done = if added.replaced { "Replaced" } else { "Added" };
	let place = added.address.unwrap_or_else( || format!( "{}/{}" , settings.address , added.slug ) );
	writeln!( out , "{done} {} at {place}" , added.name )?;
	for collection in added.collections {
		writeln!( out , "Made the collection {collection}" )?;
	}
	Ok( () )
}

fn build( lambda: &str , is_fresh: bool , out: &mut dyn Write ) -> Result<()> {
	let ( settings , _ ) = config::load()?;
	eprintln!( "Building {lambda}. This can take some minutes" );
	let report = control::build( &settings.control_dir , lambda , is_fresh )?;
	write!( out , "{}" , report.log )?;
	for refused in report.refused {
		writeln!( out , "{refused}" )?;
	}
	if let Some( problem ) = report.problem {
		bail!( "{lambda} is not built: {problem}" );
	}
	writeln!( out , "Built {lambda} in {:.1} s" , report.took.as_secs_f64() )?;
	Ok( () )
}

fn releases( waits: bool , out: &mut dyn Write ) -> Result<()> {
	let folder = config::load()?.0.control_dir;
	let status = if waits { wait_for_releases( &folder )? } else { control::releases( &folder , 0 )? };
	show( &status.repos , out )
}

/// Checks a repo. `names` are the lambdas that a host elsewhere has.
fn check_repo(
	arguments: &[ &str ] ,
	names: Option<&BTreeSet<String>> ,
	out: &mut dyn Write ,
) -> Result<()> {
	let ( folder , runs ) = match arguments {
		[] => ( "." , false ) ,
		[ "--run" ] => ( "." , true ) ,
		[ folder , "--run" ] | [ "--run" , folder ] => ( *folder , true ) ,
		[ folder ] if !folder.starts_with( '-' ) => ( *folder , false ) ,
		_ => bail!( "check takes a folder, --run and --with <file>" ) ,
	};
	check::run( Path::new( folder ) , runs , names , out )
}

/// Waits for a commit on a host elsewhere, or for the newest one of this folder.
fn wait_far( file: &str , commit: Option<&str> , out: &mut dyn Write ) -> Result<()> {
	let far = Far::read( Path::new( file ) )?;
	let commit = match commit {
		Some( commit ) => commit.to_owned() ,
		None => {
			let said = Program::new( "git" ).args( [ "rev-parse" , "HEAD" ] ).output()?;
			ensure!( said.status.success() , "this folder is not in a Git repo, so name a commit" );
			String::from_utf8( said.stdout )?.trim().to_owned()
		}
	};
	far::wait_for( &far , &commit , out )
}

fn wait_for_releases( folder: &Path ) -> Result<Status> {
	let look = control::look( folder )?;
	loop {
		let status = control::releases( folder , look )?;
		if status.is_done {
			return Ok( status );
		}
		sleep( LOOK_AGAIN );
	}
}

fn show( repos: &[ RepoStatus ] , out: &mut dyn Write ) -> Result<()> {
	for repo in repos {
		writeln!( out , "{} {}" , repo.name , repo.commit.as_deref().unwrap_or( "(nothing yet)" ) )?;
		if let Some( problem ) = &repo.problem {
			writeln!( out , "  cannot be read: {problem}" )?;
		}
		for part in &repo.parts {
			let reason =
				part.reason.as_ref().map( |reason| format!( ": {reason}" ) ).unwrap_or_default();
			writeln!( out , "  {:<9}{}{reason}" , part.state , part.name )?;
		}
	}
	if repos.iter().any( RepoStatus::has_failed ) {
		bail!( "not everything is live" );
	}
	Ok( () )
}

fn add_repo( name: &str , address: &str , has_token: bool , out: &mut dyn Write ) -> Result<()> {
	let folder = config::load()?.0.control_dir;
	let token = if has_token {
		eprintln!( "Paste the token and press Enter" );
		let mut line = Zeroizing::new( String::new() );
		io::stdin().read_line( &mut line )?;
		Some( Hidden::new( line.trim().to_owned() ) )
	} else {
		None
	};
	control::add_repo( &folder , name , address , token.as_ref() )?;
	writeln!( out , "Added {name}. Its pages and lambdas are built and checked now" )?;
	let mut status = wait_for_releases( &folder )?;
	status.repos.retain( |repo| repo.name == name );
	show( &status.repos , out )
}

fn go_back( name: &str , commit: Option<&str> , out: &mut dyn Write ) -> Result<()> {
	let folder = config::load()?.0.control_dir;
	let ( commit , others ) = control::go_back( &folder , name , commit )?;
	writeln!( out , "{name} is back on {commit}, and stays there until: host follow {name}" )?;
	if !others.is_empty() {
		writeln!(
			out ,
			"These went live together with the version it had, and may have to go back too:"
		)?;
		for other in others {
			writeln!( out , "  {other}" )?;
		}
	}
	Ok( () )
}

fn follow( name: &str , out: &mut dyn Write ) -> Result<()> {
	control::follow( &config::load()?.0.control_dir , name )?;
	writeln!( out , "{name} takes new commits again. See: host releases" )?;
	Ok( () )
}

/// Runs the host. With a port it is only for this machine, to see if its data is good: it begins
/// nothing by itself, and takes no commands. With a name it lets nobody in before `host open`.
fn serve( alone: Option<u16> , closed: Option<String> ) -> Result<()> {
	log::hide_panics();
	config::finish_change()?;
	let ( mut settings , warnings ) = config::load()?;
	if let Some( port ) = alone {
		( settings.port , settings.listen_host ) = ( port , Ipv4Addr::LOCALHOST.into() );
		settings.data_dir = env::current_dir()?.join( "data" );
		settings.sandboxes.runner = RunnerKind::Process;
	}
	for warning in warnings {
		log!( "[config] warning: {warning}" );
	}
	let ( secret , made ) = config::load_secret( &settings )?;
	if made {
		let file = settings.secret_file.display();
		log!( "[secret] made {file}. Back it up: nothing else can open the data" );
	}

	let keys = HostKeys::new( secret );
	let database = Database::open_host( &settings.data_dir , &keys )?;
	let pieces = Arc::new( Pieces::open( &settings.data_dir , &database )? );
	let pack = settings.pack.as_ref().map( |folder| Pack::open( folder , &settings.file ) );
	let pack = pack.transpose()?.map( Arc::new );
	if let Some( pack ) = &pack {
		pack.install( &pieces , &database )?;
	}
	let repos = settings.repos.iter().map( |repo| repo.name.clone() ).collect();
	let kept = releases::kept( &pieces , &database , &[] , repos )?;
	let people_settings = people::Settings {
		address: settings.address.clone() ,
		data_dir: settings.data_dir.clone() ,
		link_lasts: settings.link_lasts ,
		signing_in: settings.signing_in.clone() ,
		invite_lasts: settings.invite_lasts ,
		links: settings.links ,
		limits: settings.people.clone() ,
		has_backups: !settings.backups.to.is_empty() ,
		pack: pack.clone() ,
	};
	let connection_key = keys.connections.clone();
	let logs_database = Database::open_logs( &settings.data_dir , &keys )?;
	let keep_logs = pieces.all().iter().map( |piece| ( piece.id , piece.keep_logs ) ).collect();
	let logs = Logs::open( logs_database , settings.logs , keep_logs )?;
	let people = Arc::new( People::open( people_settings , database , keys )? );
	let link = settings.data_dir.join( "link" );
	let are_processes = settings.sandboxes.runner == RunnerKind::Processes;
	let has_sandboxes = settings.sandboxes.runner != RunnerKind::Process;
	let pass = Pass::random()?;
	let runner: Arc<dyn Runner> = if has_sandboxes {
		let images = Arc::new( Images::open( Arc::clone( &people ) , &kept.images )? );
		if let Some( pack ) = &pack {
			pack.add_images( &images )?;
		}
		Arc::new( FirecrackerRunner::new(
			link.clone() ,
			COMMIT ,
			pass.clone() ,
			kept ,
			images ,
			settings.images ,
		))
	} else {
		Arc::new( ProcessRunner::default() )
	};
	let sandboxes = Sandboxes::open(
		settings.sandboxes.clone() ,
		settings.people.clone() ,
		Arc::clone( &runner ) ,
		Arc::clone( &people ) ,
		&pieces.all() ,
	)?;
	let space = Space::new( &settings.data_dir , settings.disk , Arc::clone( &runner ) );
	let build_settings = releases::Settings {
		builds: settings.builds.clone() ,
		data_dir: settings.data_dir.clone() ,
		space: space.clone() ,
	};
	let files = Arc::new( Files::read( OWN_FILES )? );
	for page in pieces.all().iter().filter( |piece| piece.kind == PieceKind::Page ) {
		files.add( page )?;
	}
	if let Some( pack ) = &pack {
		// Before the app is read, which makes those that it does not find.
		pack.add_collections( &people )?;
	}
	let apps = Arc::new( Apps::open( &settings.data_dir , Arc::clone( &people ) , pieces )? );
	if let Some( pack ) = pack {
		pack.add_app( &people , &apps )?;
		let ( of , to ) = ( Arc::downgrade( &people ) , Arc::downgrade( &apps ) );
		people.after_setup( move || match ( of.upgrade() , to.upgrade() ) {
			( Some( people ) , Some( apps ) ) => pack.add_app( &people , &apps ) ,
			_ => Ok( () ) ,
		});
	}

	let home = Arc::new( Home::default() );
	home.watch( &settings.data_dir , settings.sandboxes.own_address.clone() )?;
	let runtime = tokio::runtime::Builder::new_multi_thread()
		.enable_all()
		.max_blocking_threads(
			THREADS
				+ sandboxes.most_calls()
				+ lambdas::MOST_PAUSES
				+ MOST_WAITING + MOST_LOOKUPS
				+ sites::MOST_WAITING
				+ services::MOST_WAITING ,
		)
		.build()?;
	let for_lambdas = runtime
		.block_on( async {
			if has_sandboxes {
				let private = settings.sandboxes.private_addresses.clone();
				let outside =
					Outside::new( Arc::clone( sandboxes.exits() ) , private , Arc::clone( &home ) );
				ForLambdas::at_socket( &link , pass , outside )
			} else {
				ForLambdas::at_port().await
			}
		})
		.with_context( || {
			if has_sandboxes {
				format!(
					"{} is made by docker/run.sh. Without it, sandboxes.runner has to be process" ,
					link.display()
				)
			} else {
				"the port for lambdas".to_owned()
			}
		})?;
	let lambdas = Arc::new( Lambdas::new(
		lambdas::Settings {
			address: for_lambdas.address( are_processes )? ,
			call_size: settings.call_size ,
		} ,
		Arc::clone( &people ) ,
		Arc::clone( &apps ) ,
		Arc::clone( &sandboxes ) ,
		Arc::clone( &logs ) ,
		Arc::clone( &home ) ,
	));

	let mut registry = Registry::default();
	people.register( &mut registry );
	apps.register( &mut registry );
	lambdas.register( &mut registry );
	let door = Arc::new( Door::default() );
	let jobs_settings = jobs::Settings {
		door: Arc::clone( &door ) ,
		note_size: settings.note_size ,
		longest: settings.longest_job ,
		private_wait: settings.updating.private_jobs ,
		space: space.clone() ,
	};
	let jobs =
		Jobs::open( jobs_settings , Arc::clone( &people ) , Arc::clone( &lambdas ) , Arc::clone( &logs ) )?;
	jobs.register( &mut registry );
	logs.register( Arc::clone( &people ) , &mut registry );
	LockVerbs { people: Arc::clone( &people ) , last: settings.locks_last }.register( &mut registry );
	let limits = Limits {
		doc: settings.doc_size ,
		call: settings.call_size ,
		batch: settings.batch_size ,
		piece: settings.piece_size ,
	};
	let docs_settings = docs::Settings {
		data_dir: settings.data_dir.clone() ,
		space: space.clone() ,
		limits ,
		time: docs::LONGEST ,
	};
	let docs = Docs::new( docs_settings , Arc::clone( &people ) );
	let sorter = Arc::clone( &docs );
	docs.take_calls_back_with( Arc::<Lambdas>::clone( &lambdas ) );
	Arc::clone( &docs ).register( &mut registry );
	let attached_settings = attached::Settings {
		data_dir: settings.data_dir.clone() ,
		space: space.clone() ,
		piece: settings.piece_size ,
		uploads: settings.uploads ,
	};
	let attached = Attached::new( attached_settings , Arc::clone( &people ) )?;
	Arc::clone( &attached ).register( &mut registry );
	Links::new( Arc::clone( &people ) , space.clone() ).register( &mut registry );
	let live =
		Live::new( Arc::clone( &docs ) , Arc::clone( &people ) , settings.messages , jobs.stopping() );
	live.register( &mut registry );
	let notes = Notes { people: Arc::clone( &people ) , live: Arc::clone( &live ) };
	let usage = Usage::new( Arc::clone( &people ) , Arc::clone( &apps ) , settings.usage );
	usage.register( &mut registry );
	let reports = Reports::new( Arc::clone( &people ) , Arc::clone( &apps ) , settings.reports );
	reports.register( &mut registry );
	let asking = Asking::new( Arc::clone( &people ) , Arc::clone( &apps ) , settings.asks_a_day );
	asking.register( &mut registry );
	let notices = Notices::new( notices::Parts {
		people: Arc::clone( &people ) ,
		apps: Arc::clone( &apps ) ,
		docs: Arc::clone( &docs ) ,
		live ,
		settings: settings.notifications.clone() ,
		texts: own_texts()? ,
		carry: Box::new( notices::carry::Curl::new( settings.data_dir.join( "pushes" ) ) ) ,
	});
	notices.register( &mut registry );
	let schedules = Schedules::new( schedules::Parts {
		people: Arc::clone( &people ) ,
		apps: Arc::clone( &apps ) ,
		docs: Arc::clone( &docs ) ,
		jobs: Arc::clone( &jobs ) ,
		sandboxes: Arc::clone( &sandboxes ) ,
	});
	schedules.register( &mut registry );
	let always = Always::new(
		always::Parts {
			people: Arc::clone( &people ) ,
			apps: Arc::clone( &apps ) ,
			lambdas: Arc::clone( &lambdas ) ,
			sandboxes: Arc::clone( &sandboxes ) ,
		} ,
		settings.always ,
	);
	always.register( &mut registry );
	let webhooks = Webhooks::new(
		Arc::clone( &people ) ,
		settings.sandboxes.private_addresses.clone() ,
		Box::new( hooks::Curl::new( Arc::clone( &home ) ) ) ,
	);
	webhooks.register( &mut registry );
	let incoming = Incoming::new( Arc::clone( &schedules ) , settings.address.clone() );
	incoming.register( &mut registry );
	let host = Host {
		people: Arc::clone( &people ) ,
		apps: Arc::clone( &apps ) ,
		lambdas ,
		docs ,
		attached: Arc::clone( &attached ) ,
		sandboxes: Arc::clone( &sandboxes ) ,
		runner ,
		logs: Arc::clone( &logs ) ,
		files: Arc::clone( &files ) ,
		config_file: settings.file.clone() ,
	};
	let engine = Engine::new( host , build_settings , settings.repos.clone() )?;
	let keeping = Keeping::new( Arc::clone( &engine ) , settings.removed )?;
	let backups = Backups::open(
		Arc::clone( &people ) ,
		settings.data_dir.clone() ,
		settings.file.clone() ,
		settings.backups.clone() ,
		settings.restore_test.clone() ,
	)?;
	let sender = Box::new( Curl );
	let alerts = Alerts::new( settings.alerts.clone() , Arc::clone( &people ) , own_texts()? , sender );
	let moving = Moving::open(
		Arc::clone( &engine ) ,
		settings.data_dir.clone() ,
		space.clone() ,
		settings.exports ,
	)?;
	let carrying = Carrying::open(
		Arc::clone( &people ) ,
		Arc::clone( &sorter ) ,
		Arc::clone( &apps ) ,
		settings.data_dir.clone() ,
		space.clone() ,
		settings.removed ,
	)?;
	carrying.register( &mut registry );
	carrying.sweep_often()?;
	carrying.mirror_often()?;
	let manage = Manage::new(
		Arc::clone( &engine ) ,
		Arc::clone( &jobs ) ,
		keeping ,
		Arc::clone( &backups ) ,
		Arc::clone( &alerts ) ,
		Arc::clone( &moving ) ,
	);
	manage.register( &mut registry );
	let told = Told {
		people: Arc::clone( &people ) ,
		docs: Arc::clone( &sorter ) ,
		manage: Arc::clone( &manage ) ,
	};
	let parts = sites::Parts {
		people: Arc::clone( &people ) ,
		apps: Arc::clone( &apps ) ,
		attached: Arc::clone( &attached ) ,
		space: space.clone() ,
		data_dir: settings.data_dir.clone() ,
		settings: settings.sites.kept ,
	};
	Sites::open( parts )?.register( &mut registry );
	let services = services::Settings {
		services: settings.services.clone() ,
		address: settings.address.clone() ,
	};
	Services::new( services , Arc::clone( &people ) , Arc::clone( &apps ) ).register( &mut registry );
	let clients = Clients::new( Arc::clone( &people ) , Arc::clone( &apps ) );
	clients.register( &mut registry );
	let api_keys =
		ApiKeys::new( Arc::clone( &people ) , Arc::clone( &apps ) , clients , settings.api_keys );
	api_keys.register( &mut registry );
	let keys = Arc::clone( &api_keys );
	schedules
		.ask_keys( move |key , account , app , lambda| keys.still_calls( key , account , app , lambda ) );
	registry.add_describe( limits );
	#[ cfg( feature = "portal" ) ]
	let portal = projectlambda::portal::Portal::new( Arc::clone( &people ) );
	#[ cfg( feature = "portal" ) ]
	portal.register( &mut registry );
	let retry_settings = retries::Settings { keep: settings.retry_keys , space };
	let retries = Arc::new( Retries::new( retry_settings , Arc::clone( &people ) ) );
	let dispatcher = Dispatcher::new( registry , people.clone() )
		.with_retries( retries )
		.with_api_keys( api_keys.clone() );
	let dispatcher = Arc::new( dispatcher );
	let mcp = Mcp::new( Arc::clone( &dispatcher ) , api_keys );
	let update = Update::new(
		settings.updating ,
		Arc::clone( &door ) ,
		Arc::clone( &jobs ) ,
		Arc::clone( &always ) ,
		Arc::clone( &engine ) ,
		Arc::clone( &dispatcher ) ,
		closed ,
	);

	runtime.block_on( async {
		let place = ( settings.listen_host , settings.port );
		let listener =
			TcpListener::bind( place ).await.with_context( || format!( "port {}" , settings.port ) )?;
		// Last, because from here on commands and signals work.
		let stop = [ signal( SignalKind::interrupt() )? , signal( SignalKind::terminate() )? ];
		let ( link_maker , adder ) = ( Arc::clone( &people ) , Arc::clone( &apps ) );
		let for_commands = Arc::clone( &engine );
		let for_reports = Arc::clone( &backups );
		let starter = Arc::clone( &sorter );
		let updated = Arc::clone( &update );
		let teller = Arc::clone( &alerts );
		let mover = Arc::clone( &moving );
		let carried = Arc::clone( &carrying );
		let note = move |what: &str , about: &str| link_maker.note_as( By::Machine , what , about );
		let link_maker = Arc::clone( &people );
		let is_packed = people.pack().is_some();
		let packer = Arc::clone( &engine );
		#[ cfg( feature = "portal" ) ]
		let connected = Arc::clone( &portal );
		let answer = move |command| match command {
			Command::AddApp( _ ) if is_packed => {
				let problems = vec![ ONLY_APP.to_owned() ];
				Ok( Json::object( [ ( "problems" , problems.into() ) ] ) )
			}
			Command::AddRepo { .. } | Command::Pack { .. } if is_packed => {
				Ok( Json::object( [ ( "problem" , ONLY_APP.into() ) ] ) )
			}
			Command::OwnerLink { signs_out , resets } => {
				if signs_out {
					link_maker.end_all_sessions()?;
				}
				if resets {
					link_maker.reset_owner_second()?;
					note( "owner_link_reset_2fa" , "" )?;
				}
				let link = link_maker.owner_link()?;
				note( if signs_out { "owner_link_sign_out" } else { "owner_link" } , "" )?;
				teller.tell( "owner_link" )?;
				Ok( link.into() )
			}
			Command::Invite { instance , role } => {
				match link_maker.invite( &instance , role.as_deref() ) {
					Ok( link ) => {
						note( "invite" , &instance )?;
						Ok( link.into() )
					}
					Err( error ) => {
						let problem = error.downcast::<Failure>()?.message;
						Ok( Json::object( [ ( "problem" , Json::from( problem.to_string() ) ) ] ) )
					}
				}
			}
			#[ cfg( feature = "portal" ) ]
			Command::PortalConnect { days , lets_in } => {
				Ok( match connected.connect( days , lets_in , None )? {
					Ok( key ) => {
						note( "portal_connect" , "" )?;
						teller.tell( "portal_connect" )?;
						Json::object( [ ( "key" , key.into() ) ] )
					}
					Err( problem ) => Json::object( [ ( "problem" , problem.into() ) ] ) ,
				})
			}
			Command::EndMaintenance => {
				let was_there = link_maker.end_maintenance()?;
				if was_there {
					note( "maintenance.end" , "" )?;
				}
				Ok( Json::object( [ ( "was_there" , was_there.into() ) ] ) )
			}
			Command::Carries => Ok( Json::object( [ ( "carries" , carried.lines()?.into() ) ] ) ) ,
			Command::StartOver { is_back } => {
				let problem = starter.start_over( is_back )?.err().map( str::to_owned );
				if problem.is_none() {
					teller.tell( "start_over" )?;
				}
				Ok( Json::object( [ ( "problem" , problem.into() ) ] ) )
			}
			Command::AddApp( file ) => Ok( match adder.add( &file )? {
				Ok( added ) => {
					note( "add_app" , &added.slug )?;
					added.into()
				}
				Err( problems ) => {
					let lines: Vec<_> = problems.iter().map( ToString::to_string ).collect();
					Json::object( [ ( "problems" , lines.into() ) ] )
				}
			}) ,
			Command::Order( order ) => {
				let ( what , about ) = match &order {
					releases::Order::Build { name , .. } => ( "build" , name.clone() ) ,
					releases::Order::GoBack { name , .. } => ( "go_back" , name.clone() ) ,
					releases::Order::Follow { name } => ( "follow" , name.clone() ) ,
				};
				let answer = for_commands.order( order )?;
				note( what , &about )?;
				Ok( answer )
			}
			Command::Look => Ok( Json::object( [ ( "look" , for_commands.ask().into() ) ] ) ) ,
			Command::Releases( look ) => for_commands.status( look ) ,
			Command::AddRepo { name , address , token } => {
				let problem = for_commands.add_repo( &name , &address , token )?.err();
				if problem.is_none() {
					note( "add_repo" , &name )?;
				}
				Ok( Json::object( [ ( "problem" , problem.into() ) ] ) )
			}
			Command::NewKeys( public ) => {
				backups.new_keys( public )?;
				note( "save_keys" , "" )?;
				Ok( good() )
			}
			Command::Backups => backups.show() ,
			Command::BackupNext => {
				let next = backups
					.next()
					.inspect_err( |error| backups.failed( &format!( "{error:#}" ) ) )?;
				Ok( control::say_next( next , backups.place() ) )
			}
			Command::BackupRead { name , to } => {
				let reading = match backups.read( &name ) {
					Ok( reading ) => reading ,
					Err( error ) => {
						return Ok( Json::object( [ ( "problem" , format!( "{error:#}" ).into() ) ] ) );
					}
				};
				let mut to = to.writer();
				writeln!( to , "{}" , Json::object( [ ( "size" , reading.size.into() ) ] ) )?;
				reading.send( &mut to ).map( |()| good() )
			}
			Command::BackupDone { name , said } => {
				let problem = backups.done( &name , &said )?.err();
				Ok( Json::object( [ ( "problem" , problem.into() ) ] ) )
			}
			Command::BackupListed( said ) => backups.listed( &said ).map( |()| good() ) ,
			Command::BackupFailed( said ) => {
				backups.failed( &said );
				Ok( good() )
			}
			Command::BackupLocal => {
				let size = backups.local( BACKUP_PATIENCE )?;
				Ok( Json::object( [ ( "size" , size.into() ) ] ) )
			}
			Command::Export { wanted , phrase , to } => {
				let mut out = to.writer();
				let say = |size: u64 , out: &mut dyn Write| {
					Ok( writeln!( out , "{}" , Json::object( [ ( "size" , size.into() ) ] ) )? )
				};
				let sent = mover.send( &wanted , phrase.reveal() , &mut out , say );
				Ok( match sent {
					Ok( () ) => {
						note( "export" , wanted.app.as_deref().unwrap_or_default() )?;
						good()
					}
					Err( error ) => problem_of( &error ) ,
				})
			}
			Command::Pack { app , to } => {
				let host = packer.host();
				let made = match Made::gather( &host.people , &host.apps , &*host.runner , &app ) {
					Ok( made ) => made ,
					Err( error ) => return Ok( problem_of( &error ) ) ,
				};
				let mut out = to.writer();
				writeln!( out , "{}" , Json::object( [ ( "size" , made.size().into() ) ] ) )?;
				made.write( &mut out )?;
				note( "pack" , &app )?;
				Ok( good() )
			}
			Command::Import { phrase , from } => {
				writeln!( from.writer() , "{}" , good() )?;
				let opened = mover
					.add_all( &mut from.reader() )
					.and_then( |id| mover.open_for_command( id , phrase.reveal() ) );
				Ok( opened.unwrap_or_else( |error| problem_of( &error ) ) )
			}
			Command::TakeImport { id , for_app } => {
				Ok( match mover.take_for_command( id , for_app ) {
					Ok( said ) => {
						note( "import" , "" )?;
						Json::object( [ ( "said" , said.into() ) ] )
					}
					Err( error ) => problem_of( &error ) ,
				})
			}
			Command::DropImport( id ) => {
				Ok( mover.remove_import( id ).map_or_else( |error| problem_of( &error ) , |()| good() ) )
			}
			Command::Update( step ) => Ok( match updated.run( step ) {
				Ok( said ) => Json::object( [ ( "said" , said.into() ) ] ) ,
				Err( error ) => Json::object( [ ( "problem" , format!( "{error:#}" ).into() ) ] ) ,
			}) ,
		};
		let _control = match alone {
			Some( _ ) => None ,
			None => Some( control::listen( &settings.control_dir , answer )? ) ,
		};
		log!( "[start] {}, port {}, commit {COMMIT}" , settings.address , settings.port );
		if !has_sandboxes {
			log!( "[start] lambdas run without a sandbox, and can read all that this host can" );
		}
		if !people.is_set_up() {
			log!( "[start] not set up yet. Get a link with: host owner-link" );
		}
		let ( finished , no_lambda_left ) = oneshot::channel::<()>();
		let serving_lambdas = tokio::spawn( serve_lambdas(
			for_lambdas ,
			Arc::clone( &dispatcher ) ,
			settings.call_size ,
			async { drop( no_lambda_left.await ) } ,
		));
		// From here on a new version can go live, because lambdas can use the host.
		let mut looking = None;
		let mut telling = None;
		if alone.is_none() {
			update.start()?;
			sorter.sort_for_owner()?;
			// Two hosts at once would both tell the same.
			let door = Arc::clone( &door );
			telling = Some( {
				let [ here , there , at_times , sending , noting , letting , staying ] =
					[ (); 7 ].map( |()| Arc::clone( &door ) );
				(
					notices.start( move || !here.is_closed() )? ,
					told.start( move || !there.is_closed() )? ,
					schedules.start( move || !at_times.is_closed() )? ,
					webhooks.start( move || !sending.is_closed() )? ,
					notes.start( move || !noting.is_closed() )? ,
					asking.start( move || !letting.is_closed() )? ,
					always.start( move || !staying.is_closed() )? ,
					usage.start()? ,
					reports.start()? ,
				)
			});
			let look = move || {
				if door.is_closed() { Ok( None ) } else { manage.entries().map( Some ) }
			};
			looking = Some( alerts.start( look )? );
		}
		let ( at_once , first ) = ( Arc::clone( &sandboxes ) , Arc::clone( &jobs ) );
		let also = Arc::clone( &always );
		let first = move || {
			first.stop();
			also.stop();
		};
		let server = Server::new( settings , dispatcher , connection_key , files , apps )
			.with_only_app( people.pack().map( |pack| pack.slug() ) );
		#[ cfg( feature = "portal" ) ]
		let server = server.with_portal( portal );
		Arc::new(
			server
				.with_engine( Arc::clone( &engine ) )
				.with_mcp( mcp )
				.with_hooks( incoming )
				.with_backups( for_reports )
				.with_moving( moving )
				.with_door( door ) ,
		)
		.serve( listener , stopped( stop , first , move || at_once.stop() ) )
		.await;
		// Lambdas can use the host until the last call has ended. Jobs have longer for that than
		// the calls that someone waits for.
		tokio::task::spawn_blocking( move || {
			jobs.wait();
			always.wait();
		})
		.await?;
		drop( ( looking , telling ) );
		engine.stop();
		sandboxes.stop();
		update.end();
		drop( finished );
		serving_lambdas.await?;
		anyhow::Ok( () )
	})?;
	runtime.shutdown_timeout( LAST_WAIT );
	logs.flush();
	log!( "[stop] stopped" );
	Ok( () )
}

/// Ends at the first signal, after `first`, so that the host stops cleanly. A second one stops
/// it at once, after `at_once`.
async fn stopped(
	[ mut interrupt , mut terminate ]: [ Signal; 2 ] ,
	first: impl FnOnce() ,
	at_once: impl FnOnce() + Send + 'static ,
) {
	async fn either( one: &mut Signal , other: &mut Signal ) {
		tokio::select! {
			_ = one.recv() => {}
			_ = other.recv() => {}
		}
	}
	either( &mut interrupt , &mut terminate ).await;
	log!( "[stop] finishing open requests" );
	first();
	tokio::spawn( async move {
		either( &mut interrupt , &mut terminate ).await;
		at_once();
		exit( 1 );
	});
}
