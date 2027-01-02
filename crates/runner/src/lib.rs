//! The program in the runner's container. It starts and ends virtual machines,
//! makes their disks, and passes bytes on. It has no keys and decides nothing:
//! who may run what, for how long and what it reaches is for the host to say.

mod confine;
pub mod disks;
pub mod packed;
pub mod processes;
pub mod serve;
pub mod try_one;
pub mod vms;
mod wasm;

/// Which commit this was built from. The host's has to be the same.
pub const COMMIT: &str = match option_env!( "HOST_COMMIT" ) {
	Some( commit ) => commit ,
	None => "unknown" ,
};

/// The folder with the two sockets. Only the host's container has it too.
pub const LINK: &str = "/link";
