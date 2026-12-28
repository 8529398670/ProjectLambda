//! Gives the host another `secret.key`. Every database is written anew beside the old one, under
//! the new key. Only when all of them are there and were read again do they take the places of
//! the old ones. Before that nothing was changed, and after that only names change, so it can
//! end at any moment and be started again.
//!
//! Docs and files keep their own keys. What changes is what these are wrapped with.

use std::fs::{ self , File };
use std::io;
use std::os::unix::fs::{ MetadataExt as _ , chown };
use std::path::{ Path , PathBuf };

use anyhow::{ Context as _ , Result , ensure };
use jiff::Timestamp;

use crate::activity::{ self , By };
use crate::alerts;
use crate::backup::{ LOCAL , keys };
use crate::config::Settings;
use crate::disk::{ sync_folder , write_new , write_over };
use crate::docs;
use crate::encryption::{ HostKeys , Key };
use crate::people;
use crate::store::{
	APP_KEYS , Bucket , Database , HOST_FILE , LINKS , MARKER , NOTICES_WAITING , PUSH_DEVICES ,
	REMOVED_DEVICES , SESSIONS , instance_dir , smaller ,
};

/// Where the new key waits, beside the old one.
fn waiting( secret_file: &Path ) -> PathBuf {
	secret_file.with_extension( "key.next" )
}

/// Where each database is.
fn databases( data_dir: &Path ) -> Result<Vec<PathBuf>> {
	let mut found = vec![ data_dir.join( HOST_FILE ) , data_dir.join( "logs.db" ) ];
	let folder = data_dir.join( "instances" );
	if folder.exists() {
		for entry in fs::read_dir( folder )? {
			found.push( entry?.path().join( "instance.db" ) );
		}
	}
	Ok( found )
}

/// Does all of it, or what an earlier run has left to do, and gives the fingerprint of the host's
/// new public key. The host must not be running.
///
/// # Errors
///
/// If something in the data does not open, or the disk is full. Then it can be started again, and
/// a host that was not changed yet can also be started as it is.
pub fn run( settings: &Settings ) -> Result<String> {
	run_with( settings , &mut |_| Ok( () ) )
}

/// `step` hears where it is, so that a test can end it there.
pub( crate ) fn run_with(
	settings: &Settings ,
	step: &mut dyn FnMut( &str ) -> Result<()> ,
) -> Result<String> {
	let ( data_dir , secret_file ) = ( &settings.data_dir , &settings.secret_file );
	let next = waiting( secret_file );
	if !data_dir.join( MARKER ).exists() {
		let old = read_key( secret_file )?;
		if !next.exists() {
			write_new( &next , format!( "{}\n" , Key::random().to_hex() ).as_bytes() )?;
			own_as( secret_file , &next )?;
		}
		step( "key" )?;
		write_all( settings , &HostKeys::new( old ) , &HostKeys::new( read_key( &next )? ) , step )?;
		write_over( &data_dir.join( MARKER ) , b"" )?;
		step( "marked" )?;
	}

	// From here on it can only go forward.
	for path in databases( data_dir )? {
		let new = smaller( &path );
		if new.exists() {
			fs::rename( &new , &path ).with_context( || path.display().to_string() )?;
			sync_folder( &path )?;
			step( "renamed" )?;
		}
	}
	if next.exists() {
		if secret_file.exists() {
			fs::rename( secret_file , old_name( secret_file )? )?;
			step( "old key" )?;
		}
		fs::rename( &next , secret_file )?;
		sync_folder( secret_file )?;
		step( "new key" )?;
	}
	// Only the old key opens the copy from before the last update, and someone may have it.
	match fs::remove_dir_all( data_dir.join( LOCAL ) ) {
		Err( error ) if error.kind() != io::ErrorKind::NotFound => return Err( error.into() ) ,
		_ => {}
	}
	fs::remove_file( data_dir.join( MARKER ) )?;
	sync_folder( &data_dir.join( MARKER ) )?;
	Ok( HostKeys::new( read_key( secret_file )? ).connections.public().fingerprint() )
}

fn read_key( path: &Path ) -> Result<Key> {
	let text = fs::read_to_string( path ).with_context( || path.display().to_string() )?;
	Key::from_hex( text.trim() ).with_context( || format!( "{} is no key" , path.display() ) )
}

/// The old key stays under the day on which it ended, because older backups need it.
fn old_name( secret_file: &Path ) -> Result<PathBuf> {
	let day = Timestamp::now().strftime( "%Y-%m-%d" ).to_string();
	for number in 1..1000 {
		let end = if number == 1 { String::new() } else { format!( "-{number}" ) };
		let path = secret_file.with_extension( format!( "key.until-{day}{end}" ) );
		if !path.exists() {
			return Ok( path );
		}
	}
	anyhow::bail!( "there are too many old keys beside {}" , secret_file.display() )
}

fn write_all(
	settings: &Settings ,
	old: &HostKeys ,
	new: &HostKeys ,
	step: &mut dyn FnMut( &str ) -> Result<()> ,
) -> Result<()> {
	let data_dir = &settings.data_dir;
	let ( from , to ) = ( Database::open_host( data_dir , old )? , Database::beside_host( data_dir , new )? );
	let stays = |bucket: Bucket , _: &[ u8 ]| {
		#[ cfg( feature = "portal" ) ]
		if bucket == crate::store::PORTAL {
			return false;
		}
		// Browsers show only what is signed with the key that they were given.
		![ SESSIONS , REMOVED_DEVICES , LINKS , APP_KEYS , PUSH_DEVICES , NOTICES_WAITING ]
			.contains( &bucket )
	};
	from.view( |own| {
		own.write_anew( &to , stays , |tx| {
			// The saved keys have the old secret, so the owner has to save them again.
			keys::end( tx )?;
			let now = Timestamp::now();
			activity::note( tx , now , By::Machine , "new_secret_key" , "" )?;
			alerts::leave( tx , &settings.alerts , "new_secret_key" , "" , now )
		})
	})?;
	check( &to )?;
	step( "host.db" )?;

	let ( logs , new_logs ) =
		( Database::open_logs( data_dir , old )? , Database::beside_logs( data_dir , new )? );
	logs.view( |own| own.write_anew( &new_logs , |_ , _| true , |_| Ok( () ) ) )?;
	check( &new_logs )?;
	step( "logs.db" )?;

	let known = from.view( people::instance_ids )?;
	for id in &known {
		let ( old , new ) = ( old.instance( *id ) , new.instance( *id ) );
		let from = Database::open_instance( data_dir , *id , &old )?;
		let to = Database::beside_instance( data_dir , *id , &new )?;
		from.view( |tx| docs::reseal( tx , &to , *id , &old , &new ) )?;
		check( &to )?;
		step( "instance.db" )?;
	}
	drop( ( from , to , logs , new_logs ) );
	for path in databases( data_dir )? {
		let new = smaller( &path );
		if new.exists() {
			own_as( &path , &new )?;
			File::open( &new )?.sync_all()?;
			sync_folder( &new )?;
		}
	}
	for id in &known {
		let new = smaller( &instance_dir( data_dir , *id ).join( "instance.db" ) );
		ensure!( new.exists() , "{} was not written" , new.display() );
	}
	Ok( () )
}

fn check( database: &Database ) -> Result<()> {
	let mut wrong = 0_u64;
	database.check_all( |_ , _| wrong += 1 )?;
	ensure!( wrong == 0 , "{wrong} records could not be read again, so nothing was changed" );
	Ok( () )
}

/// It can be root who does all this, and the host is not.
fn own_as( path: &Path , new: &Path ) -> io::Result<()> {
	let ( as_it_was , own ) = ( fs::metadata( path )? , fs::metadata( new )? );
	fs::set_permissions( new , as_it_was.permissions() )?;
	if ( own.uid() , own.gid() ) != ( as_it_was.uid() , as_it_was.gid() ) {
		chown( new , Some( as_it_was.uid() ) , Some( as_it_was.gid() ) )?;
	}
	Ok( () )
}
