//! The wall, with Landlock.
//!
//! The rules are built before the fork, so the child only has to lock itself in. A kernel
//! without Landlock, or without one of these rights, keeps as much as it has. The runner says so
//! when it starts.
#![ allow( unsafe_code ) ]

use std::io;
use std::os::unix::process::CommandExt as _;
use std::path::{ Path , PathBuf };
use std::process::Command;

use anyhow::{ Context as _ , Result };
use landlock::{
	ABI , Access as _ , AccessFs , BitFlags , CompatLevel , Compatible as _ , PathBeneath , PathFd ,
	Ruleset , RulesetAttr as _ , RulesetCreated , RulesetCreatedAttr as _ , Scope ,
};

use super::Wall;

pub fn around( wall: &Wall , command: &mut Command ) -> Result<()> {
	let mut rules = Some( build( wall ).context( "the wall around a process" )? );
	// SAFETY: the closure only locks the already-built ruleset into the new process, with
	// two system calls. It takes no lock and touches no state of another thread. Only the
	// way out after an error allocates.
	unsafe {
		command.pre_exec( move || {
			let rules = rules.take().ok_or_else( || io::Error::other( "the wall is gone" ) )?;
			rules.restrict_self().map_err( io::Error::other )?;
			Ok( () )
		} );
	}
	Ok( () )
}

pub fn check() -> Result<()> {
	start( CompatLevel::HardRequirement )?;
	Ok( () )
}

/// Rules that allow nothing yet.
fn start( level: CompatLevel ) -> Result<RulesetCreated> {
	Ok( Ruleset::default()
		.set_compatibility( level )
		.handle_access( AccessFs::from_all( ABI::V5 ) )?
		.scope( Scope::AbstractUnixSocket | Scope::Signal )?
		.create()? )
}

fn build( wall: &Wall ) -> Result<RulesetCreated> {
	let read = AccessFs::ReadFile | AccessFs::ReadDir;
	let mut rules = start( CompatLevel::BestEffort )?;
	for ( paths , access ) in [
		( &wall.own , AccessFs::from_all( ABI::V5 ) ) ,
		( &wall.reads , read ) ,
		( &wall.writes , read | AccessFs::WriteFile | AccessFs::Truncate ) ,
		( &wall.runs , read | AccessFs::Execute ) ,
		( &wall.devices , AccessFs::ReadFile | AccessFs::WriteFile | AccessFs::IoctlDev ) ,
	] {
		rules = add( rules , paths , access )?;
	}
	Ok( rules )
}

/// Opens each file now, before the fork.
fn add(
	mut rules: RulesetCreated ,
	paths: &[ PathBuf ] ,
	access: BitFlags<AccessFs> ,
) -> Result<RulesetCreated> {
	for path in paths {
		let path: &Path = path;
		let file = PathFd::new( path ).with_context( || path.display().to_string() )?;
		rules = rules.add_rule( PathBeneath::new( file , access ) )?;
	}
	Ok( rules )
}

#[ cfg( test ) ]
mod tests {
	use std::fs;

	use super::*;

	/// Runs a line of shell in a folder with three files, and says whether it went well.
	fn goes( line: &str , has_wall: bool ) -> bool {
		let folder = tempfile::tempdir().unwrap();
		let at = |name: &str| folder.path().join( name );
		fs::create_dir( at( "own" ) ).unwrap();
		for name in [ "read" , "write" , "other" ] {
			fs::write( at( name ) , name ).unwrap();
		}
		let mut command = Command::new( "/bin/sh" );
		command.args( [ "-c" , line ] ).current_dir( folder.path() );
		if has_wall {
			let system = [ "/bin" , "/lib" , "/lib64" , "/usr" ].map( PathBuf::from );
			let wall = Wall {
				own: vec![ at( "own" ) ] ,
				reads: vec![ at( "read" ) ] ,
				writes: vec![ at( "write" ) ] ,
				runs: system.into_iter().filter( |path| path.exists() ).collect() ,
				devices: Vec::new() ,
			};
			wall.around( &mut command ).unwrap();
		}
		command.output().unwrap().status.success()
	}

	#[ test ]
	fn only_what_is_allowed_goes_through() {
		check().expect( "this test needs a kernel with Landlock" );
		for ( line , wanted ) in [
			( "cat read" , true ) ,
			( "echo a >>write" , true ) ,
			( "echo a >own/new && rm own/new" , true ) ,
			( "echo a >>read" , false ) ,
			( "rm write" , false ) ,
			( "cat other" , false ) ,
			( "echo a >new" , false ) ,
			( "mv own/../other own/other" , false ) ,
			( "ls ." , false ) ,
			( "cat /proc/self/status" , false ) ,
			// Its parent, which has the same user.
			( "kill -0 $PPID" , false ) ,
		] {
			assert!( goes( line , false ) , "{line} does not work without a wall either" );
			assert_eq!( goes( line , true ) , wanted , "{line}" );
		}
	}

	#[ test ]
	fn a_file_that_is_not_there() {
		let wall = Wall { reads: vec![ "/not/there".into() ] , ..Wall::default() };
		assert!( wall.around( &mut Command::new( "/bin/true" ) ).is_err() );
	}
}
