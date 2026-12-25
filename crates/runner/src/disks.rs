//! The disks of virtual machines, as files in the runner's own folder.
//!
//! The ones with code are squashfs, which nothing can write to, whoever tries. The
//! scratch disks are ext4. What is on them is encrypted by the machine that has it.
//!
//! A build has two more: its cache, which stays for the next build if this one ends well, and
//! one without a file system, where the finished files go. Both are among the scratch disks
//! while it runs, so nothing is left of a build that was cut short.

use std::fs::{ self , File };
use std::io;
use std::os::unix::fs::MetadataExt as _;
use std::path::{ Path , PathBuf };
use std::process::Stdio;
use std::time::Duration;

use anyhow::{ Context as _ , Result , bail , ensure };
use link::{ Disk , is_id };
use rustix::fs::{ CWD , RenameFlags , renameat_with };
use tokio::io::{ AsyncRead , AsyncReadExt as _ , AsyncWriteExt as _ };
use tokio::process::Command;
use tokio::sync::Semaphore;
use tokio::time::timeout;

use crate::confine::Wall;

/// How many are made at the same time.
const AT_ONCE: usize = 2;

/// The longest that one takes. The tar file of an image can hold anything, also files that say
/// they are larger than any disk.
const LONGEST: Duration = Duration::from_secs( 5 * 60 );

/// What a disk can take besides the size of its tar file. What does not get any smaller has
/// lists of its parts too.
const SPARE: u64 = 16 * 1024 * 1024;

/// The ends of the names of the two kinds of files that stay.
const CODE: &str = "squashfs";
const CACHE: &str = "ext4";

/// Whose the files on a disk are.
#[ derive( Clone , Copy , Debug , PartialEq , Eq ) ]
enum Owner {
	/// All belong to root, whatever the tar file says.
	Root ,
	/// As the tar file says.
	Same ,
}

pub struct Disks {
	/// Has the disks that came with a packed app, if this is one. They stay as they are.
	given: Option<PathBuf> ,
	disks: PathBuf ,
	scratch: PathBuf ,
	making: Semaphore ,
}

impl Disks {
	/// Uses `folder`, and removes what an earlier runner left behind in it. `given` has more
	/// disks, which nobody changes.
	///
	/// # Errors
	///
	/// The folder cannot be written.
	pub fn open( folder: &Path , given: Option<PathBuf> ) -> Result<Self> {
		let ( disks , scratch ) = ( folder.join( "disks" ) , folder.join( "scratch" ) );
		if scratch.exists() {
			fs::remove_dir_all( &scratch ).context( "old scratch disks" )?;
		}
		for folder in [ &disks , &scratch ] {
			fs::create_dir_all( folder ).with_context( || folder.display().to_string() )?;
		}
		for entry in fs::read_dir( &disks )? {
			let path = entry?.path();
			if path.extension().is_some_and( |end| end == "part" ) {
				fs::remove_file( path )?;
			}
		}
		Ok( Self { given , disks , scratch , making: Semaphore::new( AT_ONCE ) } )
	}

	/// Where a disk with code is.
	///
	/// # Errors
	///
	/// There is none with this ID.
	pub fn find( &self , id: &str ) -> Result<PathBuf> {
		let mut path = self.path( id )?;
		if let ( false , Some( given ) ) = ( path.exists() , &self.given ) {
			path = given.join( format!( "{id}.{CODE}" ) );
		}
		ensure!( path.exists() , "there is no disk {id}" );
		Ok( path )
	}

	fn path( &self , id: &str ) -> Result<PathBuf> {
		ensure!( is_id( id ) , "{id:?} cannot be the ID of a disk" );
		Ok( self.disks.join( format!( "{id}.{CODE}" ) ) )
	}

	/// Makes a disk from a tar file of `size` bytes. It never takes the place of another one,
	/// so what a version runs is the same for as long as the version is there.
	///
	/// # Errors
	///
	/// There is one with this ID, the tar file is broken or cut short, or the machine's disk is full.
	pub async fn make( &self , id: &str , from: impl AsyncRead + Unpin , size: u64 ) -> Result<()> {
		self.make_for( id , from , size , Owner::Root ).await
	}

	/// Makes the disk of an image from the first `size` bytes of a file, which are a tar file.
	/// It has the system of a lambda, so its files keep their owners.
	///
	/// # Errors
	///
	/// As `make`.
	pub async fn make_image( &self , id: &str , from: &Path , size: u64 ) -> Result<()> {
		let file = tokio::fs::File::open( from ).await?;
		ensure!(
			size <= file.metadata().await?.len() ,
			"the finished files are larger than their disk"
		);
		self.make_for( id , file , size , Owner::Same ).await
	}

	async fn make_for(
		&self ,
		id: &str ,
		from: impl AsyncRead + Unpin ,
		size: u64 ,
		owner: Owner ,
	) -> Result<()> {
		let path = self.path( id )?;
		let _turn = self.making.acquire().await?;
		ensure!( !path.exists() , "there is a disk {id} already" );
		let part = path.with_extension( "part" );
		let made = timeout( LONGEST , pack( &part , from , size , owner ) ).await;
		let made = made.unwrap_or_else( |_| bail!( "a disk took too long to make" ) );
		if made.is_err() {
			let _ = fs::remove_file( &part );
		}
		made?;
		// Another one can have been made meanwhile.
		if let Err( error ) = renameat_with( CWD , &part , CWD , &path , RenameFlags::NOREPLACE ) {
			let _ = fs::remove_file( &part );
			return Err( error ).with_context( || format!( "the disk {id}" ) );
		}
		Ok( () )
	}

	/// # Errors
	///
	/// It is there and stays there.
	pub fn delete( &self , id: &str ) -> Result<()> {
		let path = self.path( id )?;
		remove( &path )?;
		Ok( remove( &path.with_extension( CACHE ) )? )
	}

	/// # Errors
	///
	/// The folder cannot be read.
	pub fn list( &self ) -> Result<Vec<Disk>> {
		let mut disks = self.given.as_deref().map_or_else( || Ok( Vec::new() ) , given )?;
		for entry in fs::read_dir( &self.disks )? {
			let entry = entry?;
			let name = entry.file_name();
			let id = name.to_str().and_then( |name| name.rsplit_once( '.' ) );
			let id = id.filter( |( _ , end )| [ CODE , CACHE ].contains( end ) ).map( |( id , _ )| id );
			// It can be deleted right now.
			if let ( Some( id ) , Ok( about ) ) = ( id , entry.metadata() ) {
				disks.push( Disk { id: id.to_owned() , bytes: about.blocks() * 512 } );
			}
		}
		disks.sort_by( |a , b| a.id.cmp( &b.id ) );
		Ok( disks )
	}

	/// Makes an empty scratch disk. It goes when the result is dropped.
	///
	/// # Errors
	///
	/// The size is too small, or the machine's disk is full.
	pub async fn scratch( &self , id: &str , size: u64 ) -> Result<Scratch> {
		let scratch = self.empty( id , size )?;
		format( &scratch , "encrypt,^has_journal" ).await?;
		Ok( scratch )
	}

	/// The disk with the cache of a build. It is the one with this name, which is gone from
	/// there until it is kept again, or an empty one.
	///
	/// # Errors
	///
	/// As `scratch`.
	pub async fn cache( &self , name: Option<&str> , id: &str , size: u64 ) -> Result<Scratch> {
		if let Some( name ) = name {
			let path = self.path( name )?.with_extension( CACHE );
			if fs::metadata( &path ).is_ok_and( |about| about.len() == size ) {
				let scratch = Scratch( self.scratch.join( format!( "{id}-cache" ) ) );
				fs::rename( &path , &scratch.0 )?;
				return Ok( scratch );
			}
			remove( &path )?;
		}
		let scratch = self.empty( &format!( "{id}-cache" ) , size )?;
		// With a journal, because it is not unmounted before the machine ends.
		format( &scratch , "has_journal" ).await?;
		Ok( scratch )
	}

	/// Keeps a cache for the next build.
	///
	/// # Errors
	///
	/// The name cannot be one.
	pub fn keep_cache( &self , cache: &Scratch , name: &str ) -> Result<()> {
		Ok( fs::rename( &cache.0 , self.path( name )?.with_extension( CACHE ) )? )
	}

	/// The disk for the finished files of a build.
	///
	/// # Errors
	///
	/// The machine's disk is full.
	pub fn out( &self , id: &str , size: u64 ) -> Result<Scratch> {
		self.empty( &format!( "{id}-out" ) , size )
	}

	fn empty( &self , name: &str , size: u64 ) -> Result<Scratch> {
		let scratch = Scratch( self.scratch.join( name ) );
		// It takes no room before something is written.
		File::create_new( &scratch.0 )?.set_len( size )?;
		Ok( scratch )
	}

	/// What all scratch disks take on the machine's disk, in bytes.
	#[ must_use ]
	pub fn scratch_used( &self ) -> u64 {
		let entries = fs::read_dir( &self.scratch ).into_iter().flatten().flatten();
		entries.filter_map( |entry| entry.metadata().ok() ).map( |about| about.blocks() * 512 ).sum()
	}
}

/// The disks that came with a packed app. There is no folder if it has none.
///
/// # Errors
///
/// The folder cannot be read.
pub fn given( folder: &Path ) -> Result<Vec<Disk>> {
	let entries = match fs::read_dir( folder ) {
		Err( error ) if error.kind() == io::ErrorKind::NotFound => return Ok( Vec::new() ) ,
		entries => entries.with_context( || folder.display().to_string() )? ,
	};
	let mut disks = Vec::new();
	for entry in entries {
		let entry = entry?;
		let name = entry.file_name();
		if let Some( ( id , CODE ) ) = name.to_str().and_then( |name| name.rsplit_once( '.' ) ) {
			disks.push( Disk { id: id.to_owned() , bytes: entry.metadata()?.blocks() * 512 } );
		}
	}
	Ok( disks )
}

/// A scratch disk that is there for as long as this is.
pub struct Scratch( PathBuf );

impl Scratch {
	#[ must_use ]
	pub fn path( &self ) -> &Path {
		&self.0
	}
}

impl Drop for Scratch {
	fn drop( &mut self ) {
		// The cache of a build can have been kept.
		if let Err( error ) = remove( &self.0 ) {
			eprintln!( "[error] {} is still there: {error}" , self.0.display() );
		}
	}
}

/// Removes a file that can be gone already.
fn remove( path: &Path ) -> io::Result<()> {
	match fs::remove_file( path ) {
		Err( error ) if error.kind() != io::ErrorKind::NotFound => Err( error ) ,
		_ => Ok( () ) ,
	}
}

async fn format( disk: &Scratch , features: &str ) -> Result<()> {
	let done = Command::new( "mke2fs" )
		.args( [ "-q" , "-F" , "-t" , "ext4" , "-b" , "4096" , "-m" , "0" ] )
		.args( [ "-O" , features , "-E" , "lazy_itable_init=1,root_owner=0:0" ] )
		.arg( &disk.0 )
		.stdin( Stdio::null() )
		.kill_on_drop( true )
		.output()
		.await
		.context( "mke2fs" )?;
	ensure!( done.status.success() , "mke2fs: {}" , end_of( &done.stderr ) );
	Ok( () )
}

async fn pack( to: &Path , from: impl AsyncRead + Unpin , size: u64 , owner: Owner ) -> Result<()> {
	remove( to )?;
	let owners: &[ &str ] = match owner {
		Owner::Root => &[ "-all-root" ] ,
		// These are for folders that the tar file does not have itself.
		Owner::Same => &[
			"-root-mode" ,
			"0755" ,
			"-root-uid" ,
			"0" ,
			"-root-gid" ,
			"0" ,
			"-default-mode" ,
			"0755" ,
			"-default-uid" ,
			"0" ,
			"-default-gid" ,
			"0" ,
		] ,
	};
	// The limit is in blocks of 512 bytes.
	let most = ( size + size / 8 + SPARE ) / 512;
	// It can write to this file only, and not make another one. It reads what a build made, so it
	// is behind a wall too.
	File::create_new( to )?;
	let wall = Wall {
		writes: vec![ to.to_owned() ] ,
		runs: [ "/bin" , "/lib" , "/usr" ].map( PathBuf::from ).to_vec() ,
		..Wall::default()
	};
	let mut command = std::process::Command::new( "/bin/sh" );
	command
		.env_clear()
		.env( "PATH" , "/usr/bin:/bin" )
		.args( [ "-c" , "ulimit -f \"$0\" && exec sqfstar \"$@\"" ] )
		.arg( most.to_string() )
		.args( [ "-force" , "-quiet" , "-no-progress" , "-no-xattrs" ] )
		.args( owners )
		.args( [ "-comp" , "zstd" , "-Xcompression-level" , "3" , "-processors" , "1" , "-mem" , "64M" ] )
		.arg( to )
		.stdin( Stdio::piped() )
		.stdout( Stdio::null() )
		.stderr( Stdio::piped() );
	wall.around( &mut command )?;
	let mut child = Command::from( command ).kill_on_drop( true ).spawn().context( "sqfstar" )?;
	let mut stdin = child.stdin.take().context( "no stdin" )?;
	let feed = async {
		let copied = tokio::io::copy( &mut from.take( size ) , &mut stdin ).await;
		let _ = stdin.shutdown().await;
		drop( stdin );
		copied
	};
	let ( copied , done ) = tokio::join!( feed , child.wait_with_output() );
	let done = done?;
	if !done.status.success() {
		bail!( "sqfstar: {}" , end_of( &done.stderr ) );
	}
	// It takes a file that was cut off between two entries for a whole one.
	match copied {
		// It stops at the mark for the end, and an image can have more after that.
		Err( error ) if owner == Owner::Same && error.kind() == io::ErrorKind::BrokenPipe => {}
		copied => ensure!( copied? == size , "the tar file was cut short" ) ,
	}
	File::open( to )?.sync_all()?;
	Ok( () )
}

/// The last part of what a program wrote, for a message.
fn end_of( bytes: &[ u8 ] ) -> String {
	let start = bytes.len().saturating_sub( 500 );
	String::from_utf8_lossy( &bytes[ start.. ] ).trim().to_owned()
}
