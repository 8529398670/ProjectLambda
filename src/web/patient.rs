//! A connection that ends when the other side takes nothing for too long. Otherwise an answer that
//! nobody reads would keep its memory for as long as they like. The host and the server of the sites
//! have the same file, because the image of that one is made of its own folder only.

use std::io::{ self , IoSlice };
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{ AtomicU64 , Ordering };
use std::task::{ Context , Poll , ready };
use std::time::Duration;

use tokio::io::{ AsyncRead , AsyncWrite , ReadBuf };
use tokio::time::{ Sleep , sleep };

/// How long the other side can take nothing while there is something for it, in seconds. It can be
/// changed while the connection is open.
#[ derive( Clone , Debug ) ]
pub struct Patience( Arc<AtomicU64> );

impl Patience {
	pub fn new( longest: Duration ) -> Self {
		Self( Arc::new( longest.as_secs().into() ) )
	}

	#[ allow( dead_code ) ]
	pub fn set( &self , longest: Duration ) {
		self.0.store( longest.as_secs() , Ordering::Relaxed );
	}

	fn longest( &self ) -> Duration {
		Duration::from_secs( self.0.load( Ordering::Relaxed ) )
	}
}

pub struct Patient<Stream> {
	stream: Stream ,
	patience: Patience ,
	/// Is there while something waits to be taken.
	ends: Option<Pin<Box<Sleep>>> ,
}

impl<Stream> Patient<Stream> {
	pub fn new( stream: Stream , patience: Patience ) -> Self {
		Self { stream , patience , ends: None }
	}

	/// Passes on what came of a try to write, and ends the wait or goes on with it.
	fn after<Done>(
		&mut self ,
		done: Poll<io::Result<Done>> ,
		context: &mut Context<'_> ,
	) -> Poll<io::Result<Done>> {
		if done.is_ready() {
			self.ends = None;
			return done;
		}
		let longest = self.patience.longest();
		let ends = self.ends.get_or_insert_with( || Box::pin( sleep( longest ) ) );
		ready!( ends.as_mut().poll( context ) );
		Poll::Ready( Err( io::ErrorKind::TimedOut.into() ) )
	}
}

impl<Stream: AsyncRead + Unpin> AsyncRead for Patient<Stream> {
	fn poll_read(
		mut self: Pin<&mut Self> ,
		context: &mut Context<'_> ,
		into: &mut ReadBuf<'_> ,
	) -> Poll<io::Result<()>> {
		Pin::new( &mut self.stream ).poll_read( context , into )
	}
}

impl<Stream: AsyncWrite + Unpin> AsyncWrite for Patient<Stream> {
	fn poll_write(
		mut self: Pin<&mut Self> ,
		context: &mut Context<'_> ,
		bytes: &[ u8 ] ,
	) -> Poll<io::Result<usize>> {
		let done = Pin::new( &mut self.stream ).poll_write( context , bytes );
		self.after( done , context )
	}

	fn poll_write_vectored(
		mut self: Pin<&mut Self> ,
		context: &mut Context<'_> ,
		bytes: &[ IoSlice<'_> ] ,
	) -> Poll<io::Result<usize>> {
		let done = Pin::new( &mut self.stream ).poll_write_vectored( context , bytes );
		self.after( done , context )
	}

	fn is_write_vectored( &self ) -> bool {
		self.stream.is_write_vectored()
	}

	fn poll_flush( mut self: Pin<&mut Self> , context: &mut Context<'_> ) -> Poll<io::Result<()>> {
		Pin::new( &mut self.stream ).poll_flush( context )
	}

	fn poll_shutdown( mut self: Pin<&mut Self> , context: &mut Context<'_> ) -> Poll<io::Result<()>> {
		Pin::new( &mut self.stream ).poll_shutdown( context )
	}
}

#[ cfg( test ) ]
mod tests {
	use tokio::io::{ AsyncWriteExt as _ , duplex };

	use super::*;

	#[ tokio::test ]
	async fn somebody_who_takes_nothing() {
		let ( here , _there ) = duplex( 1000 );
		let mut patient = Patient::new( here , Patience::new( Duration::from_secs( 1 ) ) );
		patient.write_all( &[ 1; 1000 ] ).await.unwrap();
		let error = patient.write_all( &[ 1; 1000 ] ).await.unwrap_err();
		assert_eq!( error.kind() , io::ErrorKind::TimedOut );
	}

	#[ test ]
	fn the_sites_have_the_same() {
		let ( own , theirs ) =
			( include_str!( "patient.rs" ) , include_str!( "../../crates/sites/src/patient.rs" ) );
		assert_eq!( own.split( "\n#[ cfg( test ) ]\n" ).next() , Some( theirs ) );
	}
}
