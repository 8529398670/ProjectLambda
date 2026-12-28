//! Counts what a sandbox loads and sends, for one that may only move so much.

use std::io;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{ AtomicU64 , Ordering };
use std::task::{ Context , Poll , ready };

use tokio::io::{ AsyncRead , AsyncWrite , ReadBuf };
use tokio::net::TcpStream;
use tokio::sync::OwnedSemaphorePermit;

use super::exits::Way;

/// The most bytes that all connections of a sandbox can move together.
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
	way: Arc<Way> ,
	/// Its place among those of the sandbox, if they are counted.
	_place: Option<OwnedSemaphorePermit> ,
}

impl Metered {
	pub fn new( stream: TcpStream , way: Arc<Way> , place: Option<OwnedSemaphorePermit> ) -> Self {
		Self { stream , way , _place: place }
	}

	fn check( &self ) -> io::Result<()> {
		if self.way.meter.as_ref().is_some_and( Meter::is_over ) {
			return Err( io::Error::other( "it has moved too much" ) );
		}
		Ok( () )
	}

	fn count( &self , bytes: usize ) {
		if let Some( meter ) = &self.way.meter {
			meter.add( bytes );
		}
	}
}

impl AsyncRead for Metered {
	fn poll_read(
		mut self: Pin<&mut Self> ,
		context: &mut Context<'_> ,
		bytes: &mut ReadBuf<'_> ,
	) -> Poll<io::Result<()>> {
		self.check()?;
		let before = bytes.filled().len();
		ready!( Pin::new( &mut self.stream ).poll_read( context , bytes ) )?;
		self.count( bytes.filled().len() - before );
		Poll::Ready( Ok( () ) )
	}
}

impl AsyncWrite for Metered {
	fn poll_write(
		mut self: Pin<&mut Self> ,
		context: &mut Context<'_> ,
		bytes: &[ u8 ] ,
	) -> Poll<io::Result<usize>> {
		self.check()?;
		let sent = ready!( Pin::new( &mut self.stream ).poll_write( context , bytes ) )?;
		self.count( sent );
		Poll::Ready( Ok( sent ) )
	}

	fn poll_flush( mut self: Pin<&mut Self> , context: &mut Context<'_> ) -> Poll<io::Result<()>> {
		Pin::new( &mut self.stream ).poll_flush( context )
	}

	fn poll_shutdown( mut self: Pin<&mut Self> , context: &mut Context<'_> ) -> Poll<io::Result<()>> {
		Pin::new( &mut self.stream ).poll_shutdown( context )
	}
}
