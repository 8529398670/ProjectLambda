//! Puts a backup back on a new machine. It reads a folder that is laid out like the place of the
//! backups, and builds everything beside where it belongs. Only when all of it is there does it
//! go into place, with `host.db` as the last thing. So whatever breaks off just starts over.

mod access;
mod check;
mod local;
pub( crate ) mod open;
mod part;
mod test_run;

use std::collections::{ BTreeMap , HashMap };
use std::fs::{ self , File , OpenOptions };
use std::io::{ self , BufReader , Read , Write };
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{ Component , Path , PathBuf };

use anyhow::{ Context as _ , Result , bail , ensure };
use jiff::Timestamp;
use zeroize::Zeroizing;

pub use self::access::Applied;
pub use self::check::{ Checked , try_data };
pub use self::local::{ Local , local };
use self::open::{ Counted , Opened };
pub use self::part::{ Part , take_part };
pub use self::test_run::test;
use crate::attached;
use crate::backup::keys::Saved;
use crate::backup::moment::{ self , LIST , List };
use crate::backup::{ self , Sent , What };
use crate::config;
use crate::disk::write_new;
use crate::encryption::{ HostKeys , SealedKind , Sum , Uuid };
use crate::sites;
use crate::store::{ Database , HOST_FILE , MAKING , MOVING , PEOPLE , instance_dir , private_folder };

/// The folders of the data folder that a backup has something for.
const FOLDERS: [ &str; 5 ] = [ "apps" , "instances" , "repos" , "sites/kept" , "versions" ];
/// How much is saved in one step, in bytes.
const AT_ONCE: usize = 32 * 1024 * 1024;
/// More than any name of a bucket or place has.
const LONGEST_PLACE: u64 = 1024 * 1024;

/// What to put back, and where.
pub struct Order<'a> {
	/// Laid out like the place of the backups.
	pub from: &'a Path ,
	/// What the owner saved. Older backups can need older ones, so there can be several.
	pub keys: &'a [ Saved ] ,
	/// Where `config.yaml` and `secret.key` go.
	pub config_file: &'a Path ,
	/// Where the data goes. Usually the settings of the backup say it.
	pub data_dir: Option<PathBuf> ,
	/// The day of the backup, or nothing for the newest one.
	pub day: Option<&'a str> ,
	/// Whether to go on without what is missing or damaged.
	pub without_missing: bool ,
	/// Whether what was deleted for good since the backup comes back too.
	pub with_deleted: bool ,
}

/// What was put back.
#[ derive( Debug ) ]
pub struct Restored {
	pub backup: Uuid ,
	/// Which of the keys it was sealed to.
	pub key: usize ,
	pub at: Timestamp ,
	pub data_dir: PathBuf ,
	/// How many files belong to it.
	pub files: usize ,
	pub applied: Applied ,
	/// What is missing, if that was allowed.
	pub missing: Vec<String> ,
}

/// Reads several sets of saved keys from one text. Each ends with its code.
///
/// # Errors
///
/// If one of them was changed, or there is none.
pub fn read_keys( text: &str ) -> Result<Vec<Saved>> {
	let ( mut all , mut own ) = ( Vec::new() , String::new() );
	for line in text.lines() {
		own.push_str( line );
		own.push( '\n' );
		if line.trim_start().starts_with( "code:" ) {
			all.push( Saved::read( &own )? );
			zeroize::Zeroize::zeroize( &mut own );
		}
	}
	zeroize::Zeroize::zeroize( &mut own );
	ensure!( !all.is_empty() , "the saved keys have to come on stdin, whole, with their code" );
	Ok( all )
}

/// Checks that a backup is the one that its name says. Whoever has the place of the backups could give
/// an old one the name of the newest.
fn check_time( list: &List , name: &str ) -> Result<()> {
	let own = moment::name_at( list.at );
	ensure!( own == name , "it is an older one with another name: {own}" );
	Ok( () )
}

/// The name of the backup to take: the newest one, or the newest of a day.
fn choose( from: &Path , day: Option<&str> ) -> Result<String> {
	let mut names = names_in( &from.join( "nightly" ) )?;
	names.retain( |name| day.is_none_or( |day| name.starts_with( day ) ) );
	let name = names.pop().with_context( || match day {
		Some( day ) => format!( "there is no backup of {day}" ) ,
		None => format!( "there is no backup in {}" , from.display() ) ,
	})?;
	Ok( format!( "nightly/{name}" ) )
}

fn names_in( folder: &Path ) -> Result<Vec<String>> {
	let entries = match fs::read_dir( folder ) {
		Err( error ) if error.kind() == io::ErrorKind::NotFound => return Ok( Vec::new() ) ,
		entries => entries.with_context( || folder.display().to_string() )? ,
	};
	let mut names = Vec::new();
	for entry in entries {
		names.extend( entry?.file_name().into_string().ok().filter( |name| !name.starts_with( '.' ) ) );
	}
	names.sort();
	Ok( names )
}

type Night = Opened<BufReader<File>>;

fn open_night( from: &Path , name: &str , keys: &[ Saved ] ) -> Result<( Night , usize )> {
	let file = File::open( from.join( name ) ).with_context( || name.to_owned() )?;
	Opened::new( BufReader::new( file ) , SealedKind::Nightly , keys ).with_context( || name.to_owned() )
}

/// The names of everything that a backup needs besides itself and what is in `access/`.
///
/// # Errors
///
/// If it does not open, and those of the disk.
pub fn needed( from: &Path , keys: &[ Saved ] , day: Option<&str> ) -> Result<Vec<String>> {
	let name = choose( from , day )?;
	let ( night , _ ) = open_night( from , &name , keys )?;
	let mut tar = tar::Archive::new( night );
	let list = read_list( tar.entries()? ).with_context( || name.clone() )?;
	check_time( &list , &name ).with_context( || name )?;
	Ok( list.files.into_keys().collect() )
}

/// The list is the first thing in the file.
fn read_list<R: Read>( mut entries: tar::Entries<'_ , R> ) -> Result<List> {
	let mut first = entries.next().context( "it is empty" )??;
	list_in( &mut first )
}

fn list_in<R: Read>( first: &mut tar::Entry<'_ , R> ) -> Result<List> {
	ensure!( first.path()?.to_str() == Some( LIST ) , "it has no list" );
	let mut text = Vec::new();
	first.read_to_end( &mut text )?;
	Ok( serde_json::from_slice( &text )? )
}

/// Puts only `config.yaml` and `secret.key` back.
///
/// # Errors
///
/// If there are others, or the backup does not open.
pub fn settings( from: &Path , keys: &[ Saved ] , day: Option<&str> , config_file: &Path ) -> Result<()> {
	let name = choose( from , day )?;
	let ( night , own ) = open_night( from , &name , keys )?;
	let mut tar = tar::Archive::new( night );
	let mut entries = tar.entries()?;
	let mut first = entries.next().context( "it is empty" )??;
	check_time( &list_in( &mut first )? , &name ).with_context( || name.clone() )?;
	for entry in entries {
		let mut entry = entry?;
		if entry.path()?.to_str() == Some( "config/config.yaml" ) {
			let mut text = Vec::new();
			entry.read_to_end( &mut text )?;
			put_config(
				&config_file.with_file_name( "secret.key" ) ,
				secret_text( &keys[ own ] ).as_bytes() ,
			)?;
			return put_config( config_file , &text );
		}
	}
	bail!( "{name} has no settings" )
}

/// What is in `secret.key`.
fn secret_text( saved: &Saved ) -> Zeroizing<String> {
	Zeroizing::new( format!( "{}\n" , saved.secret.to_hex() ) )
}

/// Puts everything back, and says what is there now.
///
/// # Errors
///
/// If there is something already, or something of the backup is missing or damaged. Then nothing
/// is in its place yet.
pub fn restore( order: &Order<'_> , out: &mut dyn Write ) -> Result<Restored> {
	let name = choose( order.from , order.day )?;
	writeln!( out , "Taking {name}" )?;
	let read = || -> Result<_> {
		let ( night , own ) = open_night( order.from , &name , order.keys )?;
		let mut tar = tar::Archive::new( night );
		let own_keys = HostKeys::new( order.keys[ own ].secret.clone() );
		let taken = Taken { folder: PathBuf::new() , keys: own_keys , list: None };
		let mut maker = Maker { order , own: &order.keys[ own ] , taken };
		for entry in tar.entries()? {
			maker.take( entry? )?;
		}
		// What comes after the last entry is a part of the file too.
		let mut night = tar.into_inner();
		io::copy( &mut night , &mut io::sink() )?;
		let Taken { folder , list , .. } = maker.taken;
		let list = list.context( "it has no list" )?;
		check_time( &list , &name )?;
		ensure!( !folder.as_os_str().is_empty() , "it has no settings" );
		Ok( ( folder , list , own , night.sent() ) )
	};
	let ( folder , list , key , sent ) = read().with_context( || name.clone() )?;
	let own = &order.keys[ key ];
	let data_dir = folder.parent().context( "the data folder" )?.to_owned();
	let keys = HostKeys::new( own.secret.clone() );
	{
		let host = Database::open_host( &folder , &keys )?;
		ensure!( !host.view( |tx| tx.places( PEOPLE , &[] , None , 1 ) )?.is_empty() , "nobody is in it" );
	}

	writeln!( out , "Checking {} files" , list.files.len() )?;
	let ( mut missing , mut lost ) = ( Vec::new() , Vec::new() );
	for ( name , sent ) in &list.files {
		if let Err( error ) = put( order , &folder , name , sent ) {
			missing.push( format!( "{name}: {error:#}" ) );
			lost.push( &sent.what );
		}
	}
	let mut access = access::read( order.from , order.keys , &folder , &keys )?;
	if order.with_deleted {
		access.gone.clear();
		access.instances = None;
	}
	missing.extend( access.missing.iter().cloned() );
	if !missing.is_empty() && !order.without_missing {
		bail!(
			"this backup is not whole:\n  {}\nWith --without-missing it is put back without that" ,
			missing.join( "\n  " )
		);
	}
	forget_files( &folder , &keys , &lost )?;
	let applied = access::apply( &folder , &keys , &access , list.at )?;
	backup::take_over( &folder , &keys , &name , &list , sent , access.files )?;

	let secret = secret_text( own );
	let secret_file = order.config_file.with_file_name( "secret.key" );
	put_config( &secret_file , secret.as_bytes() )?;
	put_config( order.config_file , &fs::read( folder.join( "config/config.yaml" ) )? )?;
	move_into_place( &folder , &data_dir )?;
	let ( backup , at , files ) = ( list.backup , list.at , list.files.len() );
	Ok( Restored { backup , key , at , data_dir , files , applied , missing } )
}

/// Takes the parts of a backup as they come.
struct Maker<'a> {
	order: &'a Order<'a> ,
	own: &'a Saved ,
	taken: Taken ,
}

/// What came so far.
struct Taken {
	/// Where all of it is made. It is known once the settings are.
	folder: PathBuf ,
	keys: HostKeys ,
	list: Option<List> ,
}

impl Taken {
	fn take<R: Read>( &mut self , mut entry: tar::Entry<'_ , R> ) -> Result<()> {
		let name = entry.path()?.to_str().context( "a name is not right" )?.to_owned();
		ensure!(
			Path::new( &name ).components().all( |part| matches!( part , Component::Normal( _ ) ) ) ,
			"{name} is no good name"
		);
		if name == LIST {
			let mut text = Vec::new();
			entry.read_to_end( &mut text )?;
			self.list = Some( serde_json::from_slice( &text )? );
			return Ok( () );
		}
		if name.ends_with( ".db" ) {
			ensure!( !self.folder.as_os_str().is_empty() , "the settings are not first" );
			return self.records( &name , entry );
		}
		let mut text = Vec::new();
		entry.read_to_end( &mut text )?;
		ensure!( !self.folder.as_os_str().is_empty() , "the settings are not first" );
		let path = self.folder.join( &name );
		private_folder( path.parent().context( "it has no folder" )? )?;
		write_new( &path , &text ).with_context( || name )
	}

	fn records( &self , name: &str , entry: impl Read ) -> Result<()> {
		let database = if name == HOST_FILE {
			Database::open_host( &self.folder , &self.keys )?
		} else {
			let id = name
				.strip_prefix( "instances/" )
				.and_then( |rest| rest.strip_suffix( "/instance.db" ) );
			let id: Uuid = id
				.and_then( |id| id.parse().ok() )
				.with_context( || format!( "{name} is unknown" ) )?;
			Database::open_instance( &self.folder , id , &self.keys.instance( id ) )?
		};
		let found = import( &database , entry ).with_context( || name.to_owned() )?;
		let wanted = self.list.as_ref().and_then( |list| list.records.get( name ) );
		let wanted = wanted.with_context( || format!( "the list does not have {name}" ) )?;
		for ( bucket , count ) in wanted {
			let own = found.get( bucket ).copied().unwrap_or( 0 );
			ensure!( own == *count , "{name} has {own} records in {bucket} instead of {count}" );
		}
		Ok( () )
	}
}

impl Maker<'_> {
	fn take<R: Read>( &mut self , mut entry: tar::Entry<'_ , R> ) -> Result<()> {
		if entry.path()?.to_str() != Some( "config/config.yaml" ) {
			return self.taken.take( entry );
		}
		let mut text = Vec::new();
		entry.read_to_end( &mut text )?;
		self.begin( &text )?;
		let path = self.taken.folder.join( "config/config.yaml" );
		private_folder( path.parent().context( "it has no folder" )? )?;
		write_new( &path , &text ).context( "config/config.yaml" )
	}

	/// Makes room for it, once the settings say where, and checks that nothing is there.
	fn begin( &mut self , settings: &[ u8 ] ) -> Result<()> {
		let own = config::data_dir_of( &String::from_utf8_lossy( settings ) , self.order.config_file );
		let data_dir = self.order.data_dir.clone().unwrap_or( own );
		let shown = data_dir.display();
		ensure!( !data_dir.join( HOST_FILE ).exists() , "{shown} has the data of a host already" );
		let folder = data_dir.join( MAKING );
		let was_moving = folder.join( MOVING ).exists();
		for one in FOLDERS {
			let path = data_dir.join( one );
			if was_moving && path.exists() {
				fs::remove_dir_all( &path )?;
			}
			ensure!( names_in( &path )?.is_empty() , "{} is not empty" , path.display() );
		}
		let secret = secret_text( self.own );
		can_put( &self.order.config_file.with_file_name( "secret.key" ) , secret.as_bytes() )?;
		can_put( self.order.config_file , settings )?;
		if folder.exists() {
			fs::remove_dir_all( &folder )?;
		}
		private_folder( &folder )?;
		self.taken.folder = folder;
		Ok( () )
	}
}

/// One record as `moment::write_record` writes it: the name of its bucket, its place and its value.
type Record = ( String , Vec<u8> , Vec<u8> );

/// Reads the next record, if there is one more.
pub( crate ) fn read_record( from: &mut impl Read ) -> Result<Option<Record>> {
	let mut sizes = [ 0; 24 ];
	let first = from.read( &mut sizes[ ..1 ] )?;
	if first == 0 {
		return Ok( None );
	}
	from.read_exact( &mut sizes[ 1.. ] )?;
	let mut parts = sizes.as_chunks::<8>().0.iter().map( |size| u64::from_be_bytes( *size ) );
	let mut part = |most: u64| -> Result<Vec<u8>> {
		let size = parts.next().context( "a record has three parts" )?;
		ensure!( size <= most , "a record is not right" );
		let mut bytes = Vec::new();
		from.by_ref().take( size ).read_to_end( &mut bytes )?;
		ensure!( bytes.len() as u64 == size , "the last record is cut off" );
		Ok( bytes )
	};
	let ( bucket , place ) = ( part( LONGEST_PLACE )? , part( LONGEST_PLACE )? );
	Ok( Some( ( String::from_utf8( bucket )? , place , part( u64::MAX )? ) ) )
}

/// Writes records into a new database, and counts them.
pub( crate ) fn import( database: &Database , from: impl Read ) -> Result<BTreeMap<String , u64>> {
	let ( mut from , mut counts , mut is_done ) = ( BufReader::new( from ) , BTreeMap::new() , false );
	while !is_done {
		database.update( |tx| {
			let mut size = 0;
			while size < AT_ONCE {
				let Some( ( name , place , value ) ) = read_record( &mut from )? else {
					is_done = true;
					break;
				};
				let bucket = database.bucket( &name );
				let bucket =
					bucket.with_context( || format!( "this host does not know {name}" ) )?;
				tx.put_raw( bucket , &place , &value )?;
				size += place.len() + value.len();
				*counts.entry( name ).or_insert( 0 ) += 1;
			}
			Ok( () )
		})?;
	}
	Ok( counts )
}

fn new_file( path: &Path ) -> Result<File> {
	private_folder( path.parent().context( "it has no folder" )? )?;
	Ok( OpenOptions::new().write( true ).create_new( true ).mode( 0o600 ).open( path )? )
}

/// Copies one file of a backup to where it belongs, if it is as it should be.
fn put( order: &Order<'_> , folder: &Path , name: &str , sent: &Sent ) -> Result<()> {
	let to = match &sent.what {
		What::File { instance , id } => {
			attached::folder_of( folder , *instance ).join( id.to_string() )
		}
		What::Version( id ) => folder.join( "versions" ).join( format!( "{id}.tar" ) ) ,
		What::Site( id ) => sites::kept_folder( folder ).join( id.to_string() ) ,
		What::Repo { .. } => folder.join( "bundle" ) ,
		_ => bail!( "it does not belong there" ) ,
	};
	let copied = copy( order , name , sent , &to );
	let done = copied.and_then( |()| match &sent.what {
		What::Repo { name , .. } => crate::repos::unbundle( folder , name , &to ) ,
		_ => Ok( () ) ,
	});
	if to.exists() && ( done.is_err() || matches!( sent.what , What::Repo { .. } ) ) {
		fs::remove_file( &to )?;
	}
	done
}

fn copy( order: &Order<'_> , name: &str , sent: &Sent , to: &Path ) -> Result<()> {
	let from = match File::open( order.from.join( name ) ) {
		Err( error ) if error.kind() == io::ErrorKind::NotFound => bail!( "it is missing" ) ,
		from => BufReader::new( from? ) ,
	};
	let mut to = Summed { to: new_file( to )? , sum: Sum::default() };
	let kind = match &sent.what {
		What::Version( _ ) => Some( SealedKind::Version ) ,
		What::Repo { .. } => Some( SealedKind::Repo ) ,
		_ => None ,
	};
	let ( size , md5 ) = if let Some( kind ) = kind {
		let ( mut opened , _ ) = Opened::new( from , kind , order.keys )?;
		io::copy( &mut opened , &mut to )?;
		opened.sent()
	} else {
		let mut from = Counted::new( from );
		io::copy( &mut from , &mut to )?;
		from.sum.end()
	};
	ensure!( size == sent.size , "it has {size} bytes instead of {}" , sent.size );
	ensure!( md5 == sent.md5 && to.sum.end().1 == sent.hash , "it was changed" );
	Ok( to.to.sync_all()? )
}

/// Sums up what is written.
struct Summed {
	to: File ,
	sum: Sum ,
}

impl Write for Summed {
	fn write( &mut self , bytes: &[ u8 ] ) -> io::Result<usize> {
		let written = self.to.write( bytes )?;
		self.sum.add( &bytes[ ..written ] );
		Ok( written )
	}

	fn flush( &mut self ) -> io::Result<()> {
		self.to.flush()
	}
}

/// Removes the records of files whose bytes are lost.
fn forget_files( folder: &Path , keys: &HostKeys , lost: &[ &What ] ) -> Result<()> {
	let mut by_instance: HashMap<Uuid , Vec<Uuid>> = HashMap::new();
	for what in lost {
		if let What::File { instance , id } = what {
			by_instance.entry( *instance ).or_default().push( *id );
		}
	}
	for ( instance , files ) in by_instance {
		let database = Database::open_instance( folder , instance , &keys.instance( instance ) )?;
		let gone = database.update( |tx| {
			let mut gone = Vec::new();
			for id in files {
				// It can have gone with the one that it is a small copy of.
				if let Some( record ) = attached::find( tx , id )? {
					gone.extend( attached::remove( tx , id , &record )? );
				}
			}
			Ok( gone )
		})?;
		attached::unlink( folder , instance , &gone );
	}
	Ok( () )
}

/// Whether a file of the settings can go there. The same one can be there from before a break.
fn can_put( path: &Path , content: &[ u8 ] ) -> Result<()> {
	match fs::read( path ) {
		Err( error ) if error.kind() == io::ErrorKind::NotFound => Ok( () ) ,
		found => {
			let is_same = found.with_context( || path.display().to_string() )? == content;
			ensure!( is_same , "{} is there already, and is another one" , path.display() );
			Ok( () )
		}
	}
}

fn put_config( path: &Path , content: &[ u8 ] ) -> Result<()> {
	can_put( path , content )?;
	if !path.exists() {
		fs::create_dir_all( path.parent().context( "it has no folder" )? )?;
		write_new( path , content ).with_context( || path.display().to_string() )?;
	}
	Ok( () )
}

fn move_into_place( folder: &Path , data_dir: &Path ) -> Result<()> {
	File::create( folder.join( MOVING ) )?.sync_all()?;
	for one in FOLDERS {
		let ( from , to ) = ( folder.join( one ) , data_dir.join( one ) );
		if from.exists() {
			if to.exists() {
				fs::remove_dir( &to )?;
			}
			private_folder( to.parent().context( "it has no folder" )? )?;
			fs::rename( from , to )?;
		}
	}
	File::open( data_dir )?.sync_all()?;
	fs::rename( folder.join( HOST_FILE ) , data_dir.join( HOST_FILE ) )?;
	File::open( data_dir )?.sync_all()?;
	Ok( fs::remove_dir_all( folder )? )
}

/// The folder of an instance that is being put back is there only if it has a database.
fn has_instance( folder: &Path , id: Uuid ) -> bool {
	instance_dir( folder , id ).join( "instance.db" ).exists()
}
