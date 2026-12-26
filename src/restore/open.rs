//! Reads the files of a backup, which only the owner's keys open.

use std::io::{ self , Read };

use crate::backup::keys::Saved;
use crate::encryption::{
	BoxKey , FileOpener , PART_GROWS , PART_SIZE , PHRASE_START_SIZE , START_SIZE , SealedKind , SentSum ,
};

/// What is in a sealed file, as it goes by. It ends with an error if anything of it was changed,
/// moved or left out.
pub struct Opened<R> {
	from: Counted<R> ,
	opener: FileOpener ,
	/// The piece that comes next, still sealed.
	ahead: Vec<u8> ,
	/// The open piece, and how much of it is read.
	part: Vec<u8> ,
	at: usize ,
	is_done: bool ,
}

/// Counts and sums up what is read, as the place of the backups has it.
pub struct Counted<R> {
	from: R ,
	pub sum: SentSum ,
}

impl<R: Read> Counted<R> {
	pub fn new( from: R ) -> Self {
		Self { from , sum: SentSum::default() }
	}
}

impl<R: Read> Read for Counted<R> {
	fn read( &mut self , into: &mut [ u8 ] ) -> io::Result<usize> {
		let read = self.from.read( into )?;
		self.sum.add( &into[ ..read ] );
		Ok( read )
	}
}

/// Why a file does not open.
pub fn damaged() -> io::Error {
	io::Error::new( io::ErrorKind::InvalidData , "it was cut off or changed" )
}

fn read_up_to( from: &mut impl Read , size: usize ) -> io::Result<Vec<u8>> {
	let mut bytes = Vec::new();
	from.take( size as u64 ).read_to_end( &mut bytes )?;
	Ok( bytes )
}

impl<R: Read> Opened<R> {
	/// Finds the keys that open it, and says which these are.
	///
	/// # Errors
	///
	/// If none of them does, and those of `from`.
	pub fn new( from: R , kind: SealedKind , keys: &[ Saved ] ) -> io::Result<( Self , usize )> {
		let mut from = Counted::new( from );
		let start = read_up_to( &mut from , START_SIZE )?;
		let mut tried = keys.iter().enumerate();
		let found = tried.find_map( |( at , one )| {
			Some( ( FileOpener::new( &one.opener() , kind , &start ).ok()? , at ) )
		} );
		let Some( ( opener , at ) ) = found else {
			return Err( io::Error::new(
				io::ErrorKind::InvalidData ,
				"the saved keys do not open it" ,
			) );
		};
		Ok( ( Self::begin( from , opener )? , at ) )
	}

	/// The same with the one key that can open it.
	///
	/// # Errors
	///
	/// If it does not, and those of `from`.
	pub fn with_key( from: R , kind: SealedKind , key: &BoxKey ) -> io::Result<Self> {
		let mut from = Counted::new( from );
		let start = read_up_to( &mut from , START_SIZE )?;
		let opener = FileOpener::new( key , kind , &start ).map_err( |_| {
			io::Error::new( io::ErrorKind::InvalidData , "this secret.key does not open it" )
		} )?;
		Self::begin( from , opener )
	}

	/// The same for a file with a passphrase.
	///
	/// # Errors
	///
	/// If the passphrase does not open it, and those of `from`.
	pub fn with_passphrase( from: R , kind: SealedKind , phrase: &str ) -> io::Result<Self> {
		let mut from = Counted::new( from );
		let start = read_up_to( &mut from , PHRASE_START_SIZE )?;
		let opener = FileOpener::with_passphrase( phrase , kind , &start ).map_err( |_| damaged() )?;
		Self::begin( from , opener )
	}

	fn begin( mut from: Counted<R> , opener: FileOpener ) -> io::Result<Self> {
		let ahead = read_up_to( &mut from , PART_SIZE + PART_GROWS )?;
		Ok( Self { from , opener , ahead , part: Vec::new() , at: 0 , is_done: false } )
	}

	/// The size and the MD5 of the sealed file, once all of it was read.
	pub fn sent( self ) -> ( u64 , String ) {
		self.from.sum.end()
	}
}

impl<R: Read> Read for Opened<R> {
	fn read( &mut self , into: &mut [ u8 ] ) -> io::Result<usize> {
		while self.at == self.part.len() {
			if self.is_done {
				return Ok( 0 );
			}
			let next = read_up_to( &mut self.from , PART_SIZE + PART_GROWS )?;
			self.is_done = next.is_empty();
			self.part = self.opener.open( &self.ahead , self.is_done ).map_err( |_| damaged() )?;
			( self.at , self.ahead ) = ( 0 , next );
		}
		let size = into.len().min( self.part.len() - self.at );
		into[ ..size ].copy_from_slice( &self.part[ self.at.. ][ ..size ] );
		self.at += size;
		Ok( size )
	}
}
