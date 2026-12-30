//! How the host starts curl, which speaks TLS for it. All of it starts here, so that nothing in an
//! address or an answer does more than one request, or takes more memory than it should.

use std::io::{ self , Read as _ };
use std::process::{ Child , Command , ExitStatus };

/// How much of an answer is read, if nothing says that it is more. In bytes.
pub const MOST: u64 = 256 * 1024;

/// One that goes to a single address, for so many seconds at most. Without `--globoff` curl takes
/// `[1-1000]` or `{a,b}` for many addresses, each with its own time. The first argument keeps it from
/// reading settings of the machine.
#[ must_use ]
pub fn command( patience: &str ) -> Command {
	let mut command = Command::new( "curl" );
	command.args( [ "--disable" , "--globoff" , "--silent" , "--max-time" , patience ] );
	command
}

/// Waits until it has ended, and gives what it wrote. One that writes more than `most` bytes is ended.
///
/// # Errors
///
/// If it wrote too much or cannot be read.
pub fn finish( mut child: Child , most: u64 ) -> io::Result<( ExitStatus , Vec<u8> )> {
	drop( child.stdin.take() );
	let mut answer = Vec::new();
	let read = match child.stdout.take() {
		Some( out ) => out.take( most + 1 ).read_to_end( &mut answer ).map( |_| () ) ,
		None => Ok( () ) ,
	};
	let is_whole = read.is_ok() && answer.len() as u64 <= most;
	if !is_whole {
		// It can have ended by itself.
		let _ = child.kill();
	}
	let status = child.wait()?;
	read?;
	if is_whole { Ok( ( status , answer ) ) } else { Err( io::Error::other( "the answer is too big" ) ) }
}

#[ cfg( test ) ]
mod tests {
	use std::io::Write as _;
	use std::net::TcpListener;
	use std::process::Stdio;
	use std::sync::Arc;
	use std::sync::atomic::{ AtomicUsize , Ordering };
	use std::thread;

	use super::*;

	/// A server that gives the same answer to everybody, and counts them.
	fn server( answer: Vec<u8> ) -> ( String , Arc<AtomicUsize> ) {
		let listener = TcpListener::bind( "127.0.0.1:0" ).unwrap();
		let address = format!( "http://{}" , listener.local_addr().unwrap() );
		let count = Arc::new( AtomicUsize::new( 0 ) );
		let counted = Arc::clone( &count );
		thread::spawn( move || {
			for stream in listener.incoming() {
				let mut stream = stream.unwrap();
				counted.fetch_add( 1 , Ordering::Relaxed );
				let _ = stream.read( &mut [ 0; 4096 ] );
				let _ = stream.write_all( &answer );
			}
		});
		( address , count )
	}

	fn get( address: &str , most: u64 ) -> io::Result<Vec<u8>> {
		let mut command = command( "10" );
		command.args( [ "--noproxy" , "*" , "--" , address ] );
		let child = command.stdin( Stdio::null() ).stdout( Stdio::piped() ).spawn()?;
		finish( child , most ).map( |( _ , answer )| answer )
	}

	#[ test ]
	fn one_address_is_one_request() {
		let answer = b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok";
		let ( address , count ) = server( answer.to_vec() );
		for path in [ "/[1-50]" , "/{a,b,c}" , "/?a[]=1" ] {
			let before = count.load( Ordering::Relaxed );
			assert_eq!( get( &format!( "{address}{path}" ) , MOST ).unwrap() , b"ok" , "{path}" );
			assert_eq!( count.load( Ordering::Relaxed ) , before + 1 , "{path}" );
		}
	}

	#[ test ]
	fn an_answer_has_a_largest_size() {
		let mut answer = b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n".to_vec();
		answer.extend( vec![ b'a'; 2_000_000 ] );
		let ( address , _ ) = server( answer );
		assert!( get( &address , 1000 ).is_err() );
		assert_eq!( get( &address , 2_000_000 ).unwrap().len() , 2_000_000 );
	}
}
