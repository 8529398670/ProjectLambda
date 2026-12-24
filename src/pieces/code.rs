//! The files of a page or a lambda, together with those of the shared folders it lists. They are
//! kept as one tar file for each version.

use std::collections::BTreeMap;
use std::io::Read as _;
use std::path::Path;

use anyhow::{ Context as _ , Result };
use bytes::Bytes;
use link::pack::pack_files;

use crate::encryption::{ Uuid , code_hash };

#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub struct File {
	/// Whether it can be run.
	pub runs: bool ,
	pub body: Bytes ,
}

/// By their paths, such as `js/app.js`.
#[ derive( Clone , Debug , Default , PartialEq , Eq ) ]
pub struct Code {
	pub files: BTreeMap<String , File> ,
	/// What was left out, for the owner. It is not kept.
	pub warnings: Vec<String> ,
}

impl Code {
	/// Writes them as a tar file, always in the same way.
	///
	/// # Errors
	///
	/// If a path is too long for one.
	pub fn pack( &self ) -> Result<Vec<u8>> {
		let files =
			self.files.iter().map( |( path , file )| ( path.as_str() , file.runs , &file.body[ .. ] ) );
		Ok( pack_files( files )? )
	}

	/// Reads such a file.
	///
	/// # Errors
	///
	/// If it is broken.
	pub fn unpack( packed: &[ u8 ] ) -> Result<Self> {
		let mut code = Self::default();
		for entry in tar::Archive::new( packed ).entries()? {
			let mut entry = entry?;
			if !entry.header().entry_type().is_file() {
				continue;
			}
			let path = entry.path()?.to_str().context( "a path that is not UTF-8" )?.to_owned();
			let runs = entry.header().mode()? & 0o111 != 0;
			let mut body = Vec::new();
			entry.read_to_end( &mut body )?;
			code.files.insert( path , File { runs , body: body.into() } );
		}
		Ok( code )
	}

	/// Writes the files into an empty folder.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn write_to( packed: &[ u8 ] , folder: &Path ) -> Result<()> {
		let mut archive = tar::Archive::new( packed );
		archive.set_preserve_mtime( false );
		Ok( archive.unpack( folder )? )
	}

	/// How much of two is the same, as the part of the files of this one that `other` has too.
	#[ must_use ]
	pub fn is_mostly( &self , other: &Self ) -> bool {
		let same = |( path , file ): &( &String , &File )| other.files.get( *path ) == Some( *file );
		self.files.iter().filter( same ).count() * 2 > self.files.len()
	}
}

/// The version of a packed piece. The defaults of its repo count too.
#[ must_use ]
pub fn version_of( packed: &[ u8 ] , defaults: &str ) -> Uuid {
	if defaults.is_empty() {
		return code_hash( packed );
	}
	let parts = [ code_hash( packed ) , code_hash( defaults.as_bytes() ) ];
	code_hash( &[ parts[ 0 ].as_bytes() , parts[ 1 ].as_bytes() ].concat() )
}
