//! What an answer is made of: all of it at once, or the contents of a file as they are read.

use std::io;
use std::pin::Pin;
use std::task::{ Context , Poll };

use bytes::Bytes;
use hyper::body::{ Body as HyperBody , Frame , SizeHint };
use tokio::sync::mpsc::Receiver;

pub enum Body {
	/// What is still to be sent, the last part first.
	Whole( Vec<Bytes> ) ,
	Stream {
		pieces: Receiver<io::Result<Bytes>> ,
		/// How many bytes are still to come. The other side is told before.
		left: u64 ,
	} ,
}

impl Default for Body {
	fn default() -> Self {
		Self::Whole( Vec::new() )
	}
}

impl From<Bytes> for Body {
	fn from( bytes: Bytes ) -> Self {
		Self::of( [ bytes ] )
	}
}

impl Body {
	/// Sends these one after the other.
	pub fn of( parts: impl IntoIterator<Item = Bytes> ) -> Self {
		let mut parts: Vec<_> = parts.into_iter().filter( |part| !part.is_empty() ).collect();
		parts.reverse();
		Self::Whole( parts )
	}
}

impl HyperBody for Body {
	type Data = Bytes;
	type Error = io::Error;

	fn poll_frame(
		self: Pin<&mut Self> ,
		context: &mut Context<'_> ,
	) -> Poll<Option<io::Result<Frame<Bytes>>>> {
		match self.get_mut() {
			Self::Whole( parts ) => Poll::Ready( parts.pop().map( |part| Ok( Frame::data( part ) ) ) ) ,
			Self::Stream { left: 0 , .. } => Poll::Ready( None ) ,
			Self::Stream { pieces , left } => pieces.poll_recv( context ).map( |piece| {
				// Whoever reads the file has given up. An end here would look like the real one.
				let piece = piece.unwrap_or_else( || Err( io::ErrorKind::UnexpectedEof.into() ) );
				Some( piece.map( |piece| {
					*left = left.saturating_sub( piece.len() as u64 );
					Frame::data( piece )
				} ) )
			} ) ,
		}
	}

	fn is_end_stream( &self ) -> bool {
		self.size_hint().exact() == Some( 0 )
	}

	fn size_hint( &self ) -> SizeHint {
		SizeHint::with_exact( match self {
			Self::Whole( parts ) => parts.iter().map( |part| part.len() as u64 ).sum() ,
			Self::Stream { left , .. } => *left ,
		} )
	}
}
