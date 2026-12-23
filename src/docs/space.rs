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
               other => other? ,
          };
     }
     Ok( sum )
}
