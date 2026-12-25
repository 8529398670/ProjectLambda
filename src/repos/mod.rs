//! Gets the repos: from Git, or from a folder of this machine for development.

mod git;
mod snapshot;
#[ cfg( test ) ]
mod tests;
mod tree;
mod watch;

pub( crate ) use git::{ MOST_FILES , bundle , histories , unbundle };
pub( crate ) use snapshot::SETTINGS;
pub use snapshot::{ Snapshot , Snapshots };
pub( crate ) use tree::{ Work , work };
pub use watch::Repos;
