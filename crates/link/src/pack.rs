//! Makes a tar file from a folder, in the form that the runner takes for a disk.

use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;

use tar::{ Builder , EntryType , Header };

/// Packs a folder. Files keep only their contents and whether they can be run, and
/// links and everything else that is no file or folder are left out.
///
/// # Errors
///
/// A file cannot be read.
pub fn pack( folder: &Path ) -> io::Result<Vec<u8>> {
	let mut tar = Builder::new( Vec::new() );
	add( &mut tar , folder , Path::new( "" ) )?;
	tar.into_inner()
}

fn add( tar: &mut Builder<Vec<u8>> , folder: &Path , inside: &Path ) -> io::Result<()> {
	let mut names = fs::read_dir( folder )?
		.map( |entry| entry.map( |entry| entry.file_name() ) )
		.collect::<io::Result<Vec<_>>>()?;
	names.sort();
	for name in names {
		let ( path , inside ) = ( folder.join( &name ) , inside.join( &name ) );
		let about = fs::symlink_metadata( &path )?;
		let mut header = Header::new_gnu();
		if about.is_dir() {
			header.set_entry_type( EntryType::Directory );
			header.set_mode( 0o755 );
			header.set_size( 0 );
			tar.append_data( &mut header , &inside , io::empty() )?;
			add( tar , &path , &inside )?;
		} else if about.is_file() {
			let bytes = fs::read( &path )?;
			let runs = about.permissions().mode() & 0o111 != 0;
			header.set_mode( if runs { 0o755 } else { 0o644 } );
			header.set_size( bytes.len() as u64 );
			tar.append_data( &mut header , &inside , &bytes[ .. ] )?;
		}
	}
	Ok( () )
}

/// Packs files that are in memory: the path of each, whether it can be run, and what is in it.
/// They have to be sorted by their paths.
///
/// # Errors
///
/// A path is too long.
pub fn pack_files<'a>(
	files: impl Iterator<Item = ( &'a str , bool , &'a [ u8 ] )> ,
) -> io::Result<Vec<u8>> {
	let mut tar = Builder::new( Vec::new() );
	let mut folders = BTreeSet::new();
	for ( path , runs , bytes ) in files {
		for ( at , _ ) in path.match_indices( '/' ) {
			if folders.insert( &path[ ..at ] ) {
				let mut header = Header::new_gnu();
				header.set_entry_type( EntryType::Directory );
				header.set_mode( 0o755 );
				header.set_size( 0 );
				tar.append_data( &mut header , &path[ ..at ] , io::empty() )?;
			}
		}
		let mut header = Header::new_gnu();
		header.set_mode( if runs { 0o755 } else { 0o644 } );
		header.set_size( bytes.len() as u64 );
		tar.append_data( &mut header , path , bytes )?;
	}
	tar.into_inner()
}

#[ cfg( test ) ]
mod tests {
	use std::io::Read as _;
	use std::os::unix::fs::symlink;

	use super::*;

	#[ test ]
	fn a_folder_is_packed() {
		let folder = tempfile::tempdir().unwrap();
		let at = |name: &str| folder.path().join( name );
		fs::create_dir( at( "data" ) ).unwrap();
		fs::write( at( "data/a.txt" ) , "hello" ).unwrap();
		fs::write( at( "main" ) , "#!/bin/sh" ).unwrap();
		fs::set_permissions( at( "main" ) , fs::Permissions::from_mode( 0o700 ) ).unwrap();
		symlink( "/etc/passwd" , at( "out" ) ).unwrap();
		let bytes = pack( folder.path() ).unwrap();
		let mut found = Vec::new();
		for entry in tar::Archive::new( &bytes[ .. ] ).entries().unwrap() {
			let mut entry = entry.unwrap();
			let mut text = String::new();
			entry.read_to_string( &mut text ).unwrap();
			let name = entry.path().unwrap().display().to_string();
			found.push( ( name , entry.header().mode().unwrap() , text ) );
		}
		let wanted =
			[ ( "data" , 0o755 , "" ) , ( "data/a.txt" , 0o644 , "hello" ) , ( "main" , 0o755 , "#!/bin/sh" ) ];
		let files: [ ( &str , bool , &[ u8 ] ); 2 ] =
			[ ( "data/a.txt" , false , b"hello" ) , ( "main" , true , b"#!/bin/sh" ) ];
		assert_eq!( pack_files( files.into_iter() ).unwrap() , bytes );
		assert_eq!(
			found ,
			wanted.map( |( name , mode , text )| ( name.to_owned() , mode , text.to_owned() ) )
		);
	}
}
