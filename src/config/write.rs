//! Changes the host's own `config.yaml` while it runs. The file is written in place, because a
//! container has it mounted by itself, and another file under that name would not be seen there.

use std::fs::{ self , File , OpenOptions };
use std::io::{ self , Write as _ };
use std::os::unix::fs::MetadataExt as _;
use std::path::{ Path , PathBuf };
use std::sync::{ Mutex , PoisonError };

use anyhow::{ Context as _ , Result , bail };

use super::edit::{ self , New };
use super::parse;
use crate::disk::write_over;
use crate::log;

/// The new text is here until the file has all of it.
const PENDING: &str = "config.yaml.new";

/// Lets one change happen at a time.
static ONE: Mutex<()> = Mutex::new( () );

fn pending( data_dir: &Path ) -> PathBuf {
	data_dir.join( PENDING )
}

/// Finishes a change that a stop of the host has cut short. It has to run before the settings
/// are read.
///
/// # Errors
///
/// Those of the disk.
pub fn finish( file: &Path , data_dir: &Path ) -> Result<()> {
	let saved = pending( data_dir );
	let text = match fs::read( &saved ) {
		Err( error ) if error.kind() == io::ErrorKind::NotFound => return Ok( () ) ,
		other => other.with_context( || saved.display().to_string() )? ,
	};
	let shown = file.display();
	let now = fs::read( file ).with_context( || shown.to_string() )?;
	// One that is whole was repaired since then, or the change never began. A longer one can still
	// have the end of the old text.
	let is_whole = str::from_utf8( &now ).is_ok_and( |now| parse( now , file ).problems.is_empty() );
	if is_whole && !now.starts_with( &text ) {
		log!( "[config] left out a change of {shown} that was cut short" );
	} else {
		overwrite( file , &text ).with_context( || shown.to_string() )?;
		log!( "[config] finished a change of {shown}" );
	}
	fs::remove_file( &saved )?;
	Ok( () )
}

fn overwrite( file: &Path , text: &[ u8 ] ) -> io::Result<()> {
	let mut file = OpenOptions::new().write( true ).open( file )?;
	file.write_all( text )?;
	file.set_len( text.len() as u64 )?;
	file.sync_all()
}

/// Changes one setting and leaves the rest of the text as it is. Nothing at all is changed if
/// the result would not be good settings.
///
/// # Errors
///
/// With a reason for the owner.
pub fn change( file: &Path , data_dir: &Path , path: &[ &str ] , new: Option<&New> ) -> Result<()> {
	change_all( file , data_dir , &[ ( path , new ) ] )
}

/// Whether another file was put under the name since the host started. Then it cannot change
/// what is there.
#[ must_use ]
pub fn is_replaced( file: &Path ) -> bool {
	File::open( file ).and_then( |file| file.metadata() ).is_ok_and( |about| about.nlink() == 0 )
}

/// Changes some settings at once, or none.
///
/// # Errors
///
/// As `change`.
pub fn change_all( file: &Path , data_dir: &Path , changes: &[ ( &[ &str ] , Option<&New> ) ] ) -> Result<()> {
	let _one = ONE.lock().unwrap_or_else( PoisonError::into_inner );
	let shown = file.display();
	// An editor often puts a new file under the name. A container still has the old one then,
	// which has no name any more.
	if is_replaced( file ) {
		bail!(
			"{shown} was replaced on the machine after the host started, so the host cannot change it. \
			 Run docker/run.sh and try again. Nothing was changed"
		);
	}
	let text = fs::read_to_string( file ).with_context( || shown.to_string() )?;
	let mut changed = text;
	for ( path , new ) in changes {
		changed = edit::change( &changed , path , *new )
			.map_err( |problem| anyhow::anyhow!( "{shown}: {problem}. Nothing was changed" ) )?;
	}
	if let Some( problem ) = parse( &changed , file ).problems.first() {
		bail!( "{problem}. Nothing was changed" );
	}
	// If this user may not write it, that has to be known before anything is saved.
	OpenOptions::new().write( true ).open( file ).with_context( || {
		format!( "the host may not change {shown}. Run docker/run.sh and try again" )
	} )?;
	write_over( &pending( data_dir ) , changed.as_bytes() )?;
	overwrite( file , changed.as_bytes() )?;
	fs::remove_file( pending( data_dir ) )?;
	Ok( () )
}

#[ cfg( test ) ]
mod tests {
	use tempfile::TempDir;

	use super::*;

	const TEXT: &str = "# mine\naddress: https://lambda.example.com # the one\n";

	#[ test ]
	fn the_file_stays_the_same_one() {
		let folder = TempDir::new().unwrap();
		let ( file , data ) = ( folder.path().join( "config.yaml" ) , folder.path() );
		fs::write( &file , TEXT ).unwrap();
		let before = fs::metadata( &file ).unwrap().ino();
		let new = New::Map( vec![ ( "folder".to_owned() , New::Text( "./tools".to_owned() ) ) ] );
		change( &file , data , &[ "repos" , "tools" ] , Some( &new ) ).unwrap();
		let text = fs::read_to_string( &file ).unwrap();
		assert!( text.starts_with( TEXT ) && text.contains( "./tools" ) , "{text}" );
		assert_eq!( fs::metadata( &file ).unwrap().ino() , before );
		assert!( !pending( data ).exists() );
		// What would be wrong is not written.
		let error = change( &file , data , &[ "address" ] , Some( &New::Text( "nowhere".to_owned() ) ) );
		assert!( error.unwrap_err().to_string().contains( "Nothing was changed" ) );
		assert_eq!( fs::read_to_string( &file ).unwrap() , text );
		change( &file , data , &[ "repos" , "tools" ] , None ).unwrap();
		assert!( !fs::read_to_string( &file ).unwrap().contains( "tools" ) );
	}

	#[ test ]
	fn a_change_that_was_cut_short() {
		let folder = TempDir::new().unwrap();
		let ( file , data ) = ( folder.path().join( "config.yaml" ) , folder.path() );
		finish( &file , data ).unwrap();
		fs::write( &file , "addr" ).unwrap();
		fs::write( pending( data ) , TEXT ).unwrap();
		finish( &file , data ).unwrap();
		assert_eq!( fs::read_to_string( &file ).unwrap() , TEXT );
		assert!( !pending( data ).exists() );
		// Someone has repaired the file by hand before the host started again.
		let own = "address: https://other.example.com\n";
		fs::write( &file , own ).unwrap();
		fs::write( pending( data ) , TEXT ).unwrap();
		finish( &file , data ).unwrap();
		assert_eq!( fs::read_to_string( &file ).unwrap() , own );
		assert!( !pending( data ).exists() );
		// The new text is shorter, and the end of the old one was still there.
		fs::write( &file , format!( "{TEXT}# old\n" ) ).unwrap();
		fs::write( pending( data ) , TEXT ).unwrap();
		finish( &file , data ).unwrap();
		assert_eq!( fs::read_to_string( &file ).unwrap() , TEXT );
	}
}
