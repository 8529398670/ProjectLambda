//! What the first program in a virtual machine and the guard of a plain process have in common:
//! they pass the bytes of `main` on to the host and back.

use std::io::{ self , Read , Write as _ };
use std::os::unix::net::UnixStream;
use std::process::ChildStdin;
use std::sync::{ Arc , Mutex , PoisonError };
use std::thread;

use rustix::process::{ Pid , WaitOptions , WaitStatus , wait };

use crate::frame::{ self , Kind };

/// The connection to the host, for several threads that write.
pub type ToHost = Arc<Mutex<UnixStream>>;

/// What tells programs where the way out is. Different ones read different names.
#[ must_use ]
pub fn variables( port: u16 ) -> [ ( &'static str , String ); 6 ] {
	let proxy = format!( "http://127.0.0.1:{port}" );
	let none = "127.0.0.1,localhost".to_owned();
	[
		( "HTTP_PROXY" , proxy.clone() ) ,
		( "HTTPS_PROXY" , proxy.clone() ) ,
		( "http_proxy" , proxy.clone() ) ,
		( "https_proxy" , proxy ) ,
		( "NO_PROXY" , none.clone() ) ,
		( "no_proxy" , none ) ,
	]
}

/// Sends one frame.
///
/// # Errors
///
/// Those of the connection.
pub fn send( to: &Mutex<UnixStream> , kind: Kind , bytes: &[ u8 ] ) -> io::Result<()> {
	frame::write( &mut *to.lock().unwrap_or_else( PoisonError::into_inner ) , kind , bytes )
}

/// Waits for one process, and lets go of all others that end before it. They have no parent any
/// more, so they belong to this one.
///
/// # Errors
///
/// There is no such process.
pub fn wait_for( main: Pid ) -> io::Result<WaitStatus> {
	loop {
		match wait( WaitOptions::empty() ) {
			Ok( Some( ( process , status ) ) ) if process == main => return Ok( status ) ,
			Ok( _ ) | Err( rustix::io::Errno::INTR ) => {}
			Err( error ) => return Err( error.into() ) ,
		}
	}
}

/// Writes what the host sends to the stdin of `main`, until the host has gone.
pub fn feed( mut from: UnixStream , mut stdin: Option<ChildStdin> ) {
	let mut bytes = Vec::new();
	while let Ok( Some( kind ) ) = frame::read( &mut from , &mut bytes ) {
		// One that does not read its input is free to. The rest is thrown away.
		let taken =
			kind == Kind::Input && stdin.as_mut().is_some_and( |to| to.write_all( &bytes ).is_ok() );
		if !taken {
			stdin = None;
		}
	}
}

/// Sends what `main` writes to the host, from a thread of its own.
pub fn pass_on(
	mut from: impl Read + Send + 'static ,
	kind: Kind ,
	to: &ToHost ,
) -> thread::JoinHandle<()> {
	let to = Arc::clone( to );
	thread::spawn( move || {
		let mut part = vec![ 0; 64 * 1024 ];
		while let Ok( count @ 1.. ) = from.read( &mut part ) {
			if send( &to , kind , &part[ ..count ] ).is_err() {
				return;
			}
		}
	} )
}
