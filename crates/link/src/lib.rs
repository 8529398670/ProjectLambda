//! What the host, the runner and the first program in a virtual machine say to
//! each other. Only the types and the bytes, the host's side of the link, and
//! how a folder is packed for a disk.
//!
//! Every connection starts with one line of JSON that says what it is for. A
//! connection to a virtual machine goes on with frames, which the runner passes on
//! without reading them.

pub mod client;
pub mod frame;
pub mod pack;
mod pass;
pub mod program;

use std::collections::BTreeMap;
use std::io::{ self , Read , Write };

use serde::de::DeserializeOwned;
use serde::{ Deserialize , Serialize };

pub use self::pass::Pass;

/// In the folder that the host and the runner share. The runner listens on it.
pub const RUNNER_SOCKET: &str = "runner.sock";
/// In the same folder. The host listens on it.
pub const HOST_SOCKET: &str = "host.sock";

/// Where a virtual machine finds the frames, as a port of its vsock device.
pub const FRAMES_PORT: u32 = 1024;
/// Where a lambda finds the host, on 127.0.0.1 and as a port of the vsock device.
pub const HOST_PORT: u16 = 7363;
/// The same for the way out.
pub const OUTSIDE_PORT: u16 = 7364;
/// Where a lambda without a virtual machine finds the two. All of them share these ports, and
/// the host of a packed app has the one above for itself.
pub const PLAIN_HOST_PORT: u16 = 17363;
pub const PLAIN_OUTSIDE_PORT: u16 = 17364;

/// The most bytes in a line.
pub const LINE_LIMIT: u64 = 64 * 1024;

/// The first line of a connection from the host to the runner.
#[ derive( Clone , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
#[ serde( tag = "open" , rename_all = "snake_case" ) ]
pub enum Open {
	/// Requests and their answers, one a line. There is only one such connection, and
	/// every virtual machine ends with it. The first answer has the number 0. For as long as it
	/// lasts, each connection below, and each one to the host, needs its pass.
	Control { commit: String , pass: Pass } ,
	/// Frames to and from one virtual machine, which ends with this connection.
	Sandbox { id: String , pass: Pass } ,
	/// A tar file of this many bytes, to make a disk from. One `Reply` comes back. If it is a
	/// lambda for the WebAssembly runner, it is compiled, and counts as a disk too.
	Files { id: String , size: u64 , wasm: bool , pass: Pass } ,
	/// The disk of an image. A `Reply` with its size comes back, and then its bytes.
	Disk { id: String , pass: Pass } ,
	/// Whether the runner works. One `Reply` comes back.
	Health ,
}

/// The first line of a connection from the runner to the host.
#[ derive( Clone , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
pub struct Arrived {
	/// The sandbox it comes from. The runner knows it, and the lambda has no say in it.
	pub from: String ,
	pub to: Door ,
	/// The one of the control connection.
	pub pass: Pass ,
}

#[ derive( Clone , Copy , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
#[ serde( rename_all = "snake_case" ) ]
pub enum Door {
	/// HTTP to the host.
	Host ,
	/// HTTP to the proxy.
	Outside ,
}

#[ derive( Clone , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
pub struct Request {
	/// Chosen by the host. The answer has the same one, and answers come in any order.
	pub number: u64 ,
	pub ask: Ask ,
}

#[ derive( Clone , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
#[ serde( rename_all = "snake_case" ) ]
pub enum Ask {
	Start( Start ) ,
	/// Answered when nothing of it is left. One that has ended already is fine.
	Stop {
		id: String ,
	} ,
	/// Ends the virtual machine of a build, and keeps what is good of its disks.
	Finish {
		id: String ,
		/// The name for the cache, if the next build can use it.
		cache: Option<String> ,
		image: Option<Finished> ,
	} ,
	DeleteDisk {
		id: String ,
	} ,
	ListDisks ,
	Usage ,
}

/// A virtual machine to start.
#[ derive( Clone , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
pub struct Start {
	pub id: String ,
	/// The disk with the system. The runner's own one, with Python, if there is none.
	pub root: Option<String> ,
	/// The disk with the lambda's folder, unless the root disk has it.
	pub code: Option<String> ,
	/// The size of the scratch disk in bytes. 0 is for none.
	pub scratch: u64 ,
	/// All of the memory of the machine, in MiB. Its kernel takes some of it.
	pub memory: u64 ,
	pub cpu: u8 ,
	/// The runner ends it after this many seconds, whatever the host does.
	pub longest: u64 ,
	/// Whether it builds an image. Then the disk with the code has the `Dockerfile`, and the
	/// system is the runner's own one for builds.
	pub build: Option<Build> ,
	/// Whether it is WebAssembly or JavaScript, which needs no machine. Then `memory` is what it
	/// can have for itself, and it has no root disk, no scratch disk and one processor.
	pub wasm: bool ,
}

/// The disks of a build. They stay until `Finish` or `Stop`.
#[ derive( Clone , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
pub struct Build {
	/// The cache to use. Without one, or if it is not there, the build starts with an empty
	/// one.
	pub cache: Option<String> ,
	/// The size of the disk for the cache, and of the one for the finished files, in bytes.
	pub disk: u64 ,
}

/// The finished files of a build, as a tar file of this many bytes.
#[ derive( Clone , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
pub struct Finished {
	/// The ID for the disk that is made from them.
	pub id: String ,
	pub size: u64 ,
}

#[ derive( Clone , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
pub struct Answer {
	pub number: u64 ,
	pub reply: Reply ,
}

#[ derive( Clone , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
#[ serde( rename_all = "snake_case" ) ]
pub enum Reply {
	Done ,
	/// The commit that the runner was built from.
	Commit( String ) ,
	Disks( Vec<Disk> ) ,
	Usage( Usage ) ,
	/// The number of bytes that follow.
	Size( u64 ) ,
	/// Why it did not work, for the log.
	Failed( String ) ,
}

#[ derive( Clone , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
pub struct Disk {
	pub id: String ,
	/// What it takes on the machine's disk.
	pub bytes: u64 ,
}

#[ derive( Clone , Debug , Default , PartialEq , Eq , Serialize , Deserialize ) ]
pub struct Usage {
	pub sandboxes: Vec<Running> ,
	/// What all scratch disks take on the machine's disk, in bytes.
	pub scratch: u64 ,
}

#[ derive( Clone , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
pub struct Running {
	pub id: String ,
	/// What it takes of the machine's memory now, in bytes.
	pub memory: u64 ,
}

/// The first frame to a virtual machine.
#[ derive( Clone , Debug , Default , PartialEq , Eq , Serialize , Deserialize ) ]
pub struct Settings {
	/// The variables that the image sets.
	pub env: BTreeMap<String , String> ,
}

/// The last frame from a virtual machine.
#[ derive( Clone , Debug , Default , PartialEq , Eq , Serialize , Deserialize ) ]
pub struct Ended {
	pub code: Option<i32> ,
	pub signal: Option<i32> ,
	/// Why `main` never ran.
	pub not_started: Option<String> ,
	pub out_of_memory: bool ,
	/// The most memory it used, in bytes.
	pub memory: u64 ,
}

/// Whether it can be the ID of a sandbox or disk. They become names of files.
#[ must_use ]
pub fn is_id( id: &str ) -> bool {
	( 1..=80 ).contains( &id.len() )
		&& id.bytes().all( |byte| matches!( byte , b'a'..=b'z' | b'0'..=b'9' | b'-' ) )
}

/// Sends one line.
///
/// # Errors
///
/// Those of the connection.
pub fn send( to: &mut impl Write , what: &impl Serialize ) -> io::Result<()> {
	let mut line = serde_json::to_vec( what )?;
	line.push( b'\n' );
	to.write_all( &line )
}

/// Reads one line, and not a byte more, because other bytes can follow it.
///
/// # Errors
///
/// Those of the connection, and a line that is too long, cut short or something else.
pub fn receive<T: DeserializeOwned>( from: &mut impl Read ) -> io::Result<T> {
	let mut line = Vec::new();
	let mut byte = [ 0 ];
	loop {
		from.read_exact( &mut byte )?;
		if byte == *b"\n" {
			return Ok( serde_json::from_slice( &line )? );
		}
		if line.len() as u64 >= LINE_LIMIT {
			return Err( io::Error::new( io::ErrorKind::InvalidData , "the line is too long" ) );
		}
		line.push( byte[ 0 ] );
	}
}

#[ cfg( test ) ]
mod tests {
	use super::*;

	#[ test ]
	fn lines_read_as_they_are_in_the_plan() {
		let mut out = Vec::new();
		let pass: Pass = serde_json::from_str( "\"ab12\"" ).unwrap();
		send( &mut out , &Open::Sandbox { id: "a-1".to_owned() , pass: pass.clone() } ).unwrap();
		send( &mut out , &Arrived { from: "a-1".to_owned() , to: Door::Outside , pass } ).unwrap();
		let wanted = "{\"open\":\"sandbox\",\"id\":\"a-1\",\"pass\":\"ab12\"}\n\
			{\"from\":\"a-1\",\"to\":\"outside\",\"pass\":\"ab12\"}\n";
		assert_eq!( String::from_utf8( out ).unwrap() , wanted );
	}

	#[ test ]
	fn what_follows_a_line_stays() {
		let mut from = &b"{\"number\":3,\"ask\":\"usage\"}\nrest"[ .. ];
		let request: Request = receive( &mut from ).unwrap();
		assert_eq!( request , Request { number: 3 , ask: Ask::Usage } );
		assert_eq!( from , b"rest" );
	}

	#[ test ]
	fn bad_lines_are_refused() {
		let long = b" ".repeat( LINE_LIMIT as usize + 10 );
		for bad in [ &b"{\"open\":\"health\"}"[ .. ] , b"{\"open\":\"else\"}\n" , b"\n" , &long ] {
			assert!( receive::<Open>( &mut &bad[ .. ] ).is_err() );
		}
	}

	#[ test ]
	fn an_id_is_never_a_path() {
		assert!( is_id( "0190-ab" ) );
		for bad in [ "" , "." , "../a" , "a/b" , "A" , "a.b" , "a\0" , &"a".repeat( 81 ) ] {
			assert!( !is_id( bad ) , "took {bad:?}" );
		}
	}
}
