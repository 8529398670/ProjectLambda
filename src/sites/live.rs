//! Puts what everybody can see where the site server reads it: every file by its hash, and one list
//! for each site. The list comes last and in one step, so a visitor gets the old site or the new one.
//! `crates/sites` reads all of this.

use std::collections::{ BTreeMap , BTreeSet , HashMap };
use std::fs::{ self , File , OpenOptions };
use std::io::{ self , Write as _ };
use std::os::unix::fs::{ DirBuilderExt as _ , OpenOptionsExt as _ };
use std::path::{ Path , PathBuf };
use std::thread;
use std::time::{ Duration , Instant };

use anyhow::{ Context as _ , Result , anyhow };
use flate2::Compression;
use flate2::write::GzEncoder;
use rustix::fs::fsync;

use super::record::{ Entry , Kept , Manifest , Public };
use super::{ kept , names };
use crate::encryption::hash_text;
use crate::json::Json;
use crate::log;

/// How long a file stays that no list names. A visitor can still be loading it.
const REST: Duration = Duration::from_secs( 10 * 60 );

/// How many files are written at the same time.
const AT_ONCE: usize = 4;

/// Below this a file does not get much smaller.
const WORTH_IT: u64 = 1024;
/// More than this would take too much memory at once.
const MOST_ZIPPED: u64 = 32 * 1024 * 1024;

#[ must_use ]
pub( crate ) fn folder_of( data_dir: &Path ) -> PathBuf {
	data_dir.join( "sites/live" )
}

/// What the folder has.
pub struct Live {
	data_dir: PathBuf ,
	/// By the names of the lists: what each says, and the files that it names.
	lists: HashMap<String , ( String , BTreeSet<String> )> ,
	/// The files that no list names any more, and since when.
	unused: HashMap<String , Instant> ,
}

/// A file that is not there yet as itself, or in gzip.
struct Missing<'a> {
	hash: &'a str ,
	kept: Kept ,
	is_new: bool ,
	is_zipped: bool ,
}

impl Live {
	/// Makes the folder, which the server mounts.
	pub fn open( data_dir: &Path ) -> Result<Self> {
		let live = Self {
			data_dir: data_dir.to_owned() ,
			lists: HashMap::new() ,
			unused: HashMap::new() ,
		};
		// The server is another user, and everything in here is for everybody anyway.
		let files = live.folder().join( "files" );
		fs::DirBuilder::new().recursive( true ).mode( 0o755 ).create( &files )?;
		Ok( live )
	}

	fn folder( &self ) -> PathBuf {
		folder_of( &self.data_dir )
	}

	/// Only one can write with the same `draft` at a time.
	fn write(
		&self ,
		draft: usize ,
		name: &str ,
		fill: impl FnOnce( &mut File ) -> Result<()> ,
	) -> Result<()> {
		let draft = self.folder().join( format!( ".new{draft}" ) );
		let mut file = OpenOptions::new()
			.write( true )
			.create( true )
			.truncate( true )
			.mode( 0o644 )
			.open( &draft )?;
		fill( &mut file )?;
		// On a Mac this is much faster than `sync_all`, which is done once for their folder.
		fsync( &file )?;
		Ok( fs::rename( draft , self.folder().join( name ) )? )
	}

	fn size_of( &self , name: &str ) -> io::Result<Option<u64>> {
		match fs::metadata( self.folder().join( name ) ) {
			Err( error ) if error.kind() == io::ErrorKind::NotFound => Ok( None ) ,
			found => Ok( Some( found?.len() ) ) ,
		}
	}

	/// Writes the files that are not there yet. The disk takes its time to make each of them last, so
	/// several are written at once.
	fn put_all(
		&self ,
		wanted: &BTreeMap<&str , bool> ,
		find: &dyn Fn( &str ) -> Result<Option<Kept>> ,
	) -> Result<()> {
		let mut missing = Vec::new();
		for ( &hash , &is_zipped ) in wanted {
			let is_new = self.size_of( &format!( "files/{hash}" ) )?.is_none();
			let is_zipped = is_zipped && self.size_of( &format!( "files/{hash}.gz" ) )?.is_none();
			if is_new || is_zipped {
				let kept = find( hash )?.context( "a file of a site is gone" )?;
				missing.push( Missing { hash , kept , is_new , is_zipped } );
			}
		}
		let each = missing.len().div_ceil( AT_ONCE ).max( 1 );
		thread::scope( |scope| {
			let parts = missing.chunks( each ).enumerate();
			let work: Vec<_> = parts
				.map( |( draft , part )| {
					scope.spawn( move || part.iter().try_for_each( |one| self.put( draft , one ) ) )
				})
				.collect();
			work.into_iter().try_for_each( |one| {
				one.join().unwrap_or_else( |_| Err( anyhow!( "a file of a site was not written" ) ) )
			})
		})
	}

	fn put( &self , draft: usize , one: &Missing<'_> ) -> Result<()> {
		let Missing { hash , kept , is_new , is_zipped } = one;
		if *is_new {
			let fill = |file: &mut File| kept::read( &self.data_dir , kept , file );
			self.write( draft , &format!( "files/{hash}" ) , fill )?;
		}
		if *is_zipped {
			let mut zip = GzEncoder::new( Vec::new() , Compression::best() );
			kept::read( &self.data_dir , kept , &mut zip )?;
			let small = zip.finish()?;
			let fill = |file: &mut File| Ok( file.write_all( &small )? );
			self.write( draft , &format!( "files/{hash}.gz" ) , fill )?;
		}
		Ok( () )
	}

	/// Puts a version of a site there for everybody. `find` gets a file that is kept.
	pub fn publish(
		&mut self ,
		site: &Public ,
		manifest: &Manifest ,
		probe: Option<&str> ,
		find: &dyn Fn( &str ) -> Result<Option<Kept>> ,
	) -> Result<()> {
		let is_zipped = |path: &str , entry: &Entry| {
			entry.marks.is_empty()
				&& names::kind_of( path ).is_some_and( names::is_text )
				&& ( WORTH_IT..=MOST_ZIPPED ).contains( &entry.size )
		};
		let mut wanted = BTreeMap::new();
		for ( path , entry ) in &manifest.files {
			*wanted.entry( &*entry.hash ).or_default() |= is_zipped( path , entry );
		}
		for ( hash , _ ) in manifest.parts.values() {
			wanted.entry( hash ).or_default();
		}
		self.put_all( &wanted , find )?;
		let mut needs = BTreeSet::new();
		let mut files = BTreeMap::new();
		for ( path , entry ) in &manifest.files {
			let kind = names::kind_of( path );
			let zipped = if is_zipped( path , entry ) {
				self.size_of( &format!( "files/{}.gz" , entry.hash ) )?
			} else {
				None
			};
			needs.insert( entry.hash.clone() );
			let marks = entry.marks.iter().map( |( from , to , name )| {
				Json::List( vec![ ( *from ).into() , ( *to ).into() , name.as_str().into() ] )
			});
			let mut about = vec![
				( "file" , entry.hash.as_str().into() ) ,
				( "kind" , kind.unwrap_or( "application/octet-stream" ).into() ) ,
				( "size" , entry.size.into() ) ,
				( "tag" , tag_of( entry , manifest ).into() ) ,
			];
			if let Some( zipped ) = zipped {
				about.push( ( "zipped" , zipped.into() ) );
			}
			if !entry.marks.is_empty() {
				about.push( ( "marks" , Json::List( marks.collect() ) ) );
			}
			if kind.is_none() {
				about.push( ( "download" , true.into() ) );
			}
			if entry.unlisted {
				about.push( ( "unlisted" , true.into() ) );
			}
			files.insert( path.clone() , Json::object( about ) );
		}
		let mut parts = BTreeMap::new();
		for ( name , ( hash , size ) ) in &manifest.parts {
			needs.insert( hash.clone() );
			let part = [ ( "file" , hash.as_str().into() ) , ( "size" , ( *size ).into() ) ];
			parts.insert( name.clone() , Json::object( part ) );
		}
		let redirects = manifest.redirects.iter();
		let redirects = redirects.map( |( from , to )| ( from.clone() , to.as_str().into() ) );
		let list = Json::object( [
			( "policy" , policy_of( site ).into() ) ,
			( "probe" , probe.into() ) ,
			( "files" , Json::Object( files.into_iter().collect() ) ) ,
			( "parts" , Json::Object( parts.into_iter().collect() ) ) ,
			( "redirects" , Json::Object( redirects.collect() ) ) ,
		]);
		let ( name , text ) = ( format!( "{}.json" , site.host() ) , list.to_string() );
		// So that nothing that this list names is taken away by the next look.
		self.unused.retain( |hash , _| !needs.contains( hash ) );
		if self.lists.get( &name ).is_none_or( |( before , _ )| *before != text ) {
			// The files have to be in their folder before the list is, also after a power cut.
			File::open( self.folder().join( "files" ) )?.sync_all()?;
			self.write( 0 , &name , |file| Ok( file.write_all( text.as_bytes() )? ) )?;
		}
		self.lists.insert( name , ( text , needs ) );
		Ok( () )
	}

	/// How many sites were put there.
	pub fn count( &self ) -> usize {
		self.lists.len()
	}

	/// Whether a site is there as it was put last.
	pub fn has( &self , site: &Public ) -> bool {
		self.lists.contains_key( &format!( "{}.json" , site.host() ) )
	}

	/// Takes away the lists of all other sites, and the files that nothing has needed for a while.
	pub fn sweep( &mut self , hosts: &BTreeSet<String> ) -> Result<()> {
		let now = Instant::now();
		for entry in fs::read_dir( self.folder() )? {
			let name = entry?.file_name().into_string().unwrap_or_default();
			let Some( host ) = name.strip_suffix( ".json" ) else { continue };
			if !hosts.contains( host ) {
				fs::remove_file( self.folder().join( &name ) )?;
				self.lists.remove( &name );
				log!( "[sites] {host} is not there any more" );
			}
		}
		// Until each site was put there once, nobody knows what the lists on the disk need.
		if hosts.iter().any( |host| !self.lists.contains_key( &format!( "{host}.json" ) ) ) {
			return Ok( () );
		}
		let used: BTreeSet<&str> = self
			.lists
			.values()
			.flat_map( |( _ , needs )| needs.iter().map( String::as_str ) )
			.collect();
		for entry in fs::read_dir( self.folder().join( "files" ) )? {
			let entry = entry?;
			let name = entry.file_name().into_string().unwrap_or_default();
			let hash = name.strip_suffix( ".gz" ).unwrap_or( &name );
			if used.contains( hash ) {
				self.unused.remove( hash );
				continue;
			}
			let since = *self.unused.entry( hash.to_owned() ).or_insert( now );
			if now.duration_since( since ) >= REST {
				fs::remove_file( entry.path() )?;
			}
		}
		self.unused.retain( |_ , since| now.duration_since( *since ) < 2 * REST );
		Ok( () )
	}
}

/// Another one as soon as a page or a part of it is another one.
fn tag_of( entry: &Entry , manifest: &Manifest ) -> String {
	if entry.marks.is_empty() {
		return entry.hash[ ..22 ].to_owned();
	}
	let parts = entry.marks.iter().filter_map( |( _ , _ , name )| manifest.parts.get( name ) );
	let all: Vec<_> = parts.map( |( hash , _ )| hash.as_str() ).collect();
	hash_text( &format!( "{} {}" , entry.hash , all.join( " " ) ) )[ ..22 ].to_owned()
}

/// What pages of a site can load and who can show them. Inline scripts never run, so one that slips
/// into a text does nothing.
fn policy_of( site: &Public ) -> String {
	let scheme = site.address.split( "://" ).next().unwrap_or( "https" );
	let sources = |scheme: &str| {
		site.allowed_hosts.iter().map( |name| format!( " {scheme}://{name}" ) ).collect::<String>()
	};
	let others = sources( "https" );
	let sockets = sources( "wss" );
	let framed: String = site.framed_by.iter().map( |one| format!( " {one}" ) ).collect();
	let mut all = vec![
		"default-src 'none'".to_owned() ,
		format!( "script-src 'self'{others}" ) ,
		format!( "style-src 'self' 'unsafe-inline'{others}" ) ,
		format!( "img-src 'self' data:{others}" ) ,
		format!( "media-src 'self'{others}" ) ,
		format!( "font-src 'self'{others}" ) ,
		format!( "connect-src 'self'{others}{sockets}" ) ,
		format!( "frame-src 'self'{others}" ) ,
		format!( "form-action 'self'{others}" ) ,
		"manifest-src 'self'".to_owned() ,
		"base-uri 'none'".to_owned() ,
		format!( "frame-ancestors 'self'{framed}" ) ,
	];
	if scheme == "https" {
		all.push( "upgrade-insecure-requests".to_owned() );
	}
	all.join( "; " )
}
