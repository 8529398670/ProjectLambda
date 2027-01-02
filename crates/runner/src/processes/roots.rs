//! The files of the systems that lambdas see, and the tree of each sandbox.
//!
//! What is unpacked belongs to root and can be written by nobody else. A sandbox gets hard links
//! to it, so its tree takes no room, and it cannot change what others see. Only a few folders in
//! a tree are its own.

use std::collections::HashMap;
use std::fs::{ self , DirBuilder , Permissions };
use std::io;
use std::os::unix::fs::{ DirBuilderExt as _ , MetadataExt as _ , PermissionsExt as _ , chown , lchown };
use std::os::unix::process::CommandExt as _;
use std::path::{ Path , PathBuf };
use std::process::{ Command , Stdio };
use std::sync::{ Arc , Mutex , PoisonError };

use anyhow::{ Context as _ , Result , bail , ensure };
use link::{ Disk , Start , is_id };
use tokio::io::{ AsyncRead , AsyncReadExt as _ };
use tokio::task::spawn_blocking;

use super::{ USERS , as_slot , system };
use crate::COMMIT;
use crate::confine::Wall;

/// The user who unpacks a system. What is in one can be from anybody.
const UNPACKER: u32 = 10_003;

/// What a tree has of its own, so none of it comes from the system.
const OWN: [ &str; 5 ] = [ "dev" , "proc" , "scratch" , "sys" , "tmp" ];

/// What the lambda can write to. Not every tree has all of them.
const FOLDERS: [ &str; 3 ] = [ "tmp" , "dev/shm" , "scratch" ];

/// The largest tar file with the code of a lambda, in bytes.
const MOST_CODE: u64 = 1024 * MIB;
const MIB: u64 = 1024 * 1024;

pub struct Roots {
	/// Has a folder for everything that is unpacked, `devices`, and `run` with the trees.
	folder: PathBuf ,
	/// Has the disks that came with the app.
	given: PathBuf ,
	/// The disk of lambdas that have no image of their own.
	usual: PathBuf ,
	/// One thing is unpacked at a time.
	making: Arc<Mutex<()>> ,
	/// How large the code of each lambda is, in bytes.
	sizes: Mutex<HashMap<String , u64>> ,
}

impl Roots {
	/// Uses `folder`, which belongs to root, and removes what an earlier runner has left in it
	/// that is of no use.
	///
	/// # Errors
	///
	/// The folder cannot be used for this.
	pub async fn open( folder: &Path , given: &Path , usual: &Path ) -> Result<Self> {
		let run = folder.join( "run" );
		make_folder( &run , 0o755 )?;
		let roots = Self {
			folder: folder.to_owned() ,
			given: given.to_owned() ,
			usual: usual.to_owned() ,
			making: Arc::default() ,
			sizes: Mutex::default() ,
		};
		for entry in fs::read_dir( &run )? {
			let tree = entry?.path();
			let user = FOLDERS
				.iter()
				.filter_map( |own| fs::symlink_metadata( tree.join( own ) ).ok() )
				.find_map( |about| about.uid().checked_sub( USERS ) );
			// Without a folder of a user it was only half made.
			roots.remove_tree( &tree , user.unwrap_or( 0 ) ).await.context( "an old sandbox" )?;
		}
		let base = base_name();
		for entry in fs::read_dir( folder )? {
			let entry = entry?;
			let name = entry.file_name().to_string_lossy().into_owned();
			let is_good = match name.split_once( '-' ) {
				None => [ "run" , "devices" , "wasm" ].contains( &name.as_str() ) ,
				Some( ( "base" , _ ) ) => name == base ,
				Some( ( "image" , _ ) ) => is_id( &name ) && roots.disk( &name ).exists() ,
				Some( ( "code" , _ ) ) => is_id( &name ) ,
				Some( _ ) => false ,
			};
			if !is_good {
				remove_made( &entry.path() ).with_context( || format!( "the old {name}" ) )?;
			} else if name.starts_with( "code-" ) {
				lock( &roots.sizes ).insert( name , size_of( &entry.path() )? );
			}
		}
		make_devices( &folder.join( "devices" ) )?;
		Ok( roots )
	}

	fn disk( &self , id: &str ) -> PathBuf {
		self.given.join( format!( "{id}.squashfs" ) )
	}

	/// Unpacks the code of a lambda, from a tar file of `size` bytes.
	///
	/// # Errors
	///
	/// There is one with this ID, or the tar file is broken or cut short.
	pub async fn make( &self , id: &str , from: impl AsyncRead + Unpin , size: u64 ) -> Result<()> {
		ensure!( is_id( id ) && id.starts_with( "code-" ) , "{id:?} cannot be the ID of a lambda" );
		ensure!( size <= MOST_CODE , "the code of a lambda is too large" );
		let mut tar = Vec::new();
		from.take( size ).read_to_end( &mut tar ).await?;
		ensure!( tar.len() as u64 == size , "the tar file was cut short" );
		let ( to , making ) = ( self.folder.join( id ) , Arc::clone( &self.making ) );
		let size = spawn_blocking( move || {
			let _one_at_a_time = making.lock().unwrap_or_else( PoisonError::into_inner );
			ensure!( !to.exists() , "it is there already" );
			let part = part_of( &to )?;
			unpack_tar( &tar , &part )?;
			fs::rename( &part , &to )?;
			size_of( &to )
		});
		let size = size.await??;
		lock( &self.sizes ).insert( id.to_owned() , size );
		Ok( () )
	}

	/// # Errors
	///
	/// It is there and stays there.
	pub fn delete( &self , id: &str ) -> Result<()> {
		ensure!( is_id( id ) , "{id:?} is no ID" );
		// What came with the app stays with it.
		if id.starts_with( "code-" ) {
			remove_made( &self.folder.join( id ) )?;
			lock( &self.sizes ).remove( id );
		}
		Ok( () )
	}

	/// # Errors
	///
	/// The folder with the disks cannot be read.
	pub fn list( &self ) -> Result<Vec<Disk>> {
		let mut disks = crate::disks::given( &self.given )?;
		let sizes = lock( &self.sizes );
		disks.extend( sizes.iter().map( |( id , bytes )| Disk { id: id.clone() , bytes: *bytes } ) );
		disks.sort_by( |a , b| a.id.cmp( &b.id ) );
		Ok( disks )
	}

	/// Makes the tree of a sandbox, for this user. It unpacks its system first, if that was never
	/// used.
	///
	/// # Errors
	///
	/// Something that it needs is not there, or the disk is full.
	pub async fn tree( &self , what: &Start , user: u32 ) -> Result<PathBuf> {
		let ( name , disk ) = match &what.root {
			Some( id ) => {
				ensure!( is_id( id ) , "{id:?} is no ID" );
				( id.clone() , self.disk( id ) )
			}
			None => ( base_name() , self.usual.clone() ) ,
		};
		let code = what.code.as_ref().map( |id| {
			ensure!( is_id( id ) , "{id:?} is no ID" );
			let code = self.folder.join( id );
			ensure!( code.exists() , "there is no code {id}" );
			Ok( code )
		});
		let ( code , making ) = ( code.transpose()? , Arc::clone( &self.making ) );
		let ( system , devices ) = ( self.folder.join( name ) , self.folder.join( "devices" ) );
		let ( tree , has_scratch ) = ( self.folder.join( "run" ).join( &what.id ) , what.scratch > 0 );
		spawn_blocking( move || {
			if !system.exists() {
				let _one_at_a_time = making.lock().unwrap_or_else( PoisonError::into_inner );
				if !system.exists() {
					unpack_disk( &disk , &system )?;
				}
			}
			let made = grow( &tree , &system , code.as_deref() , &devices , has_scratch , user );
			if made.is_err() {
				// Nothing has run in it, so all of it can still be removed from here.
				let _ = remove_made( &tree );
			}
			made.context( "the files of a sandbox" )?;
			Ok( tree )
		})
		.await?
	}

	/// Ends what still runs as the user of a sandbox, and removes its tree.
	///
	/// # Errors
	///
	/// Something is still there.
	pub async fn remove_tree( &self , tree: &Path , slot: u32 ) -> Result<()> {
		as_slot( &[ "sweep" ] , tree , slot ).await?;
		let tree = tree.to_owned();
		spawn_blocking( move || {
			// They are empty now, and root cannot look into those of others.
			for folder in FOLDERS.map( |own| tree.join( own ) ) {
				if fs::symlink_metadata( &folder ).is_ok_and( |about| about.is_dir() ) {
					lchown( folder , Some( 0 ) , Some( 0 ) )?;
				}
			}
			remove_made( &tree )
		})
		.await?
	}
}

fn lock<T>( mutex: &Mutex<T> ) -> std::sync::MutexGuard<'_ , T> {
	mutex.lock().unwrap_or_else( PoisonError::into_inner )
}

/// Another version can have another system.
fn base_name() -> String {
	format!( "base-{COMMIT}" )
}

fn make_folder( path: &Path , mode: u32 ) -> io::Result<()> {
	match DirBuilder::new().mode( mode ).create( path ) {
		Err( error ) if error.kind() != io::ErrorKind::AlreadyExists => Err( error ) ,
		_ => fs::set_permissions( path , Permissions::from_mode( mode ) ) ,
	}
}

/// An empty folder where something can be made that is moved to `path` later.
fn part_of( path: &Path ) -> Result<PathBuf> {
	let part = path.with_extension( "part" );
	remove_made( &part )?;
	make_folder( &part , 0o755 )?;
	Ok( part )
}

/// Makes the devices that programs need. All trees have links to them.
fn make_devices( folder: &Path ) -> Result<()> {
	make_folder( folder , 0o755 )?;
	for ( name , minor ) in [ ( "null" , 3 ) , ( "zero" , 5 ) , ( "full" , 7 ) , ( "random" , 8 ) , ( "urandom" , 9 ) ] {
		let path = folder.join( name );
		if !path.exists() {
			system::make_device( &path , 1 , minor )
				.context( "the data folder takes no devices. Use a volume of Docker for it" )?;
			fs::set_permissions( &path , Permissions::from_mode( 0o666 ) )?;
		}
		fs::File::open( &path ).context(
			"the data folder is on a disk without devices. Use a volume of Docker for it" ,
		)?;
	}
	Ok( () )
}

/// Puts a tree together. The folders that the lambda can write to belong to its user.
fn grow(
	tree: &Path ,
	system: &Path ,
	code: Option<&Path> ,
	devices: &Path ,
	has_scratch: bool ,
	user: u32 ,
) -> Result<()> {
	DirBuilder::new().mode( 0o755 ).create( tree )?;
	copy( system , tree , &|inside| {
		let name = inside.to_str().unwrap_or_default();
		!OWN.contains( &name )
			&& name != "etc/hosts"
			&& ( code.is_none() || !inside.starts_with( "lambda" ) )
	})?;
	if let Some( code ) = code {
		let to = tree.join( "lambda" );
		make_folder( &to , 0o755 )?;
		copy( code , &to , &|_| true )?;
	}
	let dev = tree.join( "dev" );
	make_folder( &dev , 0o755 )?;
	copy( devices , &dev , &|_| true )?;
	let mut own = vec![ tree.join( "tmp" ) , dev.join( "shm" ) ];
	own.extend( has_scratch.then( || tree.join( "scratch" ) ) );
	for folder in own {
		make_folder( &folder , 0o700 )?;
		chown( folder , Some( user ) , Some( user ) )?;
	}
	// A system without this folder is fine, and one where it leads elsewhere is not.
	let etc = tree.join( "etc" );
	match fs::symlink_metadata( &etc ) {
		Ok( about ) if about.is_dir() => {}
		Ok( _ ) => bail!( "/etc in its image is no folder" ) ,
		Err( _ ) => make_folder( &etc , 0o755 )? ,
	}
	let hosts = etc.join( "hosts" );
	fs::write( &hosts , "127.0.0.1 localhost\n" )?;
	Ok( fs::set_permissions( hosts , Permissions::from_mode( 0o644 ) )? )
}

/// Makes the same folders in another one, with links to the files. `takes` gets each path inside.
fn copy( from: &Path , to: &Path , takes: &dyn Fn( &Path ) -> bool ) -> Result<()> {
	let mut left = vec![ PathBuf::new() ];
	while let Some( folder ) = left.pop() {
		for entry in fs::read_dir( from.join( &folder ) )? {
			let entry = entry?;
			let inside = folder.join( entry.file_name() );
			if !takes( &inside ) {
				continue;
			}
			let new = to.join( &inside );
			if entry.file_type()?.is_dir() {
				make_folder( &new , entry.metadata()?.mode() & 0o777 )?;
				left.push( inside );
			} else {
				fs::hard_link( entry.path() , &new )
					.with_context( || format!( "a link to {}" , inside.display() ) )?;
			}
		}
	}
	Ok( () )
}

/// Unpacks the tar file of a lambda. It has files and folders, and nothing else.
fn unpack_tar( tar: &[ u8 ] , to: &Path ) -> Result<()> {
	let mut archive = tar::Archive::new( tar );
	for entry in archive.entries()? {
		let mut entry = entry?;
		let kind = entry.header().entry_type();
		ensure!( kind.is_dir() || kind.is_file() , "the tar file has more than files and folders" );
		let runs = entry.header().mode()? & 0o111 != 0;
		let path = to.join( entry.path()? );
		ensure!( entry.unpack_in( to )? , "a path in the tar file leads out of it" );
		if path != to {
			lchown( &path , Some( 0 ) , Some( 0 ) )?;
			let mode = if kind.is_dir() || runs { 0o755 } else { 0o644 };
			fs::set_permissions( &path , Permissions::from_mode( mode ) )?;
		}
	}
	Ok( () )
}

/// Unpacks a whole system. The program that reads it has a user without any rights and a wall,
/// and root gets what it made after that.
fn unpack_disk( disk: &Path , to: &Path ) -> Result<()> {
	ensure!( disk.exists() , "{} is not there" , disk.display() );
	let part = part_of( to )?;
	let inside = part.join( "all" );
	chown( &part , Some( UNPACKER ) , Some( UNPACKER ) )?;
	let mut command = Command::new( "/usr/bin/unsquashfs" );
	command
		.args( [ "-quiet" , "-no-progress" , "-no-xattrs" , "-no-exit-code" , "-dest" ] )
		.args( [ &inside , disk ] )
		.env_clear()
		.uid( UNPACKER )
		.gid( UNPACKER )
		.stdin( Stdio::null() );
	let wall = Wall {
		own: vec![ part.clone() ] ,
		reads: vec![ disk.to_owned() , "/proc".into() , "/sys".into() ] ,
		runs: [ "/bin" , "/lib" , "/usr" ].map( PathBuf::from ).to_vec() ,
		..Wall::default()
	};
	wall.around( &mut command )?;
	let done = command.output().context( "unsquashfs" )?;
	ensure!(
		done.status.success() && inside.exists() ,
		"unsquashfs: {}" ,
		String::from_utf8_lossy( &done.stderr ).trim()
	);
	take( &part )?;
	fs::rename( &inside , to )?;
	Ok( fs::remove_dir( part )? )
}

/// Gives everything in a folder to root, and lets nobody else write to it. What is no file, folder
/// or link is removed.
fn take( folder: &Path ) -> Result<()> {
	let mut left = vec![ folder.to_owned() ];
	while let Some( path ) = left.pop() {
		lchown( &path , Some( 0 ) , Some( 0 ) )?;
		let about = fs::symlink_metadata( &path )?;
		if about.is_symlink() {
			continue;
		}
		if !about.is_dir() && !about.is_file() {
			fs::remove_file( &path )?;
			continue;
		}
		let mode = about.mode() & 0o755 | if about.is_dir() { 0o700 } else { 0 };
		fs::set_permissions( &path , Permissions::from_mode( mode ) )?;
		if about.is_dir() {
			for entry in fs::read_dir( &path )? {
				left.push( entry?.path() );
			}
		}
	}
	Ok( () )
}

/// Removes something that root has made, whatever is in it.
fn remove_made( path: &Path ) -> Result<()> {
	match fs::remove_dir_all( path ) {
		Err( error ) if error.kind() == io::ErrorKind::PermissionDenied => {
			// The program that unpacks was ended in the middle.
			take( path )?;
			Ok( fs::remove_dir_all( path )? )
		}
		Err( error ) if error.kind() != io::ErrorKind::NotFound => {
			Err( error ).with_context( || path.display().to_string() )
		}
		_ => Ok( () ) ,
	}
}

fn size_of( folder: &Path ) -> Result<u64> {
	let ( mut left , mut bytes ) = ( vec![ folder.to_owned() ] , 0 );
	while let Some( path ) = left.pop() {
		let about = fs::symlink_metadata( &path )?;
		bytes += about.blocks() * 512;
		if about.is_dir() {
			for entry in fs::read_dir( &path )? {
				left.push( entry?.path() );
			}
		}
	}
	Ok( bytes )
}
