//! Lambdas without virtual machines, for packed apps on a machine that has no `/dev/kvm`.
//!
//! Each sandbox is a tree of files of its own, a user that no other one has, and a guard: this
//! same program, which starts `main` in there and ends all of it. They share the kernel, so this
//! is weaker than a virtual machine. It needs the rights to change the user and the root folder,
//! and none to end or read what belongs to others.

mod doors;
pub mod guard;
mod roots;
pub mod system;

use std::collections::{ BTreeSet , HashMap };
use std::os::fd::OwnedFd;
use std::path::{ Path , PathBuf };
use std::process::Stdio;
use std::sync::{ Arc , Mutex , MutexGuard , PoisonError };
use std::time::Duration;

use anyhow::{ Context as _ , Result , bail , ensure };
use link::{ Pass , Running , Start , Usage , is_id };
use tokio::io::BufReader;
use tokio::net::UnixStream;
use tokio::process::{ Child , Command };
use tokio::sync::{ Semaphore , oneshot , watch };
use tokio::time::{ sleep , timeout };

pub use self::roots::Roots;
use crate::confine::Wall;
use crate::vms::splice;

/// How many sandboxes there can be at once. Each has a number, which its user comes from.
const SLOTS: u32 = 1000;
/// The user of a lambda is this and its number.
const USERS: u32 = 20_000;
/// The guard has another one besides, so that the lambda cannot end it.
const GUARDS: u32 = 21_000;

/// How many connections one can have to the host and the proxy.
const CONNECTIONS: usize = 64;

/// How long a guard can take to end everything.
const LONGEST_END: Duration = Duration::from_secs( 10 );

const MIB: u64 = 1024 * 1024;

pub struct Processes {
	pub roots: Roots ,
	running: Mutex<HashMap<String , Process>> ,
	slots: Mutex<Slots> ,
}

/// The numbers. They are used in turn, so that one is not taken again right away.
#[ derive( Default ) ]
struct Slots {
	used: BTreeSet<u32> ,
	next: u32 ,
}

struct Process {
	slot: u32 ,
	end: watch::Sender<bool> ,
	/// Closed when nothing of it is left.
	gone: watch::Receiver<()> ,
	host: Option<oneshot::Sender<BufReader<UnixStream>>> ,
	pass: Pass ,
	connections: Arc<Semaphore> ,
}

/// Where a connection of a lambda comes from.
struct From {
	id: String ,
	pass: Pass ,
	connections: Arc<Semaphore> ,
	gone: watch::Receiver<()> ,
}

fn lock<T>( mutex: &Mutex<T> ) -> MutexGuard<'_ , T> {
	// A panic cannot leave any of them half changed.
	mutex.lock().unwrap_or_else( PoisonError::into_inner )
}

impl Slots {
	fn take( &mut self ) -> Option<u32> {
		let free = ( 0..SLOTS )
			.map( |step| ( self.next + step ) % SLOTS )
			.find( |slot| !self.used.contains( slot ) )?;
		self.used.insert( free );
		self.next = ( free + 1 ) % SLOTS;
		Some( free )
	}
}

impl Processes {
	/// Listens where the lambdas find the host and the proxy, and passes that on to the socket in
	/// `link`. It has to be called inside a runtime.
	///
	/// # Errors
	///
	/// If something else has one of the ports.
	pub async fn new( roots: Roots , link: &Path ) -> Result<Arc<Self>> {
		let ( running , slots ) = ( Mutex::default() , Mutex::default() );
		let all = Arc::new( Self { roots , running , slots } );
		doors::open( &all , link ).await?;
		Ok( all )
	}

	/// Starts one, as `Machines::start` does.
	///
	/// # Errors
	///
	/// Something is wrong with what was asked for, or with the runner.
	pub async fn start( self: &Arc<Self> , what: &Start , pass: &Pass ) -> Result<()> {
		ensure!( is_id( &what.id ) , "{:?} cannot be the ID of a sandbox" , what.id );
		ensure!( !lock( &self.running ).contains_key( &what.id ) , "{} is running already" , what.id );
		ensure!( what.build.is_none() , "images are built only in virtual machines" );
		let slot = lock( &self.slots ).take().context( "there are too many sandboxes" )?;
		let begun = self.begin( what , slot ).await;
		let ( mut child , near , tree ) = match begun {
			Ok( begun ) => begun ,
			Err( error ) => {
				lock( &self.slots ).used.remove( &slot );
				return Err( error );
			}
		};
		let ( end , mut ending ) = watch::channel( false );
		let ( is_gone , gone ) = watch::channel( () );
		let ( host , host_arrives ) = oneshot::channel();
		let connections = Arc::new( Semaphore::new( CONNECTIONS ) );
		let process =
			Process { slot , end , gone , host: Some( host ) , pass: pass.clone() , connections };
		lock( &self.running ).insert( what.id.clone() , process );
		let ( all , id , longest ) =
			( Arc::clone( self ) , what.id.clone() , Duration::from_secs( what.longest ) );
		tokio::spawn( async move {
			let joined = async {
				if let Ok( host ) = host_arrives.await {
					splice( near , host ).await;
				}
			};
			tokio::select! {
				() = joined => {}
				_ = ending.wait_for( |end| *end ) => {}
				() = sleep( longest ) => eprintln!( "[process] {id} was ended, because its time was up" ) ,
			}
			// The connection is closed now, and that ends the guard, which ends the rest.
			all.clean_up( &id , slot , &mut child , &tree ).await;
			lock( &all.running ).remove( &id );
			drop( is_gone );
		} );
		Ok( () )
	}

	/// Makes its tree and starts its guard there.
	async fn begin( &self , what: &Start , slot: u32 ) -> Result<( Child , UnixStream , PathBuf )> {
		let tree = self.roots.tree( what , USERS + slot ).await?;
		let begun = async {
			let ( near , far ) = std::os::unix::net::UnixStream::pair()?;
			near.set_nonblocking( true )?;
			let own = std::env::current_exe()?;
			let mut command = std::process::Command::new( &own );
			command
				.arg( "guard" )
				.arg( &tree )
				.args( [ slot.to_string() , ( what.memory * MIB ).to_string() ] )
				.args( [ what.scratch.to_string() , what.cpu.to_string() ] )
				.env_clear()
				.stdin( Stdio::from( OwnedFd::from( far ) ) )
				.stdout( Stdio::null() );
			let wall = Wall { own: vec![ tree.clone() ] , runs: vec![ own ] , ..Wall::default() };
			wall.around( &mut command )?;
			let child = Command::from( command ).spawn().context( "the guard of a sandbox" )?;
			anyhow::Ok( ( child , UnixStream::from_std( near )? ) )
		};
		match begun.await {
			Ok( ( child , near ) ) => Ok( ( child , near , tree ) ) ,
			Err( error ) => {
				self.roots.remove_tree( &tree , slot ).await?;
				Err( error )
			}
		}
	}

	/// Waits for the guard and removes what is left. A number whose processes could not be ended
	/// is never used again.
	async fn clean_up( &self , id: &str , slot: u32 , child: &mut Child , tree: &Path ) {
		if timeout( LONGEST_END , child.wait() ).await.is_err() {
			eprintln!( "[error] the guard of {id} does not end" );
		}
		match self.roots.remove_tree( tree , slot ).await {
			Ok( () ) => drop( lock( &self.slots ).used.remove( &slot ) ) ,
			Err( error ) => eprintln!( "[error] something is left of {id}: {error:#}" ) ,
		}
	}

	/// Gives one the host's connection for its frames.
	///
	/// # Errors
	///
	/// There is no such one, or it has a connection already.
	pub fn join( &self , id: &str , host: BufReader<UnixStream> ) -> Result<()> {
		let sender =
			lock( &self.running ).get_mut( id ).context( "there is no such sandbox" )?.host.take();
		let _ = sender.context( "it has a connection already" )?.send( host );
		Ok( () )
	}

	/// Ends one and waits until nothing of it is left.
	pub async fn stop( &self , id: &str ) {
		let gone = lock( &self.running ).get( id ).map( Process::stop );
		if let Some( mut gone ) = gone {
			while gone.changed().await.is_ok() {}
		}
	}

	pub async fn stop_all( &self ) {
		let all: Vec<_> = lock( &self.running ).values().map( Process::stop ).collect();
		for mut gone in all {
			while gone.changed().await.is_ok() {}
		}
	}

	/// What each takes of the memory is not known here, because the processes of other users
	/// cannot be looked into.
	#[ must_use ]
	pub fn usage( &self ) -> Usage {
		let mut sandboxes: Vec<_> =
			lock( &self.running ).keys().map( |id| Running { id: id.clone() , memory: 0 } ).collect();
		sandboxes.sort_by( |a , b| a.id.cmp( &b.id ) );
		Usage { sandboxes , scratch: 0 }
	}

	/// Whose connection it is, by the user who opened it.
	fn owner_of( &self , user: u32 ) -> Option<From> {
		let slot = user.checked_sub( USERS )?;
		let running = lock( &self.running );
		let ( id , process ) = running.iter().find( |( _ , process )| process.slot == slot )?;
		Some( From {
			id: id.clone() ,
			pass: process.pass.clone() ,
			connections: Arc::clone( &process.connections ) ,
			gone: process.gone.clone() ,
		} )
	}
}

impl Process {
	fn stop( &self ) -> watch::Receiver<()> {
		self.end.send_replace( true );
		self.gone.clone()
	}
}

/// Runs this same program as the user with this number, and waits for it.
async fn as_slot( words: &[ &str ] , folder: &Path , slot: u32 ) -> Result<()> {
	let done = Command::new( std::env::current_exe()? )
		.args( words )
		.arg( folder )
		.arg( slot.to_string() )
		.env_clear()
		.stdin( Stdio::null() )
		.kill_on_drop( true )
		.output();
	let done = timeout( LONGEST_END , done ).await.context( "it took too long" )??;
	if !done.status.success() {
		bail!( "{}" , String::from_utf8_lossy( &done.stderr ).trim() );
	}
	Ok( () )
}

#[ cfg( test ) ]
mod tests {
	use super::*;

	#[ test ]
	fn numbers_are_used_in_turn() {
		let mut slots = Slots::default();
		assert_eq!( ( slots.take() , slots.take() ) , ( Some( 0 ) , Some( 1 ) ) );
		slots.used.remove( &0 );
		assert_eq!( slots.take() , Some( 2 ) );
		let rest: Vec<_> = std::iter::from_fn( || slots.take() ).collect();
		assert_eq!( rest.len() , SLOTS as usize - 2 );
		assert_eq!( rest.last() , Some( &0 ) );
	}
}
