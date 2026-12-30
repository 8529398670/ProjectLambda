//! Where connections come from, and what is known of the other side before its first request.

use std::io;
use std::net::SocketAddr;
use std::sync::{ Arc , Once };
use std::time::Duration;

use link::{ Arrived , Door , LINE_LIMIT , Pass };
use tokio::io::{ AsyncBufReadExt as _ , AsyncRead , AsyncReadExt as _ , AsyncWrite , BufReader };
use tokio::net::{ TcpListener , TcpStream , UnixListener , UnixStream };

use super::contents::LONGEST_REST;
use crate::encryption::Uuid;
use crate::log;
use crate::outside::Outside;

pub( super ) trait Listener {
	/// A connection that has just come.
	type New: Send + 'static;
	type Stream: AsyncRead + AsyncWrite + Unpin + Send + 'static;
	/// Who is on the other side.
	type Peer: Copy + Send + 'static;
	/// How long the other side can leave an answer that is all in memory.
	const LEAVES: Duration;

	fn accept( &self ) -> impl Future<Output = io::Result<Self::New>> + Send;

	/// Finds out who it is, or that it is nobody who can come here.
	fn greet( new: Self::New ) -> impl Future<Output = Option<( Self::Stream , Self::Peer )>> + Send;
}

impl Listener for TcpListener {
	type New = ( TcpStream , SocketAddr );
	type Stream = TcpStream;
	type Peer = SocketAddr;
	const LEAVES: Duration = Duration::from_secs( if cfg!( test ) { 5 } else { 60 } );

	async fn accept( &self ) -> io::Result<Self::New> {
		TcpListener::accept( self ).await
	}

	async fn greet( ( stream , peer ): Self::New ) -> Option<( TcpStream , SocketAddr )> {
		// It only makes answers faster, so it does not matter if it fails.
		let _ = stream.set_nodelay( true );
		Some( ( stream , peer ) )
	}
}

/// The socket to which the runner brings what sandboxes send. The first line of a connection says
/// from which one it is, and whether it wants to go to the host or to another site.
pub struct FromRunner {
	pub( super ) listener: UnixListener ,
	/// What the runner has to show.
	pub( super ) pass: Pass ,
	pub( super ) outside: Arc<Outside> ,
}

impl Listener for FromRunner {
	type New = ( UnixStream , Pass , Arc<Outside> );
	type Stream = BufReader<UnixStream>;
	type Peer = Uuid;
	/// A sandbox can rest for long while its lambda waits for something.
	const LEAVES: Duration = LONGEST_REST;

	async fn accept( &self ) -> io::Result<Self::New> {
		Ok( ( self.listener.accept().await?.0 , self.pass.clone() , Arc::clone( &self.outside ) ) )
	}

	async fn greet( ( new , wanted , outside ): Self::New ) -> Option<( Self::Stream , Uuid )> {
		let mut stream = BufReader::new( new );
		let mut line = Vec::new();
		( &mut stream ).take( LINE_LIMIT ).read_until( b'\n' , &mut line ).await.ok()?;
		let Arrived { from , to , pass } = serde_json::from_slice( &line ).ok()?;
		if pass != wanted {
			// Said once, or whoever does this could fill the log.
			static SAID: Once = Once::new();
			SAID.call_once( || {
				log!( "[error] a connection from sandbox {from:?} has no right pass" )
			});
			return None;
		}
		let from = from.parse().ok()?;
		match to {
			Door::Host => Some( ( stream , from ) ) ,
			Door::Outside => {
				// None of it is for the host.
				tokio::spawn( outside.serve( stream , from ) );
				None
			}
		}
	}
}

#[ cfg( test ) ]
mod tests {
	use tokio::io::AsyncWriteExt as _;

	use super::*;

	#[ tokio::test ]
	async fn who_a_connection_is_from() {
		let id = Uuid::random();
		let pass = Pass::random().unwrap();
		let line = |from: &str , to: Door , pass: &Pass| {
			let line = Arrived { from: from.to_owned() , to , pass: pass.clone() };
			format!( "{}\nGET /" , serde_json::to_string( &line ).unwrap() )
		};
		let own = id.to_string();
		for ( line , good ) in [
			( line( &own , Door::Host , &pass ) , true ) ,
			( line( &own , Door::Host , &Pass::random().unwrap() ) , false ) ,
			( format!( "{{\"from\":\"{id}\",\"to\":\"host\"}}\nGET /" ) , false ) ,
			( line( &own , Door::Outside , &pass ) , false ) ,
			( line( "a-1" , Door::Host , &pass ) , false ) ,
			( "GET / HTTP/1.1\n".to_owned() , false ) ,
			( " ".repeat( 70_000 ) , false ) ,
			( String::new() , false ) ,
		] {
			let ( mut here , there ) = UnixStream::pair().unwrap();
			let sent = line.clone();
			tokio::spawn( async move { here.write_all( sent.as_bytes() ).await } );
			let outside = Outside::new( Arc::default() , Vec::new() , Arc::default() );
			let greeted = FromRunner::greet( ( there , pass.clone() , outside ) ).await;
			assert_eq!( greeted.is_some() , good , "{:.60}" , line );
			if let Some( ( mut stream , from ) ) = greeted {
				let mut rest = String::new();
				stream.read_to_string( &mut rest ).await.unwrap();
				assert_eq!( ( from , &*rest ) , ( id , "GET /" ) );
			}
		}
	}
}
