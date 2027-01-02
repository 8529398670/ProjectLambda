//! The contents of files as lambdas get and give them: open, and piece by piece, so that no
//! file is ever whole in memory.

use std::fmt;
use std::fs::File;
use std::os::unix::fs::FileExt as _;
use std::sync::Arc;

use anyhow::{ Context as _ , Result };

use super::info::Info;
use super::record::Record;
use super::{ Attached , Only };
use crate::actions::Origin;
use crate::encryption::{ BODY_GROWS , FileKey , Uuid , open_piece , seal_piece };
use crate::json::Json;
use crate::keys::Ending;
use crate::people::Instance;
use crate::retries::Retry;
use crate::room::Asker;
use crate::wire::{ Failure , Reach };

/// Opens the pieces of one file.
pub struct FileReader {
	pub( super ) file: File ,
	pub( super ) key: FileKey ,
	pub( super ) id: Uuid ,
	pub( super ) record: Record ,
	/// Who reads it.
	pub( super ) account: Uuid ,
	/// Of the call that reads it.
	pub( super ) ending: Ending ,
}

impl fmt::Debug for FileReader {
	fn fmt( &self , out: &mut fmt::Formatter<'_> ) -> fmt::Result {
		write!( out , "[the file {}]" , self.id )
	}
}

impl FileReader {
	pub( crate ) fn asker( &self ) -> Asker {
		Asker::of( self.account )
	}

	/// Of the contents, in bytes.
	#[ must_use ]
	pub fn size( &self ) -> u64 {
		self.record.size
	}

	/// How much of it is in each piece but the last.
	#[ must_use ]
	pub fn piece( &self ) -> u64 {
		self.record.piece
	}

	/// Reads one piece and opens it.
	///
	/// # Errors
	///
	/// If the call has ended, if the piece is not the right one, and those of the disk.
	pub fn read( &self , number: u64 ) -> Result<Vec<u8>> {
		drop( self.ending.hold().ok_or_else( Failure::key_expired )? );
		let sealed = read_sealed( &self.file , &self.record , number )?;
		open_piece( &self.key , self.id , number , &sealed ).context( "a piece of a file" )
	}
}

pub( super ) fn read_sealed( file: &File , record: &Record , number: u64 ) -> Result<Vec<u8>> {
	let size = usize::try_from( record.length_of( number ) )? + BODY_GROWS;
	let mut sealed = vec![ 0; size ];
	file.read_exact_at( &mut sealed , record.start_of( number ) ).context( "a piece of a file" )?;
	Ok( sealed )
}

/// Seals and saves what a lambda sends, as it comes. Without `finish`, nothing of it stays.
pub struct FileWriter {
	pub( super ) attached: Arc<Attached> ,
	pub( super ) instance: Arc<Instance> ,
	pub( super ) reach: Reach ,
	pub( super ) only: Option<Only> ,
	/// The action that the file is a part of.
	pub( super ) origin: Origin ,
	pub( super ) file: File ,
	pub( super ) key: FileKey ,
	pub( super ) id: Uuid ,
	pub( super ) info: Info ,
	pub( super ) record: Record ,
	/// How much its account can still store, if there is a limit.
	pub( super ) room: Option<u64> ,
	/// How much of it `Attached::open` has.
	pub( super ) counted: u64 ,
	pub( super ) buffer: Vec<u8> ,
	pub( super ) is_done: bool ,
	/// The request that it came with, if that has an idempotency key.
	pub( super ) retry: Option<Retry> ,
}

impl fmt::Debug for FileWriter {
	fn fmt( &self , out: &mut fmt::Formatter<'_> ) -> fmt::Result {
		write!( out , "[the new file {}]" , self.id )
	}
}

impl FileWriter {
	pub( crate ) fn asker( &self ) -> Asker {
		Asker::of( self.reach.account )
	}

	/// How much of it is in memory at most, in bytes.
	#[ must_use ]
	pub fn piece( &self ) -> u64 {
		self.record.piece
	}

	/// How many pieces of it are there.
	pub( super ) fn arrived( &self ) -> u64 {
		self.record.size / self.record.piece + u64::from( !self.is_whole() )
	}

	/// Whether all that is there is whole pieces. After one that is shorter there is no other.
	pub( super ) fn is_whole( &self ) -> bool {
		self.buffer.is_empty()
	}

	/// Forgets what is not on the disk yet.
	pub( super ) fn forget_rest( &mut self ) {
		self.buffer.clear();
	}

	/// Takes the next bytes.
	///
	/// # Errors
	///
	/// If there is no room left, if the call has ended, and those of the disk.
	pub fn push( &mut self , mut bytes: &[ u8 ] ) -> Result<()> {
		let piece = usize::try_from( self.record.piece )?;
		while !bytes.is_empty() {
			let ( now , rest ) = bytes.split_at( bytes.len().min( piece - self.buffer.len() ) );
			self.buffer.extend_from_slice( now );
			bytes = rest;
			if self.buffer.len() == piece {
				self.write_piece()?;
			}
		}
		Ok( () )
	}

	fn write_piece( &mut self ) -> Result<()> {
		drop( self.reach.ending.hold().ok_or_else( Failure::key_expired )? );
		let size = self.record.size + self.buffer.len() as u64;
		let more = self.buffer.len() as u64;
		self.attached.check_room( more )?;
		if let Err( left ) = self.attached.open.take( self.record.account , more , self.room ) {
			let place = self.instance.collections.by_id( self.record.collection );
			let failure = self.attached.no_room( self.reach.account , place.as_deref() )?;
			return Err( failure.with( "left" , left ).into() );
		}
		self.counted += more;
		let number = self.record.size / self.record.piece;
		let sealed = seal_piece( &self.key , self.id , number , &self.buffer );
		self.file.write_all_at( &sealed , self.record.start_of( number ) )?;
		self.record.size = size;
		self.buffer.clear();
		Ok( () )
	}

	/// Saves the rest, and says what the file is called from now on.
	///
	/// # Errors
	///
	/// As `push`.
	pub fn finish( mut self ) -> Result<Json> {
		if !self.buffer.is_empty() {
			self.write_piece()?;
		}
		self.file.sync_all()?;
		let done = Arc::clone( &self.attached ).keep_new( &mut self )?;
		self.is_done = true;
		if let Some( retry ) = self.retry.take() {
			retry.finish( &Ok( done.clone() ) , false );
		}
		Ok( done )
	}
}

impl Drop for FileWriter {
	fn drop( &mut self ) {
		if !self.is_done {
			self.attached.drop_new( &self.instance , self.id );
		}
		self.attached.open.give_back( self.record.account , self.counted );
	}
}
