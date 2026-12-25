//! This system has none of it. Lambdas without a virtual machine run only on Linux, and the rest
//! of the runner is still checked here.

use std::io;
use std::path::Path;
use std::process::Command;

use super::Users;

fn no<T>() -> io::Result<T> {
	Err( io::ErrorKind::Unsupported.into() )
}

pub fn as_acting_user( _: &mut Command , _: u32 ) {}

pub fn end_all_others() -> io::Result<()> {
	no()
}

pub fn remove_shared() {}

pub fn most_memory() -> u64 {
	0
}

pub fn set_groups( _: &[ u32 ] ) -> io::Result<()> {
	no()
}

pub fn become_users( _: Users , _: u32 ) -> io::Result<()> {
	no()
}

pub fn never_gain_rights() -> io::Result<()> {
	no()
}

pub fn take_in_orphans() -> io::Result<()> {
	no()
}

pub fn use_processors( _: usize , _: usize ) -> io::Result<()> {
	no()
}

pub fn make_device( _: &Path , _: u32 , _: u32 ) -> io::Result<()> {
	no()
}
