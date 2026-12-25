//! The calls themselves. Those without a safe form start a program as another user than the one
//! who starts it, who has no rights any more, send a signal to all processes of a user, ask what
//! they took, and remove what they shared in memory.
#![ allow( unsafe_code ) ]

use std::io;
use std::os::unix::process::CommandExt as _;
use std::path::Path;
use std::process::Command;

use rustix::fs::{ CWD , FileType , Mode , makedev , mknodat };
use rustix::process::{ Gid , Uid , getpid , set_child_subreaper };
use rustix::thread::{
	CpuSet , sched_getaffinity , sched_setaffinity , set_no_new_privs , set_thread_groups ,
	set_thread_res_gid , set_thread_res_uid ,
};

use super::Users;

/// Lets the command run only as the user that this process acts as now. Without it, the program
/// could go back to the other user of this process.
pub fn as_acting_user( command: &mut Command , user: u32 ) {
	let user = Uid::from_raw( user );
	// SAFETY: the closure does one system call and touches nothing else.
	unsafe {
		command.pre_exec( move || Ok( set_thread_res_uid( user , user , user )? ) );
	}
}

/// Ends every process that this one may end, except itself. The kernel does it in one step, so
/// none of them can start another one meanwhile.
pub fn end_all_others() -> io::Result<()> {
	// SAFETY: it takes two numbers and touches no memory.
	if unsafe { libc::kill( -1 , libc::SIGKILL ) } == 0 {
		return Ok( () );
	}
	Err( io::Error::last_os_error() )
}

/// Removes the shared memory, the semaphores and the message queues that this user has made. They
/// stay when the last process ends, and whoever gets the same number later could read them. The
/// kernel lets nobody remove what others made, so this just tries all of them.
pub fn remove_shared() {
	/// The number of the last one that is there, and the ID of the one with a number, whoever may
	/// read it. All three kinds have these, with other numbers.
	const KINDS: [ ( Control , i32 , i32 ); 3 ] =
		[ ( of_memory , 14 , 15 ) , ( of_semaphores , 19 , 20 ) , ( of_messages , 12 , 13 ) ];
	for ( control , last , id_of ) in KINDS {
		for number in 0..=control( 0 , last ) {
			let id = control( number , id_of );
			if id >= 0 {
				control( id , libc::IPC_RMID );
			}
		}
	}
}

/// Asks the kernel for one thing about one of them, and gives its answer. It is -1 if there is none.
type Control = fn( i32 , i32 ) -> i32;

/// Room for what the kernel says of one. The largest of them has 112 bytes.
type About = [ u64; 64 ];

fn of_memory( which: i32 , what: i32 ) -> i32 {
	let mut about: About = [ 0; 64 ];
	// SAFETY: the kernel writes less than there is room for, and nothing reads it.
	unsafe { libc::shmctl( which , what , about.as_mut_ptr().cast() ) }
}

fn of_semaphores( which: i32 , what: i32 ) -> i32 {
	let mut about: About = [ 0; 64 ];
	// SAFETY: as above. The second number is not used for any of this.
	unsafe { libc::semctl( which , 0 , what , about.as_mut_ptr() ) }
}

fn of_messages( which: i32 , what: i32 ) -> i32 {
	let mut about: About = [ 0; 64 ];
	// SAFETY: as above.
	unsafe { libc::msgctl( which , what , about.as_mut_ptr().cast() ) }
}

/// The most memory that one of the processes that ended had, in bytes.
pub fn most_memory() -> u64 {
	// SAFETY: all fields of it are numbers, for which 0 is fine, and the call fills them in.
	let usage = unsafe {
		let mut usage: libc::rusage = std::mem::zeroed();
		libc::getrusage( libc::RUSAGE_CHILDREN , &raw mut usage );
		usage
	};
	// The kernel counts in units of 1024 bytes.
	u64::try_from( usage.ru_maxrss ).unwrap_or( 0 ) * 1024
}

/// The groups that this thread has besides its own one. What it starts gets them too.
pub fn set_groups( groups: &[ u32 ] ) -> io::Result<()> {
	let groups: Vec<_> = groups.iter().copied().map( Gid::from_raw ).collect();
	Ok( set_thread_groups( &groups )? )
}

/// Changes the users and the group of this thread, which has to be the only one. Without root
/// among them, all rights of root are gone.
pub fn become_users( users: Users , group: u32 ) -> io::Result<()> {
	let group = Gid::from_raw( group );
	set_thread_res_gid( group , group , group )?;
	let Users { real , acting , saved } = users;
	set_thread_res_uid( Uid::from_raw( real ) , Uid::from_raw( acting ) , Uid::from_raw( saved ) )?;
	Ok( () )
}

/// No program that this one starts can have more rights than it has.
pub fn never_gain_rights() -> io::Result<()> {
	Ok( set_no_new_privs( true )? )
}

/// Processes whose parent has ended belong to this one then, however far down they were.
pub fn take_in_orphans() -> io::Result<()> {
	Ok( set_child_subreaper( Some( getpid() ) )? )
}

/// Lets this process use only so many processors, from the one with this number on.
pub fn use_processors( first: usize , count: usize ) -> io::Result<()> {
	let all = sched_getaffinity( None )?;
	let there: Vec<_> = ( 0..CpuSet::MAX_CPU ).filter( |one| all.is_set( *one ) ).collect();
	let mut chosen = CpuSet::new();
	for one in 0..count.min( there.len() ) {
		chosen.set( there[ ( first + one ) % there.len() ] );
	}
	Ok( sched_setaffinity( None , &chosen )? )
}

pub fn make_device( path: &Path , major: u32 , minor: u32 ) -> io::Result<()> {
	let mode = Mode::from_raw_mode( 0o666 );
	Ok( mknodat( CWD , path , FileType::CharacterDevice , mode , makedev( major , minor ) )? )
}
