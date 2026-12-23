use std::thread;

use rustix::process::test_kill_process;
use tokio::runtime::Runtime;

use super::*;

const LIMIT: u64 = 6_000_000;

fn folder( name: &str ) -> PathBuf {
     Path::new( env!( "CARGO_MANIFEST_DIR" ) ).join( "tests/browser/repo/lambdas" ).join( name )
}

fn run( runner: &ProcessRunner , name: &str , input: &str , time: Duration ) -> Outcome {
     let line = format!( "{{\"input\": {input}}}\n" );
     let job = Job { folder: &folder( name ) , input: line.as_bytes() , output_limit: LIMIT , time };
     runner.run( &job ).unwrap()
}

fn play( input: &str ) -> Outcome {
     let runtime = Runtime::new().unwrap();
     run( &ProcessRunner::new( runtime.handle().clone() ) , "play" , input , Duration::from_secs( 30 ) )
}

/// The process whose number a lambda wrote on stderr.
fn child_of( outcome: &Outcome ) -> Pid {
     let text = str::from_utf8( &outcome.stderr ).unwrap();
     Pid::from_raw( text.trim().parse().unwrap() ).unwrap()
}

#[ test ]
fn output_and_ends() {
     let outcome = play( r#"{"stdout": "out", "stderr": "err"}"# );
     assert_eq!( outcome.end , End::Exited( Some( 0 ) ) );
     assert_eq!( ( &*outcome.stdout , &*outcome.stderr ) , ( &b"out"[ .. ] , &b"err"[ .. ] ) );
     assert!( !outcome.stderr_cut && outcome.took > Duration::ZERO );
     let outcome = play( r#"{"stdout": "out", "exit": 7}"# );
     assert_eq!( ( outcome.end , &*outcome.stdout ) , ( End::Exited( Some( 7 ) ) , &b"out"[ .. ] ) );
     assert_eq!( play( r#"{"signal": 15}"# ).end , End::Exited( None ) );
}

#[ test ]
fn a_lot_of_output() {
     let outcome = play( r#"{"stdout_size": 7000000}"# );
     assert!(
          matches!( outcome.end , End::TooMuchOutput( size ) if size > LIMIT ) ,
          "{:?}" ,
          outcome.end
     );
     let outcome = play( r#"{"stdout_size": 6000000}"# );
     assert_eq!( ( outcome.end , outcome.stdout.len() ) , ( End::Exited( Some( 0 ) ) , 6_000_000 ) );
     // All of stderr is read, or the lambda would get stuck.
     let outcome = play( r#"{"stdout": "out", "stderr_size": 1000000}"# );
     assert_eq!( ( outcome.end , &*outcome.stdout ) , ( End::Exited( Some( 0 ) ) , &b"out"[ .. ] ) );
     assert_eq!( ( outcome.stderr.len() , outcome.stderr_cut ) , ( STDERR_LIMIT , true ) );
}

#[ test ]
fn nothing_is_left_behind() {
     let started = Instant::now();
     let outcome = play( r#"{"stdout": "out", "leave": 600}"# );
     assert_eq!( ( &outcome.end , &*outcome.stdout ) , ( &End::Exited( Some( 0 ) ) , &b"out"[ .. ] ) );
     assert!( test_kill_process( child_of( &outcome ) ).is_err() );

     let runtime = Runtime::new().unwrap();
     let runner = ProcessRunner::new( runtime.handle().clone() );
     let outcome = run( &runner , "sleeper" , "{}" , Duration::from_millis( 500 ) );
     assert_eq!( outcome.end , End::TimedOut );
     assert!( outcome.took >= Duration::from_millis( 500 ) );
     assert!( test_kill_process( child_of( &outcome ) ).is_err() );
     assert!( started.elapsed() < Duration::from_secs( 20 ) );
}

#[ test ]
fn a_lambda_that_does_not_read_or_start() {
     let runtime = Runtime::new().unwrap();
     let runner = ProcessRunner::new( runtime.handle().clone() );
     // More than a pipe holds.
     let input = format!( "\"{}\"" , "i".repeat( 1_000_000 ) );
     let outcome = run( &runner , "not-listed" , &input , Duration::from_secs( 30 ) );
     assert_eq!( outcome.end , End::Exited( Some( 0 ) ) );
     let outcome = run( &runner , "not-there" , "{}" , Duration::from_secs( 30 ) );
     assert!( matches!( outcome.end , End::NotStarted( _ ) ) , "{:?}" , outcome.end );
}

#[ test ]
fn stop_ends_all() {
     let runtime = Runtime::new().unwrap();
     let runner = ProcessRunner::new( runtime.handle().clone() );
     let long = Duration::from_secs( 60 );
     thread::scope( |scope| {
          let runs = [ (); 3 ].map( |()| scope.spawn( || run( &runner , "sleeper" , "{}" , long ) ) );
          while runner.running().groups.len() < 3 {
               thread::sleep( Duration::from_millis( 10 ) );
          }
          runner.stop();
          for run in runs {
               let outcome = run.join().unwrap();
               assert_eq!( outcome.end , End::Exited( None ) );
               assert!( outcome.took < long );
          }
     } );
     assert_eq!( run( &runner , "sleeper" , "{}" , long ).end , End::Exited( None ) );
     assert!( runner.running().groups.is_empty() );
}
