//! Puts the shell, the library for pages and the host's texts into the binary. With the feature
//! `portal`, what belongs to it is put in between, so that nothing of it is in any other host.

use std::fmt::Write as _;
use std::path::Path;
use std::{ env , fs };

fn main() {
	let root = env::var( "CARGO_MANIFEST_DIR" ).expect( "cargo sets it" );
	let mut files = Vec::new();
	for name in [ "shell" , "lib" , "config/language.yaml" ] {
		println!( "cargo::rerun-if-changed={name}" );
		collect( Path::new( &root ) , name , &mut files );
	}
	let out = env::var( "OUT_DIR" ).expect( "cargo sets it" );
	if has_portal() {
		files.push( PORTAL_SCRIPT.to_owned() );
	}
	files.sort();

	let mut code = String::from( "&[\n" );
	for name in files {
		let path = with_portal( &root , &out , &name ).unwrap_or_else( || format!( "{root}/{name}" ) );
		writeln!( code , "    ({name:?}, include_bytes!({path:?}))," ).expect( "a String takes it" );
	}
	code.push_str( "]\n" );
	fs::write( Path::new( &out ).join( "own_files.rs" ) , code ).expect( "OUT_DIR can be written" );

	println!( "cargo::rerun-if-changed=src/portal/portal.js" );
	println!( "cargo::rerun-if-changed=src/portal/language.yaml" );
	// The scripts that build the host say which commit it is.
	println!( "cargo::rerun-if-env-changed=HOST_COMMIT" );
}

const PORTAL_SCRIPT: &str = "shell/js/portal.js";
/// The script that it comes after.
const BEFORE_IT: &str = "	<script src=\"/_host/shell/js/usage.js\" defer></script>\n";

fn has_portal() -> bool {
	env::var_os( "CARGO_FEATURE_PORTAL" ).is_some()
}

/// Where a file is that is not the same with the portal.
fn with_portal( root: &str , out: &str , name: &str ) -> Option<String> {
	if !has_portal() {
		return None;
	}
	let read = |name: &str| fs::read_to_string( format!( "{root}/{name}" ) ).expect( name );
	let ( made , text ) = match name {
		PORTAL_SCRIPT => return Some( format!( "{root}/src/portal/portal.js" ) ) ,
		"shell/index.html" => {
			let page = read( name );
			assert!( page.contains( BEFORE_IT ) , "{name} does not load usage.js" );
			let own = BEFORE_IT.replace( "usage.js" , "portal.js" );
			( "index.html" , page.replace( BEFORE_IT , &format!( "{BEFORE_IT}{own}" ) ) )
		}
		"config/language.yaml" => {
			( "language.yaml" , merged( &read( name ) , &read( "src/portal/language.yaml" ) ) )
		}
		_ => return None ,
	};
	let path = format!( "{out}/{made}" );
	fs::write( &path , text ).expect( "OUT_DIR can be written" );
	Some( path )
}

/// Puts the lines of each part of `more` at the start of the same part of `texts`, or at the end
/// if there is no such part.
fn merged( texts: &str , more: &str ) -> String {
	let mut texts = format!( "\n{texts}" );
	let mut parts: Vec<( &str , String )> = Vec::new();
	for line in more.lines().filter( |line| !line.is_empty() && !line.starts_with( '#' ) ) {
		if line.starts_with( ' ' ) {
			let ( _ , lines ) = parts.last_mut().expect( "a part comes first" );
			writeln!( lines , "{line}" ).expect( "a String takes it" );
		} else {
			parts.push( ( line , String::new() ) );
		}
	}
	for ( name , lines ) in parts {
		let start = format!( "\n{name}\n" );
		if texts.contains( &start ) {
			texts = texts.replacen( &start , &format!( "{start}{lines}" ) , 1 );
		} else {
			write!( texts , "{start}{lines}" ).expect( "a String takes it" );
		}
	}
	texts
}

fn collect( root: &Path , name: &str , files: &mut Vec<String> ) {
	let path = root.join( name );
	if !path.is_dir() {
		files.push( name.to_owned() );
		return;
	}
	for entry in fs::read_dir( &path ).expect( "the folder can be read" ) {
		let entry = entry.expect( "the folder can be read" ).file_name();
		let entry = entry.to_str().expect( "file names are UTF-8" );
		if !entry.starts_with( '.' ) {
			collect( root , &format!( "{name}/{entry}" ) , files );
		}
	}
}
