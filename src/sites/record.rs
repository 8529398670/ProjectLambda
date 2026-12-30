//! What the database has of public sites.

use std::collections::{ BTreeMap , BTreeSet };

use anyhow::{ Context as _ , Result };
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use jiff::Timestamp;
use serde::{ Deserialize , Serialize };

use crate::encryption::{ FileKey , Uuid , hash_text };
use crate::store::{
	SITE_CHANGES , SITE_FILES , SITE_MANIFESTS , SITE_UPDATES , SITE_VERSIONS , SITES , Tx , WriteTx ,
};

/// A site, as the file of its app describes it and as the owner allows it.
#[ derive( Clone , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
pub struct Public {
	pub address: String ,
	pub instance: Uuid ,
	/// The lambdas that may publish there.
	pub published_by: BTreeSet<Uuid> ,
	/// Other sites that its pages can load things from.
	#[ serde( default ) ]
	pub allowed_hosts: BTreeSet<String> ,
	/// Other sites that can show its pages inside their own.
	#[ serde( default ) ]
	pub framed_by: BTreeSet<String> ,
}

impl Public {
	/// Stands for all of it, so that the owner allows what the screen showed.
	pub fn sum( &self ) -> String {
		hash_text( &serde_json::to_string( self ).unwrap_or_default() )
	}

	/// Its name without `https://` and a port, as the site server knows it.
	pub fn host( &self ) -> &str {
		let name = self.address.split( "://" ).last().unwrap_or_default();
		name.split( ':' ).next().unwrap_or_default()
	}
}

/// A site of an app.
#[ derive( Clone , Debug ) ]
pub( crate ) struct OfApp {
	pub app: Uuid ,
	pub app_name: String ,
	pub name: String ,
	pub in_file: Public ,
	/// The one that counts.
	pub allowed: Option<Public> ,
}

impl OfApp {
	pub fn place( &self ) -> Vec<u8> {
		place_of( self.app , &self.name )
	}
}

pub fn place_of( app: Uuid , name: &str ) -> Vec<u8> {
	[ app.as_bytes() , name.as_bytes() ].concat()
}

/// What there is of a site from its first update on.
#[ derive( Clone , Debug , Serialize , Deserialize ) ]
pub struct Site {
	pub id: Uuid ,
	/// The number of the version that everybody sees.
	#[ serde( default ) ]
	pub live: Option<u64> ,
	/// The number of the newest one.
	#[ serde( default ) ]
	pub newest: u64 ,
	/// Why an update did not go live at its time.
	#[ serde( default , skip_serializing_if = "Option::is_none" ) ]
	pub problem: Option<String> ,
}

/// One version that is kept.
#[ derive( Clone , Debug , Serialize , Deserialize ) ]
pub struct Version {
	pub made: Timestamp ,
	/// The full name of the lambda, or nothing if somebody went back to an older one.
	#[ serde( default , skip_serializing_if = "Option::is_none" ) ]
	pub lambda: Option<String> ,
	/// The number that it is the same as.
	#[ serde( default , skip_serializing_if = "Option::is_none" ) ]
	pub same_as: Option<u64> ,
	pub files: u64 ,
	/// How many files, parts and redirects it changed.
	pub changed: u64 ,
}

/// A file of a site.
#[ derive( Clone , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
pub struct Entry {
	pub hash: String ,
	pub size: u64 ,
	/// Where parts go: from, to and the name.
	#[ serde( default , skip_serializing_if = "Vec::is_empty" ) ]
	pub marks: Vec<( u64 , u64 , String )> ,
	#[ serde( default , skip_serializing_if = "std::ops::Not::not" ) ]
	pub unlisted: bool ,
}

/// All that a version has.
#[ derive( Clone , Debug , Default , PartialEq , Eq , Serialize , Deserialize ) ]
pub struct Manifest {
	pub files: BTreeMap<String , Entry> ,
	#[ serde( default ) ]
	pub parts: BTreeMap<String , ( String , u64 )> ,
	#[ serde( default ) ]
	pub redirects: BTreeMap<String , String> ,
}

impl Manifest {
	/// The hashes of everything in it.
	pub fn hashes( &self ) -> impl Iterator<Item = &String> {
		let parts = self.parts.values().map( |( hash , _ )| hash );
		self.files.values().map( |entry| &entry.hash ).chain( parts )
	}

	/// How many bytes a visitor could load.
	pub fn size( &self ) -> u64 {
		let parts = self.parts.values().map( |( _ , size )| size );
		self.files.values().map( |entry| &entry.size ).chain( parts ).sum()
	}

	pub fn take( &mut self , change: ( What , Change ) ) {
		let ( what , change ) = change;
		match ( what , change ) {
			( What::Path( path ) , Change::File( entry ) ) => {
				self.redirects.remove( &path );
				self.files.insert( path , entry );
			}
			( What::Path( path ) , Change::Redirect( to ) ) => {
				self.files.remove( &path );
				self.redirects.insert( path , to );
			}
			( What::Path( path ) , _ ) => {
				self.files.remove( &path );
				self.redirects.remove( &path );
			}
			( What::Part( name ) , Change::Part( hash , size ) ) => {
				self.parts.insert( name , ( hash , size ) );
			}
			( What::Part( name ) , _ ) => {
				self.parts.remove( &name );
			}
		}
	}

	/// A part that a page wants and that is not there, with the page.
	pub fn missing( &self ) -> Option<( &str , &str )> {
		let all = self.files.iter().flat_map( |( path , entry )| {
			entry.marks.iter().map( move |( _ , _ , name )| ( path.as_str() , name.as_str() ) )
		});
		let mut all = all;
		all.find( |( _ , name )| !self.parts.contains_key( *name ) )
	}
}

/// An update that is not live yet.
#[ derive( Clone , Debug , Serialize , Deserialize ) ]
pub struct Update {
	pub site: Uuid ,
	pub app: Uuid ,
	pub name: String ,
	/// The full name of the lambda that began it.
	pub lambda: String ,
	/// Its ID.
	#[ serde( default , skip_serializing_if = "Option::is_none" ) ]
	pub by: Option<Uuid> ,
	/// When something was put in last.
	pub touched: Timestamp ,
	/// When it goes live, if it is finished.
	#[ serde( default , skip_serializing_if = "Option::is_none" ) ]
	pub at: Option<Timestamp> ,
	/// Those that wait and go once this one is finished.
	#[ serde( default , skip_serializing_if = "Vec::is_empty" ) ]
	pub replaces: Vec<Uuid> ,
}

/// What an update changes.
#[ derive( Clone , Debug , PartialEq , Eq , PartialOrd , Ord ) ]
pub enum What {
	Path( String ) ,
	Part( String ) ,
}

impl What {
	pub fn place( &self , update: Uuid ) -> Vec<u8> {
		let ( kind , name ) = match self {
			Self::Path( path ) => ( b"f" , path ) ,
			Self::Part( name ) => ( b"p" , name ) ,
		};
		[ update.as_bytes() , &kind[ .. ] , name.as_bytes() ].concat()
	}

	fn read( place: &[ u8 ] ) -> Result<Self> {
		let name = String::from_utf8( place.get( 17.. ).context( "a change of a site" )?.to_vec() )?;
		Ok( if place[ 16 ] == b'p' { Self::Part( name ) } else { Self::Path( name ) } )
	}

	pub fn name( &self ) -> &str {
		match self {
			Self::Path( name ) | Self::Part( name ) => name ,
		}
	}
}

#[ derive( Clone , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
#[ serde( rename_all = "lowercase" ) ]
pub enum Change {
	File( Entry ) ,
	Part( String , u64 ) ,
	Redirect( String ) ,
	Gone ,
}

impl Change {
	fn hash( &self ) -> Option<&String> {
		match self {
			Self::File( Entry { hash , .. } ) | Self::Part( hash , _ ) => Some( hash ) ,
			_ => None ,
		}
	}
}

/// A file that the host keeps, sealed with a key of its own.
#[ derive( Clone , Debug , Serialize , Deserialize ) ]
pub struct Kept {
	key: String ,
	pub size: u64 ,
}

impl Kept {
	pub fn new( key: &FileKey , size: u64 ) -> Self {
		Self { key: key.reveal() , size }
	}

	pub fn key( &self ) -> Result<FileKey> {
		FileKey::read( URL_SAFE_NO_PAD.decode( &self.key )? ).context( "the key of a file of a site" )
	}
}

fn version_place( site: Uuid , number: u64 ) -> Vec<u8> {
	[ site.as_bytes() , &number.to_be_bytes() ].concat()
}

fn file_place( site: Uuid , hash: &str ) -> Vec<u8> {
	[ site.as_bytes() , hash.as_bytes() ].concat()
}

pub fn site_at( tx: &Tx , place: &[ u8 ] ) -> Result<Option<Site>> {
	tx.get( SITES , place )
}

pub fn versions( tx: &Tx , site: Uuid ) -> Result<Vec<( u64 , Version )>> {
	let found = tx.list::<Version>( SITE_VERSIONS , site.as_bytes() , None , usize::MAX )?;
	let read = |( place , version ): ( Vec<u8> , Version )| {
		Ok( ( u64::from_be_bytes( place[ 16.. ].try_into()? ) , version ) )
	};
	found.into_iter().map( read ).collect()
}

pub fn manifest( tx: &Tx , site: Uuid , number: u64 ) -> Result<Option<Manifest>> {
	tx.get( SITE_MANIFESTS , &version_place( site , number ) )
}

/// What everybody sees.
pub fn live( tx: &Tx , site: &Site ) -> Result<Manifest> {
	let Some( number ) = site.live else { return Ok( Manifest::default() ) };
	manifest( tx , site.id , number )?.context( "the live version of a site is gone" )
}

pub fn put_version(
	tx: &WriteTx ,
	site: Uuid ,
	number: u64 ,
	( version , manifest ): ( &Version , &Manifest ) ,
) -> Result<()> {
	tx.put( SITE_VERSIONS , &version_place( site , number ) , version )?;
	tx.put( SITE_MANIFESTS , &version_place( site , number ) , manifest )
}

pub fn drop_version( tx: &WriteTx , site: Uuid , number: u64 ) -> Result<()> {
	tx.delete( SITE_VERSIONS , &version_place( site , number ) )?;
	tx.delete( SITE_MANIFESTS , &version_place( site , number ) )
}

pub fn update_at( tx: &Tx , id: Uuid ) -> Result<Option<Update>> {
	tx.get( SITE_UPDATES , id.as_bytes() )
}

pub fn updates( tx: &Tx ) -> Result<Vec<( Uuid , Update )>> {
	let all = tx.all::<Update>( SITE_UPDATES )?.into_iter();
	all.map( |( place , update )| Ok( ( Uuid::from_slice( &place )? , update ) ) ).collect()
}

pub fn changes( tx: &Tx , update: Uuid ) -> Result<Vec<( What , Change )>> {
	let found = tx.list::<Change>( SITE_CHANGES , update.as_bytes() , None , usize::MAX )?;
	found.into_iter().map( |( place , change )| Ok( ( What::read( &place )? , change ) ) ).collect()
}

/// What an update changes, without how.
pub fn changed( tx: &Tx , update: Uuid ) -> Result<BTreeSet<What>> {
	let places = tx.places( SITE_CHANGES , update.as_bytes() , None , usize::MAX )?;
	places.iter().map( |place| What::read( place ) ).collect()
}

pub fn has_change( tx: &Tx , update: Uuid , what: &What ) -> Result<bool> {
	Ok( tx.get::<Change>( SITE_CHANGES , &what.place( update ) )?.is_some() )
}

pub fn drop_update( tx: &WriteTx , id: Uuid ) -> Result<()> {
	tx.delete_all( SITE_CHANGES , id.as_bytes() )?;
	tx.delete( SITE_UPDATES , id.as_bytes() )
}

pub fn kept( tx: &Tx , site: Uuid , hash: &str ) -> Result<Option<Kept>> {
	tx.get( SITE_FILES , &file_place( site , hash ) )
}

pub fn keep( tx: &WriteTx , site: Uuid , hash: &str , file: &Kept ) -> Result<()> {
	tx.put( SITE_FILES , &file_place( site , hash ) , file )
}

/// How many bytes are kept for a site.
pub fn used( tx: &Tx , site: Uuid ) -> Result<u64> {
	let found = tx.list::<Kept>( SITE_FILES , site.as_bytes() , None , usize::MAX )?;
	Ok( found.iter().map( |( _ , kept )| kept.size ).sum() )
}

/// Every file that is kept, by its name on the disk.
pub fn all_files( tx: &Tx ) -> Result<Vec<Kept>> {
	Ok( tx.all::<Kept>( SITE_FILES )?.into_iter().map( |( _ , kept )| kept ).collect() )
}

/// The names of all files that are kept, by which they are on the disk.
pub fn all_kept( tx: &Tx ) -> Result<Vec<Uuid>> {
	let all = tx.all::<Kept>( SITE_FILES )?.into_iter();
	all.map( |( _ , kept )| Ok( kept.key()?.id() ) ).collect()
}

/// The updates that did not go live at their time: the app, the name of the site and why.
pub( crate ) fn problems( tx: &Tx ) -> Result<Vec<( Uuid , String , String )>> {
	let mut found = Vec::new();
	for ( place , site ) in tx.all::<Site>( SITES )? {
		if let Some( problem ) = site.problem {
			let name = String::from_utf8( place[ 16.. ].to_vec() )?;
			found.push( ( Uuid::from_slice( &place[ ..16 ] )? , name , problem ) );
		}
	}
	Ok( found )
}

/// Forgets the files that no version and no update of the site has any more.
pub fn forget_unused( tx: &WriteTx , site: Uuid ) -> Result<()> {
	let mut used = BTreeSet::new();
	for ( number , _ ) in versions( tx , site )? {
		let manifest = manifest( tx , site , number )?.unwrap_or_default();
		used.extend( manifest.hashes().cloned() );
	}
	for ( id , _ ) in updates( tx )?.into_iter().filter( |( _ , one )| one.site == site ) {
		used.extend( changes( tx , id )?.iter().filter_map( |( _ , change )| change.hash().cloned() ) );
	}
	for place in tx.places( SITE_FILES , site.as_bytes() , None , usize::MAX )? {
		if !used.contains( std::str::from_utf8( &place[ 16.. ] )? ) {
			tx.delete( SITE_FILES , &place )?;
		}
	}
	Ok( () )
}

/// What a restore has to know of a site: what everybody saw, what only its older versions had, and the
/// updates that waited for their time. A path is there by the start of its hash, because a site can
/// have many.
#[ derive( Clone , Debug , Default , PartialEq , Eq , Serialize , Deserialize ) ]
pub( crate ) struct Shown {
	live: BTreeSet<String> ,
	#[ serde( default , skip_serializing_if = "BTreeSet::is_empty" ) ]
	older: BTreeSet<String> ,
	#[ serde( default , skip_serializing_if = "BTreeSet::is_empty" ) ]
	waiting: BTreeSet<Uuid> ,
}

/// A page that a redirect took the place of is gone, so the two have different marks.
fn mark_of_file( path: &str ) -> String {
	short_hash( &format!( "f {path}" ) )
}

fn mark_of_redirect( path: &str ) -> String {
	short_hash( &format!( "r {path}" ) )
}

fn short_hash( text: &str ) -> String {
	hash_text( text ).chars().take( 12 ).collect()
}

/// That of every site, by its ID.
pub( crate ) fn shown( tx: &Tx ) -> Result<BTreeMap<Uuid , Shown>> {
	let mut found = BTreeMap::new();
	for ( _ , site ) in tx.all::<Site>( SITES )? {
		let marks = |manifest: Manifest| -> BTreeSet<String> {
			manifest
				.files
				.keys()
				.map( |path| mark_of_file( path ) )
				.chain( manifest.redirects.keys().map( |path| mark_of_redirect( path ) ) )
				.collect()
		};
		let mut one = Shown { live: marks( live( tx , &site )? ) , ..Shown::default() };
		for ( number , _ ) in versions( tx , site.id )? {
			let all = marks( manifest( tx , site.id , number )?.unwrap_or_default() );
			one.older.extend( all.difference( &one.live ).cloned() );
		}
		found.insert( site.id , one );
	}
	for ( id , update ) in updates( tx )?.into_iter().filter( |( _ , one )| one.at.is_some() ) {
		if let Some( one ) = found.get_mut( &update.site ) {
			one.waiting.insert( id );
		}
	}
	Ok( found )
}

/// Takes off every site what it did not show any more, and out of its older versions what they did not
/// have any more. An update that did not wait any more does not go live. It says how many paths and
/// updates that were. What a page says is as it was in the backup.
pub( crate ) fn take_down_others(
	tx: &WriteTx ,
	shown: &BTreeMap<Uuid , Shown> ,
	now: Timestamp ,
) -> Result<usize> {
	let none = Shown::default();
	let mut ended = 0;
	for ( id , update ) in updates( tx )?.into_iter().filter( |( _ , one )| one.at.is_some() ) {
		if !shown.get( &update.site ).unwrap_or( &none ).waiting.contains( &id ) {
			drop_update( tx , id )?;
			ended += 1;
		}
	}
	for ( place , mut site ) in tx.all::<Site>( SITES )? {
		let was = shown.get( &site.id ).unwrap_or( &none );
		let mut left = live( tx , &site )?;
		let before = left.files.len() + left.redirects.len();
		left.files.retain( |path , _| was.live.contains( &mark_of_file( path ) ) );
		left.redirects.retain( |path , _| was.live.contains( &mark_of_redirect( path ) ) );
		let gone = before - left.files.len() - left.redirects.len();
		for ( number , version ) in versions( tx , site.id )? {
			let mut old = manifest( tx , site.id , number )?.unwrap_or_default();
			let before = old.files.len() + old.redirects.len();
			let stood = |mark: &String| was.live.contains( mark ) || was.older.contains( mark );
			old.files.retain( |path , _| stood( &mark_of_file( path ) ) );
			old.redirects.retain( |path , _| stood( &mark_of_redirect( path ) ) );
			if old.files.len() + old.redirects.len() < before {
				let version = Version { files: old.files.len() as u64 , ..version };
				put_version( tx , site.id , number , ( &version , &old ) )?;
			}
		}
		if gone > 0 {
			site.newest += 1;
			let version = Version {
				made: now ,
				lambda: None ,
				same_as: None ,
				files: left.files.len() as u64 ,
				changed: gone as u64 ,
			};
			put_version( tx , site.id , site.newest , ( &version , &left ) )?;
			site.live = Some( site.newest );
			tx.put( SITES , &place , &site )?;
			ended += gone;
		}
		forget_unused( tx , site.id )?;
	}
	Ok( ended )
}

/// Forgets every site of an app that is gone for good. Their files go with the next look.
pub( crate ) fn forget_app( tx: &WriteTx , app: Uuid ) -> Result<()> {
	for ( id , _ ) in updates( tx )?.into_iter().filter( |( _ , one )| one.app == app ) {
		drop_update( tx , id )?;
	}
	for ( place , site ) in tx.list::<Site>( SITES , app.as_bytes() , None , usize::MAX )? {
		for bucket in [ SITE_VERSIONS , SITE_MANIFESTS , SITE_FILES ] {
			tx.delete_all( bucket , site.id.as_bytes() )?;
		}
		tx.delete( SITES , &place )?;
	}
	Ok( () )
}
