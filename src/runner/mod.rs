//! Runs lambdas. A runner is told what to start and gives back what came out. It
//! knows nothing of docs, people or keys, so that another one can take its place.

mod process;

use std::path::Path;
use std::time::Duration;

use anyhow::Result;

pub use process::ProcessRunner;

/// How much of a call's stderr is kept.
pub const STDERR_LIMIT: usize = 64_000;

/// One run of one lambda.
#[ derive( Clone , Copy , Debug ) ]
pub struct Job<'a> {
     /// The lambda's folder, with its `main`.
     pub folder: &'a Path ,
     /// What it reads on stdin.
     pub input: &'a [ u8 ] ,
     /// The most it may write on stdout, in bytes.
     pub output_limit: u64 ,
     /// How long it may take.
     pub time: Duration ,
}

/// How a run ended.
#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub enum End {
     /// By itself. There is no exit code if a signal ended it.
     Exited( Option<i32> ) ,
     /// The runner stopped it, because its time was up.
     TimedOut ,
     /// The runner stopped it when it had written this many bytes.
     TooMuchOutput( u64 ) ,
     /// It never ran, for a reason that is for the log.
     NotStarted( String ) ,
}

/// What came out of a run. Nothing of it runs any more.
#[ derive( Clone , Debug ) ]
pub struct Outcome {
     pub end: End ,
     pub stdout: Vec<u8> ,
     /// The first `STDERR_LIMIT` bytes.
     pub stderr: Vec<u8> ,
     /// Whether there was more than that.
     pub stderr_cut: bool ,
     pub took: Duration ,
}

/// Many threads use one at the same time.
pub trait Runner: Send + Sync {
     /// Runs a lambda and waits until it has ended.
     ///
     /// # Errors
     ///
     /// Those of the host itself. What is wrong with the lambda is in the outcome.
     fn run( &self , job: &Job ) -> Result<Outcome>;

     /// Ends everything that runs, at once, and lets nothing run after.
     fn stop( &self );
}
