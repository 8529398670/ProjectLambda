//! The files that a backup or an export needs. Each has a second name on the disk until that is done,
//! so that nobody can delete one before it is read.

use std::collections::HashSet;
use std::ffi::OsString;
use std::fs::{ self , File };
use std::io;
use std::path::{ Path , PathBuf };

use anyhow::Result;

use super::What;
use crate::encryption::Uuid;
use crate::store::private_folder;

/// Where they are, in the folder of the data. Each user has a folder of its own in it.
const FOLDER: &str = "held";

/// The name of what says that whatever is deleted now is held too.
const ALL: &str = "all";

/// They go with this.
pub( crate ) struct Held {
	folder: PathBuf ,
}

impl Held {
	/// From now on whatever is deleted is held, until `only` says what is needed. This comes before
	/// the databases are read.
	pub fn begin( data_dir: &Path ) -> Result<Self> {
		let held = Self { folder: data_dir.join( FOLDER ).join( Uuid::random().to_string() ) };
		private_folder( &held.folder )?;
		File::create( held.folder.join( ALL ) )?;
		Ok( held )
	}

	/// Holds these, and nothing else any more. It says whether all of them were there.
	pub fn only<'a>(
		&self ,
		data_dir: &Path ,
		all: impl IntoIterator<Item = &'a What> ,
	) -> Result<bool> {
		let mut names = HashSet::new();
		for what in all {
			let ( Some( from ) , Some( name ) ) = ( what.path( data_dir ) , name_of( what ) ) else {
				continue;
			};
			let to = self.folder.join( &name );
			match link( &from , &to ) {
				Err( error ) if error.kind() == io::ErrorKind::NotFound => {
					// Whoever deletes one gives it its second name first.
					if !to.exists() {
						return Ok( false );
					}
				}
				linked => linked? ,
			}
			names.insert( OsString::from( name ) );
		}
		fs::remove_file( self.folder.join( ALL ) )?;
		for entry in fs::read_dir( &self.folder )? {
			let entry = entry?;
			if !names.contains( &entry.file_name() ) {
				fs::remove_file( entry.path() )?;
			}
		}
		Ok( true )
	}

	/// Where one of them is.
	pub fn path( &self , what: &What ) -> Option<PathBuf> {
		name_of( what ).map( |name| self.folder.join( name ) ).filter( |path| path.exists() )
	}
}

impl Drop for Held {
	fn drop( &mut self ) {
		// What stays goes at the next start.
		let _ = fs::remove_dir_all( &self.folder );
	}
}

fn name_of( what: &What ) -> Option<String> {
	Some( match what {
		What::File { instance , id } => format!( "file {instance} {id}" ) ,
		What::Version( id ) => format!( "version {id}" ) ,
		What::Site( id ) => format!( "site {id}" ) ,
		_ => return None ,
	})
}

fn link( from: &Path , to: &Path ) -> io::Result<()> {
	match fs::hard_link( from , to ) {
		Err( error ) if error.kind() == io::ErrorKind::AlreadyExists => Ok( () ) ,
		linked => linked ,
	}
}

/// Deletes one of these files from its place, after no record names it any more. Whoever reads the
/// databases right now can still get it.
///
/// # Errors
///
/// Those of the disk. It is none if the file is not there.
pub( crate ) fn delete( data_dir: &Path , what: &What ) -> io::Result<()> {
	let Some( path ) = what.path( data_dir ) else { return Ok( () ) };
	let users = match fs::read_dir( data_dir.join( FOLDER ) ) {
		Err( error ) if error.kind() == io::ErrorKind::NotFound => None ,
		users => Some( users? ) ,
	};
	for user in users.into_iter().flatten() {
		let folder = user?.path();
		if !folder.join( ALL ).exists() {
			continue;
		}
		match name_of( what ).map( |name| link( &path , &folder.join( name ) ) ) {
			// It is deleted already, or whoever wanted it is done.
			Some( Err( error ) ) if error.kind() != io::ErrorKind::NotFound => return Err( error ) ,
			_ => {}
		}
	}
	match fs::remove_file( path ) {
		Err( error ) if error.kind() != io::ErrorKind::NotFound => Err( error ) ,
		_ => Ok( () ) ,
	}
}

/// Removes what a stop has left.
pub( super ) fn forget( data_dir: &Path ) -> io::Result<()> {
	match fs::remove_dir_all( data_dir.join( FOLDER ) ) {
		Err( error ) if error.kind() != io::ErrorKind::NotFound => Err( error ) ,
		_ => Ok( () ) ,
	}
}
