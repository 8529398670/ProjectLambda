//! Where connections come from, and what is known of the other side before its first request.

use std::io;
use std::net::SocketAddr;

use link::{ Arrived , Door , LINE_LIMIT };
use tokio::io::{ AsyncBufReadExt as _ , AsyncRead , AsyncReadExt as _ , AsyncWrite , BufReader };
use tokio::net::{ TcpListener , TcpStream , UnixListener , UnixStream };

use crate::encryption::Uuid;

pub( super ) trait Listener {
	/// A connection that has just come.
	type New: Send + 'static;
	type Stream: AsyncRead + AsyncWrite + Unpin + Send + 'static;
	/// Who is on the other side.
	type Peer: Copy + Send + 'static;

	fn accept( &self ) -> impl Future<Output = io::Result<Self::New>> + Send;

	/// Finds out who it is, or that it is nobody who can come here.
	fn greet( new: Self::New ) -> impl Future<Output = Option<( Self::Stream , Self::Peer )>> + Send;
}

impl Listener for TcpListener {
	type New = ( TcpStream , SocketAddr );
	type Stream = TcpStream;
	type Peer = SocketAddr;

	async fn accept( &self ) -> io::Result<Self::New> {
		TcpListener::accept( self ).await
	}

	async fn greet( ( stream , peer ): Self::New ) -> Option<( TcpStream , SocketAddr )> {
		// It only makes answers faster, so it does not matter if it fails.
		let _ = stream.set_nodelay( true );
		Some( ( stream , peer ) )
	}
}

/// The socket to which the runner brings what sandboxes send. Its first line says from which one
/// it is.
impl Listener for UnixListener {
	type New = UnixStream;
	type Stream = BufReader<UnixStream>;
	type Peer = Uuid;

	async fn accept( &self ) -> io::Result<Self::New> {
		Ok( UnixListener::accept( self ).await?.0 )
	}

	async fn greet( new: Self::New ) -> Option<( Self::Stream , Uuid )> {
		let mut stream = BufReader::new( new );
		let mut line = Vec::new();
		( &mut stream ).take( LINE_LIMIT ).read_until( b'\n' , &mut line ).await.ok()?;
		let Arrived { from , to } = serde_json::from_slice( &line ).ok()?;
		// Nothing leaves the host through here.
		if to != Door::Host {
			return None;
		}
		Some( ( stream , from.parse().ok()? ) )
	}
}

#[ cfg( test ) ]
mod tests {
	use tokio::io::AsyncWriteExt as _;

	use super::*;

	#[ tokio::test ]
	async fn who_a_connection_is_from() {
		let id = Uuid::random();
		for ( line , good ) in [
			( format!( "{{\"from\":\"{id}\",\"to\":\"host\"}}\nGET /" ) , true ) ,
			( format!( "{{\"from\":\"{id}\",\"to\":\"outside\"}}\nGET /" ) , false ) ,
			( "{\"from\":\"a-1\",\"to\":\"host\"}\nGET /".to_owned() , false ) ,
			( "GET / HTTP/1.1\n".to_owned() , false ) ,
			( " ".repeat( 70_000 ) , false ) ,
			( String::new() , false ) ,
		] {
			let ( mut here , there ) = UnixStream::pair().unwrap();
			let sent = line.clone();
			tokio::spawn( async move { here.write_all( sent.as_bytes() ).await } );
			let greeted = UnixListener::greet( there ).await;
			assert_eq!( greeted.is_some() , good , "{:.60}" , line );
			if let Some( ( mut stream , from ) ) = greeted {
				let mut rest = String::new();
				stream.read_to_string( &mut rest ).await.unwrap();
				assert_eq!( ( from , &*rest ) , ( id , "GET /" ) );
			}
		}
	}
}
