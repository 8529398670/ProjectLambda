//! How much of the disk the data takes.

use std::fs;
use std::io::{ self , ErrorKind };
use std::os::unix::fs::MetadataExt as _;
use std::path::Path;

/// Counts the bytes that everything in a folder takes on the disk.
///
/// The length of a file is no use here. A database makes its file much longer than
/// what is in it, and the disk gives it room only once something is written there.
///
/// Folders that the host cannot open are left out. Those are the runner's.
///
/// # Errors
///
/// Those of the disk.
pub( super ) fn used( folder: &Path ) -> io::Result<u64> {
	let mut sum = 0;
	for entry in fs::read_dir( folder )? {
		let entry = entry?;
		let found = entry.metadata().and_then( |about| {
			if about.is_dir() { used( &entry.path() ) } else { Ok( about.blocks() * 512 ) }
		} );
		sum += match found {
			// It was removed in the meantime.
			Err( error ) if error.kind() == ErrorKind::NotFound => 0 ,
			Err( error ) if error.kind() == ErrorKind::PermissionDenied => 0 ,
			other => other? ,
		};
	}
	Ok( sum )
}

#[ cfg( test ) ]
mod tests {
	use std::fs::Permissions;
	use std::os::unix::fs::PermissionsExt as _;

	use super::*;

	#[ test ]
	fn leaves_out_what_it_cannot_open() {
		let folder = tempfile::tempdir().unwrap();
		let closed = folder.path().join( "vm" );
		fs::create_dir( &closed ).unwrap();
		fs::write( closed.join( "disk" ) , vec![ 1; 100_000 ] ).unwrap();
		fs::write( folder.path().join( "host.db" ) , vec![ 1; 10_000 ] ).unwrap();
		assert!( used( folder.path() ).unwrap() >= 110_000 );
		fs::set_permissions( &closed , Permissions::from_mode( 0o000 ) ).unwrap();
		let left = used( folder.path() ).unwrap();
		fs::set_permissions( &closed , Permissions::from_mode( 0o700 ) ).unwrap();
		assert!( ( 10_000..110_000 ).contains( &left ) , "{left}" );
	}
}
