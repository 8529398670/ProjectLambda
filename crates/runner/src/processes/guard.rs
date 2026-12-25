//! The two programs that this one becomes for a sandbox without a virtual machine.
//!
//! The guard goes into the tree of a sandbox, gives up every right, and starts `main` there. It
//! acts as the user of the lambda, so it can end everything that has that user, but really is
//! another one, so nothing of that can end it. It talks with the host as the first program in a
//! virtual machine does.
//!
//! The sweeper comes after it, does the same, and deletes what the lambda wrote.

use std::fs::{ self , File };
use std::io::{ self , Read as _ };
use std::os::fd::AsFd as _;
use std::os::unix::fs::{ MetadataExt as _ , PermissionsExt as _ , chroot };
use std::os::unix::net::UnixStream;
use std::path::{ Path , PathBuf };
use std::process::{ self , Command , Stdio };
use std::sync::{ Arc , Mutex };
use std::thread::{ self , sleep };
use std::time::{ Duration , Instant };

use anyhow::{ Context as _ , Result , bail , ensure };
use link::frame::{ self , Kind };
use link::program::{ feed , pass_on , send , variables , wait_for };
use link::{ Ended , PLAIN_OUTSIDE_PORT , Settings };
use rustix::fs::{ AtFlags , Dir , Mode , OFlags , openat , unlinkat };
use rustix::io::Errno;
use rustix::process::{ Pid , Resource , Rlimit , WaitOptions , getrlimit , setrlimit , umask , wait };

use super::system::{ self , Users , end_all_others };
use super::{ GUARDS , SLOTS , USERS };

/// The most processes and threads at the same time.
const PROCESSES: u64 = 1024;
/// The most files that one process can have open.
const FILES: u64 = 65536;
/// How often the guard looks how much was written.
const LOOKS: Duration = Duration::from_millis( 500 );
/// The most files that a lambda can have in its folders.
const MOST_FILES: usize = 200_000;
/// How long processes can take to go after they were ended.
const LONGEST_END: Duration = Duration::from_secs( 5 );

/// The folders that a lambda can write to. Those in memory in a virtual machine, and the disk.
const TEMPORARY: [ &str; 2 ] = [ "/tmp" , "/dev/shm" ];
const SCRATCH: &str = "/scratch";
/// Where the kernel shows the message queues that have a name. A lambda can make some without it.
const QUEUES: &str = "/dev/mqueue";

/// Goes into the tree and becomes the user with this number there, for good.
fn enter( tree: &Path , slot: u32 ) -> Result<u32> {
	ensure!( slot < SLOTS , "there is no such number" );
	chroot( tree ).context( "the files of the sandbox" )?;
	std::env::set_current_dir( "/" )?;
	let ( user , guard ) = ( USERS + slot , GUARDS + slot );
	system::set_groups( &[] )?;
	system::become_users( Users { real: guard , acting: user , saved: guard } , user )?;
	system::never_gain_rights()?;
	Ok( user )
}

/// Runs a lambda. stdin is the connection to the host.
///
/// # Errors
///
/// It could not be prepared. What is wrong with the lambda goes to the host.
pub fn guard( words: &[ &str ] ) -> Result<()> {
	let [ tree , numbers @ .. ] = words else { bail!( "the guard needs a folder" ) };
	let numbers = numbers.iter().map( |one| one.parse() ).collect::<Result<Vec<u64> , _>>()?;
	let [ slot , memory , scratch , cpu ] = numbers[ .. ] else { bail!( "the guard needs four numbers" ) };
	let mut link = UnixStream::from( io::stdin().as_fd().try_clone_to_owned()? );
	let limit =
		|what , most: u64| setrlimit( what , Rlimit { current: Some( most ) , maximum: Some( most ) } );
	limit( Resource::Core , 0 )?;
	limit( Resource::Data , memory )?;
	limit( Resource::Fsize , memory.max( scratch ) )?;
	limit( Resource::Nproc , PROCESSES )?;
	let files = getrlimit( Resource::Nofile ).maximum.map_or( FILES , |most| most.min( FILES ) );
	setrlimit( Resource::Nofile , Rlimit { current: Some( files.min( 1024 ) ) , maximum: Some( files ) } )?;
	let ( number , cpu ) = ( usize::try_from( slot )? , usize::try_from( cpu )? );
	// A few others for each number.
	system::use_processors( number * cpu , cpu )?;
	system::take_in_orphans()?;
	let user = enter( Path::new( tree ) , u32::try_from( slot )? )?;
	umask( Mode::from_raw_mode( 0o022 ) );

	let to_host = Arc::new( Mutex::new( link.try_clone()? ) );
	let ended = run( &mut link , &to_host , user , ( memory , scratch ) ).unwrap_or_else( |error| Ended {
		not_started: Some( format!( "{error:#}" ) ) ,
		..Ended::default()
	} );
	let _ = send( &to_host , Kind::Ended , &serde_json::to_vec( &ended )? );
	// The runner closes it as soon as the host has read that. With a lambda that ran, the thread
	// that reads the input ends this program first.
	let _ = io::copy( &mut link , &mut io::sink() );
	Ok( () )
}

fn run(
	link: &mut UnixStream ,
	to_host: &Arc<Mutex<UnixStream>> ,
	user: u32 ,
	( memory , scratch ): ( u64 , u64 ) ,
) -> Result<Ended> {
	let mut bytes = Vec::new();
	ensure!(
		frame::read( link , &mut bytes )? == Some( Kind::Settings ) ,
		"the first frame has to be the settings"
	);
	let settings: Settings = serde_json::from_slice( &bytes )?;
	ensure!( Path::new( "/lambda/main" ).exists() , "there is no /lambda/main" );
	let mut command = Command::new( "/lambda/main" );
	command
		.current_dir( "/lambda" )
		.env_clear()
		.env( "PATH" , "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin" )
		.env( "LANG" , "C.UTF-8" )
		.envs( &settings.env )
		.envs( [ ( "HOME" , "/tmp" ) , ( "TMPDIR" , "/tmp" ) ] )
		.envs( variables( PLAIN_OUTSIDE_PORT ) )
		.stdin( Stdio::piped() )
		.stdout( Stdio::piped() )
		.stderr( Stdio::piped() );
	system::as_acting_user( &mut command , user );
	let mut child = command.spawn().context( "main cannot be run" )?;
	send( to_host , Kind::Ready , b"" )?;

	let ( stdin , from_host ) = ( child.stdin.take() , link.try_clone()? );
	thread::spawn( move || {
		feed( from_host , stdin );
		// The host has gone, and nobody wants an answer any more.
		let _ = end_all_others();
		process::exit( 0 );
	} );
	let outputs = [
		child.stdout.take().map( |from| pass_on( from , Kind::Stdout , to_host ) ) ,
		child.stderr.take().map( |from| pass_on( from , Kind::Stderr , to_host ) ) ,
	];
	let watched = Arc::clone( to_host );
	thread::spawn( move || watch( &watched , memory , scratch ) );
	let status = wait_for( Pid::from_child( &child ) )?;
	// What it left behind ends too, and with it the last one who could still write.
	let _ = end_all_others();
	for output in outputs.into_iter().flatten() {
		let _ = output.join();
	}
	while let Ok( Some( _ ) ) | Err( Errno::INTR ) = wait( WaitOptions::empty() ) {}
	Ok( Ended {
		code: status.exit_status() ,
		signal: status.terminating_signal() ,
		not_started: None ,
		// Each process has a limit of its own here, and what it does then is its own thing.
		out_of_memory: false ,
		memory: system::most_memory() ,
	} )
}

/// Ends the lambda when it has written more than it can have.
fn watch( to_host: &Mutex<UnixStream> , memory: u64 , scratch: u64 ) {
	loop {
		sleep( LOOKS );
		let ( temporary , on_disk ) = ( used( &TEMPORARY ) , used( &[ SCRATCH ] ) );
		for ( folder , used , most ) in [ ( "/tmp" , temporary , memory ) , ( SCRATCH , on_disk , scratch ) ] {
			if used.is_none_or( |used| used > most ) {
				let words = format!( "It was ended, because it wrote too much to {folder}.\n" );
				let _ = send( to_host , Kind::Stderr , words.as_bytes() );
				let _ = end_all_others();
				return;
			}
		}
	}
}

/// What there is in some folders, in bytes. There is no answer if it is too much to look at.
fn used( folders: &[ &str ] ) -> Option<u64> {
	let mut left: Vec<_> = folders.iter().map( PathBuf::from ).collect();
	let ( mut bytes , mut files ) = ( 0 , 0 );
	while let Some( folder ) = left.pop() {
		let entries = match fs::read_dir( &folder ) {
			Ok( entries ) => entries ,
			// It can lock itself out of a folder, and this has the same rights.
			Err( error ) if error.kind() == io::ErrorKind::PermissionDenied => {
				if fs::set_permissions( &folder , fs::Permissions::from_mode( 0o700 ) ).is_err() {
					continue;
				}
				fs::read_dir( &folder ).ok()?
			}
			// It is gone, or there is none.
			Err( error ) if error.kind() == io::ErrorKind::NotFound => continue ,
			Err( _ ) => return None ,
		};
		for entry in entries.flatten() {
			files += 1;
			if files > MOST_FILES {
				return None;
			}
			let Ok( about ) = entry.metadata() else { continue };
			bytes += about.blocks() * 512;
			if about.is_dir() {
				left.push( entry.path() );
			}
		}
	}
	Some( bytes )
}

/// Ends what is left of a sandbox, empties the folders of its user, and removes what that shared in
/// memory.
///
/// # Errors
///
/// Something is still there.
pub fn sweep( words: &[ &str ] ) -> Result<()> {
	let [ tree , slot ] = words else { bail!( "the sweeper needs a folder and a number" ) };
	// There is none of it in the tree.
	let processes = File::open( "/proc" )?;
	let queues = File::open( QUEUES );
	let user = enter( Path::new( tree ) , slot.parse()? )?;
	let began = Instant::now();
	loop {
		let _ = end_all_others();
		if !has_some( &processes , user )? {
			break;
		}
		ensure!( began.elapsed() < LONGEST_END , "its processes do not end" );
		sleep( Duration::from_millis( 1 ) );
	}
	// Nobody is there any more who could make another one.
	system::remove_shared();
	if let Ok( queues ) = queues {
		for entry in Dir::read_from( &queues )? {
			// Those of others stay, because the kernel refuses that.
			let _ = unlinkat( &queues , entry?.file_name() , AtFlags::empty() );
		}
	}
	for folder in TEMPORARY.iter().chain( [ &SCRATCH ] ).map( Path::new ) {
		// One that was only half made does not have all of them, and one without a scratch disk
		// has that folder from its system.
		let is_own = fs::symlink_metadata( folder ).is_ok_and( |about| {
			about.is_dir() && about.uid() == rustix::process::geteuid().as_raw()
		} );
		if is_own {
			empty( folder ).with_context( || folder.display().to_string() )?;
		}
	}
	Ok( () )
}

/// Whether a process of this user is there that still runs.
fn has_some( processes: &File , user: u32 ) -> Result<bool> {
	for entry in Dir::read_from( processes )? {
		let entry = entry?;
		let Some( number ) =
			entry.file_name().to_str().ok().filter( |name| name.parse::<u32>().is_ok() )
		else {
			continue;
		};
		let status = openat( processes , format!( "{number}/status" ) , OFlags::RDONLY , Mode::empty() );
		let mut text = String::new();
		// It can end meanwhile.
		if status.is_ok_and( |status| File::from( status ).read_to_string( &mut text ).is_ok() )
			&& is_of( &text , user )
		{
			return Ok( true );
		}
	}
	Ok( false )
}

/// Reads what the kernel says of a process: whether it runs, and as this user.
fn is_of( status: &str , user: u32 ) -> bool {
	let word = |name: &str| {
		let line = status.lines().find_map( |line| line.strip_prefix( name ) )?;
		line.split_whitespace().next()
	};
	let has_ended = matches!( word( "State:" ) , None | Some( "Z" | "X" ) );
	!has_ended && word( "Uid:" ) == Some( &user.to_string() )
}

/// Deletes everything in a folder. What is deep down is brought up first, so that no path gets too
/// long, however deep it is.
fn empty( folder: &Path ) -> io::Result<()> {
	let open = |path: &Path| fs::set_permissions( path , fs::Permissions::from_mode( 0o700 ) );
	open( folder )?;
	let mut number = 0_u64;
	loop {
		let mut is_empty = true;
		for entry in fs::read_dir( folder )? {
			let entry = entry?;
			is_empty = false;
			let path = entry.path();
			if !entry.file_type()?.is_dir() {
				fs::remove_file( path )?;
				continue;
			}
			open( &path )?;
			for inner in fs::read_dir( &path )? {
				let inner = inner?;
				if inner.file_type()?.is_dir() {
					open( &inner.path() )?;
					let up = loop {
						number += 1;
						let up = folder.join( format!( "up-{number}" ) );
						if fs::symlink_metadata( &up ).is_err() {
							break up;
						}
					};
					fs::rename( inner.path() , up )?;
				} else {
					fs::remove_file( inner.path() )?;
				}
			}
			fs::remove_dir( path )?;
		}
		if is_empty {
			return Ok( () );
		}
	}
}

#[ cfg( test ) ]
mod tests {
	use super::*;

	#[ test ]
	fn a_process_that_has_ended_is_none() {
		let status = |state| {
			format!(
				"Name:\tmain\nState:\t{state} (x)\nPid:\t7\nUid:\t20007\t20007\t20007\t20007\n"
			)
		};
		assert!( is_of( &status( "S" ) , 20007 ) );
		assert!( !is_of( &status( "S" ) , 20008 ) );
		assert!( !is_of( &status( "Z" ) , 20007 ) );
		assert!( !is_of( "" , 20007 ) );
	}

	#[ test ]
	fn a_very_deep_folder_is_emptied() {
		let folder = tempfile::tempdir().unwrap();
		let top = folder.path();
		// It is made as a lambda would do it, from the inside out.
		fs::create_dir( top.join( "in" ) ).unwrap();
		for number in 0..3000 {
			fs::write( top.join( "in/file" ) , "a" ).unwrap();
			fs::create_dir( top.join( "out" ) ).unwrap();
			fs::rename( top.join( "in" ) , top.join( format!( "out/a-long-name-{number}" ) ) ).unwrap();
			fs::rename( top.join( "out" ) , top.join( "in" ) ).unwrap();
		}
		fs::create_dir( top.join( "up-1" ) ).unwrap();
		fs::set_permissions( top.join( "up-1" ) , fs::Permissions::from_mode( 0o000 ) ).unwrap();
		std::os::unix::fs::symlink( "/etc" , top.join( "link" ) ).unwrap();
		empty( top ).unwrap();
		assert_eq!( fs::read_dir( top ).unwrap().count() , 0 );
		assert!( Path::new( "/etc" ).exists() );
	}
}
