//! Runs `git` for the copies of repos. It gets nothing of the machine's own settings, runs no
//! hooks, and never checks anything out.

use std::collections::{ BTreeMap , BTreeSet };
use std::fs;
use std::io::{ self , BufRead as _ , BufReader , Read , Write as _ };
use std::os::unix::process::CommandExt as _;
use std::path::{ Path , PathBuf };
use std::process::{ Child , Command , Output , Stdio };
use std::sync::atomic::{ AtomicBool , Ordering };
use std::sync::{ Arc , Mutex , PoisonError };
use std::thread;
use std::time::{ Duration , Instant };

use anyhow::{ Context as _ , Result , bail , ensure };
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use bytes::Bytes;
use rustix::process::{ Pid , Signal , kill_process_group };
use zeroize::Zeroizing;

use super::snapshot::{ Entry , What };
use crate::disk::used;
use crate::log;

/// The longest that one run may take.
const LONGEST: Duration = Duration::from_secs( 2 * 60 );
/// The most that the copy of one repo takes on the disk, in bytes.
const LARGEST: u64 = 1_000_000_000;
/// How often a run is looked at.
const LOOK: Duration = Duration::from_millis( 100 );
/// The most of its messages that is read, in bytes.
const MESSAGES: u64 = 100_000;
/// The same for a list of files.
const MOST_LISTED: u64 = 20_000_000;
/// The most files that count in one repo.
pub( crate ) const MOST_FILES: usize = 50_000;

/// What the host keeps in a copy: the newest commit, and the one whose release is done. The
/// second is there for when a forced push removes it from the branch.
const NEWEST: &str = "refs/host/newest";
const DONE: &str = "refs/host/done";

/// Where to get a repo.
#[ derive( Clone , Copy , Debug ) ]
pub( super ) struct Source<'a> {
	pub address: &'a str ,
	pub token: Option<&'a str> ,
}

/// The copy of one repo.
#[ derive( Clone , Debug ) ]
pub( super ) struct Git {
	folder: PathBuf ,
	/// The ways that it may use to get something.
	protocols: &'static str ,
	largest: u64 ,
	/// Only one at a time gets something into the copy.
	busy: Arc<Mutex<()>> ,
}

/// Why a run was ended.
#[ derive( Debug , PartialEq , Eq ) ]
enum Ended {
	TooLong ,
	TooLarge ,
	SaysTooMuch ,
}

impl Git {
	pub fn new( folder: PathBuf ) -> Self {
		Self { folder , protocols: "https" , largest: LARGEST , busy: Arc::default() }
	}

	/// One that also gets repos from folders of this machine.
	#[ cfg( test ) ]
	pub fn for_tests( folder: PathBuf , largest: u64 ) -> Self {
		Self { folder , protocols: "file:http" , largest , busy: Arc::default() }
	}

	/// Prepares a run that sees only what it is given here.
	fn command( &self , token: Option<&str> ) -> Command {
		let mut command = Command::new( "git" );
		command.env_clear().arg( "--git-dir" ).arg( &self.folder );
		if let Some( path ) = std::env::var_os( "PATH" ) {
			command.env( "PATH" , path );
		}
		for ( name , value ) in [
			( "GIT_CONFIG_NOSYSTEM" , "1" ) ,
			( "GIT_CONFIG_GLOBAL" , "/dev/null" ) ,
			( "GIT_TERMINAL_PROMPT" , "0" ) ,
			( "GIT_ALLOW_PROTOCOL" , self.protocols ) ,
			( "GIT_NO_REPLACE_OBJECTS" , "1" ) ,
			( "LC_ALL" , "C" ) ,
		] {
			command.env( name , value );
		}
		let mut settings = vec![
			( "core.hooksPath" , "/dev/null".to_owned() ) ,
			( "credential.helper" , String::new() ) ,
			( "fetch.fsckObjects" , "true".to_owned() ) ,
			( "transfer.fsckObjects" , "true".to_owned() ) ,
			( "http.followRedirects" , "false".to_owned() ) ,
			// A server that says nothing for half a minute is not waited for.
			( "http.lowSpeedLimit" , "1".to_owned() ) ,
			( "http.lowSpeedTime" , "30".to_owned() ) ,
			( "gc.auto" , "0".to_owned() ) ,
			( "maintenance.auto" , "false".to_owned() ) ,
			( "diff.renameLimit" , "5000".to_owned() ) ,
		];
		if let Some( token ) = token {
			let pair = Zeroizing::new( format!( "x-access-token:{token}" ) );
			let header = format!( "Authorization: Basic {}" , STANDARD.encode( &*pair ) );
			settings.push( ( "http.extraHeader" , header ) );
		}
		// In its environment nobody else on the machine can read the token, unlike in its words.
		command.env( "GIT_CONFIG_COUNT" , settings.len().to_string() );
		for ( at , ( name , value ) ) in settings.into_iter().enumerate() {
			command.env( format!( "GIT_CONFIG_KEY_{at}" ) , name );
			command.env( format!( "GIT_CONFIG_VALUE_{at}" ) , value );
		}
		command.stdin( Stdio::null() ).stdout( Stdio::piped() ).stderr( Stdio::piped() );
		// So that everything it starts can be ended with it.
		command.process_group( 0 );
		command
	}

	/// Runs one to its end, or ends it when it takes too much, or says more than `most` bytes. What
	/// it is given on stdin is `input`.
	fn run(
		&self ,
		mut command: Command ,
		input: Vec<u8> ,
		most: u64 ,
	) -> Result<Result<Output , Ended>> {
		if !input.is_empty() {
			command.stdin( Stdio::piped() );
		}
		let mut child = command.spawn().context( "git cannot be started" )?;
		let ( stdin , stdout , stderr ) =
			( child.stdin.take() , child.stdout.take() , child.stderr.take() );
		let says_too_much = AtomicBool::new( false );
		thread::scope( |scope| {
			let says_too_much = &says_too_much;
			// It may end before it has read everything, which its own answer shows.
			scope.spawn( move || stdin.map( |mut stdin| stdin.write_all( &input ) ) );
			let stdout = scope.spawn( move || read_all( stdout , most , says_too_much ) );
			let stderr =
				scope.spawn( move || read_all( stderr , MESSAGES , &AtomicBool::new( false ) ) );
			let ended = self.watch( &mut child , says_too_much );
			if !matches!( ended , Ok( None ) ) {
				kill( &child );
			}
			let status = child.wait()?;
			let read = |part: thread::ScopedJoinHandle<'_ , io::Result<Vec<u8>>>| {
				part.join().map_err( |_| anyhow::anyhow!( "a reader of git stopped" ) )
			};
			let ( stdout , stderr ) = ( read( stdout )?? , read( stderr )?? );
			Ok( match ended? {
				Some( why ) => Err( why ) ,
				None if says_too_much.load( Ordering::Relaxed ) => Err( Ended::SaysTooMuch ) ,
				None => Ok( Output { status , stdout , stderr } ) ,
			})
		})
	}

	fn watch( &self , child: &mut Child , says_too_much: &AtomicBool ) -> Result<Option<Ended>> {
		let started = Instant::now();
		let mut looks = 0_u32;
		while child.try_wait()?.is_none() {
			if started.elapsed() > LONGEST {
				return Ok( Some( Ended::TooLong ) );
			}
			if says_too_much.load( Ordering::Relaxed ) {
				return Ok( Some( Ended::SaysTooMuch ) );
			}
			looks += 1;
			if looks.is_multiple_of( 5 ) && self.is_too_large() {
				return Ok( Some( Ended::TooLarge ) );
			}
			// Most runs are over at once.
			thread::sleep( if looks < 20 { LOOK / 20 } else { LOOK } );
		}
		Ok( self.is_too_large().then_some( Ended::TooLarge ) )
	}

	/// Files come and go while it runs, so one that cannot be read right now is no error.
	fn is_too_large( &self ) -> bool {
		used( &self.folder ).is_ok_and( |used| used > self.largest )
	}

	/// Runs one that has to work, and gives what it wrote, which can be `most` bytes.
	fn ask( &self , words: &[ &str ] , input: Vec<u8> , most: u64 ) -> Result<Vec<u8>> {
		let mut command = self.command( None );
		command.args( words );
		match self.run( command , input , most )? {
			Ok( output ) if output.status.success() => Ok( output.stdout ) ,
			Ok( output ) => bail!( "git {}: {}" , words[ 0 ] , said( &output ) ) ,
			Err( Ended::TooLong ) => bail!( "git {} took too long" , words[ 0 ] ) ,
			Err( Ended::TooLarge ) => bail!( "{}" , self.too_large() ) ,
			Err( Ended::SaysTooMuch ) => bail!( "it has too many files" ) ,
		}
	}

	fn too_large( &self ) -> String {
		format!( "it takes more than {} MB" , self.largest / 1_000_000 )
	}

	/// Gets what is new, and gives the commit that the main branch is at.
	///
	/// # Errors
	///
	/// With a reason for the owner. The copy is as before then, or is gone if it was too large.
	pub fn fetch( &self , source: Source ) -> Result<String> {
		// It guards nothing that a panic could leave half done.
		let _busy = self.busy.lock().unwrap_or_else( PoisonError::into_inner );
		let had_one = self.folder.join( "HEAD" ).exists();
		match self.try_fetch( source ) {
			Ok( Err( Ended::TooLarge ) ) if had_one => {
				// Only what old commits have left there may be too much.
				self.remove()?;
				match self.try_fetch( source )? {
					Ok( commit ) => return Ok( commit ) ,
					Err( Ended::TooLong ) => bail!( "it took longer than 2 minutes" ) ,
					Err( _ ) => {}
				}
			}
			Ok( Ok( commit ) ) => return Ok( commit ) ,
			Ok( Err( Ended::TooLong ) ) => bail!( "it took longer than 2 minutes" ) ,
			Ok( Err( _ ) ) => {}
			// A power cut can leave a copy that no fetch mends.
			Err( error ) if had_one && self.is_damaged() => {
				log!( "[error] a copy of a repo is made anew, because it is damaged: {error:#}" );
				self.remove()?;
				if let Ok( commit ) = self.try_fetch( source )? {
					return Ok( commit );
				}
			}
			Err( error ) => return Err( error ) ,
		}
		self.remove()?;
		bail!( self.too_large() )
	}

	fn remove( &self ) -> io::Result<()> {
		match fs::remove_dir_all( &self.folder ) {
			Err( error ) if error.kind() != io::ErrorKind::NotFound => Err( error ) ,
			_ => Ok( () ) ,
		}
	}

	/// Whether something is wrong with the copy itself. If that cannot be found out, nothing is.
	fn is_damaged( &self ) -> bool {
		let mut command = self.command( None );
		command.args( [ "fsck" , "--connectivity-only" , "--no-dangling" , "--no-progress" ] );
		let output = self.run( command , Vec::new() , MOST_LISTED );
		matches!( output , Ok( Ok( output ) ) if !output.status.success() )
	}

	fn try_fetch( &self , source: Source ) -> Result<Result<String , Ended>> {
		if !self.folder.join( "HEAD" ).exists() {
			// One that was cut off while it was made.
			self.remove()?;
			crate::store::private_folder( &self.folder )?;
			self.ask( &[ "init" , "--quiet" , "--bare" , "--template=" ] , Vec::new() , MOST_LISTED )?;
		}
		self.unlock();
		let mut command = self.command( source.token );
		command.args( [ "fetch" , "--quiet" , "--no-tags" , "--no-recurse-submodules" ] );
		command.args( [ "--no-write-fetch-head" , "--end-of-options" , source.address ] );
		command.arg( format!( "+HEAD:{NEWEST}" ) );
		let output = self.run( command , Vec::new() , MOST_LISTED );
		self.sweep();
		let output = match output? {
			Ok( output ) => output ,
			Err( why ) => return Ok( Err( why ) ) ,
		};
		if !output.status.success() {
			bail!( explain( &said( &output ) , source.token.is_some() ) );
		}
		let commit = self.find( NEWEST )?.context( "it has no commit yet" )?;
		Ok( Ok( commit ) )
	}

	/// Removes the locks that a run has left that was ended. No other one goes now.
	fn unlock( &self ) {
		for folder in [ self.folder.clone() , self.folder.join( "refs/host" ) ] {
			for entry in fs::read_dir( folder ).into_iter().flatten().flatten() {
				if entry.path().extension().is_some_and( |end| end == "lock" ) {
					let _ = fs::remove_file( entry.path() );
				}
			}
		}
	}

	/// Removes what a run that was ended has left.
	fn sweep( &self ) {
		let Ok( entries ) = fs::read_dir( self.folder.join( "objects/pack" ) ) else { return };
		for entry in entries.flatten() {
			if entry.file_name().to_string_lossy().starts_with( "tmp_" ) {
				// It is tried again after the next one.
				let _ = fs::remove_file( entry.path() );
			}
		}
	}

	/// The whole name of a commit, if it is there and no other starts like it.
	pub fn find( &self , commit: &str ) -> Result<Option<String>> {
		let mut command = self.command( None );
		command.args( [ "rev-parse" , "--verify" , "--quiet" , "--end-of-options" ] );
		command.arg( format!( "{commit}^{{commit}}" ) );
		let output = self.run( command , Vec::new() , MOST_LISTED )?;
		let Ok( output ) = output else { bail!( "git rev-parse did not end well" ) };
		let name = String::from_utf8( output.stdout )?.trim().to_owned();
		Ok( ( output.status.success() && !name.is_empty() ).then_some( name ) )
	}

	/// The commit that was got last.
	pub fn newest( &self ) -> Result<Option<String>> {
		if self.folder.join( "HEAD" ).exists() { self.find( NEWEST ) } else { Ok( None ) }
	}

	/// Remembers the commit whose release is done.
	pub fn set_done( &self , commit: &str ) -> Result<()> {
		self.ask( &[ "update-ref" , DONE , commit ] , Vec::new() , MOST_LISTED ).map( drop )
	}

	/// Everything in a commit that counts, by its path. What has a name that is no UTF-8 is left out.
	pub fn entries( &self , commit: &str ) -> Result<BTreeMap<String , Entry>> {
		let words = [ "ls-tree" , "-r" , "-z" , "-l" , "--full-tree" , commit , "--" ];
		let words = [ &words[ .. ] , &[ "pages" , "lambdas" , "shared" , super::SETTINGS ] ].concat();
		let listed = self.ask( &words , Vec::new() , MOST_LISTED )?;
		let mut entries = BTreeMap::new();
		for line in listed.split( |byte| *byte == 0 ).filter( |line| !line.is_empty() ) {
			let Ok( line ) = str::from_utf8( line ) else { continue };
			let ( about , path ) = line.split_once( '\t' ).context( "git ls-tree" )?;
			let about: Vec<_> = about.split_whitespace().collect();
			let [ mode , _ , object , size ] = about[ .. ] else { bail!( "git ls-tree: {line}" ) };
			let what = match mode {
				"100644" | "100664" => What::File { runs: false } ,
				"100755" => What::File { runs: true } ,
				"120000" => What::Link ,
				_ => What::Other ,
			};
			ensure!( entries.len() < MOST_FILES , "it has more than {MOST_FILES} files" );
			let entry =
				Entry { what , size: size.parse().unwrap_or( 0 ) , object: object.to_owned() };
			entries.insert( path.to_owned() , entry );
		}
		Ok( entries )
	}

	/// Reads some objects, which are so many bytes together.
	pub fn objects( &self , names: &BTreeSet<String> , size: u64 ) -> Result<BTreeMap<String , Bytes>> {
		let mut found = BTreeMap::new();
		if names.is_empty() {
			return Ok( found );
		}
		let input: String = names.iter().map( |name| format!( "{name}\n" ) ).collect();
		// With each comes a line about it.
		let most = size + 200 * names.len() as u64;
		let answer = self.ask( &[ "cat-file" , "--batch" ] , input.into_bytes() , most )?;
		let answer = Bytes::from( answer );
		let mut at = 0;
		for name in names {
			let line = answer[ at.. ].split( |byte| *byte == b'\n' ).next().unwrap_or_default();
			let text = str::from_utf8( line )?;
			let size: usize = text
				.strip_prefix( &format!( "{name} blob " ) )
				.with_context( || format!( "the object {name} cannot be read" ) )?
				.parse()?;
			let start = at + line.len() + 1;
			ensure!( start + size < answer.len() , "the object {name} is cut off" );
			found.insert( name.clone() , answer.slice( start..start + size ) );
			at = start + size + 1;
		}
		Ok( found )
	}

	/// Which files were moved between two commits, as the old and the new path of each.
	pub fn moved( &self , old: &str , new: &str ) -> Result<Vec<( String , String )>> {
		let words = [ "diff-tree" , "-r" , "-M" , "-z" , "--name-status" , "--diff-filter=R" , old , new ];
		let said = self.ask( &words , Vec::new() , MOST_LISTED )?;
		let text = String::from_utf8_lossy( &said );
		let mut parts = text.split( '\0' );
		let mut moved = Vec::new();
		while let ( Some( _ ) , Some( from ) , Some( to ) ) = ( parts.next() , parts.next() , parts.next() ) {
			moved.push( ( from.to_owned() , to.to_owned() ) );
		}
		Ok( moved )
	}
}

fn kill( child: &Child ) {
	if let Some( group ) = i32::try_from( child.id() ).ok().and_then( Pid::from_raw ) {
		// It can have ended by itself.
		let _ = kill_process_group( group , Signal::KILL );
	}
}

/// Reads to the end, but keeps no more than `most` bytes, and notes if there are more.
fn read_all( from: Option<impl Read> , most: u64 , has_more: &AtomicBool ) -> io::Result<Vec<u8>> {
	let mut kept = Vec::new();
	if let Some( from ) = from {
		let mut from = BufReader::new( from );
		( &mut from ).take( most ).read_to_end( &mut kept )?;
		while !from.fill_buf()?.is_empty() {
			has_more.store( true , Ordering::Relaxed );
			let read = from.buffer().len();
			from.consume( read );
		}
	}
	Ok( kept )
}

/// The messages of a run in one line, without the signs that control a terminal.
fn said( output: &Output ) -> String {
	let text = String::from_utf8_lossy( &output.stderr );
	let lines: Vec<_> = text.lines().map( str::trim ).filter( |line| !line.is_empty() ).collect();
	lines.join( "; " ).chars().filter( |sign| !sign.is_control() ).take( 1000 ).collect()
}

/// Says what to do about the usual reasons why a repo cannot be got.
fn explain( said: &str , has_token: bool ) -> String {
	let is = |parts: &[ &str ]| parts.iter().any( |part| said.contains( part ) );
	if is( &[ "Authentication failed" , "could not read Username" , "error: 401" , "error: 403" ] ) {
		return if has_token {
			"its token was refused. Make a new one that can read this repo".to_owned()
		} else {
			"it is private or is not there. A private one needs a token".to_owned()
		};
	}
	if is( &[ "error: 404" , "not found" , "does not appear to be a git repository" ] ) {
		return "there is no such repo, or the token cannot read it".to_owned();
	}
	if is( &[ "couldn't find remote ref HEAD" ] ) {
		return "its main branch is gone, or it has no commit yet".to_owned();
	}
	if is( &[ "unable to update url base from redirection" , "error: 301" , "error: 302" ] ) {
		return "it has moved. Change its address in config.yaml".to_owned();
	}
	format!( "git: {said}" )
}

/// The folder with the copy of one repo.
pub( super ) fn folder_of( data_dir: &Path , repo: &str ) -> PathBuf {
	data_dir.join( "repos" ).join( format!( "{repo}.git" ) )
}

/// Every repo of which there is a copy, with the commits that the host knows in it.
pub( crate ) fn histories( data_dir: &Path ) -> Result<Vec<( String , String )>> {
	let mut found = Vec::new();
	let entries = match fs::read_dir( data_dir.join( "repos" ) ) {
		Err( error ) if error.kind() == io::ErrorKind::NotFound => return Ok( found ) ,
		entries => entries? ,
	};
	for entry in entries {
		let name = entry?.file_name();
		let Some( name ) = name.to_str().and_then( |name| name.strip_suffix( ".git" ) ) else {
			continue;
		};
		let git = Git::new( folder_of( data_dir , name ) );
		let commits = [ git.newest()? , git.find( DONE )? ].map( Option::unwrap_or_default );
		// One that never came has nothing to keep.
		if !commits[ 0 ].is_empty() {
			found.push( ( name.to_owned() , commits.join( " " ) ) );
		}
	}
	found.sort();
	Ok( found )
}

/// Writes a repo with its history into one file, which Git can read as a repo.
pub( crate ) fn bundle( data_dir: &Path , repo: &str , to: &Path ) -> Result<()> {
	let git = Git::new( folder_of( data_dir , repo ) );
	let to = to.to_str().context( "the path of the data folder is no UTF-8" )?;
	let mut words = vec![ "bundle" , "create" , "--quiet" , to , NEWEST ];
	if git.find( DONE )?.is_some() {
		words.push( DONE );
	}
	git.ask( &words , Vec::new() , MOST_LISTED ).map( drop )
}

/// Makes the copy of a repo again from such a file.
pub( crate ) fn unbundle( data_dir: &Path , repo: &str , from: &Path ) -> Result<()> {
	let from = from.to_str().context( "the path of the data folder is no UTF-8" )?;
	let git = Git { protocols: "file" , ..Git::new( folder_of( data_dir , repo ) ) };
	crate::store::private_folder( &git.folder )?;
	git.ask( &[ "init" , "--quiet" , "--bare" , "--template=" ] , Vec::new() , MOST_LISTED )?;
	let refs = [ NEWEST , DONE ].map( |name| format!( "+{name}:{name}" ) );
	// The second one is not there before the first release is done.
	let words =
		[ "fetch" , "--quiet" , "--no-tags" , "--no-write-fetch-head" , "--end-of-options" , from ];
	let both = [ &words[ .. ] , &[ &refs[ 0 ] , &refs[ 1 ] ] ].concat();
	if git.ask( &both , Vec::new() , MOST_LISTED ).is_err() {
		git.ask( &[ &words[ .. ] , &[ &refs[ 0 ] ] ].concat() , Vec::new() , MOST_LISTED )?;
	}
	ensure!( git.newest()?.is_some() , "it has no commit" );
	Ok( () )
}
