//! Puts what everybody can see where the site server reads it: every file by its hash, and one list
//! for each site. The list comes last and in one step, so a visitor gets the old site or the new one.
//! `crates/sites` reads all of this.

use std::collections::{ BTreeMap , BTreeSet , HashMap };
use std::fs::{ self , File , OpenOptions };
use std::io::{ self , Write as _ };
use std::os::unix::fs::{ DirBuilderExt as _ , OpenOptionsExt as _ };
use std::path::{ Path , PathBuf };
use std::time::{ Duration , Instant };

use anyhow::{ Context as _ , Result };
use flate2::Compression;
use flate2::write::GzEncoder;

use super::record::{ Entry , Kept , Manifest , Public };
use super::{ kept , names };
use crate::encryption::hash_text;
use crate::json::Json;
use crate::log;

/// How long a file stays that no list names. A visitor can still be loading it.
const REST: Duration = Duration::from_secs( 10 * 60 );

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

	fn write( &self , name: &str , fill: impl FnOnce( &mut File ) -> Result<()> ) -> Result<()> {
		let draft = self.folder().join( ".new" );
		let mut file = OpenOptions::new()
			.write( true )
			.create( true )
			.truncate( true )
			.mode( 0o644 )
			.open( &draft )?;
		fill( &mut file )?;
		file.sync_all()?;
		Ok( fs::rename( draft , self.folder().join( name ) )? )
	}

	/// Writes a file, if it is not there yet, and gives its size in gzip if it has that.
	fn put(
		&self ,
		hash: &str ,
		is_zipped: bool ,
		find: &dyn Fn( &str ) -> Result<Option<Kept>> ,
	) -> Result<Option<u64>> {
		let size_of = |name: &str| match fs::metadata( self.folder().join( name ) ) {
			Err( error ) if error.kind() == io::ErrorKind::NotFound => Ok( None ) ,
			found => Ok::<_ , io::Error>( Some( found?.len() ) ) ,
		};
		let ( name , zipped ) = ( format!( "files/{hash}" ) , format!( "files/{hash}.gz" ) );
		let is_there = size_of( &name )?.is_some();
		let is_done = !is_zipped || size_of( &zipped )?.is_some();
		if !is_there || !is_done {
			let kept = find( hash )?.context( "a file of a site is gone" )?;
			if !is_there {
				self.write( &name , |file| kept::read( &self.data_dir , &kept , file ) )?;
			}
			if !is_done {
				let mut zip = GzEncoder::new( Vec::new() , Compression::best() );
				kept::read( &self.data_dir , &kept , &mut zip )?;
				let small = zip.finish()?;
				self.write( &zipped , |file| Ok( file.write_all( &small )? ) )?;
			}
		}
		if is_zipped { Ok( size_of( &zipped )? ) } else { Ok( None ) }
	}

	/// Puts a version of a site there for everybody. `find` gets a file that is kept.
	pub fn publish(
		&mut self ,
		site: &Public ,
		manifest: &Manifest ,
		probe: Option<&str> ,
		find: &dyn Fn( &str ) -> Result<Option<Kept>> ,
	) -> Result<()> {
		let mut needs = BTreeSet::new();
		let mut files = BTreeMap::new();
		for ( path , entry ) in &manifest.files {
			let kind = names::kind_of( path );
			let is_zipped = entry.marks.is_empty()
				&& kind.is_some_and( names::is_text )
				&& ( WORTH_IT..=MOST_ZIPPED ).contains( &entry.size );
			let zipped = self.put( &entry.hash , is_zipped , find )?;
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
			self.put( hash , false , find )?;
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
			self.write( &name , |file| Ok( file.write_all( text.as_bytes() )? ) )?;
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
