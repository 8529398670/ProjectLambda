//! The pages and lambdas that are live. A release changes them while the host runs.

mod code;
mod file;
mod note;
pub( crate ) mod read;
pub mod records;
#[ cfg( test ) ]
pub( crate ) mod tests;

use std::collections::{ BTreeMap , BTreeSet , HashMap , HashSet };
use std::fs;
use std::io;
use std::path::{ Path , PathBuf };
use std::sync::{ Arc , PoisonError , RwLock , RwLockReadGuard , RwLockWriteGuard };
use std::time::Duration;

use anyhow::{ Context as _ , Result };
use bytes::Bytes;
use jiff::{ SignedDuration , Timestamp };
use serde::{ Deserialize , Serialize };

pub( crate ) use code::version_of;
pub use code::{ Code , File };
pub use file::{ Accounts , Needs , Ready };
pub( crate ) use file::{ Declared , LONGEST_CALL , full_name , read_collections };
pub use note::{ Note , Notes , Place };
pub use read::{ Package , gather };
pub( crate ) use read::{ Read , gather_known , listing , read as read_code };

use crate::backup::{ self , What };
use crate::check;
use crate::disk::write_new;
use crate::encryption::Uuid;
use crate::json::Object;
use crate::log;
use crate::outside::Hosts;
use crate::schema::Schema;
use crate::store::{ ALIASES , Database , PIECES , VERSIONS , private_folder };
use crate::wire::Access;
use records::{ Failed , Record , Version };

/// The folder of a repo with files that several pages and lambdas use. They are in a folder of
/// the same name in each of those.
pub( crate ) const SHARED: &str = "shared";

/// How much of what the check finds in the code is shown with a release.
const MOST_FOUND: usize = 5;

/// How many versions of each page and lambda are always kept.
const MOST_VERSIONS: usize = 10;
/// How long one is kept that was live. A browser can have a page open that long.
const KEPT_FOR: SignedDuration = SignedDuration::from_hours( 7 * 24 );

#[ derive( Clone , Copy , Debug , PartialEq , Eq , Hash , PartialOrd , Ord , Serialize , Deserialize ) ]
#[ serde( rename_all = "lowercase" ) ]
pub enum PieceKind {
	Page ,
	Lambda ,
}

impl PieceKind {
	/// Both of them.
	pub const ALL: [ Self; 2 ] = [ Self::Page , Self::Lambda ];

	#[ must_use ]
	pub fn as_str( self ) -> &'static str {
		match self {
			Self::Page => "page" ,
			Self::Lambda => "lambda" ,
		}
	}

	/// The folder of a repo that has all of this kind.
	#[ must_use ]
	pub fn parent( self ) -> &'static str {
		match self {
			Self::Page => "pages" ,
			Self::Lambda => "lambdas" ,
		}
	}
}

/// One version of a page or a lambda, ready to be used.
#[ derive( Clone , Debug ) ]
pub struct Piece {
	/// It stays the same through every version, and when the folder gets another name.
	pub id: Uuid ,
	/// Its alias, such as `tools/pages/todo-board`, or the UUID if another one has that name.
	pub name: String ,
	/// The name of the repo it is in.
	pub repo: String ,
	pub kind: PieceKind ,
	/// Stands for exactly its files and settings.
	pub version: Uuid ,
	/// The first commit that had this version.
	pub commit: String ,
	/// Has all its files, as a tar file.
	pub package: PathBuf ,
	/// The image that its sandboxes use, once there is one.
	pub image: Option<Uuid> ,
	/// The collections it lists.
	pub collections: BTreeMap<String , Access> ,
	/// The full names of the lambdas it lists.
	pub lambdas: BTreeSet<String> ,
	/// The other sites it can reach.
	pub allowed_hosts: Hosts ,
	/// The names of the secrets that a lambda lists.
	pub secrets: BTreeSet<String> ,
	pub accounts: Accounts ,
	/// How many times a call of a lambda runs again after it failed.
	pub retries: u32 ,
	/// How long one call of a lambda may take.
	pub timeout: Duration ,
	/// Whether every call of a lambda is a job.
	pub jobs_only: bool ,
	/// How long one job of a lambda may run.
	pub max_run: Duration ,
	/// How long the result of a job is kept.
	pub keep_results: Duration ,
	/// How long what it wrote to the logs is kept.
	pub keep_logs: Duration ,
	/// The full name of the lambda that takes back what this one did outside.
	pub undo: Option<String> ,
	/// What the sandboxes of a lambda get.
	pub needs: Needs ,
	/// The full names of the shared folders that it uses.
	pub shared: BTreeSet<String> ,
	/// The name that it asks for in place of that of its folder.
	pub alias: Option<String> ,
	/// The commit that it stays on.
	pub pin: Option<String> ,
	/// The input for the check of a new version.
	pub health: Option<Object> ,
	/// What a lambda does.
	pub description: Option<String> ,
	/// What a lambda takes, and what it gives.
	pub input: Option<Schema> ,
	pub output: Option<Schema> ,
	/// Whether its image is built again every now and then.
	pub rebuild: bool ,
	/// Whether a lambda has a `Dockerfile`, and so an image of its own.
	pub has_dockerfile: bool ,
	/// Whether a lambda is a `main.wasm` or a `main.js`, or a page can run WebAssembly.
	pub is_wasm: bool ,
	/// What a page can ask the browser of a person for, such as `camera`.
	pub browser: BTreeSet<String> ,
	/// The texts of a page, by their dotted names.
	pub texts: Object ,
	/// What a page says about its collections, for Claude.
	pub guide: Option<String> ,
	/// The files that a page serves, by their paths.
	pub files: BTreeMap<String , Bytes> ,
}

impl Piece {
	/// What its sandboxes are made of. Two pieces with the same are the same to them.
	#[ must_use ]
	pub fn stamp( &self ) -> ( Uuid , Option<Uuid> ) {
		( self.version , self.image )
	}
}

/// What there is of the pages and lambdas right now.
#[ derive( Debug , Default ) ]
struct State {
	live: HashMap<Uuid , Arc<Piece>> ,
	/// Which one each alias leads to, also those from before a rename.
	aliases: BTreeMap<String , Uuid> ,
	/// Why something is not live, by its name. A whole repo can be one too.
	problems: BTreeMap<String , String> ,
}

/// New versions that are checked together before they go live. In the check they take the place
/// of the live ones.
#[ derive( Debug , Default ) ]
pub struct Trial( HashMap<Uuid , Arc<Piece>> );

/// Each check has one of its own.
impl PartialEq for Trial {
	fn eq( &self , other: &Self ) -> bool {
		std::ptr::eq( self , other )
	}
}

impl Eq for Trial {}

impl Trial {
	#[ must_use ]
	pub fn new( pieces: &[ Arc<Piece> ] ) -> Self {
		Self( pieces.iter().map( |piece| ( piece.id , Arc::clone( piece ) ) ).collect() )
	}
}

/// Every page and lambda there is.
#[ derive( Debug ) ]
pub struct Pieces {
	/// Has the packed files of each version.
	folder: PathBuf ,
	state: RwLock<State> ,
}

impl Pieces {
	/// Reads what is live. What is wrong with one of them goes to the log and stops nothing else.
	///
	/// # Errors
	///
	/// Those of the database.
	pub fn open( data_dir: &Path , database: &Database ) -> Result<Self> {
		let folder = data_dir.join( "versions" );
		private_folder( &folder )?;
		let pieces = Self { folder , state: RwLock::default() };
		let ( records , aliases ) =
			database.view( |tx| Ok( ( tx.all::<Record>( PIECES )? , tx.all::<Uuid>( ALIASES )? ) ) )?;
		{
			let mut state = pieces.write();
			for ( name , id ) in aliases {
				state.aliases.insert( String::from_utf8( name )? , id );
			}
		}
		for ( place , record ) in records {
			let ( id , Some( live ) ) = ( Uuid::from_slice( &place )? , record.live ) else { continue };
			match pieces.load( database , id , live ) {
				Ok( piece ) => pieces.put( Arc::new( piece ) ) ,
				Err( error ) => {
					let ( name , reason ) = ( record.folder() , format!( "{error:#}" ) );
					log!( "[pieces] {name} cannot be used: {reason}" );
					pieces.set_problem( &name , Some( reason ) );
				}
			}
		}
		Ok( pieces )
	}

	fn read( &self ) -> RwLockReadGuard<'_ , State> {
		// Each change of it is one step, so a panic leaves nothing half done.
		self.state.read().unwrap_or_else( PoisonError::into_inner )
	}

	fn write( &self ) -> RwLockWriteGuard<'_ , State> {
		self.state.write().unwrap_or_else( PoisonError::into_inner )
	}

	/// Finds a live page or lambda by one of its aliases or its UUID.
	///
	/// # Errors
	///
	/// With the reason why it is not there, for the owner.
	pub fn find( &self , name: &str , kind: PieceKind ) -> Result<Arc<Piece> , String> {
		let state = self.read();
		let id = name.parse().ok().or_else( || state.aliases.get( name ).copied() );
		let piece = id.and_then( |id| state.live.get( &id ) ).filter( |piece| piece.kind == kind );
		if let Some( piece ) = piece {
			return Ok( Arc::clone( piece ) );
		}
		let repo = name.split( '/' ).next().unwrap_or_default();
		let reason = [ name , repo ].iter().find_map( |name| state.problems.get( *name ) );
		Err( match reason {
			Some( reason ) => format!( "{name} is not live: {reason}" ) ,
			None if id.is_some() => format!( "{name} is not live yet" ) ,
			None => format!( "there is no {name}" ) ,
		})
	}

	/// The same, but a version in the trial goes before the live one.
	///
	/// # Errors
	///
	/// As `find`.
	pub fn find_in(
		&self ,
		trial: Option<&Trial> ,
		name: &str ,
		kind: PieceKind ,
	) -> Result<Arc<Piece> , String> {
		let new = trial.and_then( |trial| trial.0.get( &self.id_of( name )? ) );
		match new.filter( |piece| piece.kind == kind ) {
			Some( piece ) => Ok( Arc::clone( piece ) ) ,
			None => self.find( name , kind ) ,
		}
	}

	/// The version in the trial, or else the live one.
	#[ must_use ]
	pub fn by_id_in( &self , trial: &Trial , id: Uuid ) -> Option<Arc<Piece>> {
		trial.0.get( &id ).cloned().or_else( || self.by_id( id ) )
	}

	/// The one that is live under a UUID.
	#[ must_use ]
	pub fn by_id( &self , id: Uuid ) -> Option<Arc<Piece>> {
		self.read().live.get( &id ).cloned()
	}

	/// Which page or lambda an alias or a UUID leads to, also when that is not live.
	#[ must_use ]
	pub fn id_of( &self , name: &str ) -> Option<Uuid> {
		name.parse().ok().or_else( || self.read().aliases.get( name ).copied() )
	}

	/// Every name that leads to this page or lambda.
	#[ must_use ]
	pub fn names_of( &self , id: Uuid ) -> Vec<String> {
		let state = self.read();
		state.aliases
			.iter()
			.filter( |( _ , one )| **one == id )
			.map( |( name , _ )| name.clone() )
			.collect()
	}

	/// Lets these names lead to a page or a lambda too, unless they lead somewhere already.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn add_names( &self , database: &Database , id: Uuid , names: &[ String ] ) -> Result<()> {
		let new: Vec<_> = names.iter().filter( |name| self.id_of( name ).is_none() ).collect();
		if new.is_empty() {
			return Ok( () );
		}
		database.update( |tx| {
			new.iter().try_for_each( |name| tx.put( ALIASES , name.as_bytes() , &id ) )
		})?;
		self.write().aliases.extend( new.into_iter().map( |name| ( name.clone() , id ) ) );
		Ok( () )
	}

	/// Whether a name leads to this page or lambda.
	#[ must_use ]
	pub fn is_name_of( &self , name: &str , id: Uuid ) -> bool {
		self.id_of( name ) == Some( id )
	}

	/// Everything that is live, by name.
	#[ must_use ]
	pub fn all( &self ) -> Vec<Arc<Piece>> {
		let mut all: Vec<_> = self.read().live.values().cloned().collect();
		all.sort_by( |one , other| one.name.cmp( &other.name ) );
		all
	}

	/// Everything that there is or was.
	///
	/// # Errors
	///
	/// Those of the database.
	pub fn records( &self , database: &Database ) -> Result<Vec<( Uuid , Record )>> {
		let all = database.view( |tx| tx.all::<Record>( PIECES ) )?;
		all.into_iter().map( |( place , record )| Ok( ( Uuid::from_slice( &place )? , record ) ) ).collect()
	}

	/// What is known of one version, if it is still there.
	///
	/// # Errors
	///
	/// Those of the database.
	pub fn version(
		&self ,
		database: &Database ,
		id: Uuid ,
		version: Uuid ,
	) -> Result<Option<Version>> {
		database.view( |tx| records::version( tx , id , version ) )
	}

	/// The files of a version.
	///
	/// # Errors
	///
	/// If they are gone.
	pub fn code( &self , version: Uuid ) -> Result<Code> {
		Code::unpack(
			&fs::read( self.package( version ) ).context( "the files of this version are gone" )? ,
		)
	}

	/// Sets or clears why something is not live.
	pub fn set_problem( &self , name: &str , reason: Option<String> ) {
		let mut state = self.write();
		match reason {
			Some( reason ) => drop( state.problems.insert( name.to_owned() , reason ) ) ,
			None => drop( state.problems.remove( name ) ) ,
		}
	}

	/// Why something is not live, by its name.
	#[ must_use ]
	pub fn problems( &self ) -> BTreeMap<String , String> {
		self.read().problems.clone()
	}

	/// Puts one in the place of its version before. The database has it already.
	fn put( &self , piece: Arc<Piece> ) {
		self.write().live.insert( piece.id , piece );
	}

	fn package( &self , version: Uuid ) -> PathBuf {
		self.folder.join( format!( "{version}.tar" ) )
	}

	/// Reads one version from what the host has kept of it.
	///
	/// # Errors
	///
	/// If it is not there any more, or this host cannot use it.
	pub fn load( &self , database: &Database , id: Uuid , version: Uuid ) -> Result<Piece> {
		let ( record , found ) = database.view( |tx| {
			let record: Record = tx.get( PIECES , id.as_bytes() )?.context( "it is not there" )?;
			Ok( ( record , records::version( tx , id , version )?.context( "this version is gone" )? ) )
		})?;
		let package = self.package( version );
		let packed = fs::read( &package ).context( "the files of this version are gone" )?;
		let code = Code::unpack( &packed )?;
		self.make( id , &record , version , &found , &code )
	}

	fn make(
		&self ,
		id: Uuid ,
		record: &Record ,
		version: Uuid ,
		found: &Version ,
		code: &Code ,
	) -> Result<Piece> {
		let read = read::read( record.kind , &record.repo , code , &found.defaults )
			.map_err( anyhow::Error::msg )?;
		let Declared {
			collections ,
			lambdas ,
			allowed_hosts ,
			secrets ,
			accounts ,
			retries ,
			timeout ,
			jobs_only ,
			max_run ,
			keep_results ,
			keep_logs ,
			undo ,
			needs ,
			shared ,
			alias ,
			pin ,
			health ,
			description ,
			input ,
			output ,
			rebuild ,
			guide: _ ,
			wasm: _ ,
			browser ,
		} = read.declared;
		let wanted = alias.clone().unwrap_or_else( || record.folder() );
		let has_it = self.is_name_of( &wanted , id );
		Ok( Piece {
			id ,
			name: if has_it { wanted } else { id.to_string() } ,
			repo: record.repo.clone() ,
			kind: record.kind ,
			version ,
			commit: found.commit.clone() ,
			package: self.package( version ) ,
			image: found.image ,
			collections ,
			lambdas ,
			allowed_hosts ,
			secrets ,
			accounts ,
			retries ,
			timeout ,
			jobs_only ,
			max_run ,
			keep_results ,
			keep_logs ,
			undo ,
			needs ,
			shared: shared.into_values().collect() ,
			alias ,
			pin ,
			health ,
			description ,
			input ,
			output ,
			rebuild ,
			has_dockerfile: read.has_dockerfile ,
			is_wasm: read.is_wasm ,
			browser ,
			texts: read.texts ,
			guide: read.guide ,
			files: read.files ,
		})
	}

	/// Keeps a version of a page or a lambda, which is not live by that. It gets its UUID and its
	/// alias here if they are new. With it come warnings for the owner.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn keep(
		&self ,
		database: &Database ,
		( repo , path , kind ): ( &str , &str , PieceKind ) ,
		commit: &str ,
		package: &Package ,
	) -> Result<( Piece , Vec<String> )> {
		// What reads it later needs all of it, so the files come before the record.
		match write_new( &self.package( package.version ) , &package.packed ) {
			// The name says what is in it.
			Err( error ) if error.kind() != io::ErrorKind::AlreadyExists => {
				return Err( error.into() );
			}
			_ => {}
		}
		let read = read::read( kind , repo , &package.code , &package.defaults )
			.map_err( anyhow::Error::msg )?;
		let mut warnings = package.code.warnings.clone();
		warnings.extend( read.warnings.iter().map( ToString::to_string ) );
		let found = check::look( kind , &package.code , &read );
		warnings.extend( found.iter().take( MOST_FOUND ).map( ToString::to_string ) );
		if found.len() > MOST_FOUND {
			let more = found.len() - MOST_FOUND;
			warnings.push( format!( "and {more} more, which host check shows" ) );
		}
		let wanted = read.declared.alias.unwrap_or_else( || format!( "{repo}/{path}" ) );
		let ( id , record , found , is_named ) = database.update( |tx| {
			let known = tx.all::<Record>( PIECES )?;
			let known = known
				.into_iter()
				.find( |( _ , one )| one.kind == kind && one.repo == repo && one.path == path );
			let ( id , record ) = if let Some( ( place , record ) ) = known {
				( Uuid::from_slice( &place )? , record )
			} else {
				let ( id , repo , path ) = ( Uuid::random() , repo.to_owned() , path.to_owned() );
				let record =
					Record { repo , path , kind , live: None , previous: None , stays: false };
				tx.put( PIECES , id.as_bytes() , &record )?;
				( id , record )
			};
			let has: Option<Uuid> = tx.get( ALIASES , wanted.as_bytes() )?.filter( |has| *has != id );
			// An old name of another one ends when there is a folder with it again.
			let is_named = has.is_none() || wanted == record.folder();
			if is_named {
				tx.put( ALIASES , wanted.as_bytes() , &id )?;
			}
			let found = if let Some( found ) = records::version( tx , id , package.version )? {
				found
			} else {
				let found = Version {
					commit: commit.to_owned() ,
					defaults: package.defaults.clone() ,
					image: None ,
					previous_image: None ,
					built: None ,
					size: package.packed.len() as u64 ,
					found: Timestamp::now() ,
					lived: None ,
					failed: None ,
				};
				records::put_version( tx , id , package.version , &found )?;
				found
			};
			Ok( ( id , record , found , is_named ) )
		})?;
		if is_named {
			self.name( database , wanted , id )?;
		} else {
			warnings.push( format!(
				"another one has the name {wanted}. This one works only by its UUID, {id}. Give it \
				 another alias in its config.yaml"
			));
		}
		Ok( ( self.make( id , &record , package.version , &found , &package.code )? , warnings ) )
	}

	/// Makes some versions live, all of them at once.
	///
	/// # Errors
	///
	/// Those of the disk. Then nothing has changed.
	pub fn go_live( &self , database: &Database , new: &[ Arc<Piece> ] ) -> Result<()> {
		database.update( |tx| {
			for piece in new {
				let place = piece.id.as_bytes();
				let mut record: Record = tx.get( PIECES , place )?.context( "a piece is gone" )?;
				if record.live != Some( piece.version ) {
					if let Some( old ) = record.live
						&& let Some( mut version ) = records::version( tx , piece.id , old )?
					{
						version.lived = Some( Timestamp::now() );
						records::put_version( tx , piece.id , old , &version )?;
					}
					record.previous = record.live;
				}
				record.live = Some( piece.version );
				tx.put( PIECES , place , &record )?;
				let mut version = records::version( tx , piece.id , piece.version )?
					.context( "a version is gone" )?;
				version.lived = Some( Timestamp::now() );
				version.failed = None;
				if version.image != piece.image {
					version.previous_image = version.image;
					version.image = piece.image;
					version.built = Some( Timestamp::now() );
				}
				records::put_version( tx , piece.id , piece.version , &version )?;
			}
			Ok( () )
		})?;
		let mut state = self.write();
		for piece in new {
			state.live.insert( piece.id , Arc::clone( piece ) );
		}
		Ok( () )
	}

	/// Remembers the image of a version that is not live, so that it is not built again.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn set_image( &self , database: &Database , piece: &Piece , image: Uuid ) -> Result<()> {
		database.update( |tx| {
			let mut version =
				records::version( tx , piece.id , piece.version )?.context( "a version is gone" )?;
			version.image = Some( image );
			version.built = Some( Timestamp::now() );
			records::put_version( tx , piece.id , piece.version , &version )
		})
	}

	/// Remembers why a version could not go live, or forgets that for all of them.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn set_failed(
		&self ,
		database: &Database ,
		id: Uuid ,
		failed: Option<( Uuid , Failed )> ,
	) -> Result<()> {
		database.update( |tx| {
			let mut versions = records::versions( tx , id )?;
			if let Some( ( version , _ ) ) = &failed {
				versions.retain( |( one , _ )| one == version );
			}
			for ( id_of_version , mut version ) in versions {
				let failed = failed.as_ref().map( |( _ , failed )| failed.clone() );
				if version.failed != failed {
					version.failed = failed;
					records::put_version( tx , id , id_of_version , &version )?;
				}
			}
			Ok( () )
		})
	}

	/// Forgets versions that nobody can want any more.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn prune( &self , database: &Database ) -> Result<()> {
		let is_new = |time: Timestamp| Timestamp::now().duration_since( time ) < KEPT_FOR;
		database.update( |tx| {
			for ( place , record ) in tx.all::<Record>( PIECES )? {
				let id = Uuid::from_slice( &place )?;
				for ( version , about ) in
					records::versions( tx , id )?.into_iter().skip( MOST_VERSIONS )
				{
					let is_used = [ record.live , record.previous ].contains( &Some( version ) );
					if !is_used && !about.lived.is_some_and( is_new ) {
						tx.delete( VERSIONS , &records::place_of( id , version ) )?;
					}
				}
			}
			Ok( () )
		})?;
		self.sweep( database )
	}

	/// Sets whether a page or a lambda stays on its version, whatever new commits have.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn set_stays( &self , database: &Database , id: Uuid , stays: bool ) -> Result<()> {
		database.update( |tx| {
			let mut record: Record =
				tx.get( PIECES , id.as_bytes() )?.context( "a piece is gone" )?;
			record.stays = stays;
			tx.put( PIECES , id.as_bytes() , &record )
		})
	}

	/// Takes some out of use, because their folders are gone. They keep their UUIDs and aliases.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn end( &self , database: &Database , gone: &[ Uuid ] ) -> Result<()> {
		if gone.is_empty() {
			return Ok( () );
		}
		database.update( |tx| {
			for id in gone {
				let mut record: Record =
					tx.get( PIECES , id.as_bytes() )?.context( "a piece is gone" )?;
				record.previous = record.live.take().or( record.previous );
				tx.put( PIECES , id.as_bytes() , &record )?;
			}
			Ok( () )
		})?;
		let mut state = self.write();
		for id in gone {
			state.live.remove( id );
		}
		Ok( () )
	}

	/// Gives a page or a lambda another folder, and that name. The old alias still leads to it.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn rename( &self , database: &Database , id: Uuid , path: &str ) -> Result<()> {
		let ( name , live ) = database.update( |tx| {
			let mut record: Record =
				tx.get( PIECES , id.as_bytes() )?.context( "a piece is gone" )?;
			path.clone_into( &mut record.path );
			tx.put( PIECES , id.as_bytes() , &record )?;
			let name = record.folder();
			tx.put( ALIASES , name.as_bytes() , &id )?;
			Ok( ( name , record.live ) )
		})?;
		self.name( database , name , id )?;
		if let Some( live ) = live {
			self.put( Arc::new( self.load( database , id , live )? ) );
		}
		Ok( () )
	}

	/// Lets a name lead to this one. Another live one that had it is called by what it has left.
	fn name( &self , database: &Database , name: String , id: Uuid ) -> Result<()> {
		let before = self.write().aliases.insert( name , id ).filter( |before| *before != id );
		let before = before.and_then( |before| self.by_id( before ) );
		if let Some( before ) = before {
			self.put( Arc::new( self.load( database , before.id , before.version )? ) );
		}
		Ok( () )
	}

	/// Removes the files of versions that no record names any more.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn sweep( &self , database: &Database ) -> Result<()> {
		let mut used = HashSet::new();
		for ( place , _ ) in database.view( |tx| tx.all::<Version>( VERSIONS ) )? {
			used.insert( Uuid::from_slice( &place[ 16.. ] )? );
		}
		for entry in fs::read_dir( &self.folder )? {
			let entry = entry?;
			let name = entry.file_name();
			let id = name.to_str().and_then( |name| name.strip_suffix( ".tar" )?.parse().ok() );
			if id.is_none_or( |id: Uuid| !used.contains( &id ) ) {
				let removed = match ( id , self.folder.parent() ) {
					( Some( id ) , Some( data_dir ) ) => backup::delete( data_dir , &What::Version( id ) ) ,
					_ => fs::remove_file( entry.path() ) ,
				};
				match removed {
					Err( error ) if error.kind() != io::ErrorKind::NotFound => {
						return Err( error.into() );
					}
					_ => {}
				}
			}
		}
		Ok( () )
	}
}
