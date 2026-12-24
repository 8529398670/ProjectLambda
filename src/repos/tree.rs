//! The folder that somebody works in, before anything of it is pushed. Git is asked only what
//! would be pushed, with the settings that the person has.

use std::collections::{ BTreeMap , BTreeSet };
use std::io::Write as _;
use std::path::{ Path , PathBuf };
use std::process::{ Command , Output , Stdio };
use std::thread;

use anyhow::{ Context as _ , Result , bail };

use super::Snapshot;
use super::git::Git;

/// Which files Git leaves out, each with the file and the line that say so.
pub( crate ) type Ignored = BTreeMap<String , ( String , usize )>;

/// A folder with a repo, as a push would send it.
pub( crate ) struct Work {
	pub snapshot: Snapshot ,
	pub ignored: Ignored ,
	/// There is none if the folder belongs to no Git repo.
	pub tree: Option<Tree> ,
}

/// Reads a folder with a repo.
///
/// # Errors
///
/// If something in it cannot be read, or Git does not work.
pub( crate ) fn work( folder: &Path ) -> Result<Work> {
	let folder = folder.canonicalize().with_context( || folder.display().to_string() )?;
	let tree = Tree::of( &folder )?;
	let ( snapshot , ignored ) = Snapshot::of_work( &folder , tree.as_ref() )?;
	Ok( Work { snapshot , ignored , tree } )
}

/// A folder that belongs to a Git repo.
pub( crate ) struct Tree {
	folder: PathBuf ,
	/// Its commits. There is nothing if the folder is only a part of the repo.
	commits: Option<Git> ,
}

impl Tree {
	fn of( folder: &Path ) -> Result<Option<Self>> {
		let mut tree = Self { folder: folder.to_owned() , commits: None };
		let said = tree.git( &[ "rev-parse" , "--absolute-git-dir" , "--show-toplevel" ] , &[] )?;
		if !said.status.success() {
			return Ok( None );
		}
		let said = String::from_utf8( said.stdout )?;
		let mut lines = said.lines().map( PathBuf::from );
		if let ( Some( git ) , Some( top ) ) = ( lines.next() , lines.next() )
			&& top.canonicalize()? == folder
		{
			tree.commits = Some( Git::new( git ) );
		}
		Ok( Some( tree ) )
	}

	fn git( &self , words: &[ &str ] , input: &[ u8 ] ) -> Result<Output> {
		let mut command = Command::new( "git" );
		command.arg( "-C" ).arg( &self.folder ).args( words );
		// A hook has them, and they would lead to another folder.
		for name in [ "GIT_DIR" , "GIT_WORK_TREE" , "GIT_INDEX_FILE" , "GIT_PREFIX" ] {
			command.env_remove( name );
		}
		let mut child = command
			.stdin( Stdio::piped() )
			.stdout( Stdio::piped() )
			.stderr( Stdio::piped() )
			.spawn()
			.context( "git cannot be started" )?;
		let stdin = child.stdin.take();
		Ok( thread::scope( |scope| {
			// It may end before it has read everything, which its own answer shows.
			scope.spawn( move || stdin.map( |mut stdin| stdin.write_all( input ) ) );
			child.wait_with_output()
		} )? )
	}

	/// The parts of an answer that has a 0 after each. What is no UTF-8 is left out.
	fn parts( &self , words: &[ &str ] , input: &[ u8 ] , fine: &[ i32 ] ) -> Result<Vec<String>> {
		let said = self.git( words , input )?;
		if !said.status.code().is_some_and( |code| fine.contains( &code ) ) {
			bail!( "git {}: {}" , words[ 0 ] , String::from_utf8_lossy( &said.stderr ).trim() );
		}
		let parts = said.stdout.split( |byte| *byte == 0 ).filter( |part| !part.is_empty() );
		Ok( parts.filter_map( |part| String::from_utf8( part.to_vec() ).ok() ).collect() )
	}

	/// The folders that are repos of their own. A push sends only their names.
	pub( super ) fn submodules<'a>(
		&self ,
		paths: impl Iterator<Item = &'a String> ,
	) -> Result<BTreeSet<String>> {
		let listed = self.parts( &[ "ls-files" , "--stage" , "-z" ] , &[] , &[ 0 ] )?;
		let counts = |path: &str| {
			[ "pages/" , "lambdas/" , "shared/" ].iter().any( |start| path.starts_with( start ) )
		};
		let known = listed.iter().filter( |line| line.starts_with( "160000 " ) );
		let known = known.filter_map( |line| Some( line.split_once( '\t' )?.1.to_owned() ) );
		let mut found: BTreeSet<_> = known.filter( |path| counts( path ) ).collect();
		let mut seen = BTreeSet::new();
		for path in paths {
			// The first / ends the name of a folder such as pages.
			for ( at , _ ) in path.match_indices( '/' ).skip( 1 ) {
				let above = &path[ ..at ];
				if seen.insert( above ) && self.folder.join( above ).join( ".git" ).exists() {
					found.insert( above.to_owned() );
				}
			}
		}
		Ok( found )
	}

	pub( super ) fn ignored<'a>( &self , paths: impl Iterator<Item = &'a String> ) -> Result<Ignored> {
		let input: String = paths.map( |path| format!( "{path}\0" ) ).collect();
		let words = [ "check-ignore" , "--verbose" , "-z" , "--stdin" ];
		// It ends with 1 if nothing is ignored. An empty part would be left out, and there is
		// none, because every answer comes from a line of a file.
		let parts = self.parts( &words , input.as_bytes() , &[ 0 , 1 ] )?;
		let mut ignored = Ignored::new();
		for answer in parts.as_chunks::<4>().0 {
			// A pattern with ! takes a file back in.
			if !answer[ 2 ].starts_with( '!' ) {
				let line = answer[ 1 ].parse().unwrap_or( 0 );
				ignored.insert( answer[ 3 ].clone() , ( answer[ 0 ].clone() , line ) );
			}
		}
		Ok( ignored )
	}

	/// The paths that differ from what was pushed last, also those of files that are gone.
	/// There is nothing if the branch was never pushed.
	pub fn changed( &self ) -> Result<Option<BTreeSet<String>>> {
		let words = [ "rev-parse" , "--verify" , "--quiet" , "@{upstream}" ];
		if !self.git( &words , &[] )?.status.success() {
			return Ok( None );
		}
		let words =
			[ "diff" , "--name-only" , "--no-renames" , "--relative" , "-z" , "@{upstream}" , "--" ];
		let mut changed = self.parts( &words , &[] , &[ 0 ] )?;
		let words = [ "ls-files" , "--others" , "--exclude-standard" , "-z" ];
		changed.extend( self.parts( &words , &[] , &[ 0 ] )? );
		Ok( Some( changed.into_iter().collect() ) )
	}

	/// An earlier state. There is nothing if the folder is only a part of a repo.
	pub fn at( &self , commit: &str ) -> Option<Result<Snapshot>> {
		Some( Snapshot::at( self.commits.as_ref()? , commit ) )
	}
}
