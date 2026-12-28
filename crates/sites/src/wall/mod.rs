//! The wall around this program: it opens no file outside its folder, and makes no connection.

#[ cfg( target_os = "linux" ) ]
mod linux;

use std::path::Path;

use anyhow::Result;

/// Puts it around this thread and all that it starts, and says whether there is one now.
#[ cfg( target_os = "linux" ) ]
pub fn around( folder: &Path ) -> Result<bool> {
	linux::around( folder )
}

/// Only Linux has it. Anywhere else this program is for development.
#[ cfg( not( target_os = "linux" ) ) ]
pub fn around( _: &Path ) -> Result<bool> {
	Ok( false )
}
