//! Makes a page or a lambda out of files, with no regard to where those come from. An import, a
//! restart and a check all go through here.

use std::collections::BTreeMap;

use bytes::Bytes;

use super::code::{ Code , version_of };
use super::file::{ self , Declared };
use super::{ PieceKind , SHARED };
use crate::json::Object;
use crate::language;
use crate::names::is_plain;
use crate::repos::{ SETTINGS , Snapshot , Snapshots };

/// The most that the files of one page take, in bytes. They stay in memory.
const LARGEST_PAGE: u64 = 50_000_000;
/// The same for a lambda. What is larger belongs in its image.
const LARGEST_LAMBDA: u64 = 200_000_000;

/// What the files of a page or a lambda say.
pub( super ) struct Read {
	pub declared: Declared ,
	pub has_dockerfile: bool ,
	pub texts: Object ,
	/// What a page serves.
	pub files: BTreeMap<String , Bytes> ,
	pub warnings: Vec<String> ,
}

/// Everything that one version consists of.
#[ derive( Debug ) ]
pub struct Package {
	pub version: crate::encryption::Uuid ,
	pub packed: Vec<u8> ,
	/// The settings of the whole repo.
	pub defaults: String ,
	pub code: Code ,
}

/// Whether a page serves a file with this path. What is refused here can never be served, however
/// its address is written.
fn is_served( path: &str ) -> bool {
	path.split( '/' ).all( |part| !part.starts_with( '.' ) && !part.eq_ignore_ascii_case( SETTINGS ) )
}

/// Reads and checks the files. `repo` is the name of the one they are from.
///
/// # Errors
///
/// With a reason for the owner.
pub( super ) fn read(
	kind: PieceKind ,
	repo: &str ,
	code: &Code ,
	defaults: &str ,
) -> Result<Read , String> {
	let ( mut texts , mut files , mut warnings ) = ( Object::new() , BTreeMap::new() , Vec::new() );
	let has_dockerfile = kind == PieceKind::Lambda && code.files.contains_key( "Dockerfile" );
	match kind {
		// An image can have a main that is not in the folder. The build looks for it.
		PieceKind::Lambda if has_dockerfile => {}
		PieceKind::Lambda => check_main( code )? ,
		PieceKind::Page => {
			let served = code.files.iter().filter( |( path , _ )| is_served( path ) );
			files = served.map( |( path , file )| ( path.clone() , file.body.clone() ) ).collect();
			if !files.contains_key( "index.html" ) {
				return Err( "it has no index.html".to_owned() );
			}
			if let Some( raw ) = files.get( "language.yaml" ) {
				let text = str::from_utf8( raw ).map_err( |_| "language.yaml is not UTF-8" )?;
				texts = language::read( text ).map_err( |one| format!( "language.yaml: {one}" ) )?;
			}
		}
	}
	let text = if let Some( file ) = code.files.get( SETTINGS ) {
		str::from_utf8( &file.body ).map_err( |_| "config.yaml is not UTF-8" )?
	} else {
		// Some .gitignore files skip every config.yaml.
		warnings.push( "it has no config.yaml, so it reaches nothing of its own".to_owned() );
		""
	};
	let ( declared , more ) =
		file::parse( text , defaults , kind , repo ).map_err( |problems| problems.join( "; " ) )?;
	warnings.extend( more );
	Ok( Read { declared , has_dockerfile , texts , files , warnings } )
}

/// Checks that a lambda has something to start.
fn check_main( code: &Code ) -> Result<() , String> {
	let there = |name: &&str| code.files.contains_key( *name );
	let mains: Vec<_> = [ "main" , "main.wasm" , "main.js" ].into_iter().filter( there ).collect();
	match mains.as_slice() {
		[] => Err( "it has no main".to_owned() ) ,
		[ "main" ] if !code.files[ "main" ].runs => {
			Err( "its main is not executable. Run: chmod +x main".to_owned() )
		}
		[ "main" ] => Ok( () ) ,
		[ one ] => Err( format!( "{one} is not supported yet" ) ) ,
		several => Err( format!( "it has more than one of {}" , several.join( ", " ) ) ) ,
	}
}

/// Collects a page or a lambda from its repo, together with the shared folders it lists, which can
/// be in other repos. `path` is the one in the repo, such as `pages/todo-board`.
///
/// # Errors
///
/// With a reason for the owner.
pub fn gather(
	repos: &Snapshots ,
	repo: &str ,
	path: &str ,
	kind: PieceKind ,
) -> Result<Package , String> {
	if !is_plain( path.rsplit( '/' ).next().unwrap_or_default() ) {
		return Err( "its name can have only lowercase letters, digits, - and _".to_owned() );
	}
	let own = repos.get( repo ).ok_or_else( || format!( "there is no repo {repo}" ) )?;
	let ( counts , most ): ( fn( &str ) -> bool , u64 ) = match kind {
		PieceKind::Page => ( is_served , LARGEST_PAGE ) ,
		PieceKind::Lambda => ( |_| true , LARGEST_LAMBDA ) ,
	};
	let folder = |from: &Snapshot , path: &str| from.folder( path , most , counts );
	let mut code = folder( own , path )?.ok_or( "its folder is empty" )?;
	let defaults = own.defaults()?;
	let shared = read( kind , repo , &code , &defaults )?.declared.shared;
	if !shared.is_empty() && code.files.keys().any( |path| path.starts_with( "shared/" ) ) {
		return Err(
			"it lists shared folders, so it cannot have a folder shared itself".to_owned()
		);
	}
	for ( last , name ) in &shared {
		let ( from , path ) = name.split_once( '/' ).unwrap_or_default();
		let found = match repos.get( from ) {
			Some( from ) => folder( from , path ).map_err( |why| format!( "{name}: {why}" ) )? ,
			None => None ,
		};
		let found =
			found.ok_or_else( || format!( "it lists {name}, but there is no such folder" ) )?;
		code.warnings.extend( found.warnings.into_iter().map( |one| format!( "{name}: {one}" ) ) );
		for ( path , file ) in found.files.into_iter().filter( |( path , _ )| path != SETTINGS ) {
			code.files.insert( format!( "{SHARED}/{last}/{path}" ) , file );
		}
	}
	let size: usize = code.files.values().map( |file| file.body.len() ).sum();
	if size as u64 > most {
		return Err( format!( "its files are larger than {} MB together" , most / 1_000_000 ) );
	}
	let packed = code.pack().map_err( |error| format!( "its files cannot be kept: {error:#}" ) )?;
	Ok( Package { version: version_of( &packed , &defaults ) , packed , defaults , code } )
}
