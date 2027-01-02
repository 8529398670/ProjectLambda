//! The files of a package, for a lambda in JavaScript. They are read before it starts, because its
//! process opens nothing after that.

use std::collections::HashMap;
use std::fs;
use std::io::Read as _;
use std::path::Path;

use anyhow::{ Context as _ , Result };

#[ derive( Default ) ]
pub struct Files( HashMap<String , Vec<u8>> );

impl Files {
	/// # Errors
	///
	/// It is no tar file, or cannot be read.
	pub fn read( tar: &Path ) -> Result<Self> {
		let file = fs::File::open( tar ).with_context( || tar.display().to_string() )?;
		let mut files = HashMap::new();
		for entry in tar::Archive::new( file ).entries()? {
			let mut entry = entry?;
			if entry.header().entry_type().is_file() {
				let name = entry.path()?.to_string_lossy().trim_start_matches( "./" ).to_owned();
				let mut bytes = Vec::new();
				entry.read_to_end( &mut bytes )?;
				files.insert( name , bytes );
			}
		}
		Ok( Self( files ) )
	}

	pub fn get( &self , name: &str ) -> Option<&[ u8 ]> {
		self.0.get( name ).map( Vec::as_slice )
	}
}
