//! What is in a repo at one moment: a commit of a Git repo, or a folder as it is now. Both look
//! the same from here on.

use std::collections::{ BTreeMap , BTreeSet };
use std::fs;
use std::io::{ self , ErrorKind };
use std::os::unix::fs::{ MetadataExt as _ , PermissionsExt as _ };
use std::path::{ Path , PathBuf };
use std::sync::Arc;

use anyhow::{ Context as _ , Result , bail };
use bytes::Bytes;

use super::git::Git;
use super::tree::{ Ignored , Tree };
use crate::encryption::{ Uuid , code_hash };
use crate::pieces::{ Code , File , PieceKind };
use crate::yaml;

/// The folders of a repo that the host looks into, and the file with its defaults.
const FOLDERS: [ &str; 3 ] = [ "pages" , "lambdas" , "shared" ];
pub( crate ) const SETTINGS: &str = "config.yaml";

/// How many links can lead from one to the next.
const MOST_LINKS: usize = 10;

/// The longest place that a link can name, in bytes.
const LONGEST_LINK: u64 = 4096;

/// Where the contents of a repo come from.
#[ derive( Clone , Debug ) ]
enum From {
	Folder( PathBuf ) ,
	Git( Git ) ,
}

#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub( super ) enum What {
	File {
		runs: bool ,
	} ,
	Link ,
	/// Such as a submodule.
	Other ,
}

#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub( super ) struct Entry {
	pub what: What ,
	/// In bytes.
	pub size: u64 ,
	/// The object in Git. A folder has none.
	pub object: String ,
}

impl Entry {
	/// Only Git has something else that is an object.
	fn is_submodule( &self ) -> bool {
		self.what == What::Other && !self.object.is_empty()
	}
}

/// The newest state of each repo, by the name of that.
pub type Snapshots = BTreeMap<String , Arc<Snapshot>>;

/// One state of a repo.
#[ derive( Clone , Debug ) ]
pub struct Snapshot {
	/// The commit, or a hash of all files of a folder.
	pub commit: String ,
	from: From ,
	/// By their paths in the repo.
	entries: BTreeMap<String , Entry> ,
}

impl Snapshot {
	/// Reads a commit.
	///
	/// # Errors
	///
	/// Those of Git.
	pub( super ) fn of_commit( git: &Git , commit: &str ) -> Result<Self> {
		let entries = git.entries( commit )?;
		Ok( Self { commit: commit.to_owned() , from: From::Git( git.clone() ) , entries } )
	}

	/// Reads the commit whose name starts like this.
	///
	/// # Errors
	///
	/// With a reason for the owner.
	pub( super ) fn at( git: &Git , commit: &str ) -> Result<Self> {
		if commit.len() < 7 || !commit.bytes().all( |byte| byte.is_ascii_hexdigit() ) {
			bail!( "a commit has at least 7 signs, each 0 to 9 or a to f, not {commit:?}" );
		}
		let whole = git.find( commit )?.with_context( || format!( "there is no commit {commit}" ) )?;
		Self::of_commit( git , &whole )
	}

	/// Reads a folder as it is now.
	///
	/// # Errors
	///
	/// If something in it cannot be read.
	pub fn of_folder( folder: &Path ) -> Result<Self> {
		let mut snapshot = Self::unnamed( folder )?;
		snapshot.commit = snapshot.hash_folder( folder )?;
		Ok( snapshot )
	}

	/// The same without the hash of all files, so it reads none of them.
	fn unnamed( folder: &Path ) -> Result<Self> {
		let mut entries = BTreeMap::new();
		look( folder , &mut |path , about| {
			let kind = about.file_type();
			let what = if kind.is_symlink() {
				What::Link
			} else if kind.is_file() {
				What::File { runs: about.permissions().mode() & 0o111 != 0 }
			} else {
				What::Other
			};
			entries.insert( path , Entry { what , size: about.len() , object: String::new() } );
		} )
		.with_context( || folder.display().to_string() )?;
		let from = From::Folder( folder.to_owned() );
		Ok( Self { commit: String::new() , from , entries } )
	}

	/// Reads a folder as a push would send it: without what Git ignores, and with the
	/// submodules as such.
	///
	/// # Errors
	///
	/// If something cannot be read.
	pub( super ) fn of_work( folder: &Path , tree: Option<&Tree> ) -> Result<( Self , Ignored )> {
		let mut snapshot = Self::unnamed( folder )?;
		let mut ignored = Ignored::new();
		if let Some( tree ) = tree {
			for path in tree.submodules( snapshot.entries.keys() )? {
				let before = format!( "{path}/" );
				snapshot.entries.retain( |one , _| !one.starts_with( &before ) );
				let entry =
					Entry { what: What::Other , size: 0 , object: "submodule".to_owned() };
				snapshot.entries.insert( path , entry );
			}
			ignored = tree.ignored( snapshot.entries.keys() )?;
			snapshot.entries.retain( |path , _| !ignored.contains_key( path ) );
		}
		Ok( ( snapshot , ignored ) )
	}

	fn hash_folder( &self , folder: &Path ) -> Result<String> {
		let mut all = String::new();
		for ( path , entry ) in &self.entries {
			let content = match entry.what {
				What::File { .. } => fs::read( folder.join( path ) )? ,
				What::Link => target_of( &folder.join( path ) )?.into_bytes() ,
				What::Other => Vec::new() ,
			};
			all += &format!( "{path}\0{:?}\0{}\n" , entry.what , code_hash( &content ) );
		}
		Ok( format!( "folder-{}" , code_hash( all.as_bytes() ) ) )
	}

	/// The names of the folders that are directly in `parent`. Hidden ones are left out. With each
	/// is why it cannot be used, if that is so.
	pub( crate ) fn folders( &self , parent: &str ) -> BTreeMap<String , Option<&'static str>> {
		let before = format!( "{parent}/" );
		let mut found = BTreeMap::new();
		for ( path , entry ) in self.under( &before ) {
			match path.split_once( '/' ) {
				Some( ( name , _ ) ) => drop( found.insert( name.to_owned() , None ) ) ,
				None if entry.what == What::Link => {
					found.insert( path.to_owned() , Some( "it is a link and not a folder" ) );
				}
				None if entry.is_submodule() => {
					found.insert(
						path.to_owned() ,
						Some( "it is a submodule, which the host does not get" ) ,
					);
				}
				None => {}
			}
		}
		found.retain( |name , _| !name.starts_with( '.' ) );
		found
	}

	/// How many files count in it.
	pub( crate ) fn count( &self ) -> usize {
		self.entries.len()
	}

	/// Whether it has pages or lambdas at all.
	pub( crate ) fn has_pieces( &self ) -> bool {
		[ PieceKind::Page , PieceKind::Lambda ]
			.iter()
			.any( |kind| self.under( &format!( "{}/" , kind.parent() ) ).next().is_some() )
	}

	fn under<'a>( &'a self , before: &'a str ) -> impl Iterator<Item = ( &'a str , &'a Entry )> {
		self.entries
			.range( before.to_owned().. )
			.map_while( move |( path , entry )| Some( ( path.strip_prefix( before )? , entry ) ) )
	}

	/// The settings that count for every page and lambda in it, or an empty text.
	///
	/// # Errors
	///
	/// With a reason for the owner.
	pub( crate ) fn defaults( &self ) -> Result<String , String> {
		if !self.entries.contains_key( SETTINGS ) {
			return Ok( String::new() );
		}
		if self.entries[ SETTINGS ].size > yaml::MOST {
			return Err( format!( "config.yaml is larger than {} MB" , yaml::MOST / 1_000_000 ) );
		}
		let paths = BTreeSet::from( [ SETTINGS.to_owned() ] );
		let mut read = self.read( &paths ).map_err( |error| format!( "config.yaml: {error:#}" ) )?;
		let raw = read.remove( SETTINGS ).unwrap_or_default();
		String::from_utf8( raw.to_vec() ).map_err( |_| "config.yaml is not UTF-8".to_owned() )
	}

	/// Reads the files of one folder, by their paths in it. A link to one of them is a copy of it.
	/// There is none if the folder is not there. `most` is how large they can be together, in bytes.
	/// Except for the settings, only paths that `counts` takes are read, also through links.
	///
	/// # Errors
	///
	/// With a reason for the owner.
	pub( crate ) fn folder(
		&self ,
		path: &str ,
		most: u64 ,
		counts: fn( &str ) -> bool ,
	) -> Result<Option<Code> , String> {
		let before = format!( "{path}/" );
		let wrong = |error: anyhow::Error| format!( "its files cannot be read: {error:#}" );
		let ( mut wanted , mut links , mut code ) = ( BTreeMap::new() , Vec::new() , Code::default() );
		let ( mut size , mut is_there ) = ( 0 , false );
		for ( name , entry ) in self.under( &before ) {
			is_there = true;
			if name != SETTINGS && !counts( name ) {
				continue;
			}
			match entry.what {
				What::File { runs } => {
					size += entry.size;
					wanted.insert( name.to_owned() , ( format!( "{before}{name}" ) , runs ) );
				}
				What::Link if entry.size > LONGEST_LINK => {
					return Err( format!( "the link {name} is too long" ) );
				}
				What::Link => links.push( name.to_owned() ) ,
				What::Other if entry.is_submodule() => {
					return Err( format!( "{name} is a submodule, which the host does not get" ) );
				}
				What::Other => code.warnings.push( format!(
					"{name} is left out, because it is no file, folder or link"
				) ) ,
			}
		}
		let targets = links.iter().map( |name| format!( "{before}{name}" ) ).collect();
		let targets = self.read( &targets ).map_err( wrong )?;
		for name in &links {
			let end = self.end_of( path , name , &targets )?;
			match self.entries.get( &format!( "{before}{end}" ) ) {
				Some( Entry { what: What::File { runs } , size: more , .. } ) if counts( &end ) => {
					size += more;
					wanted.insert( name.clone() , ( format!( "{before}{end}" ) , *runs ) );
				}
				_ => code.warnings.push( format!(
					"{name} is left out, because it is a link to no file that counts"
				) ) ,
			}
		}
		if size > most {
			return Err( format!( "its files are larger than {} MB together" , most / 1_000_000 ) );
		}
		if !is_there {
			return Ok( None );
		}
		let paths = wanted.values().map( |( path , _ )| path.clone() ).collect();
		let read = self.read( &paths ).map_err( wrong )?;
		for ( name , ( path , runs ) ) in wanted {
			let body = read.get( &path ).cloned().unwrap_or_default();
			code.files.insert( name , File { runs , body } );
		}
		Ok( Some( code ) )
	}

	/// Where a link in a folder ends, as a path in that folder.
	fn end_of(
		&self ,
		folder: &str ,
		link: &str ,
		targets: &BTreeMap<String , Bytes> ,
	) -> Result<String , String> {
		let mut at = link.to_owned();
		for _ in 0..MOST_LINKS {
			let Some( target ) = targets.get( &format!( "{folder}/{at}" ) ) else { return Ok( at ) };
			let target = String::from_utf8_lossy( target );
			let start = at.rsplit_once( '/' ).map_or( "" , |( start , _ )| start );
			at = follow( start , &target )
				.ok_or_else( || format!( "the link {link} leads out of its folder" ) )?;
		}
		Err( format!( "the link {link} leads to itself" ) )
	}

	/// Reads some files, or where links lead.
	fn read( &self , paths: &BTreeSet<String> ) -> Result<BTreeMap<String , Bytes>> {
		match &self.from {
			From::Folder( folder ) => {
				let read = paths.iter().map( |path| {
					let ( at , is_link ) =
						( folder.join( path ) , self.entries.get( path ).map( |one| &one.what ) );
					let body = if is_link == Some( &What::Link ) {
						target_of( &at )?.into_bytes()
					} else {
						fs::read( &at )?
					};
					Ok( ( path.clone() , body.into() ) )
				} );
				read.collect()
			}
			From::Git( git ) => {
				let object =
					|path: &String| self.entries.get( path ).map( |one| one.object.clone() );
				let objects: BTreeSet<_> = paths.iter().filter_map( object ).collect();
				let size =
					paths.iter().filter_map( |path| Some( self.entries.get( path )?.size ) ).sum();
				let bodies = git.objects( &objects , size )?;
				let find =
					|path: &String| Some( ( path.clone() , bodies.get( &object( path )? )?.clone() ) );
				Ok( paths.iter().filter_map( find ).collect() )
			}
		}
	}
}

/// Goes from a folder along a link. There is nothing if that leads out of the top.
fn follow( start: &str , target: &str ) -> Option<String> {
	if target.starts_with( '/' ) {
		return None;
	}
	let mut parts: Vec<_> = start.split( '/' ).filter( |part| !part.is_empty() ).collect();
	for part in target.split( '/' ) {
		match part {
			"" | "." => {}
			".." => drop( parts.pop()? ) ,
			part => parts.push( part ) ,
		}
	}
	Some( parts.join( "/" ) )
}

fn target_of( link: &Path ) -> io::Result<String> {
	let target = fs::read_link( link )?;
	target.into_os_string().into_string().map_err( |_| ErrorKind::InvalidData.into() )
}

/// Gives every file and link that counts in a folder with a repo.
fn look( folder: &Path , found: &mut dyn FnMut( String , &fs::Metadata ) ) -> io::Result<()> {
	fs::read_dir( folder )?;
	for name in FOLDERS.iter().chain( [ &SETTINGS ] ) {
		let path = folder.join( name );
		match fs::symlink_metadata( &path ) {
			Err( error ) if error.kind() == ErrorKind::NotFound => {}
			Err( error ) => return Err( error ) ,
			Ok( about ) if about.is_dir() => look_in( &path , name , found )? ,
			Ok( about ) => found( ( *name ).to_owned() , &about ) ,
		}
	}
	Ok( () )
}

fn look_in(
	folder: &Path ,
	before: &str ,
	found: &mut dyn FnMut( String , &fs::Metadata ) ,
) -> io::Result<()> {
	for entry in fs::read_dir( folder )? {
		let entry = entry?;
		// One that is no UTF-8 can have no address either.
		let Ok( name ) = entry.file_name().into_string() else { continue };
		if name == ".git" {
			continue;
		}
		let ( path , name , about ) = ( entry.path() , format!( "{before}/{name}" ) , entry.metadata()? );
		if about.is_dir() {
			look_in( &path , &name , found )?;
		} else {
			found( name , &about );
		}
	}
	Ok( () )
}

/// Changes whenever a file of the folder probably did. It reads none of them.
///
/// # Errors
///
/// If the folder cannot be read.
pub( super ) fn stamp_of( folder: &Path ) -> io::Result<Uuid> {
	let mut lines = Vec::new();
	look( folder , &mut |path , about| {
		lines.push( format!(
			"{path}\0{}\0{}\0{}\0{}\0{}" ,
			about.mode() ,
			about.len() ,
			about.ino() ,
			about.mtime() ,
			about.mtime_nsec()
		) );
	} )?;
	lines.sort_unstable();
	Ok( code_hash( lines.join( "\n" ).as_bytes() ) )
}
