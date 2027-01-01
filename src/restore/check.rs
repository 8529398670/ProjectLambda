//! Looks at everything that was put back, as nobody would before it is needed.

use std::collections::HashMap;
use std::fs::File;
use std::io::{ self , Read as _ };
use std::path::Path;

use anyhow::{ Context as _ , Result };

use super::has_instance;
use crate::attached;
use crate::backup::{ self , What };
use crate::carry::went::Ways;
use crate::docs::check::{ Signers , check_all };
use crate::encryption::{ HostKeys , Key , Sum , Uuid };
use crate::lists;
use crate::owner::{ self , ListKeys };
use crate::people::{ self , People , Settings };
use crate::sites;
use crate::store::Database;

/// What there is, and what is wrong with it.
#[ derive( Clone , Debug , Default , PartialEq , Eq ) ]
pub struct Checked {
	pub records: u64 ,
	pub docs: u64 ,
	pub copies: u64 ,
	pub notes: u64 ,
	pub files: u64 ,
	pub versions: u64 ,
	/// The files of public sites.
	pub sites: u64 ,
	pub lists: u64 ,
	/// What could not be checked, because the host does not know how it should be.
	pub unknown: u64 ,
	pub wrong: Vec<String> ,
}

/// Opens every record, every doc and every file that the host can open, and checks everything
/// that is signed. It changes nothing.
///
/// # Errors
///
/// If it cannot look at all. What is wrong is in the answer.
pub fn try_data( data_dir: &Path , secret: Key ) -> Result<Checked> {
	let keys = HostKeys::new( secret );
	let mut found = Checked::default();
	let host = Database::open_host( data_dir , &keys )?;
	found.count( "host.db" , &host )?;
	let ( owners , signers , sums , ways ) = host.view( |tx| {
		let ( lists , problem ) = match owner::check_lists( tx ) {
			Ok( lists ) => ( lists , None ) ,
			Err( error ) => ( ListKeys::new() , Some( error ) ) ,
		};
		let signers = people::signers(
			tx ,
			&lists ,
			|account| people::person_of( tx , account ) ,
			|problem| found.wrong.push( problem ) ,
		)?;
		let ways = Ways::read( tx )?;
		let of_owner = lists.get( &owner::Whose::Owner ).map_or( &[] as &[ _ ] , Vec::as_slice );
		match ways.check( of_owner , &signers ) {
			Ok( unknown ) => found.unknown += unknown ,
			Err( error ) => found.wrong.push( format!( "{error:#}" ) ) ,
		}
		Ok( ( problem , signers , backup::sums( tx )? , ways ) )
	})?;
	found.wrong.extend( owners.map( |error| format!( "{error:#}" ) ) );
	for ( what , hash ) in sums.iter().filter( |( what , _ )| matches!( what , What::Version( _ ) ) ) {
		let path = what.path( data_dir ).context( "a version is a file" )?;
		if path.exists() {
			found.versions += 1;
			found.compare( &path , Some( hash ) )?;
		}
	}
	for ( name , is_whole ) in host.view( |tx| sites::check_all( tx , data_dir ) )? {
		found.sites += 1;
		if !is_whole {
			found.wrong.push( format!( "the file {name} of a public site is missing or damaged" ) );
		}
	}
	let settings = Settings {
		address: String::new() ,
		data_dir: data_dir.to_owned() ,
		link_lasts: std::time::Duration::ZERO ,
		signing_in: Default::default() ,
		invite_lasts: std::time::Duration::from_secs( 7 * 24 * 60 * 60 ) ,
		links: Default::default() ,
		limits: Default::default() ,
		has_backups: false ,
		pack: None ,
	};
	let people = People::open( settings , host , keys )?;
	let of_owner = |account| {
		let whose = people.database().view( |tx| people::person_of( tx , account ) )?;
		Ok( whose == owner::Whose::Owner )
	};
	for instance in people.instances() {
		if !has_instance( data_dir , instance.id ) {
			found.wrong.push( format!( "the instance {} has no database" , instance.id ) );
		}
		found.instance( data_dir , &instance , ( &signers , &ways ) , &sums )?;
		let lists = instance
			.database
			.view( |tx| lists::check_all( tx , instance.id , &signers , of_owner ) )?;
		found.lists += lists.lists;
		found.unknown += lists.unknown;
		found.wrong.extend( lists.wrong );
	}
	Ok( found )
}

impl Checked {
	fn count( &mut self , name: &str , database: &Database ) -> Result<()> {
		let mut wrong = Vec::new();
		self.records += database.check_all( |bucket , place| {
			let place: String = place.iter().map( |byte| format!( "{byte:02x}" ) ).collect();
			wrong.push( format!( "{name}: {} {place} does not open" , bucket.name() ) );
		})?;
		self.wrong.extend( wrong );
		Ok( () )
	}

	fn instance(
		&mut self ,
		data_dir: &Path ,
		instance: &crate::people::Instance ,
		( signers , ways ): ( &Signers , &Ways ) ,
		sums: &HashMap<What , String> ,
	) -> Result<()> {
		self.count( &format!( "instance {}" , instance.id ) , &instance.database )?;
		let docs = instance.database.view( |tx| check_all( tx , instance , signers , ways ) )?;
		self.docs += docs.docs;
		self.copies += docs.copies;
		self.notes += docs.notes;
		self.unknown += docs.unknown;
		self.wrong.extend( docs.wrong );
		// A record that does not open was found above.
		let files: Vec<( Uuid , Uuid , bool )> =
			instance.database.view( attached::all_of ).unwrap_or_default();
		for ( id , _ , is_done ) in files {
			if is_done {
				let what = What::File { instance: instance.id , id };
				self.files += 1;
				self.compare( &what.path( data_dir ).context( "it is a file" )? , sums.get( &what ) )?;
			}
		}
		Ok( () )
	}

	fn compare( &mut self , path: &Path , hash: Option<&String> ) -> Result<()> {
		let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
		let mut file = match File::open( path ) {
			Err( error ) if error.kind() == io::ErrorKind::NotFound => {
				self.wrong.push( format!( "the file {name} is missing" ) );
				return Ok( () );
			}
			file => file? ,
		};
		let Some( hash ) = hash else {
			self.unknown += 1;
			return Ok( () );
		};
		let ( mut sum , mut bytes ) = ( Sum::default() , vec![ 0; 256 * 1024 ] );
		loop {
			let read = file.read( &mut bytes )?;
			if read == 0 {
				break;
			}
			sum.add( &bytes[ ..read ] );
		}
		if sum.end().1 != *hash {
			self.wrong.push( format!( "the file {name} was changed" ) );
		}
		Ok( () )
	}
}
