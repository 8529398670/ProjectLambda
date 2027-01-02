//! What works on one lambda in the folder of a repo: calling it, and knowing from which files a
//! `main.wasm` was built.

use std::io::{ self , Read as _ , Write };
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{ Result , bail , ensure };

use super::REPO;
use crate::config::units::MB;
use crate::encryption::{ Uuid , code_hash };
use crate::pieces::{ Code , Declared , Note , Package , PieceKind , Place , SHARED , gather , read_code };
use crate::repos::{ SETTINGS , Snapshot };
use crate::runner::{ End , Limits , ProcessRunner , Runner as _ , Start };

/// What was built from the other files.
const BUILT: &str = "main.wasm";
/// Has the hash of those, which `host built-from` prints.
const BUILT_FROM: &str = "main.wasm.from";

/// The most that the lambda can answer, in bytes.
const MOST: u64 = 100 * MB;

fn read( repo: &Path , path: &str ) -> Result<Package> {
	let repos = [ ( REPO.to_owned() , Arc::new( Snapshot::of_folder( repo )? ) ) ].into();
	gather( &repos , REPO , path , PieceKind::Lambda )
		.map_err( |notes| anyhow::Error::msg( notes ).context( path.to_owned() ) )
}

/// Is `host call`: gives a lambda the call that is on stdin, on this machine and without a sandbox,
/// and writes its answer to `out`.
///
/// # Errors
///
/// If it cannot be called, or has no answer.
pub fn call( repo: &Path , path: &str , out: &mut dyn Write ) -> Result<()> {
	let package = read( repo , path )?;
	let read = read_code( PieceKind::Lambda , REPO , &package.code , &package.defaults )
		.map_err( anyhow::Error::msg )?;
	let mut input = Vec::new();
	io::stdin().read_to_end( &mut input )?;
	if input.last() != Some( &b'\n' ) {
		input.push( b'\n' );
	}
	let place = super::run::Place::make()?;
	let file = place.0.join( "code.tar" );
	std::fs::write( &file , &package.packed )?;
	let needs = read.declared.needs;
	let runner = ProcessRunner::default();
	let mut sandbox = runner.start( &Start {
		id: Uuid::random() ,
		package: &file ,
		version: package.version ,
		has_dockerfile: read.has_dockerfile ,
		image: None ,
		is_wasm: read.is_wasm ,
		memory: needs.memory.unwrap_or( 64 * MB ) ,
		cpu: 1 ,
		scratch: 0 ,
		longest: Duration::from_secs( 24 * 60 * 60 ) ,
		is_warm: false ,
	})?;
	let time = if read.declared.jobs_only { read.declared.max_run } else { read.declared.timeout };
	let limits = Limits { output: MOST , time , stop: None };
	let outcome = sandbox.call( input.into() , &limits , &mut |part| {
		let _ = io::stderr().write_all( part );
	});
	sandbox.end();
	out.write_all( &outcome.stdout )?;
	match outcome.end {
		End::Answered | End::Exited( Some( 0 ) ) => Ok( () ) ,
		End::NotStarted( why ) => bail!( "{path} did not start: {why}" ) ,
		end => bail!( "{path} ended with {end:?}" ) ,
	}
}

/// Is `host built-from`: prints what belongs into `main.wasm.from` right after a build.
///
/// # Errors
///
/// If the files cannot be read.
pub fn built_from( repo: &Path , path: &str , out: &mut dyn Write ) -> Result<()> {
	let code = read( repo , path )?.code;
	ensure!( code.files.contains_key( BUILT ) , "{path} has no {BUILT}" );
	Ok( writeln!( out , "{}" , hash_of( &code ) )? )
}

/// Stands for all files of a lambda that a build can use, with those of its shared folders.
fn hash_of( code: &Code ) -> Uuid {
	let mut all = Vec::new();
	for ( path , file ) in &code.files {
		if ![ SETTINGS , BUILT , BUILT_FROM ].contains( &path.as_str() ) {
			all.extend( format!( "{path}\0{}\0" , file.body.len() ).bytes() );
			all.extend_from_slice( &file.body );
		}
	}
	code_hash( &all )
}

/// What is wrong with the `main.wasm` of a lambda that has its source beside it: it is not the one
/// that this source makes.
pub( super ) fn look_at_built( code: &Code , declared: &Declared ) -> Option<Note> {
	code.files.get( BUILT )?;
	// A shared folder that is in another repo may not be here.
	let is_here = |last: &String| {
		let folder = format!( "{SHARED}/{last}/" );
		code.files.keys().any( |path| path.starts_with( &folder ) )
	};
	if !declared.shared.keys().all( is_here ) {
		return None;
	}
	let message = match code.files.get( BUILT_FROM ) {
		Some( from ) if *hash_of( code ).to_string().as_bytes() == *from.body.trim_ascii() => {
			return None;
		}
		Some( _ ) => {
			"it was built from other files than those beside it. Build it again with scripts/wasm.sh"
		}
		None if code.files.contains_key( "Cargo.toml" ) => {
			"nothing says from which files it was built. Build it with scripts/wasm.sh, which writes main.wasm.from"
		}
		None => return None ,
	};
	Some( Note::new( Place::File( BUILT.to_owned() ) , 0 , message ) )
}
