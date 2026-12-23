//! The disks of virtual machines, as files in the runner's own folder.
//!
//! The ones with code are squashfs, which nothing can write to, whoever tries. The
//! scratch disks are ext4. What is on them is encrypted by the machine that has it.

use std::fs::{ self , File };
use std::io;
use std::os::unix::fs::MetadataExt as _;
use std::path::{ Path , PathBuf };
use std::process::Stdio;

use anyhow::{ Context as _ , Result , bail , ensure };
use link::{ Disk , is_id };
use tokio::io::{ AsyncRead , AsyncReadExt as _ , AsyncWriteExt as _ };
use tokio::process::Command;
use tokio::sync::Semaphore;

/// How many are made at the same time.
const AT_ONCE: usize = 2;

pub struct Disks {
	disks: PathBuf ,
	scratch: PathBuf ,
	making: Semaphore ,
}

impl Disks {
	/// Uses `folder`, and removes what an earlier runner left behind in it.
	///
	/// # Errors
	///
	/// The folder cannot be written.
	pub fn open( folder: &Path ) -> Result<Self> {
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
		Ok( Self { disks , scratch , making: Semaphore::new( AT_ONCE ) } )
	}

	/// Where a disk with code is.
	///
	/// # Errors
	///
	/// There is none with this ID.
	pub fn find( &self , id: &str ) -> Result<PathBuf> {
		let path = self.path( id )?;
		ensure!( path.exists() , "there is no disk {id}" );
		Ok( path )
	}

	fn path( &self , id: &str ) -> Result<PathBuf> {
		ensure!( is_id( id ) , "{id:?} cannot be the ID of a disk" );
		Ok( self.disks.join( format!( "{id}.squashfs" ) ) )
	}

	/// Makes a disk from a tar file of `size` bytes. One with the same ID stays until
	/// the new one is whole.
	///
	/// # Errors
	///
	/// The tar file is broken or cut short, or the machine's disk is full.
	pub async fn make( &self , id: &str , from: impl AsyncRead + Unpin , size: u64 ) -> Result<()> {
		let path = self.path( id )?;
		let _turn = self.making.acquire().await?;
		let part = path.with_extension( "part" );
		let made = pack( &part , from , size ).await;
		if made.is_err() {
			let _ = fs::remove_file( &part );
		}
		made?;
		fs::rename( &part , &path )?;
		Ok( () )
	}

	/// # Errors
	///
	/// It is there and stays there.
	pub fn delete( &self , id: &str ) -> Result<()> {
		match fs::remove_file( self.path( id )? ) {
			Err( error ) if error.kind() != io::ErrorKind::NotFound => Err( error.into() ) ,
			_ => Ok( () ) ,
		}
	}

	/// # Errors
	///
	/// The folder cannot be read.
	pub fn list( &self ) -> Result<Vec<Disk>> {
		let mut disks = Vec::new();
		for entry in fs::read_dir( &self.disks )? {
			let entry = entry?;
			let name = entry.file_name();
			let id = name.to_str().and_then( |name| name.strip_suffix( ".squashfs" ) );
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
		let scratch = Scratch( self.scratch.join( id ) );
		// It takes no room before something is written.
		File::create_new( &scratch.0 )?.set_len( size )?;
		let done = Command::new( "mke2fs" )
			.args( [ "-q" , "-F" , "-t" , "ext4" , "-b" , "4096" , "-m" , "0" ] )
			.args( [ "-O" , "encrypt,^has_journal" , "-E" , "lazy_itable_init=1,root_owner=0:0" ] )
			.arg( &scratch.0 )
			.stdin( Stdio::null() )
			.kill_on_drop( true )
			.output()
			.await
			.context( "mke2fs" )?;
		ensure!( done.status.success() , "mke2fs: {}" , end_of( &done.stderr ) );
		Ok( scratch )
	}

	/// What all scratch disks take on the machine's disk, in bytes.
	#[ must_use ]
	pub fn scratch_used( &self ) -> u64 {
		let entries = fs::read_dir( &self.scratch ).into_iter().flatten().flatten();
		entries.filter_map( |entry| entry.metadata().ok() ).map( |about| about.blocks() * 512 ).sum()
	}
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
		if let Err( error ) = fs::remove_file( &self.0 ) {
			eprintln!( "[error] {} is still there: {error}" , self.0.display() );
		}
	}
}

async fn pack( to: &Path , from: impl AsyncRead + Unpin , size: u64 ) -> Result<()> {
	match fs::remove_file( to ) {
		Err( error ) if error.kind() != io::ErrorKind::NotFound => return Err( error.into() ) ,
		_ => {}
	}
	let mut child = Command::new( "sqfstar" )
		.args( [ "-quiet" , "-no-progress" , "-all-root" , "-no-xattrs" ] )
		.args( [ "-comp" , "zstd" , "-Xcompression-level" , "3" , "-processors" , "1" , "-mem" , "64M" ] )
		.arg( to )
		.stdin( Stdio::piped() )
		.stdout( Stdio::null() )
		.stderr( Stdio::piped() )
		.kill_on_drop( true )
		.spawn()
		.context( "sqfstar" )?;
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
	ensure!( copied? == size , "the tar file was cut short" );
	File::open( to )?.sync_all()?;
	Ok( () )
}

/// The last part of what a program wrote, for a message.
fn end_of( bytes: &[ u8 ] ) -> String {
	let start = bytes.len().saturating_sub( 500 );
	String::from_utf8_lossy( &bytes[ start.. ] ).trim().to_owned()
}
