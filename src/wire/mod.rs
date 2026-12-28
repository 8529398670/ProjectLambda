//! The one format in which anything talks to the host: a request that names a
//! verb, and an envelope with the answer. It is the same over HTTP, inside the
//! sealed connection and from a sandbox, so nothing here knows how a request
//! travelled.
//!
//! All of it is plain blocking code, because nearly every verb waits for the disk.
//! Whoever calls it does so from a thread that may wait.

mod dispatcher;
mod envelope;
mod failure;
mod registry;
mod request;
#[ cfg( test ) ]
mod tests;

pub use dispatcher::Dispatcher;
pub( crate ) use dispatcher::as_failure;
pub use envelope::{ Beside , Cookie , Envelope , Follows };
pub use failure::Failure;
#[ cfg( test ) ]
pub( crate ) use registry::AS_OWNER;
pub use registry::{
	Access , AskedByKey , ByApiKey , Call , Caller , Callers , Fetcher , Input , Into , Kind , Limits ,
	Reach , Registry , Run , SignedIn , Verb ,
};
pub use request::{ Came , Sent , Site , not_read };
