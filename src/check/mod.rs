//! `host check`: what is wrong with a repo, before it is pushed. An import goes through the same
//! code, so what stops one is an error here, and everything else is a warning.

mod code;
mod html;
mod names;
mod one;
mod run;
mod script;
#[ cfg( test ) ]
pub( crate ) mod tests;

use std::collections::{ BTreeMap , BTreeSet };
use std::fmt;
use std::io::Write;
use std::path::Path;
use std::sync::Arc;

use anyhow::{ Result , bail };

pub( crate ) use self::code::look;
use self::code::shared_name;
pub( crate ) use self::html::{ Tag , tags };
pub use self::one::{ built_from , call };
pub( crate ) use self::script::Script;
use crate::encryption::Uuid;
use crate::pieces::read::MOST_PAGES;
use crate::pieces::{
	Code , Declared , Note , Notes , PieceKind , Place , gather_known , listing , read_code ,
};
use crate::repos::{ MOST_FILES , SETTINGS , Snapshot , Snapshots , Work , work };

/// What the repo is called here. Its real name is only in the settings of the host.
const REPO: &str = "this-repo";
const BEFORE: &str = "this-repo/";

/// The files without which a page or a lambda is not what it should be.
const NEEDED: [ &str; 7 ] =
	[ SETTINGS , "language.yaml" , "index.html" , "main" , "main.wasm" , "main.js" , "Dockerfile" ];

/// One thing to change.
#[ derive( Clone , Debug , PartialEq , Eq , PartialOrd , Ord ) ]
struct Finding {
	/// A file or a folder, by its path in the repo.
	file: String ,
	/// 0 if it is about no line of its own.
	line: usize ,
	/// Whether an import would refuse it.
	is_error: bool ,
	message: String ,
}

impl fmt::Display for Finding {
	fn fmt( &self , out: &mut fmt::Formatter<'_> ) -> fmt::Result {
		out.write_str( &self.file )?;
		if self.line > 0 {
			write!( out , ":{}" , self.line )?;
		}
		let kind = if self.is_error { "error" } else { "warning" };
		write!( out , ": {kind}: {}" , self.message )
	}
}

/// A page or a lambda that an import would take.
struct Good {
	path: String ,
	kind: PieceKind ,
	code: Code ,
	declared: Declared ,
	/// The shared folders that are in other repos.
	unknown: Vec<String> ,
}

struct Checked {
	work: Work ,
	good: Vec<Good> ,
	findings: BTreeSet<Finding> ,
	/// What cannot be known here, and why.
	unknown: BTreeSet<String> ,
	/// How much the pages take together so far, in bytes.
	pages: usize ,
}

/// Is `host check`. With `runs` it also calls the lambdas that changed. `there` are the lambdas
/// that a host has, if one was asked.
///
/// # Errors
///
/// If the host would not take everything, or the folder cannot be read.
pub fn run(
	folder: &Path ,
	runs: bool ,
	there: Option<&BTreeSet<String>> ,
	out: &mut dyn Write ,
) -> Result<()> {
	let mut checked = check( folder , there )?;
	show( &checked.findings , out )?;
	if runs {
		let before = checked.findings.clone();
		run::run( &mut checked , out )?;
		show( &( &checked.findings - &before ) , out )?;
	}
	for unknown in &checked.unknown {
		writeln!( out , "not checked: {unknown}" )?;
	}
	let errors = checked.findings.iter().filter( |one| one.is_error ).count();
	let count = |number: usize , word: &str| {
		format!( "{number} {word}{}" , if number == 1 { "" } else { "s" } )
	};
	let warnings = count( checked.findings.len() - errors , "warning" );
	if errors > 0 {
		bail!( "{} and {warnings}. The host would not take all of this" , count( errors , "error" ) );
	}
	let pages = checked.good.iter().filter( |one| one.kind == PieceKind::Page ).count();
	let ( pages , lambdas ) = ( count( pages , "page" ) , count( checked.good.len() - pages , "lambda" ) );
	writeln!( out , "The host would take all of it: {pages} and {lambdas}, with {warnings}" )?;
	Ok( () )
}

fn show( findings: &BTreeSet<Finding> , out: &mut dyn Write ) -> Result<()> {
	for finding in findings {
		writeln!( out , "{finding}" )?;
	}
	Ok( () )
}

fn check( folder: &Path , there: Option<&BTreeSet<String>> ) -> Result<Checked> {
	let work = work( folder )?;
	let mut checked = Checked {
		work ,
		good: Vec::new() ,
		findings: BTreeSet::new() ,
		unknown: BTreeSet::new() ,
		pages: 0 ,
	};
	if checked.work.snapshot.count() > MOST_FILES {
		checked.find( true , "." , 0 , &format!( "it has more than {MOST_FILES} files" ) );
	}
	if !checked.work.snapshot.has_pieces() {
		let message = "it has no pages and no lambdas in the folders pages and lambdas";
		checked.find( true , "." , 0 , message );
	}
	if checked.work.tree.is_none() {
		checked
			.unknown
			.insert( "what .gitignore leaves out, because this is not in a Git repo".to_owned() );
	}
	checked.see_ignored();
	let snapshot = checked.work.snapshot.clone();
	let repos = Snapshots::from( [ ( REPO.to_owned() , Arc::new( snapshot.clone() ) ) ] );
	for kind in PieceKind::ALL {
		for ( name , problem ) in snapshot.folders( kind.parent() ) {
			let path = format!( "{}/{name}" , kind.parent() );
			match problem {
				Some( problem ) => checked.find( true , &path , 0 , problem ) ,
				None => checked.see( &repos , path , kind ) ,
			}
		}
	}
	checked.see_names( there );
	checked.see_tools();
	Ok( checked )
}

impl Checked {
	fn find( &mut self , is_error: bool , file: &str , line: usize , message: &str ) {
		let ( file , message ) = ( file.to_owned() , message.replace( BEFORE , "" ) );
		self.findings.insert( Finding { file , line , is_error , message } );
	}

	/// Adds a note about a page or a lambda.
	fn note(
		&mut self ,
		is_error: bool ,
		path: &str ,
		shared: &BTreeMap<String , String> ,
		note: &Note ,
	) {
		let file = match &note.place {
			Place::Folder => path.to_owned() ,
			Place::Defaults => SETTINGS.to_owned() ,
			Place::File( file ) => match shared_name( file , shared ) {
				Some( ( name , end ) ) => format!( "{}{}" , name.replace( BEFORE , "" ) , &file[ end.. ] ) ,
				None => format!( "{path}/{file}" ) ,
			} ,
		};
		self.find( is_error , &file , note.line , &note.message );
	}

	fn see_ignored( &mut self ) {
		let ignored = self.work.ignored.clone();
		for ( path , ( by , line ) ) in &ignored {
			let parts: Vec<_> = path.split( '/' ).collect();
			let is_needed = match parts.as_slice() {
				[ one ] => *one == SETTINGS ,
				[ "pages" | "lambdas" , _ , name ] => NEEDED.contains( name ) ,
				_ => false ,
			};
			if is_needed {
				let message = format!(
					"Git leaves it out because of line {line} of {by}, so the host never gets it. Add the \
					 line !/{path} at the end of .gitignore"
				);
				self.find( false , path , 0 , &message );
			}
		}
	}

	/// Reads one as an import does.
	fn see( &mut self , repos: &Snapshots , path: String , kind: PieceKind ) {
		let mut unknown = Vec::new();
		let none = BTreeMap::new();
		let found = gather_known( repos , REPO , &path , kind , &mut unknown ).and_then( |package| {
			let read = read_code( kind , REPO , &package.code , &package.defaults )?;
			Ok( ( package.code , read ) )
		});
		let ( code , read ) = match found {
			Ok( found ) => found ,
			Err( Notes( notes ) ) => {
				return notes.iter().for_each( |note| self.note( true , &path , &none , note ) );
			}
		};
		self.pages += read.files.values().map( bytes::Bytes::len ).sum::<usize>();
		if kind == PieceKind::Page && self.pages > MOST_PAGES {
			let most = MOST_PAGES / 1_000_000;
			let message = format!( "the pages of its repo are larger than {most} MB together" );
			return self.find( true , &path , 0 , &message );
		}
		for warning in &code.warnings {
			self.find( false , &path , 0 , warning );
		}
		for note in read.warnings.iter().chain( &look( kind , &code , &read ) ) {
			self.note( false , &path , &read.declared.shared , note );
		}
		let declared = &read.declared;
		if kind == PieceKind::Page && !declared.collections.is_empty() && declared.guide.is_none()
		{
			let message = "it has no guide, so Claude does not know what its docs mean. Write a file guide.md that \
				 says what each collection holds and what its fields can be, and add guide: guide.md";
			self.find( false , &path , 0 , message );
		}
		for name in &unknown {
			self.unknown
				.insert( format!( "{name}, which {path} uses and which is in another repo" ) );
		}
		if let Some( pin ) = &read.declared.pin {
			self.see_pin( &path , kind , &code , pin );
		}
		self.good.push( Good { path , kind , code , declared: read.declared , unknown } );
	}

	/// The version that the pin stands for has to be good too.
	fn see_pin( &mut self , path: &str , kind: PieceKind , code: &Code , pin: &str ) {
		let tree = self.work.tree.as_ref();
		let Some( found ) = tree.and_then( |tree| tree.at( pin ) ) else {
			let why = format!( "the pin of {path}, because this folder is not a whole Git repo" );
			self.unknown.insert( why );
			return;
		};
		let problem = match found {
			Err( error ) => format!( "its pin does not work: {error:#}" ) ,
			Ok( then ) => {
				let then = Snapshots::from( [ ( REPO.to_owned() , Arc::<Snapshot>::new( then ) ) ] );
				match gather_known( &then , REPO , path , kind , &mut Vec::new() ) {
					Ok( _ ) => return ,
					Err( problems ) => format!( "in the commit of its pin: {problems}" ) ,
				}
			}
		};
		let note = listing( code , pin , problem );
		self.note( true , path , &BTreeMap::new() , &note );
	}

	/// Sees whether Claude knows what the lambdas of the pages take. A connector offers each of them.
	fn see_tools( &mut self ) {
		let pages = self.good.iter().filter( |one| one.kind == PieceKind::Page );
		let offered: BTreeSet<String> =
			pages.flat_map( |one| one.declared.lambdas.iter().cloned() ).collect();
		let mut found = Vec::new();
		for one in self.good.iter().filter( |one| one.kind == PieceKind::Lambda ) {
			let usual = format!( "{BEFORE}{}" , one.path );
			let name = one.declared.alias.as_ref().unwrap_or( &usual );
			let lacks = match ( &one.declared.input , &one.declared.description ) {
				( Some( _ ) , Some( _ ) ) => continue ,
				( None , Some( _ ) ) => "input" ,
				( Some( _ ) , None ) => "a description" ,
				( None , None ) => "a description and input" ,
			};
			if offered.contains( name ) {
				found.push( ( one.path.clone() , lacks ) );
			}
		}
		for ( path , lacks ) in found {
			let message = format!(
				"Claude can call it from the app and does not know what it is for or what it takes. Add \
				 {lacks} to its config.yaml"
			);
			self.find( false , &path , 0 , &message );
		}
	}

	/// Sees whether every name in the lists leads somewhere.
	fn see_names( &mut self , there: Option<&BTreeSet<String>> ) {
		let mut names: BTreeMap<String , String> = BTreeMap::new();
		let mut renamed = BTreeMap::new();
		let mut found = Vec::new();
		for one in &self.good {
			let usual = format!( "{BEFORE}{}" , one.path );
			let name = one.declared.alias.clone().unwrap_or_else( || usual.clone() );
			if name != usual {
				renamed.insert( usual , name.clone() );
			}
			if let Some( other ) = names.insert( name.clone() , one.path.clone() ) {
				let message =
					format!( "{other} has the name {name} too. Only one of them gets it" );
				found.push( ( false , one.path.clone() , listing( &one.code , &name , message ) ) );
			}
		}
		// One that is broken has errors of its own, and is there.
		for ( name , _ ) in self.work.snapshot.folders( PieceKind::Lambda.parent() ) {
			let path = format!( "{}/{name}" , PieceKind::Lambda.parent() );
			if !self.good.iter().any( |one| one.path == path ) {
				names.insert( format!( "{BEFORE}{path}" ) , path );
			}
		}
		for one in &self.good {
			for name in one.declared.lambdas.iter().filter( |name| !names.contains_key( *name ) ) {
				if let Some( now ) = renamed.get( name ) {
					let message = format!(
						"{name} has the name {now} now. The host knows the old one only if it was live \
						 with that before. Write {now}"
					);
					found.push( ( false , one.path.clone() , listing( &one.code , name , message ) ) );
				} else if name.starts_with( BEFORE ) {
					let message = format!(
						"there is no lambda {name} in this repo. Add it, or take it out of the list"
					);
					// A lambda may not need that call, but a page would only fail when it is used.
					let is_error = one.kind == PieceKind::Page;
					found.push( (
						is_error ,
						one.path.clone() ,
						listing( &one.code , name , message ) ,
					));
				} else if let Some( there ) = there.filter( |_| name.parse::<Uuid>().is_err() ) {
					if !there.contains( name ) {
						let message = format!(
							"the host has no lambda {name}. Push its repo first, or take it out of the \
							 list"
						);
						let note = listing( &one.code , name , message );
						found.push( ( false , one.path.clone() , note ) );
					}
				} else {
					let why = if name.parse::<Uuid>().is_ok() {
						"only the host knows"
					} else {
						"is in another repo"
					};
					self.unknown
						.insert( format!( "{name}, which {} calls and which {why}" , one.path ) );
				}
			}
		}
		for ( is_error , path , note ) in found {
			self.note( is_error , &path , &BTreeMap::new() , &note );
		}
	}
}
