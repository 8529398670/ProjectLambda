//! What a backup cannot know: who may no longer get in since then, and what was deleted for good.

use std::collections::{ BTreeMap , HashSet };
use std::fs::File;
use std::io::{ BufReader , Read };
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{ Context as _ , Result , ensure };
use jiff::Timestamp;
use serde::Deserialize;
use serde_json::Value;

use super::open::Opened;
use super::{ names_in , read_record };
use crate::backup::early::Kind;
use crate::backup::keys::Saved;
use crate::backup::{ ACCESS , Sent , What , last_access };
use crate::disk::Space;
use crate::docs::{ self , Docs , Lost };
use crate::encryption::{ HostKeys , SealedKind , Uuid , open_record };
use crate::jobs;
use crate::owner;
use crate::people::start_over::sort_after_restore;
use crate::people::{ self , People };
use crate::runner::ProcessRunner;
use crate::store::{
	ACCOUNT_KEYS , ACCOUNT_PUBLIC , ACCOUNTS , APP_KEYS , Bucket , Database , HOST_FILE , IMAGES , LINKS ,
	SESSIONS ,
};
use crate::wire::Limits;

/// What the first part of a file about access says.
#[ derive( Deserialize ) ]
struct About {
	number: u64 ,
	at: Timestamp ,
	gone: Vec<Gone> ,
}

#[ derive( Clone , Copy , Debug , Deserialize ) ]
pub struct Gone {
	instance: Uuid ,
	collection: Uuid ,
	kind: Kind ,
	id: Uuid ,
}

/// The records of an access file, open, by their bucket.
type Records = BTreeMap<&'static str , Vec<( Vec<u8> , Value )>>;

/// Everything from later than the backup.
pub struct Access {
	/// The records of the last file, open, by their bucket.
	records: Option<Records> ,
	/// With the number and the time of the file that says it.
	pub gone: Vec<( Gone , u64 , Timestamp )> ,
	/// The files themselves, by their names.
	pub files: Vec<( String , Sent )> ,
	/// What is not there or does not open.
	pub missing: Vec<String> ,
}

/// Reads the files that came after the backup.
pub fn read( from: &Path , keys: &[ Saved ] , folder: &Path , own: &HostKeys ) -> Result<Access> {
	let last = Database::open_host( folder , own )?.view( last_access )?;
	let mut found =
		Access { records: None , gone: Vec::new() , files: Vec::new() , missing: Vec::new() };
	let mut next = last + 1;
	for name in names_in( &from.join( "access" ) )? {
		let Some( number ) = name.parse().ok().filter( |number| *number > last ) else { continue };
		for missing in next..number {
			found.missing.push( format!( "access/{missing:012}: it is missing" ) );
		}
		next = number + 1;
		let name = format!( "access/{name}" );
		match open( &from.join( &name ) , keys , number ) {
			Ok( ( about , records , ( size , md5 ) ) ) => {
				found.records = Some( records );
				found.gone.extend( about.gone.into_iter().map( |one| ( one , number , about.at ) ) );
				let what = What::Access( number );
				// Which key it is sealed to matters only to whoever sends it again.
				let ( hash , key ) = ( String::new() , None );
				let sent = Sent { what , at: about.at , is_there: true , size , md5 , hash , key };
				found.files.push( ( name , sent ) );
			}
			Err( error ) => found.missing.push( format!( "{name}: {error:#}" ) ) ,
		}
	}
	Ok( found )
}

type Read1 = ( About , Records , ( u64 , String ) );

fn open( path: &Path , keys: &[ Saved ] , number: u64 ) -> Result<Read1> {
	let ( opened , own ) = Opened::new( BufReader::new( File::open( path )? ) , SealedKind::Access , keys )?;
	// They are sealed with the secret that the host had then.
	let secret = HostKeys::new( keys[ own ].secret.clone() ).records;
	let mut tar = tar::Archive::new( opened );
	let ( mut about , mut records ) = ( None::<About> , BTreeMap::new() );
	for bucket in ACCESS {
		records.insert( bucket.name() , Vec::new() );
	}
	for entry in tar.entries()? {
		let mut entry = entry?;
		if entry.path()?.to_str() == Some( HOST_FILE ) {
			while let Some( ( bucket , place , value ) ) = read_record( &mut entry )? {
				let own = records.get_mut( &*bucket ).context( "it has something else" )?;
				let raw = open_record( &secret , &bucket , &place , &value )?;
				own.push( ( place , serde_json::from_slice( &raw )? ) );
			}
		} else {
			let mut text = Vec::new();
			entry.read_to_end( &mut text )?;
			about = Some( serde_json::from_slice( &text )? );
		}
	}
	let mut opened = tar.into_inner();
	std::io::copy( &mut opened , &mut std::io::sink() )?;
	let about = about.context( "it does not say what it is" )?;
	ensure!( about.number == number , "it is number {}" , about.number );
	Ok( ( about , records , opened.sent() ) )
}

/// Brings what was put back up to date, ends everything that ran, and says how much was deleted.
pub fn apply( folder: &Path , keys: &HostKeys , access: &Access , at: Timestamp ) -> Result<usize> {
	let host = Database::open_host( folder , keys )?;
	if let Some( records ) = &access.records {
		take_records( &host , records )?;
	}
	host.update( |tx| {
		for bucket in [ SESSIONS , LINKS , APP_KEYS , IMAGES ] {
			tx.delete_all( bucket , &[] )?;
		}
		sort_after_restore( tx )
	} )?;
	let settings = people::Settings {
		address: String::new() ,
		data_dir: folder.to_owned() ,
		link_lasts: Duration::ZERO ,
		has_backups: false ,
		pack: None ,
	};
	let people = Arc::new( People::open( settings , host , keys.clone() )? );
	let settings = docs::Settings {
		data_dir: folder.to_owned() ,
		space: Space::new( folder , u64::MAX , Arc::new( ProcessRunner::default() ) ) ,
		limits: Limits { doc: 0 , call: 0 , batch: 0 , piece: 0 } ,
		time: docs::LONGEST ,
	};
	let docs = Docs::new( settings , Arc::clone( &people ) );
	let mut count = 0;
	for instance in people.instances() {
		jobs::end_all( &instance.database , at )?;
		let own = access.gone.iter().filter( |( gone , .. )| gone.instance == instance.id );
		let own: Vec<_> = own
			.map( |( gone , number , at )| {
				let Gone { kind , collection , id , .. } = *gone;
				Lost { kind , collection , id , at: *at , number: *number }
			} )
			.collect();
		count += docs.lose( &instance , &own )?;
	}
	docs.sort_for_owner()?;
	Ok( count )
}

fn take_records( host: &Database , records: &Records ) -> Result<()> {
	host.update( |tx| {
		let own: HashSet<_> = tx.places( ACCOUNTS , &[] , None , usize::MAX )?.into_iter().collect();
		// An account that came later has no instance here, and neither docs nor a person.
		let is_known = |bucket: Bucket , place: &[ u8 ]| match bucket {
			ACCOUNTS => own.contains( place ) ,
			ACCOUNT_KEYS | ACCOUNT_PUBLIC => owner::read_place( place )
				.is_ok_and( |( account , _ )| own.contains( account.as_bytes() ) ) ,
			_ => true ,
		};
		for bucket in ACCESS {
			tx.delete_all( bucket , &[] )?;
			for ( place , value ) in &records[ bucket.name() ] {
				if is_known( bucket , place ) {
					tx.put( bucket , place , value )?;
				}
			}
		}
		Ok( () )
	} )
}
