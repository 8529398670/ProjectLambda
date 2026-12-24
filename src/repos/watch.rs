//! Looks at every repo now and then, and has the newest state of each.

use std::collections::BTreeMap;
use std::path::{ Path , PathBuf };
use std::sync::Arc;
use std::thread::sleep;
use std::time::{ Duration , Instant };

use anyhow::{ Context as _ , Result , bail };

use super::git::{ self , Git };
use super::snapshot::stamp_of;
use super::{ Snapshot , Snapshots };
use crate::config::{ Repo , Source };
use crate::encryption::Uuid;
use crate::log;

/// How long the files of a folder must stay the same before they are read, so that nobody's
/// half saved work is.
const SETTLE: Duration = Duration::from_millis( 50 );
/// How often that is tried. After that they are read as they are.
const MOST_SETTLES: usize = 20;

/// The longest that a repo which cannot be reached is left alone.
const LONGEST_REST: Duration = Duration::from_secs( 10 * 60 );

/// Every repo of the settings.
#[ derive( Debug ) ]
pub struct Repos {
	data_dir: PathBuf ,
	all: BTreeMap<String , Known> ,
}

/// What the host knows of one repo.
#[ derive( Debug ) ]
struct Known {
	repo: Repo ,
	/// Its copy, if it is from Git.
	git: Option<Git> ,
	snapshot: Option<Arc<Snapshot>> ,
	/// Changes when a file of a folder does.
	stamp: Option<Uuid> ,
	next: Instant ,
	/// How often in a row it could not be read, and why.
	fails: u32 ,
	problem: Option<String> ,
}

impl Known {
	fn new( data_dir: &Path , repo: Repo ) -> Self {
		let git = match &repo.source {
			Source::Folder( _ ) => None ,
			#[ cfg( test ) ]
			Source::Git { address , .. } if address.starts_with( "file://" ) => {
				Some( Git::for_tests( git::folder_of( data_dir , &repo.name ) , 1_000_000_000 ) )
			}
			Source::Git { .. } => Some( Git::new( git::folder_of( data_dir , &repo.name ) ) ) ,
		};
		let next = Instant::now();
		Self { repo , git , snapshot: None , stamp: None , next , fails: 0 , problem: None }
	}

	/// Gives the newest state, if it is another one than before.
	fn look( &mut self ) -> Result<Option<Snapshot>> {
		let known = self.snapshot.as_ref().map( |snapshot| &snapshot.commit );
		let snapshot = match ( &self.repo.source , &self.git ) {
			( Source::Git { address , token } , Some( git ) ) => {
				let token = token.as_ref().map( |token| token.reveal() );
				let commit = git.fetch( git::Source { address , token } )?;
				if known == Some( &commit ) {
					return Ok( None );
				}
				Snapshot::of_commit( git , &commit )?
			}
			( Source::Folder( folder ) , _ ) => {
				let read = || stamp_of( folder ).with_context( || folder.display().to_string() );
				let mut stamp = read()?;
				if self.stamp == Some( stamp ) {
					return Ok( None );
				}
				for _ in 0..MOST_SETTLES {
					sleep( SETTLE );
					let now = read()?;
					if now == stamp {
						break;
					}
					stamp = now;
				}
				let snapshot = Snapshot::of_folder( folder )?;
				self.stamp = Some( stamp );
				if known == Some( &snapshot.commit ) {
					return Ok( None );
				}
				snapshot
			}
			( Source::Git { .. } , None ) => return Ok( None ) ,
		};
		if !snapshot.has_pieces() {
			// Also so that one mistake does not end everything that is live.
			bail!( "it has no pages and no lambdas in the folders pages and lambdas" );
		}
		Ok( Some( snapshot ) )
	}
}

impl Repos {
	#[ must_use ]
	pub fn new( data_dir: &Path , repos: Vec<Repo> ) -> Self {
		let mut all = Self { data_dir: data_dir.to_owned() , all: BTreeMap::new() };
		all.set( repos );
		all
	}

	/// Takes these in place of the ones before. Those that stay the same keep what is known.
	pub fn set( &mut self , repos: Vec<Repo> ) {
		let mut before = std::mem::take( &mut self.all );
		for repo in repos {
			let known = before.remove( &repo.name ).filter( |known| known.repo == repo );
			let known = known.unwrap_or_else( || Known::new( &self.data_dir , repo ) );
			self.all.insert( known.repo.name.clone() , known );
		}
	}

	/// Gets a repo that is not in the settings yet, to see whether that works.
	///
	/// # Errors
	///
	/// With a reason for the owner.
	pub fn try_out( data_dir: &Path , repo: Repo ) -> Result<()> {
		Known::new( data_dir , repo ).look().map( drop )
	}

	/// When the next one has to be looked at.
	#[ must_use ]
	pub fn next( &self ) -> Option<Instant> {
		self.all.values().map( |known| known.next ).min()
	}

	/// Has one looked at right away, or all of them.
	pub fn hurry( &mut self , name: Option<&str> ) {
		for known in
			self.all.values_mut().filter( |one| name.is_none_or( |name| one.repo.name == name ) )
		{
			known.next = Instant::now();
		}
	}

	/// Looks at every one whose time has come, and says whether anything is new.
	pub fn look( &mut self ) -> bool {
		let mut is_new = false;
		for ( name , known ) in &mut self.all {
			if known.next > Instant::now() {
				continue;
			}
			let mut found = known.look();
			let every = known.repo.check_every;
			match &found {
				Ok( _ ) => ( known.fails , known.problem ) = ( 0 , None ) ,
				Err( error ) => {
					let problem = format!( "{error:#}" );
					if known.problem.as_ref() != Some( &problem ) {
						log!( "[repos] {name} cannot be read: {problem}" );
						is_new = true;
					}
					known.problem = Some( problem );
					known.fails = ( known.fails + 1 ).min( 16 );
				}
			}
			let rest = every.saturating_mul( 1 << known.fails.saturating_sub( 1 ) );
			known.next = Instant::now() + rest.min( LONGEST_REST.max( every ) );
			if found.is_err() && known.snapshot.is_none() {
				// What it had when it could be reached is better than nothing.
				found = known.last();
			}
			if let Ok( Some( snapshot ) ) = found {
				known.snapshot = Some( Arc::new( snapshot ) );
				is_new = true;
			}
		}
		is_new
	}

	/// The newest state of each. One that could not be read yet is not there.
	#[ must_use ]
	pub fn snapshots( &self ) -> Snapshots {
		let found =
			|( name , known ): ( &String , &Known )| Some( ( name.clone() , known.snapshot.clone()? ) );
		self.all.iter().filter_map( found ).collect()
	}

	/// The name of each, with why it cannot be read, if so.
	#[ must_use ]
	pub fn problems( &self ) -> BTreeMap<String , Option<String>> {
		self.all.iter().map( |( name , known )| ( name.clone() , known.problem.clone() ) ).collect()
	}

	/// An earlier state of one.
	///
	/// # Errors
	///
	/// With a reason for the owner.
	pub fn at( &self , repo: &str , commit: &str ) -> Result<Snapshot> {
		let git = self.all.get( repo ).and_then( |known| known.git.as_ref() );
		let git = git.with_context( || format!( "{repo} is a folder, which has no commits" ) )?;
		if commit.len() < 7 || !commit.bytes().all( |byte| byte.is_ascii_hexdigit() ) {
			bail!( "a commit has at least 7 signs, each 0 to 9 or a to f, not {commit:?}" );
		}
		let whole = git.find( commit )?.with_context( || format!( "there is no commit {commit}" ) )?;
		Snapshot::of_commit( git , &whole )
	}

	/// Which files were moved since an older commit, as the old and the new path of each. There is
	/// nothing if Git cannot say.
	#[ must_use ]
	pub fn moved( &self , repo: &str , old: &str , new: &str ) -> Option<Vec<( String , String )>> {
		self.all.get( repo )?.git.as_ref()?.moved( old , new ).ok()
	}

	/// Remembers that everything of a commit is done.
	///
	/// # Errors
	///
	/// Those of Git.
	pub fn set_done( &self , repo: &str , commit: &str ) -> Result<()> {
		match self.all.get( repo ).and_then( |known| known.git.as_ref() ) {
			Some( git ) => git.set_done( commit ) ,
			None => Ok( () ) ,
		}
	}
}

impl Known {
	/// The state that was got last, from the copy of the host.
	fn last( &self ) -> Result<Option<Snapshot>> {
		let Some( git ) = &self.git else { return Ok( None ) };
		let Some( commit ) = git.newest()? else { return Ok( None ) };
		let snapshot = Snapshot::of_commit( git , &commit )?;
		Ok( snapshot.has_pieces().then_some( snapshot ) )
	}
}
