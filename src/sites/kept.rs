//! The files of public sites on the disk. Each has a key of its own, which only the database knows,
//! so an update that waits for its time can be read by nobody but the host.

use std::collections::HashSet;
use std::fs::{ self , File , OpenOptions };
use std::io::{ self , Read as _ , Write };
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{ Path , PathBuf };
use std::time::{ Duration , SystemTime };

use anyhow::{ Context as _ , Result };
use rustix::fs::fsync;

use super::record::Kept;
use crate::backup::{ self , What };
use crate::encryption::{ BODY_GROWS , FileKey , Sum , Uuid , open_piece , seal_piece };
use crate::store::private_folder;

/// How much of a file is sealed at once.
const PIECE: usize = 1024 * 1024;

/// A file that is not in the database can still be on its way there.
const YOUNG: Duration = Duration::from_secs( 60 * 60 );

/// Where the sealed files are.
#[ must_use ]
pub( crate ) fn folder_of( data_dir: &Path ) -> PathBuf {
	data_dir.join( "sites/kept" )
}

/// A file that is written now. It goes again, unless somebody keeps it.
pub struct Writer {
	key: FileKey ,
	path: PathBuf ,
	file: File ,
	sum: Sum ,
	pieces: u64 ,
	buffer: Vec<u8> ,
	is_kept: bool ,
}

impl Writer {
	pub fn new( data_dir: &Path ) -> Result<Self> {
		let ( key , folder ) = ( FileKey::random() , folder_of( data_dir ) );
		private_folder( &folder )?;
		let path = folder.join( key.id().to_string() );
		let file = OpenOptions::new().write( true ).create_new( true ).mode( 0o600 ).open( &path )?;
		let ( sum , buffer ) = ( Sum::default() , Vec::new() );
		Ok( Self { key , path , file , sum , pieces: 0 , buffer , is_kept: false } )
	}

	fn seal( &mut self ) -> io::Result<()> {
		let sealed = seal_piece( &self.key , self.key.id() , self.pieces , &self.buffer );
		self.buffer.clear();
		self.pieces += 1;
		self.file.write_all( &sealed )
	}

	/// Gives the hash of what is in it, and what the database needs. It counts once `settle` and
	/// `keep` were called.
	pub fn end( &mut self ) -> io::Result<( String , Kept )> {
		if !self.buffer.is_empty() {
			self.seal()?;
		}
		// On a Mac this is much faster than `sync_all`, which `settle` does once for all.
		fsync( &self.file )?;
		let ( size , hash ) = std::mem::take( &mut self.sum ).end();
		Ok( ( hash , Kept::new( &self.key , size ) ) )
	}

	pub fn keep( mut self ) {
		self.is_kept = true;
	}
}

impl Write for Writer {
	fn write( &mut self , bytes: &[ u8 ] ) -> io::Result<usize> {
		let more = bytes.len().min( PIECE - self.buffer.len() );
		self.buffer.extend_from_slice( &bytes[ ..more ] );
		self.sum.add( &bytes[ ..more ] );
		if self.buffer.len() == PIECE {
			self.seal()?;
		}
		Ok( more )
	}

	fn flush( &mut self ) -> io::Result<()> {
		Ok( () )
	}
}

impl Drop for Writer {
	fn drop( &mut self ) {
		if !self.is_kept {
			let _ = fs::remove_file( &self.path );
		}
	}
}

/// Has the names of all new files outlast a power cut. It is done once for many files, because it
/// takes as long as writing one.
///
/// # Errors
///
/// Those of the disk.
pub fn settle( data_dir: &Path ) -> io::Result<()> {
	File::open( folder_of( data_dir ) )?.sync_all()
}

/// Opens a file and writes all of it to `out`.
///
/// # Errors
///
/// Those of the disk, and if it is not as it was sealed.
pub fn read( data_dir: &Path , kept: &Kept , out: &mut dyn Write ) -> Result<()> {
	let key = kept.key()?;
	let id = key.id();
	let mut file = File::open( folder_of( data_dir ).join( id.to_string() ) )?;
	let ( mut left , mut number , mut piece ) = ( kept.size , 0 , Vec::new() );
	while left > 0 {
		let size = left.min( PIECE as u64 );
		piece.clear();
		piece.resize( usize::try_from( size )? + BODY_GROWS , 0 );
		file.read_exact( &mut piece )?;
		out.write_all( &open_piece( &key , id , number , &piece ).context( "a file of a site" )? )?;
		( left , number ) = ( left - size , number + 1 );
	}
	Ok( () )
}

/// Whether a file is on the disk.
pub fn is_there( data_dir: &Path , kept: &Kept ) -> Result<bool> {
	Ok( folder_of( data_dir ).join( kept.key()?.id().to_string() ).exists() )
}

/// Removes the files that nothing needs.
pub fn sweep( data_dir: &Path , known: &[ Uuid ] , is_start: bool ) -> Result<()> {
	let known: HashSet<String> = known.iter().map( ToString::to_string ).collect();
	let entries = match fs::read_dir( folder_of( data_dir ) ) {
		Err( error ) if error.kind() == io::ErrorKind::NotFound => return Ok( () ) ,
		entries => entries? ,
	};
	for entry in entries {
		let entry = entry?;
		let name = entry.file_name();
		if name.to_str().is_some_and( |name| known.contains( name ) ) {
			continue;
		}
		let made = entry.metadata()?.modified()?;
		let age = SystemTime::now().duration_since( made ).unwrap_or_default();
		if is_start || age > YOUNG {
			match name.to_str().and_then( |name| name.parse().ok() ) {
				Some( id ) => backup::delete( data_dir , &What::Site( id ) )? ,
				None => fs::remove_file( entry.path() )? ,
			}
		}
	}
	Ok( () )
}
