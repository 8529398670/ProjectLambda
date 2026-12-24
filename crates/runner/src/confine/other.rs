//! Where there is no Landlock. No virtual machine starts there.

use std::process::Command;

use anyhow::{ Result , bail };

use super::Wall;

/// Refuses, so that nothing ever starts without the wall because of the system.
pub fn around( _: &Wall , _: &mut Command ) -> Result<()> {
	bail!( "virtual machines need Linux" )
}

pub fn check() -> Result<()> {
	bail!( "it needs Linux" )
}
