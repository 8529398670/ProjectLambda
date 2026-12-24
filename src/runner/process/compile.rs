//! Makes the `main` of a lambda in Rust or Go on this machine, which its image does elsewhere.

use std::env;
use std::path::{ Path , PathBuf };
use std::process::{ Command , Stdio };

use anyhow::{ Context as _ , Result };

use crate::json::Json;

/// How much of what a compiler says is shown, in signs.
const LONGEST_REASON: usize = 300;

/// What came out of it.
pub enum Compiled {
	/// The program. The next one can take its place, so it has to be copied.
	Main( PathBuf ) ,
	/// Only the image can make it, for this reason.
	Not( String ) ,
	/// The compiler found something wrong.
	Broken( String ) ,
}

/// Compiles the lambda in this folder.
///
/// # Errors
///
/// If this user has no home folder, or the compiler cannot be waited for.
pub fn compile( folder: &Path ) -> Result<Compiled> {
	let mut command;
	let is_rust = folder.join( "Cargo.toml" ).exists();
	if is_rust {
		command = Command::new( "cargo" );
		command.args( [ "build" , "--release" , "--message-format=json-render-diagnostics" ] );
		// What it uses from others is compiled only once.
		let home = env::home_dir().context( "this user has no home folder" )?;
		command.arg( "--target-dir" ).arg( home.join( ".cache/projectlambda/check" ) );
	} else if folder.join( "go.mod" ).exists() {
		command = Command::new( "go" );
		command.args( [ "build" , "-o" , "main" , "." ] );
	} else {
		let why = "only its image can make its main. The host builds that after a push";
		return Ok( Compiled::Not( why.to_owned() ) );
	}
	let program = command.get_program().to_string_lossy().into_owned();
	let output = match command.current_dir( folder ).stdin( Stdio::null() ).output() {
		Ok( output ) => output ,
		Err( error ) => {
			let why = format!( "{program} cannot be started on this machine: {error}" );
			return Ok( Compiled::Not( why ) );
		}
	};
	if !output.status.success() {
		let said = String::from_utf8_lossy( &output.stderr );
		// Go has no word for it, and begins with the name of the package.
		let lines: Vec<_> = said
			.lines()
			.filter( |line| !line.starts_with( '#' ) && !line.trim().is_empty() )
			.collect();
		let first = lines.iter().position( |line| line.starts_with( "error" ) ).unwrap_or( 0 );
		let shown = lines[ first.min( lines.len() ).. ].iter().take( 2 ).map( |line| line.trim() );
		let shown: String =
			shown.collect::<Vec<_>>().join( " " ).chars().take( LONGEST_REASON ).collect();
		return Ok( Compiled::Broken( format!( "it does not compile: {shown}" ) ) );
	}
	if !is_rust {
		return Ok( Compiled::Main( folder.join( "main" ) ) );
	}
	let said = String::from_utf8_lossy( &output.stdout );
	let programs: Vec<_> = said
		.lines()
		.filter_map( |line| match Json::parse( line.as_bytes() ) {
			Ok( Json::Object( mut about ) ) => match about.remove( "executable" ) {
				Some( Json::Text( path ) ) => Some( PathBuf::from( path ) ) ,
				_ => None ,
			} ,
			_ => None ,
		} )
		.collect();
	Ok( match programs.as_slice() {
		[ one ] => Compiled::Main( one.clone() ) ,
		_ => Compiled::Not( format!(
			"it makes {} programs, and only its Dockerfile says which is main" ,
			programs.len()
		) ) ,
	} )
}
