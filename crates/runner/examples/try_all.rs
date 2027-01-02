//! Tries a real runner: what its machines can do, what they cannot, and how fast
//! they are. scripts/test.sh sandbox runs it in a container that has the same two
//! folders as the runner, and nothing else. It is the runner's only host.

use std::collections::BTreeMap;
use std::fs;
use std::hash::{ DefaultHasher , Hasher as _ };
use std::io::{ self , BufRead as _ , BufReader , Read as _ , Write as _ };
use std::os::unix::fs::{ MetadataExt as _ , PermissionsExt as _ };
use std::os::unix::net::{ UnixListener , UnixStream };
use std::path::{ Path , PathBuf };
use std::process::ExitCode;
use std::sync::{ Arc , Mutex };
use std::thread;
use std::time::{ Duration , Instant , SystemTime , UNIX_EPOCH };

use link::client::{ Client , Input , Machine , Said };
use link::pack::pack;
use link::{
	Arrived , Build , Door , Ended , Finished , HOST_SOCKET , Open , Pass , RUNNER_SOCKET , Start , receive ,
	send ,
};
use runner::{ COMMIT , LINK };
use serde_json::{ Value , json };

const VM: &str = "/vm";
const MB: u64 = 1024 * 1024;
const STARTS: usize = 50;

/// What a lambda did.
#[ derive( Debug , Default ) ]
struct Run {
	stdout: Vec<u8> ,
	stderr: Vec<u8> ,
	/// There is none if the machine went without a word.
	ended: Option<Ended> ,
	/// Until its program was started.
	ready: Duration ,
	took: Duration ,
}

impl Run {
	fn text( &self ) -> String {
		String::from_utf8_lossy( &self.stdout ).trim().to_owned()
	}

	fn json( &self ) -> Value {
		serde_json::from_slice( &self.stdout ).unwrap_or_else(
			|_| json!( { "stdout": self.text() , "stderr": String::from_utf8_lossy( &self.stderr ) } ) ,
		)
	}

	fn code( &self ) -> Option<i32> {
		self.ended.as_ref().and_then( |ended| ended.code )
	}
}

#[ derive( Default ) ]
struct Results( Mutex<Vec<String>> );

impl Results {
	fn check( &self , what: &str , good: bool , found: impl std::fmt::Display ) {
		println!( "{} {what}: {found}" , if good { "ok    " } else { "WRONG " } );
		if !good {
			self.0.lock().unwrap().push( what.to_owned() );
		}
	}

	fn end( self ) -> ExitCode {
		let wrong = self.0.into_inner().unwrap();
		if wrong.is_empty() {
			return ExitCode::SUCCESS;
		}
		println!( "\nWRONG: {}" , wrong.join( ", " ) );
		ExitCode::FAILURE
	}
}

fn machine( id: &str , lambda: &str ) -> Start {
	let ( id , code ) = ( id.to_owned() , Some( lambda.to_owned() ) );
	Start {
		id ,
		root: None ,
		code ,
		scratch: 0 ,
		memory: 256 ,
		cpu: 1 ,
		longest: 60 ,
		build: None ,
		wasm: false ,
	}
}

fn begin( client: &Client , start: &Start ) -> ( Machine , Input ) {
	let machine = client.start( start , &BTreeMap::new() ).expect( "it starts" );
	let input = machine.input().unwrap();
	( machine , input )
}

fn finish( machine: &mut Machine , began: Instant ) -> Run {
	let mut run = Run::default();
	loop {
		match machine.hear().expect( "frames" ) {
			Said::Ready => run.ready = began.elapsed() ,
			Said::Stdout( bytes ) => run.stdout.extend_from_slice( bytes ) ,
			Said::Stderr( bytes ) => run.stderr.extend_from_slice( bytes ) ,
			Said::Ended( ended ) => {
				run.ended = Some( ended );
				break;
			}
			Said::Gone => break ,
		}
	}
	run.took = began.elapsed();
	run
}

fn call( client: &Client , start: &Start , input: &[ u8 ] ) -> Run {
	let began = Instant::now();
	let ( mut machine , mut to ) = begin( client , start );
	let _ = to.write( input ).and_then( |()| to.end() );
	finish( &mut machine , began )
}

fn middle( mut times: Vec<Duration> ) -> ( u128 , u128 ) {
	times.sort();
	( times[ times.len() / 2 ].as_millis() , times[ times.len() - 1 ].as_millis() )
}

fn main() -> ExitCode {
	let results = Results::default();
	let link = Path::new( LINK );
	let pass = Pass::random().unwrap();
	try_connections( &results , link );
	let client = Client::connect( link , COMMIT , &pass ).expect( "the runner" );
	let only = std::env::args().nth( 1 );
	if only.as_deref() == Some( "builds" ) {
		try_builds( &results , &client );
		return results.end();
	}
	if only.as_deref() == Some( "intruder" ) {
		try_intruder( &results , &client , link , &pass );
		return results.end();
	}
	make_disks( &results , &client );
	try_speed( &results , &client );
	try_programs( &results , &client );
	// For comparing two runners, which needs nothing else.
	if only.as_deref() == Some( "speed" ) {
		return ExitCode::SUCCESS;
	}
	// These use one processor or none, so they do not wait for each other.
	thread::scope( |all| {
		all.spawn( || try_walls( &results , &client ) );
		all.spawn( || try_ends( &results , &client ) );
		all.spawn( || try_host( &results , &client , link , &pass ) );
		all.spawn( || try_scratch( &results , &client ) );
	});
	try_greed( &results , &client );
	try_end_of_host( &results , client , link );
	results.end()
}

/// Who gets a control connection, and what the runner makes of nonsense.
fn try_connections( results: &Results , link: &Path ) {
	let pass = Pass::random().unwrap();
	let other = Client::connect( link , "another" , &pass ).err().map( |error| error.to_string() );
	results.check( "another commit is refused" , other.is_some() , format!( "{other:?}" ) );
	// The runner lets go of that one in its own time.
	let first = ( 0..50 ).find_map( |_| {
		thread::sleep( Duration::from_millis( 20 ) );
		Client::connect( link , COMMIT , &pass ).ok()
	});
	let second = Client::connect( link , COMMIT , &pass ).err().map( |error| error.to_string() );
	results.check(
		"a second host is refused" ,
		first.is_some() && second.is_some() ,
		format!( "{second:?}" ) ,
	);
	for bytes in
		[ &b"nonsense\n"[ .. ] , b"{\"open\":\"sandbox\",\"id\":\"../x\"}\n" , &[ b'x'; 100_000 ] ]
	{
		let mut connection = UnixStream::connect( link.join( RUNNER_SOCKET ) ).unwrap();
		let _ = connection.write_all( bytes );
		let mut rest = Vec::new();
		let _ = connection.read_to_end( &mut rest );
		results.check( "nonsense is refused" , rest.is_empty() , rest.len() );
	}
	let other = Pass::random().unwrap();
	for open in [
		Open::Sandbox { id: "a".to_owned() , pass: other.clone() } ,
		Open::Files { id: "a".to_owned() , size: 0 , wasm: false , pass: other } ,
	] {
		let mut connection = UnixStream::connect( link.join( RUNNER_SOCKET ) ).unwrap();
		send( &mut connection , &open ).unwrap();
		let mut rest = Vec::new();
		let _ = connection.read_to_end( &mut rest );
		results.check( "another pass is refused" , rest.is_empty() , rest.len() );
	}
	drop( first );
	for _ in 0..50 {
		if Client::connect( link , COMMIT , &pass ).is_ok() {
			break;
		}
		thread::sleep( Duration::from_millis( 20 ) );
	}
	thread::sleep( Duration::from_millis( 100 ) );
}

fn make_disks( results: &Results , client: &Client ) {
	let all = [
		( "ask-host" , "/apps/tests/lambdas/ask-host" ) ,
		( "echo" , "/apps/tests/lambdas/echo" ) ,
		( "look" , "/apps/tests/lambdas/look" ) ,
		( "greedy" , "/apps/tests/lambdas/greedy" ) ,
	];
	for ( id , folder ) in all {
		let tar = pack( Path::new( folder ) ).unwrap();
		let made = client.make_disk( id , &mut &tar[ .. ] , tar.len() as u64 );
		results.check( "a disk" , made.is_ok() , format!( "{id} {made:?}" ) );
	}
	let tar = pack( Path::new( "/apps/tests/lambdas/echo" ) ).unwrap();
	let half = &tar[ ..1024 ];
	let cut = client.make_disk( "cut" , &mut &half[ .. ] , tar.len() as u64 );
	results.check( "a tar file that is cut short is refused" , cut.is_err() , format!( "{cut:?}" ) );
	let nonsense = client.make_disk( "nonsense" , &mut &[ 9; 5000 ][ .. ] , 5000 );
	results.check(
		"a file that is no tar file is refused" ,
		nonsense.is_err() ,
		format!( "{nonsense:?}" ) ,
	);
	let path = client.make_disk( "../up" , &mut &tar[ .. ] , tar.len() as u64 );
	results.check( "a disk with a path for a name is refused" , path.is_err() , format!( "{path:?}" ) );
	let twice = client.make_disk( "echo" , &mut &tar[ .. ] , tar.len() as u64 );
	results.check( "a disk is never replaced" , twice.is_err() , format!( "{twice:?}" ) );
	let names: Vec<String> = client.disks().unwrap().into_iter().map( |disk| disk.id ).collect();
	results.check( "the disks" , names == [ "ask-host" , "echo" , "greedy" , "look" ] , names.join( " " ) );
	let none = client
		.start( &machine( "a" , "none" ) , &BTreeMap::new() )
		.err()
		.map( |error| error.to_string() );
	results.check( "a disk that is not there" , none.is_some() , format!( "{none:?}" ) );
}

fn try_speed( results: &Results , client: &Client ) {
	let input = b"{\"a\": 1}\n";
	let ( mut starts , mut booted ) = ( Vec::new() , Vec::new() );
	let mut good = true;
	for number in 0..STARTS {
		let run = call( client , &machine( &format!( "cold-{number}" ) , "echo" ) , input );
		good &= run.json()[ "result" ] == json!( { "a": 1 } ) && run.code() == Some( 0 );
		starts.push( run.took );
		booted.push( run.ready );
	}
	let ( half , most ) = middle( starts );
	results.check( "50 starts gave the right answer" , good , good );
	results.check(
		"from start to answer, under 300 ms" ,
		half < 300 ,
		format!( "{half} ms, at most {most} ms" ) ,
	);
	let ( half , most ) = middle( booted );
	results.check( "until its program starts" , true , format!( "{half} ms, at most {most} ms" ) );

	let ( mut calls , mut good ) = ( Vec::new() , true );
	for round in 0..STARTS / 10 {
		let ids = ( 0..10 ).map( |number| format!( "ready-{round}-{number}" ) );
		let ready: Vec<_> = ids.map( |id| begin( client , &machine( &id , "echo" ) ) ).collect();
		// A start takes about half a second of a processor, and the runner has two here.
		thread::sleep( Duration::from_millis( 3500 ) );
		for ( mut machine , mut to ) in ready {
			let began = Instant::now();
			to.write( input ).and_then( |()| to.end() ).unwrap();
			let run = finish( &mut machine , began );
			good &= run.json()[ "result" ] == json!( { "a": 1 } );
			calls.push( run.took );
		}
	}
	let ( half , most ) = middle( calls );
	results.check( "50 ready ones gave the right answer" , good , good );
	results.check(
		"from a ready one, under 40 ms" ,
		half < 40 ,
		format!( "{half} ms, at most {most} ms" ) ,
	);
}

/// Lambdas that need no machine, and how fast they are beside the others.
fn try_programs( results: &Results , client: &Client ) {
	let folder = Path::new( "/tmp/program" );
	let make = |id: &str , name: &str , bytes: &[ u8 ]| {
		fs::create_dir_all( folder ).unwrap();
		fs::write( folder.join( name ) , bytes ).unwrap();
		let tar = pack( folder ).unwrap();
		let began = Instant::now();
		let made = client.make_program( id , &mut &tar[ .. ] , tar.len() as u64 );
		let took = began.elapsed().as_millis();
		results.check( "a program" , made.is_ok() , format!( "{id} {made:?} in {took} ms" ) );
		fs::remove_dir_all( folder ).unwrap();
	};
	let program =
		|id: &str , code: &str| Start { memory: 64 , wasm: true , longest: 5 , ..machine( id , code ) };
	make( "code-js" , "main.js" , b"export default ( input ) => input;" );
	make( "code-loop" , "main.js" , b"export default () => { for ( ;; ); };" );
	make( "code-hog" , "main.js" , b"const all = []; export default () => { for ( ;; ) all.push( new Uint8Array( 1e6 ) ); };" );
	make( "code-bad" , "main.wasm" , b"#!/bin/sh" );
	let echo = r#"(module
		(import "wasi_snapshot_preview1" "fd_read" (func $read (param i32 i32 i32 i32) (result i32)))
		(import "wasi_snapshot_preview1" "fd_write" (func $write (param i32 i32 i32 i32) (result i32)))
		(memory (export "memory") 2)
		(func (export "_start") (loop $again
			(i32.store (i32.const 0) (i32.const 100))
			(i32.store (i32.const 4) (i32.const 60000))
			(drop (call $read (i32.const 0) (i32.const 0) (i32.const 1) (i32.const 8)))
			(i32.store (i32.const 4) (i32.load (i32.const 8)))
			(if (i32.load (i32.const 8)) (then
				(drop (call $write (i32.const 1) (i32.const 0) (i32.const 1) (i32.const 8)))
				(br $again))))))"#;
	make( "code-wat" , "main.wasm" , &wat::parse_str( echo ).unwrap() );

	let line = b"{\"input\":{\"a\":1},\"context\":{\"address\":\"\",\"key\":\"secret\",\"request_id\":\"r\",\"action_id\":\"a\"}}\n";
	for ( code , most ) in [ ( "code-wat" , 50 ) , ( "code-js" , 100 ) ] {
		let ( mut starts , mut good ) = ( Vec::new() , true );
		for number in 0..STARTS {
			let run = call( client , &program( &format!( "{code}-{number}" ) , code ) , line );
			let said = run.json();
			good &= run.code() == Some( 0 ) && !run.text().contains( "secret" );
			good &=
				said[ "result" ] == json!( { "a": 1 } ) || said[ "input" ] == json!( { "a": 1 } );
			starts.push( run.took );
		}
		results.check( &format!( "50 starts of {code} gave the right answer" ) , good , good );
		let ( half , longest ) = middle( starts );
		let what = format!( "{code}, from start to answer, under {most} ms" );
		results.check( &what , half < most , format!( "{half} ms, at most {longest} ms" ) );
	}

	let mut warm = program( "warm" , "code-js" );
	warm.longest = 30;
	let ( mut lambda , mut to ) = begin( client , &warm );
	let mut calls = Vec::new();
	for _ in 0..100 {
		let began = Instant::now();
		to.write( line ).unwrap();
		while !matches!( lambda.hear().unwrap() , Said::Stdout( _ ) ) {}
		calls.push( began.elapsed() );
	}
	let total: Duration = calls.iter().sum();
	results.check( "100 calls of a warm one" , total < Duration::from_secs( 1 ) , format!( "{total:?}" ) );
	let usage = client.usage().unwrap().sandboxes;
	let used = usage.iter().find( |one| one.id == "warm" ).map_or( 0 , |one| one.memory );
	results.check( "what it takes of the machine" , used > 0 && used < 64 * MB , used );
	to.end().unwrap();
	let code = finish( &mut lambda , Instant::now() ).code();
	results.check( "a warm one ends with its input" , code == Some( 0 ) , format!( "{code:?}" ) );

	let began = Instant::now();
	let run = call( client , &program( "loop" , "code-loop" ) , line );
	let good = run.ended.is_none_or( |ended| ended.code != Some( 0 ) )
		&& began.elapsed() < Duration::from_secs( 9 );
	results.check( "one that never ends is ended" , good , format!( "{:?}" , began.elapsed() ) );
	let run = call( client , &program( "hog" , "code-hog" ) , line );
	let full = run.ended.as_ref().is_some_and( |ended| ended.out_of_memory );
	results.check( "one that wants all the memory" , full , format!( "{:?}" , run.ended ) );
	let run = call( client , &program( "bad" , "code-bad" ) , line );
	let why = run.ended.and_then( |ended| ended.not_started );
	let good = why.as_ref().is_some_and( |why| why.contains( "is not WebAssembly" ) );
	results.check( "a main.wasm that is none" , good , format!( "{why:?}" ) );
	let ( mut lambda , _to ) = begin( client , &program( "stopped" , "code-js" ) );
	client.stop( "stopped" ).unwrap();
	let gone = finish( &mut lambda , Instant::now() ).ended.is_none();
	let left = client.usage().unwrap().sandboxes.iter().any( |one| one.id == "stopped" );
	results.check( "one is stopped" , gone && !left , format!( "it is left: {left}" ) );

	let ours = || {
		client.disks().unwrap().into_iter().filter( |disk| disk.id.starts_with( "code-" ) ).count()
	};
	let before = ours();
	for id in [ "code-js" , "code-loop" , "code-hog" , "code-bad" , "code-wat" ] {
		client.delete_disk( id ).unwrap();
	}
	results.check( "they are deleted as disks are" , before == 5 && ours() == 0 , before );
}

/// What a process gets that is in the place of Firecracker: examples/intruder.rs, which the runner
/// starts here as it starts every machine.
fn try_intruder( results: &Results , client: &Client , link: &Path , pass: &Pass ) {
	let path = link.join( HOST_SOCKET );
	let _ = fs::remove_file( &path );
	let listener = UnixListener::bind( &path ).unwrap();
	fs::set_permissions( &path , fs::Permissions::from_mode( 0o666 ) ).unwrap();
	let seen: Arc<Mutex<Vec<Arrived>>> = Arc::default();
	let kept = Arc::clone( &seen );
	thread::spawn( move || {
		for mut connection in listener.incoming().flatten() {
			// Without a pass it is no line that the host takes.
			if let Ok( arrived ) = receive( &mut connection ) {
				kept.lock().unwrap().push( arrived );
			}
		}
	});
	let tar = pack( Path::new( "/apps/tests/lambdas/echo" ) ).unwrap();
	for id in [ "own" , "other" ] {
		client.make_disk( id , &mut &tar[ .. ] , tar.len() as u64 ).unwrap();
	}
	// Earlier tests have left some too.
	let before = client.disks().unwrap();
	let mut neighbour = machine( "neighbour" , "other" );
	neighbour.scratch = 10 * MB;
	let ( _neighbour , _input ) = begin( client , &neighbour );
	let mut start = machine( "intruder" , "own" );
	start.scratch = 10 * MB;
	let run = call( client , &start , b"" );
	let said = run.json();
	let Some( tried ) = said.as_object().filter( |tried| tried.len() > 10 ) else {
		return results.check( "an intruder" , false , said );
	};
	for ( what , how ) in tried {
		let how = how.as_str().unwrap_or_default();
		// Something that is not there would be refused too, and show nothing.
		let refused = [ "denied" , "not permitted" , "closed without" , "reset" , "Broken pipe" ];
		let is_own = what.starts_with( "its own" );
		let good =
			if is_own { how == "worked" } else { refused.iter().any( |word| how.contains( word ) ) };
		results.check( &format!( "an intruder, {what}" ) , good , how );
	}
	thread::sleep( Duration::from_millis( 200 ) );
	let seen = seen.lock().unwrap();
	let right = seen.iter().all( |one| one.from == "intruder" && one.pass == *pass );
	results.check(
		"the host knows it as itself only" ,
		right && seen.len() == 1 ,
		format!( "{seen:?}" ) ,
	);
	let there = client.usage().unwrap().sandboxes.iter().any( |one| one.id == "neighbour" );
	results.check( "its neighbour is still there" , there , there );
	let after = client.disks().unwrap();
	results.check( "the disks are the same" , before == after , format!( "{} disks" , after.len() ) );
	client.stop( "neighbour" ).unwrap();
	for id in [ "own" , "other" ] {
		client.delete_disk( id ).unwrap();
	}
	fs::remove_file( path ).unwrap();
}

/// What a lambda sees of its machine, and what it cannot reach.
fn try_walls( results: &Results , client: &Client ) {
	// Another machine at the same time, which could be reached if any could.
	let ( _neighbour , _input ) = begin( client , &machine( "neighbour" , "echo" ) );
	let mut start = machine( "look" , "look" );
	start.scratch = 64 * MB;
	let seen = call( client , &start , b"" ).json();
	let Some( tried ) = seen[ "tried" ].as_object() else {
		return results.check( "a look around" , false , seen );
	};
	for ( what , how ) in tried {
		let refused = how.as_str().is_some_and( |how| how.starts_with( "refused" ) );
		// The system can be changed in memory, but only by its root user.
		results.check( &format!( "no way to {what}" ) , refused , how );
	}
	let none = "0000000000000000";
	for ( what , wanted ) in [
		( "network" , json!( [ "lo" ] ) ) ,
		( "user" , json!( [ 1000 , 1000 , [] ] ) ) ,
		( "rights" , json!( [ none , none , none , none , "1" ] ) ) ,
		( "folder" , json!( [ "/lambda" , [ "main" ] ] ) ) ,
		( "files" , json!( [ "0" , "1" , "2" , "3" ] ) ) ,
		( "temporary" , json!( "worked: None" ) ) ,
		( "localhost" , json!( "127.0.0.1" ) ) ,
		( "child" , json!( "1000\n" ) ) ,
		(
			"devices" ,
			json!( [
				"fd" , "full" , "null" , "random" , "shm" , "stderr" , "stdin" , "stdout" , "tty" ,
				"urandom" , "zero"
			]) ,
		) ,
	] {
		results.check( what , seen[ what ] == wanted , &seen[ what ] );
	}
	let home =
		[ "HOME" , "TMPDIR" , "HTTPS_PROXY" , "NO_PROXY" ].map( |name| seen[ "variables" ][ name ].clone() );
	let wanted = [ "/tmp" , "/tmp" , "http://127.0.0.1:7364" , "127.0.0.1,localhost" ];
	results.check( "variables" , home == wanted , json!( home ) );
}

/// Every way in which a run can end.
fn try_ends( results: &Results , client: &Client ) {
	let now = || SystemTime::now().duration_since( UNIX_EPOCH ).unwrap().as_secs_f64();
	let before = now();
	let clock = call( client , &machine( "clock" , "echo" ) , b"1\n" ).json();
	let ( time , after ) = ( clock[ "time" ].as_f64().unwrap_or( 0.0 ) , now() );
	let good = time > before && time < after;
	results.check(
		"the clock is right" ,
		good ,
		format!( "{:.3} s of {:.3}" , time - before , after - before ) ,
	);

	let long = json!( "é".repeat( 3_000_000 ) );
	let run = call( client , &machine( "long" , "echo" ) , format!( "{long}\n" ).as_bytes() );
	results.check( "6 MB in and out" , run.json()[ "result" ] == long , run.stdout.len() );

	let run = call( client , &machine( "child" , "greedy" ) , b"child\n" );
	let good = run.code() == Some( 3 ) && run.stdout.len() == 3_000_000;
	results.check(
		"an exit code, with a process left behind" ,
		good ,
		format!( "{:?} {}" , run.ended , run.stdout.len() ) ,
	);
	let run = call( client , &machine( "signal" , "greedy" ) , b"signal\n" );
	let good =
		run.ended.as_ref().is_some_and( |ended| ended.signal == Some( 15 ) && !ended.out_of_memory );
	results.check( "a signal" , good , format!( "{:?}" , run.ended ) );

	// Bytes of a disk with a main that cannot be run, and of one with none.
	let folder = Path::new( "/tmp/bad" );
	fs::create_dir_all( folder ).unwrap();
	for ( id , mode ) in [ ( "no-main" , None ) , ( "no-program" , Some( 0o755 ) ) , ( "no-run" , Some( 0o644 ) ) ] {
		let main = folder.join( "main" );
		if let Some( mode ) = mode {
			fs::write( &main , "#!/usr/bin/not-there\n" ).unwrap();
			fs::set_permissions( &main , fs::Permissions::from_mode( mode ) ).unwrap();
		}
		let tar = pack( folder ).unwrap();
		client.make_disk( id , &mut &tar[ .. ] , tar.len() as u64 ).unwrap();
		let ended = call( client , &machine( id , id ) , b"" ).ended;
		let why = ended.and_then( |ended| ended.not_started );
		results.check( "a main that cannot be run" , why.is_some() , format!( "{id} {why:?}" ) );
		client.delete_disk( id ).unwrap();
	}

	let mut start = machine( "late" , "greedy" );
	start.longest = 3;
	let began = Instant::now();
	let ( mut late , _input ) = begin( client , &start );
	let run = finish( &mut late , began );
	let good = run.ended.is_none() && ( 2900..4500 ).contains( &run.took.as_millis() );
	results.check(
		"the runner ends one whose time is up" ,
		good ,
		format!( "{} ms" , run.took.as_millis() ) ,
	);

	let ( mut stopped , _input ) = begin( client , &machine( "stopped" , "greedy" ) );
	client.stop( "stopped" ).unwrap();
	let left = client.usage().unwrap().sandboxes.iter().any( |one| one.id == "stopped" );
	let run = finish( &mut stopped , Instant::now() );
	results.check(
		"a stopped one is gone" ,
		run.ended.is_none() && !left ,
		format!( "{:?}" , run.ended ) ,
	);
}

/// A lambda that asks the host, which knows from which machine that comes.
fn try_host( results: &Results , client: &Client , link: &Path , pass: &Pass ) {
	let path = link.join( HOST_SOCKET );
	let _ = fs::remove_file( &path );
	let listener = UnixListener::bind( &path ).unwrap();
	let seen: Arc<Mutex<Vec<Arrived>>> = Arc::default();
	let kept = Arc::clone( &seen );
	thread::spawn( move || {
		for connection in listener.incoming().flatten() {
			let kept = Arc::clone( &kept );
			thread::spawn( move || answer( connection , &kept ) );
		}
	});
	let context = json!( { "address": "http://127.0.0.1:7363/" , "key": "k" , "request_id": "r" , "action_id": "a" } );
	let given = json!( { "input": {} , "context": context } );
	let run = call( client , &machine( "asker" , "ask-host" ) , given.to_string().as_bytes() );
	results.check(
		"a lambda that asks the host" ,
		run.json() == json!( { "result": [ "b" , "a" ] } ) ,
		run.json() ,
	);
	let seen = seen.lock().unwrap();
	let good = seen.len() == 2
		&& seen
			.iter()
			.all( |one| one.from == "asker" && one.to == Door::Host && one.pass == *pass );
	results.check( "the host knows who asks" , good , format!( "{seen:?}" ) );
	fs::remove_file( path ).unwrap();
}

/// Has two cards, and takes any change.
fn answer( mut connection: UnixStream , seen: &Mutex<Vec<Arrived>> ) {
	seen.lock().unwrap().push( receive( &mut connection ).unwrap() );
	let mut from = BufReader::new( connection.try_clone().unwrap() );
	let mut size = 0;
	loop {
		let mut line = String::new();
		from.read_line( &mut line ).unwrap();
		if let Some( length ) = line.to_lowercase().strip_prefix( "content-length:" ) {
			size = length.trim().parse().unwrap();
		}
		if line.trim().is_empty() {
			break;
		}
	}
	let mut body = vec![ 0; size ];
	from.read_exact( &mut body ).unwrap();
	let request: Value = serde_json::from_slice( &body ).unwrap();
	let card =
		|id: &str , order: u32| json!( { "id": id , "revision": 1 , "data": { "order": order } } );
	let result = if request[ "verb" ] == "docs.list" {
		json!( { "items": [ card( "b" , 1 ) , card( "a" , 2 ) ] , "next": "" } )
	} else {
		json!( { "revision": 2 } )
	};
	let text = json!( { "status": 200 , "result": result } ).to_string();
	let _ = write!( connection , "HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n{text}" , text.len() );
}

/// The scratch disk works, and says nothing to whoever has the machine's disk.
fn try_scratch( results: &Results , client: &Client ) {
	let secret = "marker-5b1f0c";
	let mut start = machine( "secret" , "greedy" );
	start.scratch = 100 * MB;
	let ( mut machine , mut to ) = begin( client , &start );
	to.write( format!( "secret\n{secret}\n" ).as_bytes() ).unwrap();
	let mut said = String::new();
	while !said.ends_with( '\n' ) {
		match machine.hear().unwrap() {
			Said::Stdout( bytes ) => said.push_str( &String::from_utf8_lossy( bytes ) ) ,
			Said::Ready => {}
			other => return results.check( "a scratch disk" , false , format!( "{other:?}" ) ) ,
		}
	}
	results.check( "a scratch disk reads as it was written" , said.trim() == "1300000" , said.trim() );
	let file = Path::new( VM ).join( "scratch/secret" );
	let taken = fs::metadata( &file ).unwrap().blocks() * 512;
	results.check( "the bytes are in the file" , taken > 1_300_000 , taken );
	let bytes = fs::read( &file ).unwrap();
	let found = bytes.windows( secret.len() ).filter( |part| *part == secret.as_bytes() ).count();
	results.check( "nothing of them can be read there" , found == 0 , found );
	drop( machine );
	client.stop( "secret" ).unwrap();
	results.check( "the file goes with the machine" , !file.exists() , !file.exists() );

	start.id = "speed".to_owned();
	start.scratch = 400 * MB;
	let run = call( client , &start , b"speed\n" );
	results.check( "MB a second, written and read" , run.code() == Some( 0 ) , run.text() );
}

/// Each uses up all it has of something, while a neighbour has to go on answering.
fn try_greed( results: &Results , client: &Client ) {
	let full = |id: &str| {
		let mut start = machine( id , "greedy" );
		start.scratch = 50 * MB;
		start.longest = 8;
		if id == "processes" {
			// Enough that it comes to the limit of processes before that of memory.
			start.memory = 1000;
		}
		call( client , &start , format!( "{id}\n" ).as_bytes() )
	};
	let out_of_memory = |run: &Run| run.ended.as_ref().is_some_and( |ended| ended.out_of_memory );
	thread::scope( |all| {
		all.spawn( || {
			let run = full( "memory" );
			results.check(
				"one that takes all memory" ,
				out_of_memory( &run ) ,
				format!( "{:?}" , run.ended ) ,
			);
			let run = full( "temporary" );
			let good = out_of_memory( &run ) || run.code().is_some_and( |code| code != 0 );
			results.check( "one that fills /tmp" , good , format!( "{:?}" , run.ended ) );
			let run = full( "scratch" );
			let written: u64 = run.text().parse().unwrap_or( 0 );
			results.check(
				"one that fills its scratch disk" ,
				( 40_000_000..52_500_000 ).contains( &written ) ,
				written ,
			);
		});
		all.spawn( || {
			let run = full( "processes" );
			let count: u64 = run.text().parse().unwrap_or( 0 );
			results.check(
				"one that starts processes without end" ,
				( 1000..1024 ).contains( &count ) && run.code() == Some( 0 ) ,
				format!( "{count}, {:?}" , run.ended ) ,
			);
			let run = full( "processor" );
			results.check(
				"one that never ends" ,
				run.ended.is_none() ,
				format!( "{} ms" , run.took.as_millis() ) ,
			);
		});
		all.spawn( || {
			let ( mut machine , mut to ) =
				begin( client , &Start { longest: 5 , ..machine( "output" , "greedy" ) } );
			to.write( b"output\n" ).unwrap();
			// The host does not read, so the lambda waits, and nothing piles up in between.
			thread::sleep( Duration::from_secs( 2 ) );
			let usage = client.usage().unwrap();
			let memory = usage
				.sandboxes
				.iter()
				.find( |one| one.id == "output" )
				.map_or( 0 , |one| one.memory );
			results.check(
				"output that nobody reads" ,
				memory > 0 && memory < 280 * MB ,
				format!( "{} MB" , memory / MB ) ,
			);
			let _ = machine.hear();
		});
		let mut times = Vec::new();
		for number in 0..15 {
			let run = call( client , &machine( &format!( "calm-{number}" ) , "echo" ) , b"1\n" );
			if run.code() != Some( 0 ) {
				results.check( "a neighbour" , false , format!( "{:?}" , run.ended ) );
			}
			times.push( run.took );
		}
		let ( half , most ) = middle( times );
		results.check(
			"their neighbour, meanwhile" ,
			most < 4000 ,
			format!( "{half} ms, at most {most} ms" ) ,
		);
	});
}

/// Makes a folder for a build. Its image has only the programs of this container's busybox, so
/// that it needs no other site.
fn context( name: &str , steps: &str ) -> PathBuf {
	let folder = Path::new( "/tmp" ).join( name );
	let _ = fs::remove_dir_all( &folder );
	fs::create_dir_all( &folder ).unwrap();
	let library = "ld-musl-x86_64.so.1";
	fs::copy( "/bin/busybox" , folder.join( "busybox" ) ).unwrap();
	fs::copy( Path::new( "/lib" ).join( library ) , folder.join( library ) ).unwrap();
	let main = "#!/bin/sh\nread line\necho \"$GREETING $line $( id -u ) $( cat made )\"\n";
	fs::write( folder.join( "main" ) , main ).unwrap();
	fs::set_permissions( folder.join( "main" ) , fs::Permissions::from_mode( 0o755 ) ).unwrap();
	let start = format!(
		"FROM scratch\nCOPY busybox /bin/sh\nCOPY busybox /bin/busybox\nCOPY {library} /lib/{library}\n\
		 ENV GREETING=hello\nWORKDIR /lambda\nRUN [\"/bin/busybox\", \"--install\", \"-s\", \"/bin\"]\n"
	);
	fs::write( folder.join( "Dockerfile" ) , start + steps ).unwrap();
	folder
}

/// Builds a folder. The machine is still there after that.
fn build( client: &Client , id: &str , folder: &Path , cache: Option<&str> , longest: u64 ) -> Run {
	let tar = pack( folder ).unwrap();
	client.make_disk( id , &mut &tar[ .. ] , tar.len() as u64 ).unwrap();
	let build = Build { cache: cache.map( str::to_owned ) , disk: 300 * MB };
	let start = Start { memory: 900 , cpu: 2 , longest , build: Some( build ) , ..machine( id , id ) };
	let run = call( client , &start , b"" );
	client.delete_disk( id ).unwrap();
	run
}

fn log_of( run: &Run ) -> String {
	let log = String::from_utf8_lossy( &run.stderr );
	let start = log.char_indices().rev().nth( 250 ).map_or( 0 , |( at , _ )| at );
	format!( "{:?} {:?}\n{}" , run.ended , run.took , &log[ start.. ] )
}

/// Images are built, and what goes wrong in one build stays there.
fn try_builds( results: &Results , client: &Client ) {
	let steps = "RUN sleep 2 && echo $RANDOM$RANDOM >made\nCOPY . .\n";
	let good = context( "good" , steps );
	let finish = |id: &str , run: &Run , cache: &str , image: &str| {
		let size = run.json()[ "size" ].as_u64().unwrap_or( 0 );
		let image = Finished { id: image.to_owned() , size };
		client.finish( id , Some( cache.to_owned() ) , Some( image ) )
	};
	let answer = |image: &str| {
		let start = Start { root: Some( image.to_owned() ) , code: None , ..machine( image , "" ) };
		let env = BTreeMap::from( [ ( "GREETING".to_owned() , "hello".to_owned() ) ] );
		let mut machine = client.start( &start , &env ).unwrap();
		let mut input = machine.input().unwrap();
		input.write( b"you\n" ).and_then( |()| input.end() ).unwrap();
		finish_run( &mut machine )
	};
	let first = build( client , "build-1" , &good , Some( "cache-a" ) , 60 );
	let made = finish( "build-1" , &first , "cache-a" , "image-1" );
	results.check( "a build" , made.is_ok() , format!( "{made:?} {}" , log_of( &first ) ) );
	if made.is_err() {
		return;
	}
	let env = first.json()[ "env" ].to_string();
	results.check( "its variables" , env.contains( "GREETING=hello" ) , env );
	let said = answer( "image-1" );
	let text = said.text();
	results.check( "its image answers" , text.starts_with( "hello you 1000 " ) , log_of( &said ) + &text );

	let second = build( client , "build-2" , &good , Some( "cache-a" ) , 60 );
	let made = finish( "build-2" , &second , "cache-a" , "image-2" );
	let same = answer( "image-2" ).text();
	results.check(
		"a second one uses the cache" ,
		made.is_ok() && same == text ,
		format!( "{:?} and {:?}" , first.took , second.took ) ,
	);
	let other = build( client , "build-3" , &good , Some( "cache-b" ) , 60 );
	let made = finish( "build-3" , &other , "cache-b" , "image-3" );
	let another = answer( "image-3" ).text();
	results.check( "another cache knows nothing of it" , made.is_ok() && another != text , &another );

	let before = cache_of( "cache-b" );
	for ( id , cache , steps , longest , code , says ) in [
		( "fails" , "cache-a" , "RUN echo why && exit 3\n" , 60 , Some( 1 ) , "why" ) ,
		( "no-main" , "cache-a" , "RUN true\n" , 60 , Some( 1 ) , "no /lambda/main" ) ,
		( "no-end" , "cache-a" , "RUN while true; do true; done\n" , 5 , None , "" ) ,
		// With what is in the cache it does not fit, so it asks for an empty one.
		( "too-large" , "cache-a" , "RUN cat /dev/zero >large\n" , 60 , Some( 9 ) , "" ) ,
		( "too-large" , "cache-new" , "RUN cat /dev/zero >large\n" , 60 , Some( 1 ) , "builds.disk" ) ,
		( "no-memory" , "cache-a" , "RUN tail /dev/zero\n" , 60 , None , "" ) ,
		// It wants to write over every disk of its machine.
		(
			"breaks" ,
			"cache-a" ,
			"RUN for n in 0 16 32 48; do mknod /d$n b 254 $n || touch /no; done; test ! -e /no\n" ,
			60 ,
			Some( 1 ) ,
			"not permitted" ,
		) ,
	] {
		let run = build( client , id , &context( id , steps ) , Some( cache ) , longest );
		let log = String::from_utf8_lossy( &run.stderr ).into_owned();
		let good = run.code() == code && log.contains( says );
		results.check( "a bad build ends" , good , format!( "{id} {}" , log_of( &run ) ) );
		client.finish( id , Some( cache.to_owned() ) , None ).unwrap();
	}
	results.check( "the cache of another is as it was" , cache_of( "cache-b" ) == before , "" );
	let after = build( client , "build-4" , &good , Some( "cache-b" ) , 60 );
	let made = finish( "build-4" , &after , "cache-b" , "image-4" );
	results.check(
		"and still works" ,
		made.is_ok() && answer( "image-4" ).text() == another ,
		log_of( &after ) ,
	);

	// Finished files that are nonsense, or that say they are larger than the disk.
	let run = build( client , "build-5" , &good , None , 60 );
	let size = run.json()[ "size" ].as_u64().unwrap_or( 0 );
	let bad = Finished { id: "image-5".to_owned() , size: size + 1000 * MB };
	let made = client.finish( "build-5" , None , Some( bad ) );
	results.check( "a wrong size is refused" , made.is_err() , format!( "{made:?}" ) );
	let gone = client.finish( "build-5" , None , None );
	results.check( "a build ends only once" , gone.is_err() , format!( "{gone:?}" ) );
	let left = fs::read_dir( Path::new( VM ).join( "scratch" ) ).unwrap().count();
	results.check( "nothing of the builds is left" , left == 0 , left );
	let disks: Vec<_> = client.disks().unwrap().into_iter().map( |disk| disk.id ).collect();
	for disk in disks.iter().filter( |id| id.starts_with( "image-" ) || id.starts_with( "cache-" ) ) {
		client.delete_disk( disk ).unwrap();
	}
	let seen = disks.join( " " );
	results.check(
		"caches and images are listed" ,
		seen.contains( "cache-b" ) && seen.contains( "image-4" ) ,
		seen ,
	);
}

fn finish_run( machine: &mut Machine ) -> Run {
	finish( machine , Instant::now() )
}

/// The bytes of a cache, as one number.
fn cache_of( name: &str ) -> u64 {
	let mut file = fs::File::open( Path::new( VM ).join( format!( "disks/{name}.ext4" ) ) ).unwrap();
	let ( mut hasher , mut part ) = ( DefaultHasher::new() , vec![ 0; 1 << 20 ] );
	while let Ok( count @ 1.. ) = file.read( &mut part ) {
		hasher.write( &part[ ..count ] );
	}
	hasher.finish()
}

/// No machine stays when the host goes.
fn try_end_of_host( results: &Results , client: Client , link: &Path ) {
	let pass = Pass::random().unwrap();
	let mut start = machine( "left-1" , "greedy" );
	start.scratch = 10 * MB;
	let ( mut first , _one ) = begin( &client , &start );
	let _second = begin( &client , &machine( "left-2" , "echo" ) );
	assert!( matches!( first.hear() , Ok( Said::Ready ) ) );
	let before = client.usage().unwrap();
	let takes = before.sandboxes.iter().map( |one| format!( "{} MB" , one.memory / MB ) );
	let takes: Vec<String> = takes.collect();
	results.check( "what two waiting ones take" , before.sandboxes.len() == 2 , takes.join( ", " ) );
	drop( client );
	let began = Instant::now();
	let run = finish( &mut first , began );
	results.check(
		"one without its host" ,
		run.ended.is_none() ,
		format!( "gone after {} ms" , run.took.as_millis() ) ,
	);
	let mut again = None;
	while again.is_none() && began.elapsed() < Duration::from_secs( 5 ) {
		again = Client::connect( link , COMMIT , &pass ).ok();
		thread::sleep( Duration::from_millis( 20 ) );
	}
	let usage = again.as_ref().map( |client| client.usage().unwrap() );
	let left = fs::read_dir( Path::new( VM ).join( "scratch" ) ).unwrap().count();
	let good = usage.as_ref().is_some_and( |usage| usage.sandboxes.is_empty() ) && left == 0;
	results.check( "nothing is left" , good , format!( "{usage:?}, {left} scratch disks" ) );
	// A connection to a machine that is gone is closed.
	let mut late = UnixStream::connect( link.join( RUNNER_SOCKET ) ).unwrap();
	send( &mut late , &Open::Sandbox { id: "left-1".to_owned() , pass } ).unwrap();
	let rest = io::copy( &mut late , &mut io::sink() );
	results.check( "a connection to it is closed" , matches!( rest , Ok( 0 ) ) , format!( "{rest:?}" ) );
}
