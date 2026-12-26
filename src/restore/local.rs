//! Takes the data back to the copy that `Backups::local` made before an update. The attached files,
//! the versions and the repos are still in the data folder, so only the records and the settings of
//! apps, instances and collections change. The host must not be running.

use std::fs::{ self , File };
use std::io;
use std::path::{ Path , PathBuf };

use anyhow::{ Context as _ , Result , ensure };
use jiff::Timestamp;

use super::access::{ self , Access };
use super::open::Opened;
use super::{ Taken , choose , forget_files , names_in };
use crate::attached;
use crate::backup::{ self , REPLACED , What };
use crate::disk::sync_folder;
use crate::encryption::{ HostKeys , Key , SealedKind , Uuid };
use crate::store::{ Database , HOST_FILE , MAKING , MOVING , is_in_use , private_folder };

/// What was put back.
#[ derive( Debug ) ]
pub struct Local {
	/// The moment of the copy. There is none if an earlier run had made everything ready, and this
	/// one only moved it.
	pub at: Option<Timestamp> ,
	/// Whether the data that was there could still say who is signed in.
	pub stays_signed_in: bool ,
}

/// Puts the copy in the place of what is there. It can break off at any time and be started again.
///
/// # Errors
///
/// If there is no copy or it does not open. Then nothing was changed.
pub fn local( data_dir: &Path , secret: Key ) -> Result<Local> {
	ensure!( !is_in_use( data_dir ) , "the host is running. Stop it first" );
	let ( folder , copies ) = ( data_dir.join( MAKING ) , data_dir.join( backup::LOCAL ) );
	if folder.join( MOVING ).exists() {
		take_the_place( &folder , data_dir , &copies.join( REPLACED ) )?;
		return Ok( Local { at: None , stays_signed_in: false } );
	}
	let keys = HostKeys::new( secret );
	let name = choose( &copies , None )?;
	if folder.exists() {
		fs::remove_dir_all( &folder )?;
	}
	private_folder( &folder )?;
	let at = make( &folder , &copies.join( &name ) , &keys ).with_context( || name )?;
	// What is damaged may not open. Then nobody can tell who was put out since the copy.
	let access = Access::from_here( data_dir , &keys );
	let stays_signed_in = access.is_ok();
	let access = access.unwrap_or_default();
	let lost = missing_files( data_dir , &folder , &keys )?;
	forget_files( &folder , &keys , &lost.iter().collect::<Vec<_>>() )?;
	access::apply( &folder , &keys , &access , at )?;
	backup::came_back( &folder , &keys , at , access.last )?;
	File::create( folder.join( MOVING ) )?.sync_all()?;
	sync_folder( &folder.join( MOVING ) )?;
	take_the_place( &folder , data_dir , &copies.join( REPLACED ) )?;
	Ok( Local { at: Some( at ) , stays_signed_in } )
}

/// Builds all of it in a folder of its own.
fn make( folder: &Path , copy: &Path , keys: &HostKeys ) -> Result<Timestamp> {
	let from = io::BufReader::new( File::open( copy )? );
	let opened = Opened::with_key( from , SealedKind::Nightly , &keys.local_copies() )?;
	let mut tar = tar::Archive::new( opened );
	let mut taken = Taken { folder: folder.to_owned() , keys: keys.clone() , list: None };
	for entry in tar.entries()? {
		taken.take( entry? )?;
	}
	// What comes after the last entry is a part of the file too.
	io::copy( &mut tar.into_inner() , &mut io::sink() )?;
	let list = taken.list.context( "it has no list" )?;
	for name in list.records.keys() {
		ensure!( folder.join( name ).exists() , "{name} is not in it" );
	}
	Ok( list.at )
}

/// The attached files that the copy knows and that were deleted since.
fn missing_files( data_dir: &Path , folder: &Path , keys: &HostKeys ) -> Result<Vec<What>> {
	let mut lost = Vec::new();
	for name in names_in( &folder.join( "instances" ) )? {
		let instance: Uuid =
			name.parse().ok().with_context( || format!( "{name} is no instance" ) )?;
		let database = Database::open_instance( folder , instance , &keys.instance( instance ) )?;
		for ( id , _ , is_done ) in database.view( attached::all_of )? {
			let what = What::File { instance , id };
			if is_done && !what.path( data_dir ).is_some_and( |path| path.exists() ) {
				lost.push( what );
			}
		}
	}
	Ok( lost )
}

/// Moves everything that is ready to where it belongs, and what was there out of the way. Each step
/// is done by a new name, so the next run goes on where this one ended.
fn take_the_place( folder: &Path , data_dir: &Path , replaced: &Path ) -> Result<()> {
	let mut ready = Vec::new();
	for name in names_in( &folder.join( "instances" ) )? {
		let instance = Path::new( "instances" ).join( name );
		for part in names_in( &folder.join( &instance ) )? {
			ready.push( instance.join( part ) );
		}
	}
	if folder.join( "apps" ).exists() {
		ready.push( "apps".into() );
	}
	// As long as this one is not in its place, the host cannot start with a part of it.
	ready.push( HOST_FILE.into() );
	let ready: Vec<PathBuf> = ready.into_iter().filter( |one| folder.join( one ).exists() ).collect();
	for one in ready {
		let ( to , old ) = ( data_dir.join( &one ) , replaced.join( &one ) );
		if to.exists() {
			private_folder( old.parent().context( "it has no folder" )? )?;
			if old.is_dir() {
				fs::remove_dir_all( &old )?;
			}
			fs::rename( &to , &old )?;
		}
		private_folder( to.parent().context( "it has no folder" )? )?;
		fs::rename( folder.join( &one ) , &to ).with_context( || to.display().to_string() )?;
		sync_folder( &to )?;
	}
	Ok( fs::remove_dir_all( folder )? )
}
