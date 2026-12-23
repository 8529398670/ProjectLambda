//! Counts what a sandbox downloads, for one that may only get so much.

use std::io;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{ AtomicU64 , Ordering };
use std::task::{ Context , Poll , ready };

use tokio::io::{ AsyncRead , AsyncWrite , ReadBuf };
use tokio::net::TcpStream;

use super::Whose;

/// The most bytes that all connections of a sandbox get together.
#[ derive( Debug ) ]
pub struct Meter {
	most: u64 ,
	taken: AtomicU64 ,
}

impl Meter {
	#[ must_use ]
	pub fn new( most: u64 ) -> Self {
		Self { most , taken: AtomicU64::new( 0 ) }
	}

	/// Whether more came than is allowed. Then nothing else comes.
	#[ must_use ]
	pub fn is_over( &self ) -> bool {
		self.taken.load( Ordering::Relaxed ) > self.most
	}

	fn add( &self , bytes: usize ) {
		self.taken.fetch_add( bytes as u64 , Ordering::Relaxed );
	}
}

/// A connection to another site, whose bytes count if its sandbox has a meter.
pub( super ) struct Metered {
	stream: TcpStream ,
	whose: Arc<Whose> ,
}

impl Metered {
	pub fn new( stream: TcpStream , whose: Arc<Whose> ) -> Self {
		Self { stream , whose }
	}
}

impl AsyncRead for Metered {
	fn poll_read(
		mut self: Pin<&mut Self> ,
		context: &mut Context<'_> ,
		bytes: &mut ReadBuf<'_> ,
	) -> Poll<io::Result<()>> {
		if self.whose.meter.as_ref().is_some_and( Meter::is_over ) {
			return Poll::Ready( Err( io::Error::other( "it has downloaded too much" ) ) );
		}
		let before = bytes.filled().len();
		ready!( Pin::new( &mut self.stream ).poll_read( context , bytes ) )?;
		if let Some( meter ) = &self.whose.meter {
			meter.add( bytes.filled().len() - before );
		}
		Poll::Ready( Ok( () ) )
	}
}

impl AsyncWrite for Metered {
	fn poll_write(
		mut self: Pin<&mut Self> ,
		context: &mut Context<'_> ,
		bytes: &[ u8 ] ,
	) -> Poll<io::Result<usize>> {
		Pin::new( &mut self.stream ).poll_write( context , bytes )
	}

	fn poll_flush( mut self: Pin<&mut Self> , context: &mut Context<'_> ) -> Poll<io::Result<()>> {
		Pin::new( &mut self.stream ).poll_flush( context )
	}

	fn poll_shutdown( mut self: Pin<&mut Self> , context: &mut Context<'_> ) -> Poll<io::Result<()>> {
		Pin::new( &mut self.stream ).poll_shutdown( context )
	}
}
