//! Writes files that hold something private, and knows how much room there is on the disk.

mod space;
mod used;

use std::fs::{ self , File , OpenOptions };
use std::io::{ self , Write as _ };
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::Path;

pub use space::{ Space , Stage };
pub( crate ) use used::used;

use crate::encryption::Uuid;

/// Writes a file only this user can read, whole or not at all, and never over one
/// that is there.
///
/// # Errors
///
/// `AlreadyExists` if there is one, and those of the disk.
pub fn write_new( path: &Path , content: &[ u8 ] ) -> io::Result<()> {
	// Unlike a rename, a link fails if the name is taken.
	write( path , content , |draft| fs::hard_link( draft , path ) )
}

/// As `write_new`, but takes the place of a file that is there.
///
/// # Errors
///
/// Those of the disk.
pub fn write_over( path: &Path , content: &[ u8 ] ) -> io::Result<()> {
	write( path , content , |draft| fs::rename( draft , path ) )
}

fn write( path: &Path , content: &[ u8 ] , put: impl FnOnce( &Path ) -> io::Result<()> ) -> io::Result<()> {
	let folder = path.parent().ok_or( io::ErrorKind::InvalidInput )?;
	let draft = folder.join( format!( ".new-{}.tmp" , Uuid::random() ) );
	let write = || {
		let mut file =
			OpenOptions::new().write( true ).create_new( true ).mode( 0o600 ).open( &draft )?;
		file.write_all( content )?;
		file.sync_all()?;
		put( &draft )
	};
	let written = write();
	let left = match fs::remove_file( &draft ) {
		Err( error ) if error.kind() != io::ErrorKind::NotFound => written.and( Err( error ) ) ,
		_ => written ,
	};
	// Without this a power cut can take the name back, although whoever asked for the file goes
	// on as if it were there.
	left.and_then( |()| sync_folder( path ) )
}

/// Waits until the disk has the names in the folder of a file.
///
/// # Errors
///
/// Those of the disk.
pub fn sync_folder( path: &Path ) -> io::Result<()> {
	File::open( path.parent().ok_or( io::ErrorKind::InvalidInput )? )?.sync_all()
}
