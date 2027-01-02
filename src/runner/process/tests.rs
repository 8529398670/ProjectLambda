use rustix::process::test_kill_process;

use std::io::Write as _;
use std::os::unix::fs::PermissionsExt as _;
use tempfile::NamedTempFile;

use super::*;
use crate::encryption::code_hash;
use crate::pieces::{ PieceKind , gather };
use crate::repos::Snapshot;

const LIMIT: u64 = 6_000_000;

/// The process of a lambda that is WebAssembly or JavaScript. It gets its words from a variable, as
/// the others belong to the test.
#[ cfg( feature = "wasm" ) ]
#[ test ]
#[ ignore = "the other tests start it" ]
fn one_program() {
	let words: Vec<String> = serde_json::from_str( &env::var( "LAMBDA_WORDS" ).unwrap() ).unwrap();
	let words: Vec<&str> = words.iter().map( String::as_str ).collect();
	wasm::main( &words[ 1.. ] ).unwrap();
}

/// Packs a lambda as the host keeps it.
fn package( name: &str ) -> NamedTempFile {
	let repo = Path::new( env!( "CARGO_MANIFEST_DIR" ) ).join( "tests/browser/repo" );
	let repos = [ ( "test".to_owned() , Arc::new( Snapshot::of_folder( &repo ).unwrap() ) ) ].into();
	let package = gather( &repos , "test" , &format!( "lambdas/{name}" ) , PieceKind::Lambda ).unwrap();
	let mut file = NamedTempFile::new().unwrap();
	file.write_all( &package.packed ).unwrap();
	file
}

/// An outcome, with what was on stderr.
struct Run {
	outcome: Outcome ,
	stderr: Vec<u8> ,
}

fn start( runner: &ProcessRunner , name: &str , is_warm: bool ) -> Box<dyn Sandbox> {
	// The same version each time, so that a runner unpacks it only once.
	start_version( runner , package( name ).path() , code_hash( name.as_bytes() ) , is_warm )
}

fn start_package( runner: &ProcessRunner , package: &Path , is_warm: bool ) -> Box<dyn Sandbox> {
	start_version( runner , package , Uuid::random() , is_warm )
}

fn start_version(
	runner: &ProcessRunner ,
	package: &Path ,
	version: Uuid ,
	is_warm: bool ,
) -> Box<dyn Sandbox> {
	let what = Start {
		id: Uuid::random() ,
		image: None ,
		package ,
		version ,
		has_dockerfile: false ,
		is_wasm: false ,
		memory: 0 ,
		cpu: 1 ,
		scratch: 0 ,
		longest: Duration::from_secs( 100 ) ,
		is_warm ,
	};
	runner.start( &what ).unwrap()
}

fn ask( sandbox: &mut dyn Sandbox , input: &str , time: Duration ) -> Run {
	let line = format!( "{{\"input\": {input}}}\n" ).into_bytes().into();
	let mut stderr = Vec::new();
	let limits = Limits { output: LIMIT , time , stop: None };
	let outcome = sandbox.call( line , &limits , &mut |part| stderr.extend_from_slice( part ) );
	Run { outcome , stderr }
}

fn run( runner: &ProcessRunner , name: &str , input: &str , time: Duration ) -> Run {
	let mut sandbox = start( runner , name , false );
	let run = ask( &mut *sandbox , input , time );
	sandbox.end();
	run
}

fn play( input: &str ) -> Run {
	run( &ProcessRunner::default() , "play" , input , Duration::from_secs( 30 ) )
}

/// The process whose number a lambda wrote on stderr.
fn child_of( run: &Run ) -> Pid {
	let text = str::from_utf8( &run.stderr ).unwrap();
	Pid::from_raw( text.trim().parse().unwrap() ).unwrap()
}

#[ test ]
fn output_and_ends() {
	let Run { outcome , stderr } = play( r#"{"stdout": "out", "stderr": "err"}"# );
	assert_eq!( outcome.end , End::Exited( Some( 0 ) ) );
	assert_eq!( ( &*outcome.stdout , &*stderr ) , ( &b"out"[ .. ] , &b"err"[ .. ] ) );
	assert!( outcome.took > Duration::ZERO );
	let outcome = play( r#"{"stdout": "out", "exit": 7}"# ).outcome;
	assert_eq!( ( outcome.end , &*outcome.stdout ) , ( End::Exited( Some( 7 ) ) , &b"out"[ .. ] ) );
	assert_eq!( play( r#"{"signal": 15}"# ).outcome.end , End::Exited( None ) );
}

#[ test ]
fn a_lot_of_output() {
	let end = play( r#"{"stdout_size": 7000000}"# ).outcome.end;
	assert!( matches!( end , End::TooMuchOutput( size ) if size > LIMIT ) , "{end:?}" );
	let outcome = play( r#"{"stdout_size": 6000000}"# ).outcome;
	assert_eq!( ( outcome.end , outcome.stdout.len() ) , ( End::Exited( Some( 0 ) ) , 6_000_000 ) );
	let Run { outcome , stderr } = play( r#"{"stdout": "out", "stderr_size": 1000000}"# );
	assert_eq!( ( outcome.end , &*outcome.stdout ) , ( End::Exited( Some( 0 ) ) , &b"out"[ .. ] ) );
	assert_eq!( stderr.len() , 1_000_000 );
}

#[ test ]
fn nothing_is_left_behind() {
	let started = Instant::now();
	let run_of_play = play( r#"{"stdout": "out", "leave": 600}"# );
	let outcome = &run_of_play.outcome;
	assert_eq!( ( &outcome.end , &*outcome.stdout ) , ( &End::Exited( Some( 0 ) ) , &b"out"[ .. ] ) );
	assert!( test_kill_process( child_of( &run_of_play ) ).is_err() );

	// macOS looks through a new program first, which can take longer than this on a busy machine.
	let runner = ProcessRunner::default();
	run( &runner , "sleeper" , "{}" , Duration::from_secs( 8 ) );
	let slow = run( &runner , "sleeper" , "{}" , Duration::from_secs( 2 ) );
	assert_eq!( slow.outcome.end , End::TimedOut );
	assert!( slow.outcome.took >= Duration::from_secs( 2 ) );
	// Something else can still have to notice that it ended.
	let is_gone = ( 0..100 ).any( |_| {
		thread::sleep( Duration::from_millis( 20 ) );
		test_kill_process( child_of( &slow ) ).is_err()
	});
	assert!( is_gone );
	assert!( started.elapsed() < Duration::from_secs( 20 ) );
}

#[ test ]
fn a_lambda_that_does_not_read_or_start() {
	let runner = ProcessRunner::default();
	// More than a pipe holds.
	let input = format!( "\"{}\"" , "i".repeat( 1_000_000 ) );
	let end = run( &runner , "not-listed" , &input , Duration::from_secs( 30 ) ).outcome.end;
	assert_eq!( end , End::Exited( Some( 0 ) ) );
	let mut empty = NamedTempFile::new().unwrap();
	empty.write_all( &link::pack::pack_files( std::iter::empty() ).unwrap() ).unwrap();
	assert_eq!( start( &runner , "sleeper" , true ).check( Duration::from_secs( 30 ) ) , None );
	let mut without_main = start_package( &runner , empty.path() , false );
	let end = ask( &mut *without_main , "{}" , Duration::from_secs( 30 ) ).outcome.end;
	assert!( matches!( end , End::NotStarted( _ ) ) , "{end:?}" );
	let mut again = start_package( &runner , empty.path() , false );
	assert!( matches!( again.check( Duration::from_secs( 30 ) ) , Some( End::NotStarted( _ ) ) ) );
	assert!( !start_package( &runner , empty.path() , false ).is_waiting() );
}

#[ test ]
fn a_warm_one_takes_call_after_call() {
	let ( runner , long ) = ( ProcessRunner::default() , Duration::from_secs( 30 ) );
	let mut warm = start( &runner , "counter" , true );
	for number in 1..=3 {
		assert!( warm.is_waiting() );
		let run = ask( &mut *warm , "{}" , long );
		assert_eq!( run.outcome.end , End::Answered );
		let answer: serde_json::Value = serde_json::from_slice( &run.outcome.stdout ).unwrap();
		assert_eq!( answer[ "result" ][ "calls" ] , number );
	}
	// Whoever writes a line that nobody asked for has to go.
	assert_eq!( ask( &mut *warm , r#"{"twice": true}"# , long ).outcome.end , End::Answered );
	sleep( Duration::from_millis( 200 ) );
	assert!( !warm.is_waiting() );
	warm.end();

	let mut warm = start( &runner , "counter" , true );
	assert_eq!( ask( &mut *warm , r#"{"exit": 3}"# , long ).outcome.end , End::Exited( Some( 3 ) ) );
	assert!( !warm.is_waiting() );
	warm.end();
	assert!( lock( &runner.0 ).groups.is_empty() );
}

#[ test ]
fn stop_ends_all() {
	let runner = ProcessRunner::default();
	let long = Duration::from_secs( 60 );
	thread::scope( |scope| {
		let runs = [ (); 3 ].map( |()| scope.spawn( || run( &runner , "sleeper" , "{}" , long ) ) );
		while lock( &runner.0 ).groups.len() < 3 {
			sleep( Duration::from_millis( 10 ) );
		}
		runner.stop();
		for run in runs {
			let outcome = run.join().unwrap().outcome;
			assert_eq!( outcome.end , End::Exited( None ) );
			assert!( outcome.took < long );
		}
	});
	let package = package( "sleeper" );
	let ( id , version ) = ( Uuid::random() , Uuid::random() );
	let what = Start {
		id ,
		image: None ,
		package: package.path() ,
		version ,
		has_dockerfile: false ,
		is_wasm: false ,
		memory: 0 ,
		cpu: 1 ,
		scratch: 0 ,
		longest: long ,
		is_warm: false ,
	};
	assert!( runner.start( &what ).is_err() );
	assert!( lock( &runner.0 ).groups.is_empty() );
}

/// Packs a lambda with an image and these files.
fn pack( files: &[ ( &str , &str ) ] ) -> NamedTempFile {
	let folder = tempfile::TempDir::new().unwrap();
	let place = folder.path().join( "lambdas/hello" );
	fs::create_dir_all( place.join( "src" ) ).unwrap();
	for ( file , text ) in files.iter().chain( &[ ( "Dockerfile" , "FROM scratch" ) ] ) {
		fs::write( place.join( file ) , text ).unwrap();
		let mode = if *file == "main" { 0o755 } else { 0o644 };
		fs::set_permissions( place.join( file ) , fs::Permissions::from_mode( mode ) ).unwrap();
	}
	let repos =
		[ ( "test".to_owned() , Arc::new( Snapshot::of_folder( folder.path() ).unwrap() ) ) ].into();
	let package = gather( &repos , "test" , "lambdas/hello" , PieceKind::Lambda ).unwrap();
	let mut file = NamedTempFile::new().unwrap();
	file.write_all( &package.packed ).unwrap();
	file
}

#[ test ]
fn a_lambda_with_packages() {
	let main =
		"#!/usr/bin/env python3\nimport sys\nprint( sys.prefix != sys.base_prefix , end=\"\" )\n";
	// No package is needed to see that it has a place for them.
	let package = pack( &[ ( "main" , main ) , ( "requirements.txt" , "" ) ] );
	let runner = ProcessRunner::default();
	let mut sandbox = start_package( &runner , package.path() , false );
	let run = ask( &mut *sandbox , "1" , Duration::from_secs( 20 ) );
	assert_eq!( &*run.outcome.stdout , b"True" , "{}" , String::from_utf8_lossy( &run.stderr ) );
}

#[ test ]
fn a_program_that_an_image_would_make() {
	let about = "[package]\nname = \"hello\"\nversion = \"0.1.0\"\nedition = \"2024\"\n";
	let program = |text: &str| pack( &[ ( "Cargo.toml" , about ) , ( "src/main.rs" , text ) ] );
	let build = |package: &NamedTempFile| {
		let what = Build {
			id: Uuid::random() ,
			package: package.path() ,
			image: Uuid::random() ,
			repo: "test" ,
			is_fresh: false ,
			memory: 0 ,
			disk: 0 ,
			longest: Duration::from_secs( 100 ) ,
		};
		ProcessRunner::default().build( &what , &mut |_| {} , &mut || true ).unwrap()
	};
	let good = program( "fn main() { println!( \"{{\\\"result\\\": 7}}\" ); }\n" );
	assert_eq!( build( &good ) , Built::Done( BTreeMap::new() ) );
	// Another runner has it too, as after a restart.
	let runner = ProcessRunner::default();
	let mut sandbox = start_package( &runner , good.path() , false );
	let run = ask( &mut *sandbox , "1" , Duration::from_secs( 20 ) );
	assert_eq!( &*run.outcome.stdout , b"{\"result\": 7}\n" );
	let Built::Failed( reason ) = build( &program( "fn main() { nothing() }\n" ) ) else { panic!() };
	assert!( reason.starts_with( "it does not compile: error" ) , "{reason}" );
}
