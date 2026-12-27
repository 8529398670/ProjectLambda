//! Takes a part of a backup and makes an export of it, which the owner then imports. It runs where
//! the saved keys are, because the live host cannot open its own backups.

use std::fs::{ self , OpenOptions };
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::Path;
use std::sync::Arc;

use anyhow::{ Context as _ , Result };

use super::{ Order , restore };
use crate::apps::Apps;
use crate::backup::keys::Saved;
use crate::encryption::{ FileSealer , HostKeys , SealedKind };
use crate::export::{ Export , Wanted , check_phrase };
use crate::people::{ self , People };
use crate::pieces::Pieces;
use crate::store::{ Database , private_folder };

/// What to take out of a backup, and where to.
pub struct Part<'a> {
	pub from: &'a Path ,
	pub keys: &'a [ Saved ] ,
	pub day: Option<&'a str> ,
	pub without_missing: bool ,
	pub wanted: &'a Wanted ,
	pub phrase: &'a str ,
	pub to: &'a Path ,
}

/// Removes what is open, however this ends.
struct Room<'a>( &'a Path );

impl Drop for Room<'_> {
	fn drop( &mut self ) {
		if let Err( error ) = fs::remove_dir_all( self.0 ) {
			crate::log!( "[error] {} could not be deleted: {error}" , self.0.display() );
		}
	}
}

/// Puts the backup back into `folder`, which must not be there, exports the part, and removes the
/// rest.
///
/// # Errors
///
/// If the backup does not open or does not have it, or there is something at `to`.
pub fn take_part( part: &Part<'_> , folder: &Path , out: &mut dyn Write ) -> Result<u64> {
	check_phrase( part.phrase )?;
	let mut file = OpenOptions::new()
		.write( true )
		.create_new( true )
		.mode( 0o600 )
		.open( part.to )
		.with_context( || part.to.display().to_string() )?;
	let made = write( part , folder , &mut file , out );
	if made.is_err() {
		fs::remove_file( part.to )?;
	}
	made
}

fn write( part: &Part<'_> , folder: &Path , file: &mut fs::File , out: &mut dyn Write ) -> Result<u64> {
	fs::create_dir( folder ).with_context( || folder.display().to_string() )?;
	let _room = Room( folder );
	private_folder( folder )?;
	let order = Order {
		from: part.from ,
		keys: part.keys ,
		config_file: &folder.join( "config/config.yaml" ) ,
		data_dir: Some( folder.join( "data" ) ) ,
		day: part.day ,
		without_missing: part.without_missing ,
		with_deleted: true ,
	};
	let restored = restore( &order , out )?;
	for missing in &restored.missing {
		writeln!( out , "Left out: {missing}" )?;
	}
	let data_dir = restored.data_dir;
	let keys = HostKeys::new( part.keys[ restored.key ].secret.clone() );
	let host = Database::open_host( &data_dir , &keys )?;
	let pieces = Arc::new( Pieces::open( &data_dir , &host )? );
	let settings = people::Settings {
		address: String::new() ,
		data_dir: data_dir.clone() ,
		link_lasts: std::time::Duration::ZERO ,
		signing_in: Default::default() ,
		invite_lasts: std::time::Duration::from_secs( 7 * 24 * 60 * 60 ) ,
		links: Default::default() ,
		limits: Default::default() ,
		has_backups: false ,
		pack: None ,
	};
	let people = Arc::new( People::open( settings , host , keys )? );
	let apps = Apps::open( &data_dir , Arc::clone( &people ) , pieces )?;
	let export = Export::gather( &people , &apps , &data_dir , part.wanted , &folder.join( "export" ) )?;
	let sealer = FileSealer::with_passphrase( part.phrase , export.about.id , SealedKind::Export );
	export.write( sealer , file )?;
	file.sync_all()?;
	Ok( export.size() )
}
