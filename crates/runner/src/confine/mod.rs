//! A wall around each process that works on what others made: Firecracker, for the case that a
//! lambda breaks out of its virtual machine, and the program that reads the files of a build.
//!
//! On bare metal Firecracker's jailer does this. In Docker all of them share the runner's user,
//! so without a wall one that was taken over could read the scratch disk of another. With
//! Landlock a process opens only the files it is given, reaches no abstract unix socket of
//! another process, and cannot signal or watch another process.
//!
//! It does not stop a connection to a unix socket that has a path: Landlock has no rule for that
//! in the kernels we use. So the sockets look at who connects. Those of the link want the host's
//! pass, and those of a machine want its own process.

#[ cfg( target_os = "linux" ) ]
mod linux;
#[ cfg( target_os = "linux" ) ]
use self::linux as system;

#[ cfg( not( target_os = "linux" ) ) ]
mod other;
#[ cfg( not( target_os = "linux" ) ) ]
use self::other as system;

use std::path::PathBuf;
use std::process::Command;

use anyhow::Result;

/// What a process may touch, as files or whole folders. All else is refused.
#[ derive( Debug , Default ) ]
#[ cfg_attr( not( target_os = "linux" ) , expect( dead_code ) ) ]
pub struct Wall {
	/// It can do everything here.
	pub own: Vec<PathBuf> ,
	pub reads: Vec<PathBuf> ,
	/// It can change what is there, but not make or remove a file.
	pub writes: Vec<PathBuf> ,
	/// It can read and run these.
	pub runs: Vec<PathBuf> ,
	pub devices: Vec<PathBuf> ,
}

impl Wall {
	/// The command starts behind this wall, and so does everything that it starts.
	///
	/// # Errors
	///
	/// One of the files is not there.
	pub fn around( &self , command: &mut Command ) -> Result<()> {
		system::around( self , command )
	}
}

/// Whether this system has all of the wall.
///
/// # Errors
///
/// It does not. What it has is still used.
pub fn check() -> Result<()> {
	system::check()
}
