//! Sets the machine up: its disks, its clock, and the limits of the lambda.

use std::ffi::CStr;
use std::fs::{ self , DirBuilder , File };
use std::io::{ self , Read as _ , Seek as _ , Write as _ };
use std::os::unix::fs::{ DirBuilderExt as _ , MetadataExt as _ , chown , chroot , symlink };
use std::path::Path;
use std::sync::atomic::{ AtomicBool , Ordering };
use std::{ env , thread };

use rustix::event::{ PollFd , PollFlags , poll };
use rustix::fs::{ CWD , FileType , Mode , makedev , mknodat };
use rustix::mount::{ MountFlags , mount , mount_bind };
use rustix::process::{ Resource , Rlimit , setrlimit , umask };
use rustix::thread::{ CapabilitySet , remove_capability_from_bounding_set , set_no_new_privs };

use crate::{ USER , read_text , sys };

/// Where the lambda's system is put together, before it becomes /.
const ROOT: &str = "/root";
/// The limits of the lambda. It cannot see this folder.
const GROUPS: &str = "/groups";

/// What the lambda leaves for the kernel and the first program, in bytes.
const SPARE_MEMORY: u64 = 8 * 1024 * 1024;
/// The most processes and threads at the same time.
const PROCESSES: u32 = 1024;

/// When the lambda stands still because it is almost out of memory: all of it waited
/// for memory during this many microseconds of each million. The kernel itself waits
/// much longer, while it reads the same parts of programs from disk again and again.
const STUCK: &str = "full 700000 1000000";

const PLAIN: MountFlags = MountFlags::NOSUID.union( MountFlags::NODEV );
const LOCKED: MountFlags = PLAIN.union( MountFlags::RDONLY );

/// Says what an error is about.
pub fn what( about: &str , error: io::Error ) -> io::Error {
	io::Error::new( error.kind() , format!( "{about}: {error}" ) )
}

fn attach( from: &str , to: &str , kind: &str , flags: MountFlags , options: &CStr ) -> io::Result<()> {
	fs::create_dir_all( to )?;
	mount( from , to , kind , flags , options ).map_err( |error| what( to , error.into() ) )
}

fn folder( path: &str , mode: u32 ) -> io::Result<()> {
	DirBuilder::new().mode( mode ).recursive( true ).create( path )
}

/// Mounts what is needed to find anything else.
pub fn mount_basics() -> io::Result<()> {
	umask( Mode::empty() );
	attach( "proc" , "/proc" , "proc" , PLAIN , c"" )?;
	attach( "dev" , "/dev" , "devtmpfs" , MountFlags::NOSUID , c"" )?;
	attach( "groups" , GROUPS , "cgroup2" , PLAIN , c"" )
}

/// Whether this machine builds an image. The kernel passes on the names of the disks.
pub fn is_build() -> bool {
	env::args().skip( 1 ).any( |name| name == "context" )
}

/// Puts the lambda's system together. The kernel passes on which disks there are, in
/// their order.
pub fn set_up() -> io::Result<Group> {
	// Changes to the system go to memory.
	attach( "changes" , "/changes" , "tmpfs" , PLAIN , c"mode=755" )?;
	let mut out = None;
	for ( name , letter ) in env::args().skip( 1 ).zip( 'a'.. ) {
		let device = format!( "/dev/vd{letter}" );
		match name.as_str() {
			"root" => {
				attach( &device , "/system" , "squashfs" , LOCKED , c"" )?;
				folder( "/changes/upper" , 0o755 )?;
				folder( "/changes/work" , 0o755 )?;
				let layers = c"lowerdir=/system,upperdir=/changes/upper,workdir=/changes/work";
				attach( "system" , ROOT , "overlay" , PLAIN , layers )?;
			}
			"code" => attach( &device , &inside( "/lambda" ) , "squashfs" , LOCKED , c"" )? ,
			"scratch" => {
				add_scratch( &device ).map_err( |error| what( "the scratch disk" , error ) )?
			}
			"context" => attach( &device , &inside( "/context" ) , "squashfs" , LOCKED , c"" )? ,
			"cache" => {
				let flags = PLAIN.union( MountFlags::NOATIME );
				attach( &device , &inside( "/var/lib/containers" ) , "ext4" , flags , c"" )?;
			}
			"out" => out = Some( fs::metadata( &device )?.rdev() ) ,
			_ => return Err( io::Error::other( format!( "a disk of an unknown kind, {name:?}" ) ) ) ,
		}
	}
	let quiet = PLAIN.union( MountFlags::NOEXEC );
	attach( "proc" , &inside( "/proc" ) , "proc" , quiet , c"" )?;
	attach( "sys" , &inside( "/sys" ) , "sysfs" , quiet.union( MountFlags::RDONLY ) , c"" )?;
	attach( "tmp" , &inside( "/tmp" ) , "tmpfs" , PLAIN , c"mode=1777" )?;
	add_devices()?;
	if let Some( device ) = out {
		let mode = Mode::from_raw_mode( 0o600 );
		mknodat( CWD , inside( "/dev/out" ) , FileType::BlockDevice , mode , device )?;
	}
	folder( &inside( "/etc" ) , 0o755 )?;
	fs::write( inside( "/etc/hosts" ) , "127.0.0.1 localhost\n" )?;
	Group::make().map_err( |error| what( "the limits" , error ) )
}

fn inside( path: &str ) -> String {
	format!( "{ROOT}{path}" )
}

fn add_scratch( device: &str ) -> io::Result<()> {
	let flags = PLAIN.union( MountFlags::NOATIME );
	attach( device , "/scratch" , "ext4" , flags , c"noinit_itable" )?;
	// The top folder of a disk cannot be encrypted.
	folder( "/scratch/all" , 0o700 )?;
	sys::encrypt( &File::open( "/scratch/all" )? )?;
	chown( "/scratch/all" , Some( USER ) , Some( USER ) )?;
	folder( &inside( "/scratch" ) , 0o755 )?;
	Ok( mount_bind( "/scratch/all" , inside( "/scratch" ) )? )
}

/// Makes a /dev with only what programs need. The disks are not in it.
fn add_devices() -> io::Result<()> {
	attach(
		"dev" ,
		&inside( "/dev" ) ,
		"tmpfs" ,
		MountFlags::NOSUID.union( MountFlags::NOEXEC ) ,
		c"mode=755" ,
	)?;
	for ( name , major , minor ) in [
		( "null" , 1 , 3 ) ,
		( "zero" , 1 , 5 ) ,
		( "full" , 1 , 7 ) ,
		( "random" , 1 , 8 ) ,
		( "urandom" , 1 , 9 ) ,
		( "tty" , 5 , 0 ) ,
	] {
		let mode = Mode::from_raw_mode( 0o666 );
		mknodat(
			CWD ,
			inside( &format!( "/dev/{name}" ) ) ,
			FileType::CharacterDevice ,
			mode ,
			makedev( major , minor ) ,
		)?;
	}
	for ( name , to ) in [ ( "fd" , "" ) , ( "stdin" , "/0" ) , ( "stdout" , "/1" ) , ( "stderr" , "/2" ) ] {
		symlink( format!( "/proc/self/fd{to}" ) , inside( &format!( "/dev/{name}" ) ) )?;
	}
	attach( "shm" , &inside( "/dev/shm" ) , "tmpfs" , PLAIN.union( MountFlags::NOEXEC ) , c"mode=1777" )
}

/// Makes the lambda's system the only one that can be seen.
pub fn enter( program: &str ) -> io::Result<()> {
	chroot( ROOT )?;
	env::set_current_dir( "/" )?;
	if !Path::new( program ).exists() {
		return Err( io::Error::other( format!( "there is no {program}" ) ) );
	}
	umask( Mode::from_raw_mode( 0o022 ) );
	Ok( () )
}

/// Makes sure that nothing started from this thread can ever get more rights than
/// an ordinary user has. It keeps its own.
pub fn give_up_rights() -> io::Result<()> {
	debug_assert_eq!( thread::current().name() , Some( "main" ) );
	setrlimit( Resource::Core , Rlimit { current: Some( 0 ) , maximum: Some( 0 ) } )?;
	setrlimit( Resource::Nofile , Rlimit { current: Some( 1024 ) , maximum: Some( 65536 ) } )?;
	for capability in CapabilitySet::all().iter() {
		// The kernel knows fewer than the library.
		match remove_capability_from_bounding_set( capability ) {
			Ok( () ) | Err( rustix::io::Errno::INVAL ) => {}
			Err( error ) => return Err( error.into() ) ,
		}
	}
	Ok( set_no_new_privs( true )? )
}

/// The lambda and everything it starts, with their limits. The files are open,
/// because the folder cannot be reached any more once the lambda's system is /.
pub struct Group {
	all: File ,
	members: File ,
	end: File ,
	most: File ,
	events: File ,
	pressure: File ,
	was_stuck: AtomicBool ,
}

impl Group {
	fn make() -> io::Result<Self> {
		// The first program goes last if the machine is out of memory.
		fs::write( "/proc/self/oom_score_adj" , "-1000" )?;
		fs::write( format!( "{GROUPS}/cgroup.subtree_control" ) , "+memory +pids" )?;
		let folder = format!( "{GROUPS}/lambda" );
		fs::create_dir( &folder )?;
		let set = |name: &str , value: String| fs::write( format!( "{folder}/{name}" ) , value );
		set( "memory.max" , available()?.saturating_sub( SPARE_MEMORY ).to_string() )?;
		// All of it ends together, and not one process that the others wait for.
		set( "memory.oom.group" , "1".to_owned() )?;
		set( "pids.max" , PROCESSES.to_string() )?;
		let write = |path: String| File::options().write( true ).open( path );
		let mut pressure =
			File::options().read( true ).write( true ).open( format!( "{folder}/memory.pressure" ) )?;
		// The kernel wants all of it at once, with a 0 at the end.
		pressure.write_all( format!( "{STUCK}\0" ).as_bytes() )?;
		Ok( Self {
			all: write( format!( "{GROUPS}/cgroup.procs" ) )? ,
			members: write( format!( "{folder}/cgroup.procs" ) )? ,
			end: write( format!( "{folder}/cgroup.kill" ) )? ,
			most: File::open( format!( "{folder}/memory.peak" ) )? ,
			events: File::open( format!( "{folder}/memory.events" ) )? ,
			pressure ,
			was_stuck: AtomicBool::new( false ) ,
		} )
	}

	pub fn enter( &self ) -> io::Result<()> {
		( &self.members ).write_all( b"0" )
	}

	pub fn leave( &self ) -> io::Result<()> {
		( &self.all ).write_all( b"0" )
	}

	pub fn kill( &self ) -> io::Result<()> {
		( &self.end ).write_all( b"1" )
	}

	/// The most memory it had at one time, in bytes.
	pub fn most_memory( &self ) -> u64 {
		read( &self.most ).trim().parse().unwrap_or( 0 )
	}

	/// Ends the lambda when it stands still for want of memory. Does not return.
	pub fn watch( &self ) {
		loop {
			let mut wanted = [ PollFd::new( &self.pressure , PollFlags::PRI ) ];
			if poll( &mut wanted , None ).is_ok() && wanted[ 0 ].revents().contains( PollFlags::PRI ) {
				self.was_stuck.store( true , Ordering::Release );
				let _ = self.kill();
			}
		}
	}

	pub fn ran_out_of_memory( &self ) -> bool {
		let events = read( &self.events );
		let killed = events.lines().find_map( |line| line.strip_prefix( "oom_kill " ) );
		self.was_stuck.load( Ordering::Acquire ) || killed.is_some_and( |count| count != "0" )
	}
}

fn read( mut file: &File ) -> String {
	let mut text = String::new();
	let _ = file.rewind().and_then( |()| file.read_to_string( &mut text ) );
	text
}

/// The memory that nobody uses yet, in bytes.
fn available() -> io::Result<u64> {
	let text = read_text( "/proc/meminfo" )?;
	let line = text.lines().find_map( |line| line.strip_prefix( "MemAvailable:" ) );
	let kilobytes: Option<u64> =
		line.and_then( |line| line.trim().strip_suffix( " kB" )?.parse().ok() );
	kilobytes.map( |count| count * 1024 ).ok_or_else( || io::Error::other( "/proc/meminfo" ) )
}
