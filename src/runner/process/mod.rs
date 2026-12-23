//! Runs a lambda as an ordinary process of the host's own user. This is not a
//! sandbox: the lambda could read everything the host can.

#[ cfg( test ) ]
mod tests;

use std::cell::Cell;
use std::collections::HashSet;
use std::fs::{ self , DirBuilder };
use std::os::unix::fs::DirBuilderExt as _;
use std::os::unix::process::ExitStatusExt as _;
use std::path::{ Path , PathBuf };
use std::process::Stdio;
use std::sync::{ Mutex , MutexGuard , PoisonError };
use std::time::{ Duration , Instant };

use anyhow::{ Context as _ , Result };
use rustix::process::{
     Pid , Signal , WaitId , WaitIdOptions , kill_process_group , test_kill_process_group , waitid ,
};
use tokio::io::{ AsyncRead , AsyncReadExt as _ , AsyncWriteExt as _ };
use tokio::process::Command;
use tokio::runtime::Handle;
use tokio::signal::unix::{ Signal as Signals , SignalKind , signal };
use tokio::sync::Notify;
use tokio::time::{ sleep , timeout };

use super::{ End , Job , Outcome , Runner , STDERR_LIMIT };
use crate::encryption::Uuid;
use crate::log;

/// Where a lambda finds programs. It is the same on every machine, whatever the
/// host itself was started with.
const PATH: &str = "/usr/local/bin:/opt/homebrew/bin:/usr/bin:/bin:/usr/sbin:/sbin";

/// Holds the temporary folder of each run. In the container it is in memory.
const SCRATCH: &str = "/tmp";

/// How long to wait for the last output, and for the last process to go, after all
/// of them were killed. Only one that left its group can make this take long.
const LAST_WAIT: Duration = Duration::from_secs( 1 );

pub struct ProcessRunner {
     runtime: Handle ,
     running: Mutex<Running> ,
}

#[ derive( Default ) ]
struct Running {
     stopped: bool ,
     /// The process group of each run. One is taken out before its first process is
     /// reaped, because the number can be somebody else's after that.
     groups: HashSet<Pid> ,
}

impl Runner for ProcessRunner {
     fn run( &self , job: &Job ) -> Result<Outcome> {
          let scratch = Scratch::make().context( "the temporary folder of a lambda" )?;
          self.runtime.block_on( self.run_in( job , &scratch.0 ) )
     }

     fn stop( &self ) {
          let mut running = self.running();
          running.stopped = true;
          running.groups.iter().copied().for_each( kill );
     }
}

impl ProcessRunner {
     /// `runtime` waits for the processes. It has to have its timer and its signals
     /// switched on.
     #[ must_use ]
     pub fn new( runtime: Handle ) -> Self {
          Self { runtime , running: Mutex::default() }
     }

     fn running( &self ) -> MutexGuard<'_ , Running> {
          // A panic cannot leave the list half changed.
          self.running.lock().unwrap_or_else( PoisonError::into_inner )
     }

     async fn run_in( &self , job: &Job<'_> , scratch: &Path ) -> Result<Outcome> {
          let started = Instant::now();
          // It comes before the start, so that no end is missed.
          let mut ends = signal( SignalKind::child() )?;
          let spawned = Command::new( job.folder.join( "main" ) )
               .current_dir( job.folder )
               .env_clear()
               .env( "PATH" , PATH )
               .env( "TMPDIR" , scratch )
               .stdin( Stdio::piped() )
               .stdout( Stdio::piped() )
               .stderr( Stdio::piped() )
               .process_group( 0 )
               .kill_on_drop( true )
               .spawn();
          let mut child = match spawned {
               Ok( child ) => child ,
               Err( error ) => {
                    let end = End::NotStarted( error.to_string() );
                    let ( stdout , stderr , took ) = ( Vec::new() , Vec::new() , started.elapsed() );
                    return Ok( Outcome { end , stdout , stderr , stderr_cut: false , took } );
               }
          };
          let id = child.id().and_then( |id| i32::try_from( id ).ok() ).and_then( Pid::from_raw );
          let group = id.context( "a new process has no number" )?;
          self.add( group );

          let mut stdin = child.stdin.take().context( "no stdin" )?;
          let from_stdout = child.stdout.take().context( "no stdout" )?;
          let from_stderr = child.stderr.take().context( "no stderr" )?;
          let ( mut stdout , mut stderr ) = ( Vec::new() , Vec::new() );
          let output_limit = usize::try_from( job.output_limit )?;
          let ( output_size , stderr_size ) = ( Cell::new( 0 ) , Cell::new( 0 ) );
          let too_much = Notify::new();
          let mut pipes = Box::pin( async {
               let write = async {
                    // One that does not read its input is free to.
                    let _ = stdin.write_all( job.input ).await;
                    drop( stdin );
               };
               let read_output = async {
                    read( from_stdout , &mut stdout , output_limit , &output_size , true ).await;
                    if output_size.get() > output_limit {
                         too_much.notify_one();
                    }
               };
               // The rest is still read, so that the lambda does not get stuck on it.
               let read_errors = read( from_stderr , &mut stderr , STDERR_LIMIT , &stderr_size , false );
               tokio::join!( write , read_output , read_errors );
          } );

          let mut pipes_done = false;
          let time_is_up = sleep( job.time.saturating_sub( started.elapsed() ) );
          tokio::pin!( time_is_up );
          let timed_out = {
               let exited = exited( group , &mut ends );
               tokio::pin!( exited );
               loop {
                    tokio::select! {
                         done = &mut exited => {
                              done?;
                              break false;
                         }
                         () = &mut time_is_up => break true ,
                         () = too_much.notified() => break false ,
                         () = &mut pipes , if !pipes_done => pipes_done = true ,
                    }
               }
          };

          // Whatever the reason, nothing that the lambda started may stay.
          kill( group );
          self.running().groups.remove( &group );
          let status = child.wait().await?;
          if !pipes_done {
               let _ = timeout( LAST_WAIT , &mut pipes ).await;
          }
          drop( pipes );
          wait_until_gone( group ).await;

          let end = if output_size.get() > output_limit {
               End::TooMuchOutput( output_size.get() as u64 )
          } else if timed_out {
               End::TimedOut
          } else {
               debug_assert!( status.code().is_some() || status.signal().is_some() );
               End::Exited( status.code() )
          };
          let stderr_cut = stderr_size.get() > STDERR_LIMIT;
          Ok( Outcome { end , stdout , stderr , stderr_cut , took: started.elapsed() } )
     }

     fn add( &self , group: Pid ) {
          let mut running = self.running();
          if running.stopped {
               kill( group );
          }
          running.groups.insert( group );
     }
}

/// Reads all there is and keeps the first `limit` bytes. `size` says how much there
/// was. It can end as soon as that is more than the limit.
async fn read(
     mut from: impl AsyncRead + Unpin ,
     kept: &mut Vec<u8> ,
     limit: usize ,
     size: &Cell<usize> ,
     end_at_limit: bool ,
) {
     let mut part = vec![ 0; 64 * 1024 ];
     // A pipe that breaks has ended.
     while let Ok( count @ 1.. ) = from.read( &mut part ).await {
          let room = limit.saturating_sub( kept.len() );
          kept.extend_from_slice( &part[ ..count.min( room ) ] );
          size.set( size.get() + count );
          if end_at_limit && size.get() > limit {
               return;
          }
     }
}

/// Waits until a process has ended, and leaves it there to be reaped, so that its
/// number still belongs to it.
async fn exited( process: Pid , ends: &mut Signals ) -> Result<()> {
     let options = WaitIdOptions::EXITED | WaitIdOptions::NOWAIT | WaitIdOptions::NOHANG;
     while waitid( WaitId::Pid( process ) , options )?.is_none() {
          ends.recv().await;
     }
     Ok( () )
}

fn kill( group: Pid ) {
     // It fails if all of them have ended.
     let _ = kill_process_group( group , Signal::KILL );
}

/// Waits for the processes that the lambda left behind. They are not the host's
/// own children, so it can only look whether there are any.
async fn wait_until_gone( group: Pid ) {
     let look = async {
          while test_kill_process_group( group ).is_ok() {
               sleep( Duration::from_millis( 5 ) ).await;
          }
     };
     if timeout( LAST_WAIT , look ).await.is_err() {
          log!( "[error] a process of a lambda is still there after it was killed" );
     }
}

/// The temporary folder of one run. It goes with everything in it.
struct Scratch( PathBuf );

impl Scratch {
     fn make() -> std::io::Result<Self> {
          let path = Path::new( SCRATCH ).join( format!( "lambda-{}" , Uuid::random() ) );
          DirBuilder::new().mode( 0o700 ).create( &path )?;
          Ok( Self( path ) )
     }
}

impl Drop for Scratch {
     fn drop( &mut self ) {
          if let Err( error ) = fs::remove_dir_all( &self.0 ) {
               log!( "[error] {} is still there: {error}" , self.0.display() );
          }
     }
}
