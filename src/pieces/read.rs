//! Makes a page or a lambda out of files, with no regard to where those come from. An import, a
//! restart and a check all go through here.

use std::collections::BTreeMap;

use bytes::Bytes;

use super::code::{ Code , version_of };
use super::file::{ self , Declared };
use super::note::{ Note , Notes , Place };
use super::{ PieceKind , SHARED };
use crate::json::Object;
use crate::language;
use crate::names::is_plain;
use crate::repos::{ SETTINGS , Snapshot , Snapshots };

/// The most that the files of one page take, in bytes. They stay in memory.
const LARGEST_PAGE: u64 = 50_000_000;
/// How much memory the pages of one repo can take together, in bytes.
pub( crate ) const MOST_PAGES: usize = 200_000_000;
/// The same for a lambda. What is larger belongs in its image.
const LARGEST_LAMBDA: u64 = 200_000_000;

/// How long the guide of a page can be, in bytes.
const LONGEST_GUIDE: usize = 8_000;

/// What the files of a page or a lambda say.
pub( crate ) struct Read {
	pub declared: Declared ,
	pub has_dockerfile: bool ,
	/// Whether a lambda is a `main.wasm` or a `main.js`, or a page can run WebAssembly.
	pub is_wasm: bool ,
	pub texts: Object ,
	/// What a page says about its collections, for Claude.
	pub guide: Option<String> ,
	/// What a page serves.
	pub files: BTreeMap<String , Bytes> ,
	pub warnings: Vec<Note> ,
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
pub( crate ) fn read(
	kind: PieceKind ,
	repo: &str ,
	code: &Code ,
	defaults: &str ,
) -> Result<Read , Notes> {
	let ( mut texts , mut files , mut warnings ) = ( Object::new() , BTreeMap::new() , Vec::new() );
	let has_dockerfile = kind == PieceKind::Lambda && code.files.contains_key( "Dockerfile" );
	let mut is_wasm = false;
	match kind {
		// An image can have a main that is not in the folder. The build looks for it. A main.js
		// there can be a file of the program in it.
		PieceKind::Lambda if has_dockerfile => {
			if code.files.contains_key( "main.wasm" ) {
				return Err(
					"it has a main.wasm, which runs without an image. Remove the Dockerfile"
						.into() ,
				);
			}
		}
		PieceKind::Lambda => is_wasm = check_main( code )? ,
		PieceKind::Page => {
			let served = code.files.iter().filter( |( path , _ )| is_served( path ) );
			files = served.map( |( path , file )| ( path.clone() , file.body.clone() ) ).collect();
			if !files.contains_key( "index.html" ) {
				return Err( "it has no index.html, which is what opens. Add one".into() );
			}
			if let Some( raw ) = files.get( "language.yaml" ) {
				let text = str::from_utf8( raw ).map_err( |_| "language.yaml is not UTF-8" )?;
				texts = language::read( text ).map_err( |one| {
					Note::new( Place::File( "language.yaml".to_owned() ) , one.line , one.message )
				})?;
			}
		}
	}
	let text = if let Some( file ) = code.files.get( SETTINGS ) {
		str::from_utf8( &file.body ).map_err( |_| "config.yaml is not UTF-8" )?
	} else {
		// Some .gitignore files skip every config.yaml.
		warnings.push( Note::new(
			Place::Folder ,
			0 ,
			"it has no config.yaml, so it reaches nothing of its own. Add one, even if it is empty" ,
		));
		""
	};
	let ( declared , more ) = file::parse( text , defaults , ( kind , is_wasm ) , repo )?;
	warnings.extend( more );
	is_wasm |= declared.wasm;
	let guide = declared.guide.as_ref().map( |( name , line )| {
		read_guide( code , name ).map_err( |why| {
			Note::new( Place::File( SETTINGS.to_owned() ) , *line , format!( "guide {why}" ) )
		})
	});
	let guide = guide.transpose()?;
	Ok( Read { declared , has_dockerfile , is_wasm , texts , guide , files , warnings } )
}

/// Reads the text file that a page has for Claude, or says what is wrong as the end of a sentence.
fn read_guide( code: &Code , name: &str ) -> Result<String , String> {
	let file = code.files.get( name );
	let file = file.ok_or_else( || format!( "names {name:?}, which is not there" ) )?;
	if file.body.len() > LONGEST_GUIDE {
		return Err( format!( "is longer than {} KB" , LONGEST_GUIDE / 1000 ) );
	}
	let text = str::from_utf8( &file.body ).map_err( |_| "is not a text in UTF-8".to_owned() )?;
	Ok( text.trim().to_owned() )
}

/// Checks that a lambda has something to start, and gives whether that is WebAssembly or
/// JavaScript.
fn check_main( code: &Code ) -> Result<bool , String> {
	let there = |name: &&str| code.files.contains_key( *name );
	let mains: Vec<_> = [ "main" , "main.wasm" , "main.js" ].into_iter().filter( there ).collect();
	match mains.as_slice() {
		[] => Err( "it has no main. Add a program with that name, or a Dockerfile that makes one"
			.to_owned() ) ,
		[ "main" ] if !code.files[ "main" ].runs => {
			Err( "its main is not executable. Run: chmod +x main".to_owned() )
		}
		[ "main" ] => Ok( false ) ,
		[ "main.wasm" ] => check_wasm( &code.files[ "main.wasm" ].body ).map( |()| true ) ,
		[ _ ] => Ok( true ) ,
		several => Err( format!( "it has more than one of {}" , several.join( ", " ) ) ) ,
	}
}

/// Checks the first bytes of a `main.wasm`. The rest shows when it is compiled.
fn check_wasm( code: &[ u8 ] ) -> Result<() , String> {
	let wrong = match code {
		[ 0 , b'a' , b's' , b'm' , 1 , 0 , 0 , 0 , .. ] => return Ok( () ) ,
		[ 0 , b'a' , b's' , b'm' , _ , _ , 1 , 0 , .. ] => "is a component" ,
		_ => "is not WebAssembly" ,
	};
	Err( format!( "its main.wasm {wrong}. Build a program for wasm32-wasip1" ) )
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
) -> Result<Package , Notes> {
	let mut unknown = Vec::new();
	let package = gather_known( repos , repo , path , kind , &mut unknown )?;
	match unknown.first() {
		Some( name ) => Err( no_shared( &package.code , name ).into() ) ,
		None => Ok( package ) ,
	}
}

fn no_shared( code: &Code , name: &str ) -> Note {
	let message = format!( "it lists {name}, but there is no such folder" );
	listing( code , name , message )
}

/// A note about a name that the settings of a page or a lambda list, at the line with it. Names
/// can be written there without their repo.
pub( crate ) fn listing( code: &Code , name: &str , message: String ) -> Note {
	let own = code.files.get( SETTINGS ).map( |file| String::from_utf8_lossy( &file.body ) );
	let short = name.split_once( '/' ).map_or( name , |( _ , short )| short );
	let has = |line: &str| {
		let is_part = |sign: char| sign.is_ascii_alphanumeric() || "-_/".contains( sign );
		let line = line.split( '#' ).next().unwrap_or_default();
		line.split( |sign| !is_part( sign ) ).any( |word| word == name || word == short )
	};
	match own.as_deref().unwrap_or_default().lines().position( has ) {
		Some( at ) => Note::new( Place::File( SETTINGS.to_owned() ) , at + 1 , message ) ,
		// It can only be in the settings of the whole repo.
		None => Note::new( Place::Defaults , 0 , message ) ,
	}
}

/// As `gather`, but shared folders in repos that are not here only get into `unknown`.
///
/// # Errors
///
/// As `gather`.
pub( crate ) fn gather_known(
	repos: &Snapshots ,
	repo: &str ,
	path: &str ,
	kind: PieceKind ,
	unknown: &mut Vec<String> ,
) -> Result<Package , Notes> {
	if !is_plain( path.rsplit( '/' ).next().unwrap_or_default() ) {
		return Err( "its name can have only lowercase letters, digits, - and _".into() );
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
	if !shared.is_empty() && code.files.keys().any( |path| path.split( '/' ).next() == Some( SHARED ) ) {
		return Err(
			"it lists shared folders, so it cannot have something called shared itself".into()
		);
	}
	for ( last , name ) in &shared {
		let ( from , path ) = name.split_once( '/' ).unwrap_or_default();
		let Some( from ) = repos.get( from ) else {
			unknown.push( name.clone() );
			continue;
		};
		let found = folder( from , path ).map_err( |why| format!( "{name}: {why}" ) )?;
		let found = found.ok_or_else( || no_shared( &code , name ) )?;
		code.warnings.extend( found.warnings.into_iter().map( |one| format!( "{name}: {one}" ) ) );
		for ( path , file ) in found.files.into_iter().filter( |( path , _ )| path != SETTINGS ) {
			code.files.insert( format!( "{SHARED}/{last}/{path}" ) , file );
		}
	}
	let size: usize = code.files.values().map( |file| file.body.len() ).sum();
	if size as u64 > most {
		return Err( format!( "its files are larger than {} MB together" , most / 1_000_000 ).into() );
	}
	let packed = code.pack().map_err( |error| format!( "its files cannot be kept: {error:#}" ) )?;
	Ok( Package { version: version_of( &packed , &defaults ) , packed , defaults , code } )
}
