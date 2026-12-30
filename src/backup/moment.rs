//! Everything as it was at one moment, and how that becomes one file: a tar file with the records
//! of each database, the settings, and a list of what else belongs to it.

use std::collections::{ BTreeMap , HashSet };
use std::fs;
use std::io::{ self , Write };
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{ Context as _ , Result };
use jiff::Timestamp;
use serde::{ Deserialize , Serialize };

use super::{ Sent , What };
use crate::attached;
use crate::collections;
use crate::encryption::Uuid;
use crate::people::Instance;
use crate::sites;
use crate::store::{
	Bucket , COPIES , COPY_BODY , DOC_BODY , DOC_CHANGES , DOC_IDS , DOC_INDEX , DOC_META , Database ,
	FILES , FILES_OF_DOC , HOST_FILE , LIST_CHANGES , LOST , OPEN_LINK_KEYS , OPEN_LINKS , RETRY_KEYS ,
	RETRY_TIMES , Snapshot , TO_DELETE , Tx , VERSIONS , at_one_moment ,
};

/// How long the databases may be too busy before it is tried again later.
const LONGEST_WAIT: Duration = Duration::from_secs( 5 );

/// The parts of a tar file have this size.
const BLOCK: u64 = 512;

/// The list, as the first thing in the file.
pub const LIST: &str = "list.json";

/// What the list says.
#[ derive( Debug , Serialize , Deserialize ) ]
pub struct List {
	pub backup: Uuid ,
	pub at: Timestamp ,
	/// The host that made it.
	pub commit: String ,
	/// How many records each bucket of each database has.
	pub records: BTreeMap<String , BTreeMap<String , u64>> ,
	/// What else belongs to it, by its name in the place of the backups.
	pub files: BTreeMap<String , Sent> ,
}

/// One database at that moment.
pub( crate ) struct Part {
	/// Its name in the file.
	name: String ,
	snapshot: Snapshot ,
	left_out: LeftOut ,
	size: u64 ,
	records: BTreeMap<String , u64> ,
}

pub struct Moment {
	pub backup: Uuid ,
	pub at: Timestamp ,
	parts: Vec<Part> ,
	/// Every `config.yaml`, by its name in the file.
	texts: Vec<( String , Vec<u8> )> ,
	/// What it needs besides.
	pub needs: Vec<What> ,
}

/// What of an instance is not in a backup.
#[ derive( Default ) ]
pub struct LeftOut {
	/// Collections whose docs do not matter.
	throwaway: HashSet<Uuid> ,
	/// Their files, and those of which a part is still missing.
	files: HashSet<Uuid> ,
}

impl LeftOut {
	fn has( &self , bucket: Bucket , place: &[ u8 ] ) -> bool {
		let is_in = |all: &HashSet<Uuid> , id: Option<&[ u8 ]>| {
			id.and_then( |id| Uuid::from_slice( id ).ok() ).is_some_and( |id| all.contains( &id ) )
		};
		match bucket {
			// A link that was stopped since must not come back.
			RETRY_KEYS | RETRY_TIMES | OPEN_LINKS | OPEN_LINK_KEYS => true ,
			FILES => is_in( &self.files , place.get( ..16 ) ) ,
			FILES_OF_DOC => is_in( &self.files , place.get( 32.. ) ) ,
			DOC_META | DOC_BODY | DOC_IDS | DOC_INDEX | DOC_CHANGES | COPIES | COPY_BODY
			| TO_DELETE => is_in( &self.throwaway , place.get( ..16 ) ) ,
			LIST_CHANGES | LOST => is_in( &self.throwaway , place.get( 16..32 ) ) ,
			_ => false ,
		}
	}
}

/// Reads every `config.yaml` of the data folder, and that of the host.
fn read_texts( data_dir: &Path , config_file: &Path ) -> Result<Vec<( String , Vec<u8> )>> {
	let mut texts = vec![ ( "config/config.yaml".to_owned() , fs::read( config_file )? ) ];
	let mut take = |name: String| -> Result<()> {
		match fs::read( data_dir.join( &name ) ) {
			Ok( text ) => texts.push( ( name , text ) ) ,
			// A folder can be there before its file, or be what is left of something deleted.
			Err( error ) if error.kind() == io::ErrorKind::NotFound => {}
			Err( error ) => return Err( error ).context( name ) ,
		}
		Ok( () )
	};
	for app in names_in( &data_dir.join( "apps" ) )? {
		take( format!( "apps/{app}/config.yaml" ) )?;
	}
	for instance in names_in( &data_dir.join( "instances" ) )? {
		take( format!( "instances/{instance}/config.yaml" ) )?;
		let collections = format!( "instances/{instance}/collections" );
		for collection in names_in( &data_dir.join( &collections ) )? {
			take( format!( "{collections}/{collection}/config.yaml" ) )?;
		}
	}
	Ok( texts )
}

/// What a folder has, in order. One that is not there has nothing.
fn names_in( folder: &Path ) -> Result<Vec<String>> {
	let entries = match fs::read_dir( folder ) {
		Err( error ) if error.kind() == io::ErrorKind::NotFound => return Ok( Vec::new() ) ,
		entries => entries.with_context( || folder.display().to_string() )? ,
	};
	let mut names = Vec::new();
	for entry in entries {
		names.extend( entry?.file_name().into_string().ok() );
	}
	names.sort();
	Ok( names )
}

/// The attached files of an instance that belong in a backup, and what does not.
fn look_at_files(
	tx: &Tx ,
	instance: Uuid ,
	texts: &[ ( String , Vec<u8> ) ] ,
) -> Result<( Vec<What> , LeftOut )> {
	let prefix = format!( "instances/{instance}/collections/" );
	let mut left_out = LeftOut::default();
	for ( name , text ) in texts {
		let id = name.strip_prefix( &prefix ).and_then( |rest| rest.split( '/' ).next()?.parse().ok() );
		if let Some( id ) = id
			&& let Ok( ( _ , keep , _ ) ) = collections::check( &String::from_utf8_lossy( text ) )
			&& keep.is_throwaway
		{
			left_out.throwaway.insert( id );
		}
	}
	let mut files = Vec::new();
	for ( id , collection , is_done ) in attached::all_of( tx )? {
		if is_done && !left_out.throwaway.contains( &collection ) {
			files.push( What::File { instance , id } );
		} else {
			left_out.files.insert( id );
		}
	}
	Ok( ( files , left_out ) )
}

fn versions( tx: &Tx , data_dir: &Path ) -> Result<Vec<What>> {
	let mut found = HashSet::new();
	for ( place , _ ) in tx.all::<serde_json::Value>( VERSIONS )? {
		let id = Uuid::from_slice( &place[ 16.. ] )?;
		if What::Version( id ).path( data_dir ).is_some_and( |path| path.exists() ) {
			found.insert( id );
		}
	}
	Ok( found.into_iter().map( What::Version ).collect() )
}

/// The files of public sites. One that is lost stops no backup: the restore says what is missing.
fn of_sites( tx: &Tx , data_dir: &Path ) -> Result<Vec<What>> {
	let all = sites::all_kept( tx )?.into_iter().map( What::Site );
	Ok( all.filter( |what| what.path( data_dir ).is_some_and( |path| path.exists() ) ).collect() )
}

/// What a backup of now would need besides the databases.
pub fn needs_now(
	data_dir: &Path ,
	config_file: &Path ,
	host: &Database ,
	instances: &[ Arc<Instance> ] ,
) -> Result<Vec<What>> {
	let texts = read_texts( data_dir , config_file )?;
	let mut needs = host.view( |tx| versions( tx , data_dir ) )?;
	needs.extend( host.view( |tx| of_sites( tx , data_dir ) )? );
	needs.extend( repos( data_dir )? );
	for instance in instances {
		needs.extend( instance.database.view( |tx| look_at_files( tx , instance.id , &texts ) )?.0 );
	}
	Ok( needs )
}

fn repos( data_dir: &Path ) -> Result<Vec<What>> {
	let all = crate::repos::histories( data_dir )?.into_iter();
	Ok( all.map( |( name , commits )| What::Repo { name , commits } ).collect() )
}

/// The name of a backup of this moment.
pub( crate ) fn name_at( at: Timestamp ) -> String {
	format!( "nightly/{}" , at.strftime( "%Y-%m-%dT%H%M%SZ" ) )
}

impl Moment {
	/// Reads all databases at one moment. There is nothing if they are too busy for that now, or a
	/// new version is being checked, which leaves things in the test instance for a while.
	pub fn take(
		data_dir: &Path ,
		config_file: &Path ,
		host: &Database ,
		instances: &[ Arc<Instance> ] ,
		now: impl Fn() -> Timestamp ,
	) -> Result<Option<Self>> {
		for instance in instances.iter().filter( |one| one.is_test ) {
			if instance.database.is_remembered()? {
				return Ok( None );
			}
		}
		let databases: Vec<_> =
			std::iter::once( host ).chain( instances.iter().map( |one| &one.database ) ).collect();
		let taken = at_one_moment( &databases , LONGEST_WAIT , || {
			Ok( ( now() , read_texts( data_dir , config_file )? ) )
		})?;
		let Some( ( snapshots , ( at , texts ) ) ) = taken else { return Ok( None ) };
		let mut snapshots = snapshots.into_iter();
		let own = snapshots.next().context( "the host has a database" )?;
		let mut needs = versions( own.tx() , data_dir )?;
		needs.extend( of_sites( own.tx() , data_dir )? );
		needs.extend( repos( data_dir )? );
		let mut parts = vec![ Part::new( HOST_FILE.to_owned() , own , LeftOut::default() )? ];
		for ( instance , snapshot ) in instances.iter().zip( snapshots ) {
			let ( files , left_out ) = look_at_files( snapshot.tx() , instance.id , &texts )?;
			needs.extend( files );
			let name = format!( "instances/{}/instance.db" , instance.id );
			parts.push( Part::new( name , snapshot , left_out )? );
		}
		Ok( Some( Self { backup: Uuid::random() , at , parts , texts , needs } ) )
	}

	/// The list of what belongs to it. `files` has everything that it needs.
	#[ must_use ]
	pub fn list( &self , files: BTreeMap<String , Sent> ) -> Vec<u8> {
		let records = self.parts.iter().map( |part| ( part.name.clone() , part.records.clone() ) );
		let list = List {
			backup: self.backup ,
			at: self.at ,
			commit: crate::COMMIT.to_owned() ,
			records: records.collect() ,
			files ,
		};
		serde_json::to_vec( &list ).expect( "a list is JSON" )
	}

	/// Its name at the place of the backups.
	#[ must_use ]
	pub fn name( &self ) -> String {
		name_at( self.at )
	}

	/// How large `write` makes it.
	#[ must_use ]
	pub fn size( &self , list: &[ u8 ] ) -> u64 {
		let texts = self.texts.iter().map( |( _ , text )| text.len() as u64 );
		tar_size( texts.chain( self.parts.iter().map( |part| part.size ) ).chain( [ list.len() as u64 ] ) )
	}

	/// # Errors
	///
	/// Those of `out`, and those of the disk.
	pub fn write( &self , list: &[ u8 ] , out: &mut dyn Write ) -> Result<()> {
		entry( out , LIST , list.len() as u64 , |out| Ok( out.write_all( list )? ) )?;
		for ( name , text ) in &self.texts {
			entry( out , name , text.len() as u64 , |out| Ok( out.write_all( text )? ) )?;
		}
		for part in &self.parts {
			entry( out , &part.name , part.size , |out| {
				part.each( |record| Ok( out.write_all( record )? ) )
			})?;
		}
		end( out )
	}
}

/// How large a tar file is that has files of these sizes.
pub fn tar_size( sizes: impl Iterator<Item = u64> ) -> u64 {
	sizes.map( |size| BLOCK + size.next_multiple_of( BLOCK ) ).sum::<u64>() + 2 * BLOCK
}

impl Part {
	/// All of a database as it is now.
	pub fn whole( database: &Database ) -> Result<Self> {
		let taken = at_one_moment( &[ database ] , LONGEST_WAIT , || Ok( () ) )?;
		let ( mut snapshots , () ) = taken.context( "a database is too busy" )?;
		let snapshot = snapshots.pop().context( "a database has a moment" )?;
		Self::new( String::new() , snapshot , LeftOut::default() )
	}

	pub fn size( &self ) -> u64 {
		self.size
	}

	fn new( name: String , snapshot: Snapshot , left_out: LeftOut ) -> Result<Self> {
		let mut part = Self { name , snapshot , left_out , size: 0 , records: BTreeMap::new() };
		let ( mut size , mut records ) = ( 0 , BTreeMap::new() );
		for bucket in part.snapshot.buckets() {
			let mut count = 0;
			part.snapshot.each( *bucket , |place , value| {
				if !part.left_out.has( *bucket , place ) {
					size += record_size( *bucket , place , value );
					count += 1;
				}
				Ok( () )
			})?;
			records.insert( bucket.name().to_owned() , count );
		}
		( part.size , part.records ) = ( size , records );
		Ok( part )
	}

	/// Goes through its records, each as `write_record` makes it.
	pub fn each( &self , mut work: impl FnMut( &[ u8 ] ) -> Result<()> ) -> Result<()> {
		let mut record = Vec::new();
		for bucket in self.snapshot.buckets() {
			self.snapshot.each( *bucket , |place , value| {
				if self.left_out.has( *bucket , place ) {
					return Ok( () );
				}
				record.clear();
				write_record( &mut record , *bucket , place , value );
				work( &record )
			})?;
		}
		Ok( () )
	}
}

/// One record: the lengths of the bucket's name, the place and the value, and then these three.
/// The value is sealed as it is in the database.
pub fn write_record( out: &mut Vec<u8> , bucket: Bucket , place: &[ u8 ] , value: &[ u8 ] ) {
	let name = bucket.name().as_bytes();
	for part in [ name , place , value ] {
		out.extend_from_slice( &( part.len() as u64 ).to_be_bytes() );
	}
	for part in [ name , place , value ] {
		out.extend_from_slice( part );
	}
}

fn record_size( bucket: Bucket , place: &[ u8 ] , value: &[ u8 ] ) -> u64 {
	( 3 * size_of::<u64>() + bucket.name().len() + place.len() + value.len() ) as u64
}

/// Writes one file of a tar file. `work` has to write exactly `size` bytes.
pub fn entry(
	out: &mut dyn Write ,
	name: &str ,
	size: u64 ,
	work: impl FnOnce( &mut dyn Write ) -> Result<()> ,
) -> Result<()> {
	let mut header = tar::Header::new_ustar();
	header.set_path( name )?;
	header.set_size( size );
	header.set_mode( 0o600 );
	header.set_cksum();
	out.write_all( header.as_bytes() )?;
	work( out )?;
	let rest = size.next_multiple_of( BLOCK ) - size;
	Ok( out.write_all( &[ 0; BLOCK as usize ][ ..rest as usize ] )? )
}

pub fn end( out: &mut dyn Write ) -> Result<()> {
	Ok( out.write_all( &[ 0; 2 * BLOCK as usize ] )? )
}
