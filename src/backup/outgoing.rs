//! What is read to be sent: sealed on the way if it has to be, and with the sums of both what is
//! in it and what is sent.

use std::io::{ self , Write };

use crate::encryption::{ FileSealer , PART_SIZE , SentSum , Sum };

pub struct Outgoing<'a> {
	to: &'a mut dyn Write ,
	content: Sum ,
	sent: SentSum ,
	/// With what is not sealed yet. The last piece is sealed in another way, so one goes only
	/// when more comes.
	sealer: Option<( FileSealer , Vec<u8> )> ,
}

/// What went out.
#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub struct Read {
	pub size: u64 ,
	pub md5: String ,
	/// BLAKE2b-256 of what is in it.
	pub hash: String ,
}

impl<'a> Outgoing<'a> {
	pub fn plain( to: &'a mut dyn Write ) -> Self {
		Self { to , content: Sum::default() , sent: SentSum::default() , sealer: None }
	}

	pub fn sealed(
		to: &'a mut dyn Write ,
		( sealer , start ): ( FileSealer , Vec<u8> ) ,
	) -> io::Result<Self> {
		let mut made = Self::plain( to );
		made.send( &start )?;
		made.sealer = Some( ( sealer , Vec::with_capacity( PART_SIZE ) ) );
		Ok( made )
	}

	fn send( &mut self , bytes: &[ u8 ] ) -> io::Result<()> {
		self.sent.add( bytes );
		self.to.write_all( bytes )
	}

	pub fn end( mut self ) -> io::Result<Read> {
		if let Some( ( mut sealer , part ) ) = self.sealer.take() {
			self.send( &sealer.seal( &part , true ) )?;
		}
		self.to.flush()?;
		let ( size , md5 ) = self.sent.end();
		Ok( Read { size , md5 , hash: self.content.end().1 } )
	}
}

impl Write for Outgoing<'_> {
	fn write( &mut self , bytes: &[ u8 ] ) -> io::Result<usize> {
		self.content.add( bytes );
		let mut rest = bytes;
		while !rest.is_empty() {
			let sealed = match &mut self.sealer {
				None => {
					self.send( rest )?;
					break;
				}
				Some( ( sealer , part ) ) => {
					let sealed = ( part.len() == PART_SIZE ).then( || sealer.seal( part , false ) );
					if sealed.is_some() {
						part.clear();
					}
					let ( now , later ) = rest.split_at( rest.len().min( PART_SIZE - part.len() ) );
					part.extend_from_slice( now );
					rest = later;
					sealed
				}
			};
			if let Some( sealed ) = sealed {
				self.send( &sealed )?;
			}
		}
		Ok( bytes.len() )
	}

	fn flush( &mut self ) -> io::Result<()> {
		self.to.flush()
	}
}
