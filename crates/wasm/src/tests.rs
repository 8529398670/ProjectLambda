//! Each lambda here is a real process with its filter, which is this same program once more.

use std::collections::HashMap;
use std::fmt::Write as _;
use std::fs;
use std::io::{ BufRead as _ , BufReader , Read as _ , Write as _ };
use std::os::fd::OwnedFd;
use std::os::unix::net::{ UnixListener , UnixStream };
use std::path::{ Path , PathBuf };
use std::process::{ Child , Command , Stdio };
use std::sync::atomic::{ AtomicUsize , Ordering };
use std::sync::{ Arc , LazyLock , Mutex };
use std::thread;
use std::time::{ Duration , Instant };

use link::Ended;
use link::frame::{ self , Kind as Frame };
use serde_json::{ Value , json };

use crate::{ Kind , Run , engine , javascript };

const MIB: u64 = 1024 * 1024;

/// The process itself. It gets its words from a variable, as the others belong to the test.
#[ test ]
#[ ignore = "the other tests start it" ]
fn process() {
	let words = std::env::var( "LAMBDA_WORDS" ).unwrap();
	let words: Vec<&str> = words.split( '\n' ).collect();
	crate::main( &words[ 1.. ] ).unwrap();
}

/// What is left to somebody who broke out of WebAssembly.
#[ cfg( target_os = "linux" ) ]
#[ test ]
#[ ignore = "the next test starts it" ]
fn locked() {
	let engine = engine::engine().unwrap();
	let code = wat::parse_str( "(module (func))" ).unwrap();
	assert!( wasmtime::Module::from_binary( &engine , &code ).is_ok() );
	// Not even this can be asked for later.
	let parent = rustix::process::getppid().unwrap();
	crate::filter::close().unwrap();
	let refused = |what: &str , how: std::io::Result<()>| {
		let code = how.expect_err( what ).raw_os_error();
		assert_eq!( code , Some( 1 ) , "{what}" );
	};
	refused( "a file" , fs::File::open( "/etc/passwd" ).map( drop ) );
	refused( "a new file" , fs::write( "/tmp/wasm-new" , "" ) );
	refused( "a list" , fs::read_dir( "/" ).map( drop ) );
	refused( "a network" , std::net::TcpStream::connect( "127.0.0.1:1" ).map( drop ) );
	refused( "a program" , Command::new( "/bin/true" ).spawn().map( drop ) );
	// The C library of Alpine gives the same code for each way in which a thread is refused.
	assert!( thread::Builder::new().spawn( || {} ).is_err() , "a thread" );
	refused( "a signal" , rustix::process::test_kill_process( parent ).map_err( Into::into ) );
	assert!( wasmtime::Module::from_binary( &engine , &code ).is_err() , "memory became code" );
	assert!( UnixStream::pair().is_err() );
}

#[ cfg( target_os = "linux" ) ]
#[ test ]
fn nothing_but_talking_is_left_to_it() {
	let done = Command::new( std::env::current_exe().unwrap() )
		.args( [ "tests::locked" , "--exact" , "--ignored" , "--nocapture" , "--test-threads=1" ] )
		.output()
		.unwrap();
	assert!( done.status.success() , "{}" , String::from_utf8_lossy( &done.stderr ) );
}

/// A folder that goes when the test is over.
struct Folder( PathBuf );

impl Folder {
	fn new() -> Self {
		static NEXT: AtomicUsize = AtomicUsize::new( 0 );
		let number = NEXT.fetch_add( 1 , Ordering::Relaxed );
		// The names of sockets have to be short.
		let path = PathBuf::from( "/tmp" ).join( format!( "wasm-{}-{number}" , std::process::id() ) );
		fs::create_dir_all( &path ).unwrap();
		Self( path )
	}
}

impl Drop for Folder {
	fn drop( &mut self ) {
		let _ = fs::remove_dir_all( &self.0 );
	}
}

#[ derive( Clone , Debug ) ]
struct Asked {
	line: String ,
	headers: HashMap<String , String> ,
	body: Vec<u8> ,
}

type Answers = Arc<dyn Fn( &Asked ) -> ( String , Vec<u8> ) + Send + Sync>;

/// Something that answers requests on a socket. A whole answer without a length ends with the
/// connection.
fn serve( path: &Path , answer: Answers ) -> Arc<Mutex<Vec<Asked>>> {
	let asked: Arc<Mutex<Vec<Asked>>> = Arc::default();
	let ( listener , all ) = ( UnixListener::bind( path ).unwrap() , Arc::clone( &asked ) );
	thread::spawn( move || {
		for stream in listener.incoming() {
			let ( mut stream , answer , all ) =
				( stream.unwrap() , Arc::clone( &answer ) , Arc::clone( &all ) );
			thread::spawn( move || {
				let mut from = BufReader::new( stream.try_clone().unwrap() );
				loop {
					let mut line = String::new();
					if from.read_line( &mut line ).unwrap_or( 0 ) == 0 {
						return;
					}
					let mut one = Asked {
						line: line.trim().to_owned() ,
						headers: HashMap::new() ,
						body: Vec::new() ,
					};
					loop {
						let mut header = String::new();
						from.read_line( &mut header ).unwrap();
						let Some( ( name , value ) ) = header.trim().split_once( ": " ) else {
							break;
						};
						one.headers.insert( name.to_lowercase() , value.to_owned() );
					}
					let length = one
						.headers
						.get( "content-length" )
						.map_or( 0 , |length| length.parse().unwrap() );
					one.body.resize( length , 0 );
					from.read_exact( &mut one.body ).unwrap();
					all.lock().unwrap().push( one.clone() );
					let ( head , body ) = answer( &one );
					let whole =
						format!( "HTTP/1.1 {head}\r\ncontent-length: {}\r\n\r\n" , body.len() );
					if stream
						.write_all( whole.as_bytes() )
						.and_then( |()| stream.write_all( &body ) )
						.is_err()
					{
						return;
					}
				}
			});
		}
	});
	asked
}

/// The host of these tests. It gives back what came, and has files of any size.
fn host( asked: &Asked ) -> ( String , Vec<u8> ) {
	if asked.line.starts_with( "GET /_host/file/long" ) {
		return ( "200 OK\r\ncontent-type: image/png".to_owned() , vec![ 7; 3_000_000 ] );
	}
	if asked.line.starts_with( "GET /_host/file/part" ) {
		return ( "206 Partial Content".to_owned() , asked.headers[ "range" ].clone().into_bytes() );
	}
	if asked.line.starts_with( "POST /_host/file" ) {
		let result =
			json!( { "about": asked.headers[ "host-file" ] , "length": asked.body.len() } );
		return (
			"200 OK".to_owned() ,
			json!( { "status": 200 , "result": result } ).to_string().into() ,
		);
	}
	let line: Value = serde_json::from_slice( &asked.body ).unwrap();
	let answer = match line[ "verb" ].as_str().unwrap() {
		"refuse" => {
			json!( { "status": 404 , "error": { "code": "not_found" , "message": "It is gone." , "what": 3 } } )
		}
		"large" => json!( { "status": 200 , "result": "x".repeat( 50_000_000 ) } ) ,
		"docs.watch" => {
			let all = "data: {\"kind\":\"open\",\"at\":{}}\n\ndata: {\"kind\":\"still\"}\n\ndata: {\"kind\":\"changed\",\"name\":\"ü\"}\n\n";
			return ( "200 OK\r\ncontent-type: text/event-stream".to_owned() , all.into() );
		}
		_ => json!( { "status": 200 , "result": line } ) ,
	};
	( "200 OK".to_owned() , answer.to_string().into() )
}

/// The proxy of these tests, which lets everything through but `no.example`.
fn proxy( asked: &Asked ) -> ( String , Vec<u8> ) {
	let text = "site_not_allowed: no.example is not in allowed_hosts";
	match asked.line.as_str() {
		line if line.contains( "no.example" ) => ( format!( "403 {text}" ) , text.into() ) ,
		"GET http://a.example/moved HTTP/1.1" => {
			( "302 Found\r\nlocation: http://b.example/new?x=1".to_owned() , Vec::new() )
		}
		"GET http://a.example/around HTTP/1.1" => {
			( "302 Found\r\nlocation: /around".to_owned() , Vec::new() )
		}
		_ => {
			let seen = json!( { "line": asked.line , "headers": asked.headers , "body": String::from_utf8_lossy( &asked.body ) } );
			( "201 Created\r\nx-a: 1\r\nx-a: 2".to_owned() , seen.to_string().into() )
		}
	}
}

struct Lambda {
	child: Child ,
	link: UnixStream ,
	host: Arc<Mutex<Vec<Asked>>> ,
	outside: Arc<Mutex<Vec<Asked>>> ,
	_folder: Folder ,
}

#[ derive( Debug ) ]
struct Done {
	stdout: String ,
	stderr: String ,
	ended: Ended ,
}

fn start( kind: impl FnOnce( &Path ) -> Kind , memory: u64 , longest: u64 ) -> Lambda {
	let folder = Folder::new();
	let ( host_door , outside_door ) = ( folder.0.join( "host" ) , folder.0.join( "outside" ) );
	let ( host , outside ) =
		( serve( &host_door , Arc::new( host ) ) , serve( &outside_door , Arc::new( proxy ) ) );
	let run =
		Run { kind: kind( &folder.0 ) , memory , longest , doors: Some( ( host_door , outside_door ) ) };
	let ( mut link , theirs ) = UnixStream::pair().unwrap();
	let child = Command::new( std::env::current_exe().unwrap() )
		.args( [ "tests::process" , "--exact" , "--ignored" , "--nocapture" ] )
		.env( "LAMBDA_WORDS" , run.words().join( "\n" ) )
		.stdin( Stdio::from( OwnedFd::from( theirs ) ) )
		.stdout( Stdio::null() )
		.spawn()
		.unwrap();
	frame::write( &mut link , Frame::Settings , b"{\"env\":{}}" ).unwrap();
	Lambda { child , link , host , outside , _folder: folder }
}

impl Lambda {
	fn send( &mut self , line: &str ) {
		frame::write( &mut self.link , Frame::Input , line.as_bytes() ).unwrap();
	}

	fn finish( mut self ) -> Done {
		let _ = frame::write( &mut self.link , Frame::InputEnd , b"" );
		let mut done =
			Done { stdout: String::new() , stderr: String::new() , ended: Ended::default() };
		let mut bytes = Vec::new();
		while let Some( kind ) = frame::read( &mut self.link , &mut bytes ).unwrap() {
			let text = String::from_utf8_lossy( &bytes );
			match kind {
				Frame::Stdout => done.stdout.push_str( &text ) ,
				Frame::Stderr => done.stderr.push_str( &text ) ,
				Frame::Ended => {
					done.ended = serde_json::from_slice( &bytes ).unwrap();
					break;
				}
				_ => {}
			}
		}
		drop( self.link );
		let begun = Instant::now();
		self.child.wait().unwrap();
		assert!( begun.elapsed() < Duration::from_secs( 3 ) , "it has to end with the link" );
		done
	}
}

fn wasm( folder: &Path , text: &str ) -> Kind {
	let to = folder.join( "main.cwasm" );
	fs::write( &to , engine::compile( &wat::parse_str( text ).unwrap() ).unwrap() ).unwrap();
	Kind::Wasm( to )
}

/// A module with the functions of WASI and the host, and this as what it does. The two numbers say
/// where and how long something is that `say` writes.
fn program( body: &str ) -> String {
	let mut text = "(module\n".to_owned();
	for ( module , name , takes , gives ) in [
		( "wasi_snapshot_preview1" , "fd_read" , 4 , true ) ,
		( "wasi_snapshot_preview1" , "fd_write" , 4 , true ) ,
		( "wasi_snapshot_preview1" , "poll_oneoff" , 4 , true ) ,
		( "wasi_snapshot_preview1" , "random_get" , 2 , true ) ,
		( "wasi_snapshot_preview1" , "proc_exit" , 1 , false ) ,
		( "wasi_snapshot_preview1" , "path_open" , 2 , true ) ,
		( "wasi_snapshot_preview1" , "args_get" , 2 , true ) ,
		( "lambda_host" , "start" , 2 , true ) ,
		( "lambda_host" , "wait" , 1 , true ) ,
		( "lambda_host" , "read" , 2 , true ) ,
		( "lambda_host" , "stop" , 1 , false ) ,
	] {
		let ( takes , gives ) = ( "i32 ".repeat( takes ) , if gives { "(result i32)" } else { "" } );
		writeln!( text , "(import \"{module}\" \"{name}\" (func ${name} (param {takes}) {gives}))" )
			.unwrap();
	}
	text + r#"(memory (export "memory") 2)
		(data (i32.const 1000) "{\"verb\":\"kv.get\",\"input\":{}}")
		(func $say (param $ptr i32) (param $len i32)
			(i32.store (i32.const 0) (local.get $ptr))
			(i32.store (i32.const 4) (local.get $len))
			(drop (call $fd_write (i32.const 1) (i32.const 0) (i32.const 1) (i32.const 8))))
		"# + body
		+ ")"
}

fn run( body: &str , memory: u64 , input: &str ) -> Done {
	let mut lambda = start( |folder| wasm( folder , &program( body ) ) , memory , 20 );
	lambda.send( input );
	lambda.finish()
}

const ECHO: &str = r#"(func (export "_start")
	(loop $again
		(i32.store (i32.const 0) (i32.const 2000))
		(i32.store (i32.const 4) (i32.const 1000))
		(drop (call $fd_read (i32.const 0) (i32.const 0) (i32.const 1) (i32.const 8)))
		(if (i32.load (i32.const 8)) (then
			(call $say (i32.const 2000) (i32.load (i32.const 8)))
			(br $again)))))"#;

const CALL: &str = r#"{"input":{"a":1},"context":{"address":"http://127.0.0.1:1","key":"secret","request_id":"r1","action_id":"a1","caller":{"id":"x"}}}"#;

#[ test ]
fn a_program_reads_and_writes_and_never_sees_the_key() {
	let done = run( ECHO , 64 * MIB , &format!( "{CALL}\n" ) );
	assert_eq!( done.ended.code , Some( 0 ) , "{done:?}" );
	let seen: Value = serde_json::from_str( &done.stdout ).unwrap();
	assert_eq!(
		seen ,
		json!( { "input": { "a": 1 } , "context": { "request_id": "r1" , "action_id": "a1" , "caller": { "id": "x" } } } )
	);
	assert!( done.ended.memory >= 2 * 65536 );
}

#[ test ]
fn it_ends_as_it_says_and_has_no_files() {
	let done = run(
		r#"(func (export "_start") (call $proc_exit (call $path_open (i32.const 0) (i32.const 0))))"# ,
		64 * MIB ,
		"" ,
	);
	assert_eq!( done.ended.code , Some( 52 ) , "{done:?}" );
}

#[ test ]
fn one_that_never_ends_is_stopped() {
	for body in [
		r#"(func (export "_start") (loop $again (br $again)))"# ,
		// It waits for a line that never comes, and sleeps for an hour.
		ECHO ,
		r#"(func (export "_start")
			(i64.store (i32.const 24) (i64.const 3600000000000))
			(i32.store (i32.const 16) (i32.const 1))
			(drop (call $poll_oneoff (i32.const 0) (i32.const 100) (i32.const 1) (i32.const 200))))"# ,
	] {
		let begun = Instant::now();
		let mut lambda = start( |folder| wasm( folder , &program( body ) ) , 64 * MIB , 1 );
		let mut bytes = Vec::new();
		while frame::read( &mut lambda.link , &mut bytes ).unwrap() != Some( Frame::Ended ) {}
		let took = begun.elapsed();
		assert!( took > Duration::from_millis( 900 ) && took < Duration::from_secs( 4 ) , "{took:?}" );
		// Also if the host goes away first.
		let mut lambda = start( |folder| wasm( folder , &program( body ) ) , 64 * MIB , 60 );
		assert_eq!( frame::read( &mut lambda.link , &mut bytes ).unwrap() , Some( Frame::Ready ) );
		drop( lambda.link );
		let begun = Instant::now();
		lambda.child.wait().unwrap();
		assert!( begun.elapsed() < Duration::from_secs( 3 ) );
	}
}

#[ test ]
fn one_that_wants_all_the_memory_gets_no_more() {
	let body = r#"(func (export "_start")
		(loop $again (br_if $again (i32.ne (memory.grow (i32.const 16)) (i32.const -1))))
		(unreachable))"#;
	let done = run( body , 64 * MIB , "" );
	assert!( done.ended.out_of_memory , "{done:?}" );
	assert!( ( 63 * MIB..=64 * MIB ).contains( &done.ended.memory ) , "{done:?}" );
}

#[ test ]
fn a_mistake_is_said_on_stderr() {
	for ( body , said ) in [
		(
			r#"(func (export "_start") (drop (i32.load (i32.const -8))))"# ,
			"out of bounds memory access" ,
		) ,
		(
			r#"(func (export "_start") (drop (i32.div_s (i32.const 1) (i32.const 0))))"# ,
			"integer divide by zero" ,
		) ,
		( r#"(func $deep (export "_start") (call $deep))"# , "call stack exhausted" ) ,
	] {
		let done = run( body , 64 * MIB , "" );
		assert_eq!( done.ended.code , Some( 134 ) , "{done:?}" );
		assert!( done.stderr.contains( said ) , "{done:?}" );
	}
}

#[ test ]
fn a_wrong_pointer_ends_it_in_every_function() {
	let last = 2 * 65536 - 2;
	for call in [
		"(drop (call $fd_read (i32.const 0) (i32.const -4) (i32.const 1) (i32.const 8)))".to_owned() ,
		"(drop (call $fd_write (i32.const 1) (i32.const -4) (i32.const 1) (i32.const 8)))".to_owned() ,
		"(i32.store (i32.const 4) (i32.const -1)) (drop (call $fd_write (i32.const 1) (i32.const 0) (i32.const 1) (i32.const 8)))".to_owned() ,
		"(drop (call $poll_oneoff (i32.const -9) (i32.const 0) (i32.const 1) (i32.const 8)))".to_owned() ,
		"(drop (call $poll_oneoff (i32.const 0) (i32.const -9) (i32.const 1) (i32.const 8)))".to_owned() ,
		"(drop (call $random_get (i32.const 0) (i32.const -1)))".to_owned() ,
		format!( "(drop (call $random_get (i32.const {last}) (i32.const 3)))" ) ,
		"(drop (call $args_get (i32.const -1) (i32.const 0)))".to_owned() ,
		"(drop (call $start (i32.const -1) (i32.const -1)))".to_owned() ,
		format!( "(drop (call $start (i32.const {last}) (i32.const 3)))" ) ,
		"(drop (call $read (i32.const 5) (i32.const -1)))".to_owned() ,
	] {
		let done = run( &format!( "(func (export \"_start\") {call})" ) , 64 * MIB , "" );
		assert_eq!( done.ended.code , Some( 134 ) , "{call}: {done:?}" );
		assert!( done.stderr.contains( "outside its memory" ) , "{call}: {done:?}" );
	}
}

#[ test ]
fn a_request_has_the_key_of_its_call() {
	let body = r#"(func (export "_start") (local $len i32)
		(i32.store (i32.const 0) (i32.const 2000))
		(i32.store (i32.const 4) (i32.const 5000))
		(drop (call $fd_read (i32.const 0) (i32.const 0) (i32.const 1) (i32.const 8)))
		(local.set $len (call $wait (call $start (i32.const 1000) (i32.const 28))))
		(drop (call $read (i32.const 9000) (local.get $len)))
		(call $say (i32.const 9000) (local.get $len))
		;; These are no requests, and that is no mistake.
		(call $stop (i32.const 77))
		(call $proc_exit (call $wait (i32.const 77))))"#;
	let done = run( body , 64 * MIB , &format!( "{CALL}\n" ) );
	assert_eq!( done.ended.code , Some( 0 ) , "{done:?}" );
	let answer: Value = serde_json::from_str( &done.stdout ).unwrap();
	let sent = json!( { "verb": "kv.get" , "input": {} , "key": "secret" , "request_id": "r1" , "action_id": "a1" } );
	assert_eq!( answer[ "result" ] , sent );
}

#[ test ]
fn ten_thousand_requests_are_all_answered() {
	let body = r#"(func (export "_start") (local $n i32) (local $sum i32)
		(loop $more
			(drop (call $start (i32.const 1000) (i32.const 28)))
			(br_if $more (i32.lt_u (local.tee $n (i32.add (local.get $n) (i32.const 1))) (i32.const 10000))))
		(local.set $n (i32.const 0))
		;; Each has one part and its end.
		(loop $more
			(local.set $sum (i32.add (local.get $sum) (i32.ne (call $wait (i32.const 0)) (i32.const 0))))
			(br_if $more (i32.lt_u (local.tee $n (i32.add (local.get $n) (i32.const 1))) (i32.const 20000))))
		(call $proc_exit (i32.ne (local.get $sum) (i32.const 10000))))"#;
	let done = run( body , 64 * MIB , &format!( "{CALL}\n" ) );
	assert_eq!( done.ended.code , Some( 0 ) , "{done:?}" );
	let endless = r#"(func (export "_start") (loop $more (drop (call $start (i32.const 1000) (i32.const 28))) (br $more)))"#;
	let done = run( endless , 64 * MIB , &format!( "{CALL}\n" ) );
	assert!( done.ended.out_of_memory , "{done:?}" );
}

#[ test ]
fn what_is_no_program_is_refused() {
	let refused = |code: &[ u8 ]| format!( "{:#}" , engine::compile( code ).unwrap_err() );
	assert_eq!( refused( b"#!/bin/sh" ) , "is not WebAssembly" );
	assert!( refused( b"\0asm\x0d\0\x01\0" ).contains( "component" ) );
	assert!( refused( b"\0asm\x01\0\0\0\xff" ).contains( "is not right" ) );
	assert!( refused( &wat::parse_str( "(module)" ).unwrap() ).contains( "a library" ) );
	let hidden = wat::parse_str( r#"(module (memory 1) (func (export "_start")))"# ).unwrap();
	assert!( refused( &hidden ).contains( "memory" ) );
	let broken = Kind::Broken( "main.wasm is not right".to_owned() );
	let done = start( |_| broken , 64 * MIB , 5 ).finish();
	assert_eq!( done.ended.not_started.as_deref() , Some( "main.wasm is not right" ) );
}

/// The engine, compiled once for all tests.
static ENGINE: LazyLock<Vec<u8>> = LazyLock::new( || engine::compile( javascript() ).unwrap() );

fn js( files: &[ ( &str , &str ) ] , memory: u64 ) -> Lambda {
	start(
		|folder| {
			let ( code , package ) = ( folder.join( "js.cwasm" ) , folder.join( "files.tar" ) );
			fs::write( &code , &*ENGINE ).unwrap();
			let mut tar = tar::Builder::new( fs::File::create( &package ).unwrap() );
			for ( name , text ) in files {
				let mut header = tar::Header::new_ustar();
				header.set_size( text.len() as u64 );
				tar.append_data( &mut header , name , text.as_bytes() ).unwrap();
			}
			tar.finish().unwrap();
			Kind::JavaScript( code , package )
		} ,
		memory ,
		20 ,
	)
}

/// What one call gives.
fn result_of( code: &str ) -> Value {
	let mut lambda = js( &[ ( "main.js" , code ) ] , 64 * MIB );
	lambda.send( &format!( "{CALL}\n" ) );
	let done = lambda.finish();
	assert_eq!( done.ended.code , Some( 0 ) , "{done:?}" );
	serde_json::from_str( &done.stdout ).unwrap()
}

#[ test ]
fn javascript_runs_a_call_after_the_other() {
	let files = [
		(
			"main.js" ,
			"import { plus } from './lib/plus.js'; import by from './by.json'; let n = 0; export default async ( input , context ) => ( { sum: plus( input.a , by.by ) , n: ++n , caller: context.caller.id , key: context.key } );" ,
		) ,
		( "lib/plus.js" , "export const plus = ( a , b ) => a + b;" ) ,
		( "by.json" , "{ \"by\": 41 }" ) ,
	];
	let mut lambda = js( &files , 64 * MIB );
	for _ in 0..2 {
		lambda.send( &format!( "{CALL}\n" ) );
	}
	let done = lambda.finish();
	assert_eq!(
		done.stdout ,
		"{\"result\":{\"sum\":42,\"n\":1,\"caller\":\"x\"}}\n{\"result\":{\"sum\":42,\"n\":2,\"caller\":\"x\"}}\n" ,
		"{done:?}"
	);
}

#[ test ]
fn javascript_uses_verbs_and_files() {
	let answer = result_of(
		r#"export default async () => {
		const all = await Promise.all( [ 1 , 2 , 3 ].map( ( n ) => host.call( "kv.get" , { n } ) ) );
		let parts = 0 , length = 0;
		for await ( const part of host.stream( "files.read" , { file: "long" } ) ) { parts++; length += part.length; }
		for await ( const part of host.stream( "files.read" , { file: "long" } ) ) break;
		const range = await host.call( "files.read" , { file: "part" , from: 5 , length: 10 } );
		const written = await host.call( "files.write" , { name: "a" } , new Uint8Array( [ 1 , 2 , 3 ] ) );
		const error = await host.call( "refuse" ).catch( ( error ) => [ error.code , error.status , error.what , error.message ] );
		return { ns: all.map( ( one ) => one.input.n ) , key: all[ 0 ].key , parts , length , range: new TextDecoder().decode( range ) , written , error };
	};"# ,
	);
	let parts = answer[ "result" ][ "parts" ].as_u64().unwrap();
	assert!( parts > 40 , "{answer}" );
	assert_eq!(
		answer[ "result" ] ,
		json!( {
			"ns": [ 1 , 2 , 3 ] , "key": "secret" , "parts": parts , "length": 3_000_000 , "range": "bytes=5-14" ,
			"written": { "about": "eyJuYW1lIjoiYSJ9" , "length": 3 } , "error": [ "not_found" , 404 , 3 , "It is gone." ] ,
		})
	);
}

#[ test ]
fn javascript_that_stays() {
	let run = |code: &str| {
		let mut lambda = js( &[ ( "main.js" , code ) ] , 64 * MIB );
		lambda.send( "{\"note\":{\"n\":4},\"context\":{\"key\":\"secret\"}}\n" );
		lambda.finish()
	};
	let done = run( r#"export default async ( note ) => {
		const all = [];
		const code = await ( async () => {
			for await ( const event of host.stream( "docs.watch" ) ) all.push( event );
		})().catch( ( error ) => error.code );
		const stream = host.stream( "docs.watch" );
		await stream.next();
		const meanwhile = ( await host.call( "kv.get" , { n: 5 } ) ).input.n;
		const refused = await host.stream( "refuse" ).next().catch( ( error ) => error.code );
		console.log( note , all , code , refused , meanwhile );
		return "nobody reads this";
	};"# );
	assert_eq!( ( done.ended.code , done.stdout.as_str() ) , ( Some( 0 ) , "" ) , "{done:?}" );
	assert!(
		done.stderr.contains(
			r#"{"n":4} [{"kind":"open","at":{}},{"kind":"changed","name":"ü"}] host_unreachable not_found 5"#
		) ,
		"{done:?}"
	);
	// Every error ends it, also one of the host.
	let done = run( "export default () => host.call( 'refuse' );" );
	assert_eq!( done.ended.code , Some( 1 ) , "{done:?}" );
	assert!( done.stderr.contains( "It is gone." ) , "{done:?}" );
}

#[ test ]
fn javascript_asks_other_sites() {
	let code = r#"export default async () => {
		const moved = await host.fetch( "http://a.example/moved" , { headers: { Authorization: "mine" , "X-B": "b" , Host: "other" } } );
		const seen = await moved.json();
		const posted = await ( await host.fetch( "http://a.example/p?q=ü" , { method: "post" , body: "hey" } ) ).json();
		const stays = await host.fetch( "http://a.example/moved" , { redirect: "manual" } );
		const codes = [];
		for ( const url of [ "http://no.example/" , "https://no.example/" , "http://a.example/around" , "file:///etc/passwd" , "nothing" ] ) {
			codes.push( await host.fetch( url ).catch( ( error ) => error.code ) );
		}
		return { status: moved.status , url: moved.url , a: moved.headers.get( "X-A" ) , seen , posted , stays: stays.status , codes };
	};"#;
	let mut lambda = js( &[ ( "main.js" , code ) ] , 64 * MIB );
	lambda.send( &format!( "{CALL}\n" ) );
	let ( outside , host ) = ( Arc::clone( &lambda.outside ) , Arc::clone( &lambda.host ) );
	let done = lambda.finish();
	let answer: Value = serde_json::from_str( &done.stdout ).unwrap_or_else( |_| panic!( "{done:?}" ) );
	let result = &answer[ "result" ];
	assert_eq!( ( &result[ "status" ] , &result[ "a" ] ) , ( &json!( 201 ) , &json!( "1, 2" ) ) , "{answer}" );
	assert_eq!( result[ "url" ] , "http://b.example/new?x=1" );
	assert_eq!( result[ "seen" ][ "line" ] , "GET http://b.example/new?x=1 HTTP/1.1" );
	let headers = &result[ "seen" ][ "headers" ];
	assert_eq!( ( &headers[ "host" ] , &headers[ "x-b" ] ) , ( &json!( "b.example" ) , &json!( "b" ) ) );
	assert_eq!( headers[ "authorization" ] , Value::Null , "it was only for the first site" );
	assert_eq!( result[ "posted" ][ "line" ] , "POST http://a.example/p?q=%C3%BC HTTP/1.1" );
	assert_eq!( result[ "posted" ][ "body" ] , "hey" );
	assert_eq!( result[ "stays" ] , 302 );
	assert_eq!(
		result[ "codes" ] ,
		json!( [
			"site_not_allowed" ,
			"site_not_allowed" ,
			"site_failed" ,
			"bad_request" ,
			"bad_request"
		])
	);
	assert!(
		outside
			.lock()
			.unwrap()
			.iter()
			.any( |asked| asked.line == "CONNECT no.example:443 HTTP/1.1" )
	);
	assert!( host.lock().unwrap().is_empty() );
}

#[ test ]
fn javascript_has_what_a_browser_has() {
	let answer = result_of(
		r#"export default async () => {
		const order = [];
		await new Promise( ( done ) => {
			setTimeout( ( x ) => { order.push( x ); done(); } , 60 , "late" );
			setTimeout( () => order.push( "soon" ) , 5 );
			clearTimeout( setTimeout( () => order.push( "never" ) , 1 ) );
		} );
		console.log( "hey" , { a: 1 } );
		const random = crypto.getRandomValues( new Uint8Array( 32 ) );
		return { order , b: btoa( "\u00ffhey" ) , a: atob( btoa( "hello" ) ) , e: new TextEncoder().encode( "ü" ).length ,
			uuid: /^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/.test( crypto.randomUUID() ) ,
			random: random.some( ( byte ) => byte !== 0 ) , now: Date.now() > 1700000000000 , none: typeof fetch };
	};"# ,
	);
	assert_eq!(
		answer[ "result" ] ,
		json!( {
			"order": [ "soon" , "late" ] , "b": "/2hleQ==" , "a": "hello" , "e": 2 , "uuid": true , "random": true , "now": true , "none": "undefined" ,
		})
	);
}

#[ test ]
fn javascript_says_what_is_wrong() {
	let own = result_of(
		"export default () => { throw Object.assign( new Error( 'Not now.' ) , { code: 'busy' , until: 5 } ); };" ,
	);
	assert_eq!(
		own ,
		json!( { "error": { "code": "busy" , "message": "Not now." , "until": 5 , "status": 400 } } )
	);
	assert_eq!( result_of( "export default () => {};" ) , json!( { "result": null } ) );
	for ( code , said ) in [
		( "export default () => nothing.at.all;" , "main.js:1" ) ,
		( "export default (" , "SyntaxError" ) ,
		( "import 'lodash'; export default () => 1;" , "only files of the lambda" ) ,
		( "import './none.js'; export default () => 1;" , "which is not there" ) ,
		( "import '../out.js'; export default () => 1;" , "outside its folder" ) ,
		( "export const a = 1;" , "has to export one function" ) ,
		( "export default () => new Promise( () => {} );" , "waits for something that never comes" ) ,
		( "const f = () => f() + 1; export default f;" , "RangeError" ) ,
		( "const f = ( all ) => [ 1 ].map( () => f( all ) ); export default f;" , "RangeError" ) ,
		( "export default () => JSON.parse( '['.repeat( 1e6 ) );" , "RangeError" ) ,
		( "export default () => eval( '('.repeat( 1e6 ) );" , "Error" ) ,
		( "export default () => new RegExp( '('.repeat( 1e6 ) );" , "Error" ) ,
	] {
		let mut lambda = js( &[ ( "main.js" , code ) ] , 64 * MIB );
		lambda.send( &format!( "{CALL}\n" ) );
		let done = lambda.finish();
		assert_eq!( done.ended.code , Some( 1 ) , "{code}: {done:?}" );
		assert!( done.stderr.contains( said ) , "{code}: {done:?}" );
	}
	for code in [
		"export default () => { const all = []; for ( ;; ) all.push( new Uint8Array( 1e6 ) ); };" ,
		"export default () => host.call( 'large' ).then( ( text ) => text.length );" ,
	] {
		let mut lambda = js( &[ ( "main.js" , code ) ] , 64 * MIB );
		lambda.send( &format!( "{CALL}\n" ) );
		let done = lambda.finish();
		assert!( done.ended.out_of_memory , "{code}: {done:?}" );
	}
}

#[ test ]
fn the_engine_of_javascript_is_made_from_its_source() {
	let folder = Path::new( env!( "CARGO_MANIFEST_DIR" ) ).join( "../quickjs" );
	let mut all = Vec::new();
	for name in [
		".cargo/config.toml" ,
		"Cargo.lock" ,
		"Cargo.toml" ,
		"Dockerfile" ,
		"src/host.js" ,
		"src/main.rs" ,
	] {
		all.extend( fs::read( folder.join( name ) ).unwrap() );
	}
	let mut sum = Command::new( "sh" )
		.args( [ "-c" , "sha256sum 2>/dev/null || shasum -a 256" ] )
		.stdin( Stdio::piped() )
		.stdout( Stdio::piped() )
		.spawn()
		.unwrap();
	sum.stdin.take().unwrap().write_all( &all ).unwrap();
	let sum = String::from_utf8( sum.wait_with_output().unwrap().stdout ).unwrap();
	let made = fs::read_to_string( folder.join( "quickjs.wasm.from" ) ).unwrap();
	assert_eq!( sum.split_whitespace().next() , Some( made.trim() ) , "run crates/quickjs/build.sh" );
}
