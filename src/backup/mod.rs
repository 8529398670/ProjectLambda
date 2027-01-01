//! Backups. The host decides what the place of the backups should have, and docker/backup.sh asks
//! it again and again what to do next: send a file, delete one, or say what is there. So a break
//! at any time only means that the same thing is asked for once more.
//!
//! Attached files, versions and repos are sent once, as soon as they are there. Each night comes
//! one file with all records and a list of the files that belong to it, after these. A file goes
//! once no backup lists it.

pub mod early;
mod held;
mod keep;
pub mod keys;
pub( crate ) mod moment;
pub( crate ) mod outgoing;
pub mod report;
pub( crate ) mod standing;
#[ cfg( test ) ]
mod tests;

use std::collections::{ BTreeMap , HashMap , HashSet , VecDeque };
use std::fs::{ self , File , OpenOptions };
use std::io::{ self , Read as _ , Write };
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::{ Path , PathBuf };
use std::sync::{ Arc , Mutex , MutexGuard , PoisonError };
use std::thread;
use std::time::{ Duration , Instant };

use anyhow::{ Context as _ , Result , bail , ensure };
use jiff::Timestamp;
use jiff::tz::TimeZone;
use serde::{ Deserialize , Serialize };
use serde_json::Value;

use self::early::Early;
pub( crate ) use self::held::{ Held , delete };
use self::keys::{ Known , Public };
use self::moment::Moment;
use self::outgoing::{ Outgoing , Read };
use self::report::Report;
use self::standing::Standing;
use crate::activity::{ self , By };
use crate::attached;
use crate::config::{ Backups as Settings , RestoreTest };
use crate::disk::sync_folder;
use crate::encryption::{ FileSealer , SealedKind , Sum , Uuid , sealed_size , short_hash };
use crate::json::Json;
use crate::lists;
use crate::log;
use crate::people::{ self , Instance , People };
use crate::sites;
use crate::store::{
	ACCOUNT_KEYS , ACCOUNT_PUBLIC , ACCOUNTS , API_KEYS , APP_RIGHTS , BACKUP_FILES , BACKUPS , Bucket ,
	Database , GONE_ACCOUNTS , GONE_EARLY , HOLDERS , HOST_FILE , INSTANCE_LINKS , KNOWN_PEOPLE , MERGES ,
	OWNER_LISTS , OWNER_RECOVERY , PASSKEYS , PASSWORDS , PERSON_HOLDERS , PERSON_KEYS , PERSON_LISTS ,
	PERSON_PUBLIC , PERSON_RECOVERY , PICKS , SECONDS , SET_ASIDE , Tx , UNIONS , VOUCHERS , WENT ,
	WriteTx , private_folder ,
};

/// How long the host remembers what it found to send.
const LOOKED_FOR: Duration = Duration::from_secs( 60 );
/// The same if nothing of it is left.
const LOOK_AGAIN: Duration = Duration::from_secs( if cfg!( test ) { 0 } else { 5 } );
/// How long one moment may stay open. As long as it is, its database cannot use the room again of
/// what was deleted since.
const LONGEST_MOMENT: Duration = Duration::from_secs( 6 * 60 * 60 );
/// How often it takes another moment if something was deleted while it held what that needs.
const TRIES: usize = 10;
/// How many files about access are made within a time, as each has everything about it. Somebody who
/// gets a new key and removes the old one needs a few at once.
const LISTS_AT_ONCE: usize = 5;
const LISTS_APART: jiff::SignedDuration =
	jiff::SignedDuration::from_secs( if cfg!( test ) { 0 } else { 5 * 60 } );
/// How many letters of a problem are kept.
const LONGEST_PROBLEM: usize = 500;
/// What is read of a file at once.
const AT_ONCE: usize = 256 * 1024;

/// Where `BACKUPS` has each backup, the names of its files, and `Rest`.
const BACKUP: u8 = 0;
const LISTED: u8 = 1;
const REST: &[ u8 ] = &[ 2 ];
/// What says that all of the data comes from a backup, and what the restore test found last.
const RESTORED: &[ u8 ] = &[ 3 ];
const TESTED: &[ u8 ] = &[ 4 ];

/// How much later than usual a report of the restore test can come. That machine can be asleep.
const TEST_SLACK: Duration = Duration::from_secs( 3 * 24 * 60 * 60 );

/// The folder in the data folder with the copy from before the last update, and what is in it of the
/// data that this copy took the place of.
pub( crate ) const LOCAL: &str = "backups";
pub( crate ) const REPLACED: &str = "replaced";

/// The records that say which devices may open what.
pub( crate ) const ACCESS: [ Bucket; 25 ] = [
	API_KEYS ,
	GONE_ACCOUNTS ,
	APP_RIGHTS ,
	OWNER_LISTS ,
	HOLDERS ,
	ACCOUNT_KEYS ,
	ACCOUNT_PUBLIC ,
	ACCOUNTS ,
	SET_ASIDE ,
	OWNER_RECOVERY ,
	WENT ,
	MERGES ,
	UNIONS ,
	INSTANCE_LINKS ,
	PICKS ,
	PERSON_LISTS ,
	PERSON_HOLDERS ,
	PERSON_KEYS ,
	PERSON_RECOVERY ,
	PERSON_PUBLIC ,
	KNOWN_PEOPLE ,
	VOUCHERS ,
	SECONDS ,
	PASSWORDS ,
	PASSKEYS ,
];

/// What the names of the parts of such a file begin with that have the lists of an instance.
pub( crate ) const LISTS_IN: &str = "lists/";

/// What a file at the place of the backups is.
#[ derive( Clone , Debug , PartialEq , Eq , Hash , Serialize , Deserialize ) ]
#[ serde( rename_all = "lowercase" ) ]
pub enum What {
	/// A file that is attached to a doc, as it is on the disk.
	File { instance: Uuid , id: Uuid } ,
	/// The package of a version.
	Version( Uuid ) ,
	/// A repo, with the commits that the host knows in it.
	Repo { name: String , commits: String } ,
	/// A file of a public site, as it is on the disk.
	Site( Uuid ) ,
	/// Everything else, of one night.
	Nightly( Uuid ) ,
	/// What a restore has to take from later than the backup.
	Access( u64 ) ,
}

impl What {
	/// Where the host has it, if it is a file there.
	pub( crate ) fn path( &self , data_dir: &Path ) -> Option<PathBuf> {
		match self {
			Self::File { instance , id } => {
				Some( attached::folder_of( data_dir , *instance ).join( id.to_string() ) )
			}
			Self::Version( id ) => Some( data_dir.join( "versions" ).join( format!( "{id}.tar" ) ) ) ,
			Self::Site( id ) => Some( sites::kept_folder( data_dir ).join( id.to_string() ) ) ,
			_ => None ,
		}
	}

	/// How it is sealed. Attached files are sealed already.
	fn kind( &self ) -> Option<SealedKind> {
		match self {
			Self::File { .. } | Self::Site( _ ) => None ,
			Self::Version( _ ) => Some( SealedKind::Version ) ,
			Self::Repo { .. } => Some( SealedKind::Repo ) ,
			Self::Nightly( _ ) => Some( SealedKind::Nightly ) ,
			Self::Access( _ ) => Some( SealedKind::Access ) ,
		}
	}
}

/// What the host knows of a file at the place of the backups.
#[ derive( Clone , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
pub struct Sent {
	pub what: What ,
	/// When it was made. What it has is from before that.
	pub at: Timestamp ,
	/// Whether it is there, as far as anyone knows. If not, a part of it can be.
	pub is_there: bool ,
	pub size: u64 ,
	pub md5: String ,
	/// BLAKE2b-256 of what is in it, before it is sealed.
	pub hash: String ,
	/// The key it is sealed to, if it is.
	pub key: Option<Uuid> ,
}

/// One backup.
#[ derive( Clone , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
pub struct Backup {
	/// The moment that it shows.
	pub at: Timestamp ,
	/// The name of its own file.
	pub name: String ,
	pub key: Uuid ,
	/// How many files it lists, and how large they are with its own.
	pub files: u64 ,
	pub size: u64 ,
}

/// What else has to be remembered.
#[ derive( Clone , Debug , Default , Serialize , Deserialize ) ]
struct Rest {
	/// The number of the last file about access.
	access: u64 ,
	/// Stands for the records about access that it had.
	owner: String ,
}

/// That the data was put back from a backup.
#[ derive( Clone , Copy , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
pub struct FromBackup {
	/// Another one for each time.
	pub id: Uuid ,
	/// When that was, and the moment that the backup shows.
	pub at: Timestamp ,
	pub moment: Timestamp ,
}

impl FromBackup {
	pub( crate ) fn to_json( self ) -> Json {
		Json::object( [
			( "id" , self.id.into() ) ,
			( "at" , self.at.into() ) ,
			( "moment" , self.moment.into() ) ,
		])
	}
}

/// # Errors
///
/// Those of the disk.
pub( crate ) fn restored( tx: &Tx ) -> Result<Option<FromBackup>> {
	tx.get( BACKUPS , RESTORED )
}

/// The number of the last file about access that the host knows.
pub( crate ) fn last_access( tx: &Tx ) -> Result<u64> {
	Ok( tx.get::<Rest>( BACKUPS , REST )?.unwrap_or_default().access )
}

/// How each file has to be that the host has on its disk, as it was when it was sent.
pub( crate ) fn sums( tx: &Tx ) -> Result<HashMap<What , String>> {
	let all = tx.all::<Sent>( BACKUP_FILES )?.into_iter().map( |( _ , sent )| sent );
	Ok( all.filter( |sent| !sent.hash.is_empty() ).map( |sent| ( sent.what , sent.hash ) ).collect() )
}

/// Has a host know that it was put back from the copy on its own disk. `access` is the number of the
/// last file about access that it had sent before.
pub( crate ) fn came_back(
	folder: &Path ,
	keys: &crate::encryption::HostKeys ,
	moment: Timestamp ,
	access: u64 ,
) -> Result<()> {
	Database::open_host( folder , keys )?.update( |tx| {
		let access = access.max( last_access( tx )? );
		tx.put( BACKUPS , REST , &Rest { access , owner: String::new() } )?;
		note_restored( tx , moment )
	})
}

fn note_restored( tx: &WriteTx , moment: Timestamp ) -> Result<()> {
	let at = Timestamp::now();
	activity::note( tx , at , By::Machine , "restored" , "" )?;
	tx.put( BACKUPS , RESTORED , &FromBackup { id: Uuid::random() , at , moment } )
}

/// Has a host that was put back know what is at the place of the backups: the backup that it came
/// from, and what it did not know of yet at that moment.
pub( crate ) fn take_over(
	folder: &Path ,
	keys: &crate::encryption::HostKeys ,
	name: &str ,
	list: &moment::List ,
	( size , md5 ): ( u64 , String ) ,
	access: Vec<( String , Sent )> ,
) -> Result<()> {
	Database::open_host( folder , keys )?.update( |tx| {
		let last = access.iter().map( |( _ , sent )| match sent.what {
			What::Access( number ) => number ,
			_ => 0 ,
		});
		let rest = Rest { access: last.max().unwrap_or( last_access( tx )? ) , owner: String::new() };
		tx.put( BACKUPS , REST , &rest )?;
		note_restored( tx , list.at )?;
		for ( name , sent ) in
			list.files.iter().chain( access.iter().map( |( name , sent )| ( name , sent ) ) )
		{
			put_file( tx , name , sent )?;
		}
		// Without keys there is nothing that it could be sealed to.
		let Some( current ) = keys::current( tx )? else { return Ok( () ) };
		let ( what , key ) = ( What::Nightly( list.backup ) , Some( current.id ) );
		let own = Sent { what , at: list.at , is_there: true , size , md5 , hash: String::new() , key };
		put_file( tx , name , &own )?;
		let backup = Backup {
			at: list.at ,
			name: name.to_owned() ,
			key: current.id ,
			files: list.files.len() as u64 ,
			size: size + list.files.values().map( |sent| sent.size ).sum::<u64>() ,
		};
		tx.put( BACKUPS , &backup_place( BACKUP , list.backup ) , &backup )?;
		let names: Vec<_> = list.files.keys().collect();
		tx.put( BACKUPS , &backup_place( LISTED , list.backup ) , &names )
	})
}

/// What docker/backup.sh has to do.
#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub enum Next {
	Nothing ,
	/// With its size.
	Send( String , u64 ) ,
	Delete( String ) ,
	/// Say everything that is there.
	List ,
}

/// Where a file comes from that is being sent.
#[ derive( Clone ) ]
enum Content {
	Disk( PathBuf ) ,
	Memory( Arc<Vec<u8>> ) ,
	/// The moment with its list.
	Moment( Arc<Moment> , Arc<Vec<u8>> ) ,
}

impl Content {
	fn size( &self ) -> Result<u64> {
		match self {
			Self::Disk( path ) => Ok( fs::metadata( path )?.len() ) ,
			Self::Memory( content ) => Ok( content.len() as u64 ) ,
			Self::Moment( moment , list ) => Ok( moment.size( list ) ) ,
		}
	}

	fn write( &self , size: u64 , out: &mut dyn Write ) -> Result<()> {
		match self {
			Self::Disk( path ) => {
				let read = io::copy( &mut File::open( path )?.take( size ) , out )?;
				ensure!( read == size , "the file is shorter than it was" );
				Ok( () )
			}
			Self::Memory( content ) => Ok( out.write_all( content )? ) ,
			Self::Moment( moment , list ) => moment.write( list , out ) ,
		}
	}
}

/// What a file about access says of `GONE_EARLY`, as the instance, the ID and the time of each, and the
/// hash of the records in it.
type Said = ( Vec<( Uuid , Uuid , Timestamp )> , String );

/// What was handed out and is not done yet.
#[ derive( Clone ) ]
#[ expect( clippy::large_enum_variant , reason = "there is only one" ) ]
enum Offer {
	Send {
		name: String ,
		sent: Sent ,
		content: Content ,
		size: u64 ,
		/// What went out the last time that all of it was read.
		read: Option<Read> ,
		/// What is in it of `GONE_EARLY`, and the hash of the records about access.
		access: Option<Said> ,
	} ,
	Delete( String ) ,
}

#[ derive( Default ) ]
struct State {
	files: BTreeMap<String , Sent> ,
	/// The oldest first.
	backups: Vec<( Uuid , Backup )> ,
	/// The names that these need.
	listed: HashSet<String> ,
	/// What a backup of now would need, and which of that is not there yet.
	needs: Vec<What> ,
	queue: VecDeque<What> ,
	looked: Option<Instant> ,
	moment: Option<( Instant , Arc<Moment> )> ,
	/// The files of that moment.
	held: Option<Held> ,
	/// How much of the queue may still go before a backup that is due. Files that come all the time
	/// would keep it away.
	before: Option<usize> ,
	offer: Option<Offer> ,
	/// Whether the last thing that arrived was a file about access.
	had_access: bool ,
	/// When somebody said what is there.
	checked: Option<Timestamp> ,
	/// Whether the owner wants one now.
	is_wanted: bool ,
	/// Why it did not go on the last time.
	problem: Option<( Timestamp , String )> ,
	/// When the script asked last.
	asked: Option<Timestamp> ,
}

/// Knows what is backed up.
pub struct Backups {
	people: Arc<People> ,
	data_dir: PathBuf ,
	config_file: PathBuf ,
	settings: Settings ,
	test: RestoreTest ,
	zone: TimeZone ,
	started: Timestamp ,
	/// Held as long as it is decided what comes next.
	turn: Mutex<()> ,
	state: Mutex<State> ,
	/// How much later than now a test wants it to be.
	#[ cfg( test ) ]
	pub( crate ) later: Mutex<jiff::SignedDuration> ,
}

/// What of this needs the owner.
#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub enum Needs {
	Nothing ,
	/// The keys are not saved.
	Keys ,
	/// Nobody said where the backups go, so there are none.
	Place ,
	/// The newest one is too old, with the reason if one is known.
	Late( Option<String> ) ,
}

/// What the restore test has to say to the owner.
#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub enum TestNeeds {
	Nothing ,
	/// The last one says that the backup is not good.
	Failed( String ) ,
	/// It works, but took longer than it may.
	Slow ,
	/// None came for a while.
	Late ,
}

fn lock<T>( one: &Mutex<T> ) -> MutexGuard<'_ , T> {
	// Whatever a panic leaves half done is read or done again.
	one.lock().unwrap_or_else( PoisonError::into_inner )
}

fn backup_place( kind: u8 , id: Uuid ) -> Vec<u8> {
	[ &[ kind ] , id.as_bytes() ].concat()
}

fn read_backups( tx: &Tx ) -> Result<Vec<( Uuid , Backup )>> {
	let all = tx.list::<Backup>( BACKUPS , &[ BACKUP ] , None , usize::MAX )?.into_iter();
	let mut all = all
		.map( |( place , backup )| Ok( ( Uuid::from_slice( &place[ 1.. ] )? , backup ) ) )
		.collect::<Result<Vec<_>>>()?;
	all.sort_by_key( |( _ , backup )| backup.at );
	Ok( all )
}

fn read_listed( tx: &Tx ) -> Result<HashSet<String>> {
	let all = tx.list::<Vec<String>>( BACKUPS , &[ LISTED ] , None , usize::MAX )?;
	Ok( all.into_iter().flat_map( |( _ , names )| names ).collect() )
}

/// What is in memory of a file is the newest, because only one thing about backups goes on at a time.
fn put_file( tx: &WriteTx , name: &str , sent: &Sent ) -> Result<()> {
	tx.replace( BACKUP_FILES , name.as_bytes() , sent )
}

impl Backups {
	/// # Errors
	///
	/// Those of the disk.
	pub fn open(
		people: Arc<People> ,
		data_dir: PathBuf ,
		config_file: PathBuf ,
		settings: Settings ,
		test: RestoreTest ,
	) -> Result<Arc<Self>> {
		let mut state = State::default();
		people.database().view( |tx| {
			for ( place , sent ) in tx.all::<Sent>( BACKUP_FILES )? {
				state.files.insert( String::from_utf8( place )? , sent );
			}
			( state.backups , state.listed ) = ( read_backups( tx )? , read_listed( tx )? );
			Ok( () )
		})?;
		let made = Self {
			people ,
			data_dir ,
			config_file ,
			settings ,
			test ,
			zone: TimeZone::system() ,
			started: Timestamp::now() ,
			turn: Mutex::default() ,
			state: Mutex::new( state ) ,
			#[ cfg( test ) ]
			later: Mutex::default() ,
		};
		// What a stop left of a repo that was being sent.
		if made.folder().exists() {
			fs::remove_dir_all( made.folder() )?;
		}
		held::forget( &made.data_dir )?;
		Ok( Arc::new( made ) )
	}

	#[ cfg( not( test ) ) ]
	#[ expect( clippy::unused_self , reason = "it is needed in tests" ) ]
	fn now( &self ) -> Timestamp {
		Timestamp::now()
	}

	#[ cfg( test ) ]
	fn now( &self ) -> Timestamp {
		Timestamp::now() + *lock( &self.later )
	}

	/// Where the file of a repo is until it is sent.
	fn folder( &self ) -> PathBuf {
		self.data_dir.join( "sending" )
	}

	fn database( &self ) -> &Database {
		self.people.database()
	}

	/// Every instance, always in the same order.
	fn instances( &self ) -> Vec<Arc<Instance>> {
		let mut all = self.people.instances();
		all.sort_by_key( |one| one.id.0 );
		all
	}

	/// Where the backups go, for rclone. It is empty if nobody said it.
	#[ must_use ]
	pub fn place( &self ) -> &str {
		&self.settings.to
	}

	/// Says what to do next.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn next( &self ) -> Result<Next> {
		let _turn = lock( &self.turn );
		let now = self.now();
		lock( &self.state ).asked = Some( now );
		let keys = self.database().view( keys::current )?;
		self.forget_early()?;
		self.forget_local()?;
		let Some( keys ) = keys.filter( |_| !self.settings.to.is_empty() ) else {
			return Ok( Next::Nothing );
		};
		let next = self.choose( &keys , now )?;
		// What is not sent any more needs no file.
		if !matches!( next , Next::Send( .. ) ) && self.folder().exists() {
			fs::remove_dir_all( self.folder() )?;
		}
		Ok( next )
	}

	fn choose( &self , keys: &Known , now: Timestamp ) -> Result<Next> {
		// It is short, and matters more than anything else. But somebody who deletes all the time would
		// have one after the other, so what else there is has every other turn.
		let had_access = std::mem::take( &mut lock( &self.state ).had_access );
		if had_access {
			// The next run looks for another one.
			return self.choose_rest( keys , now );
		}
		if let Some( offer ) = self.access( keys , now )? {
			return self.offer( offer );
		}
		self.choose_rest( keys , now )
	}

	fn choose_rest( &self , keys: &Known , now: Timestamp ) -> Result<Next> {
		self.look()?;
		// Before anything large is sent, so that a full place gets room again.
		if let Some( name ) = self.unneeded() {
			lock( &self.state ).offer = Some( Offer::Delete( name.clone() ) );
			return Ok( Next::Delete( name ) );
		}
		let is_due = self.is_due( now );
		let is_first = {
			let mut state = lock( &self.state );
			let all = state.queue.len();
			state.before = is_due.then( || state.before.unwrap_or( all ) );
			state.before == Some( 0 )
		};
		if is_first {
			let next = self.nightly( keys , now )?;
			if next != Next::Nothing {
				return Ok( next );
			}
		}
		loop {
			let Some( what ) = lock( &self.state ).queue.front().cloned() else { break };
			if let Some( offer ) = self.offer_of( &what , keys , now )? {
				let mut state = lock( &self.state );
				state.before = state.before.map( |left| left.saturating_sub( 1 ) );
				drop( state );
				return self.offer( offer );
			}
			lock( &self.state ).queue.pop_front();
		}
		if is_first { Ok( Next::Nothing ) } else { self.nightly( keys , now ) }
	}

	/// Whether it is time for the one of the night.
	fn is_due( &self , now: Timestamp ) -> bool {
		let due = keep::last_due( now , self.settings.at , &self.zone );
		let state = lock( &self.state );
		state.is_wanted || state.newest().is_none_or( |newest| newest.at < due )
	}

	fn offer( &self , offer: Offer ) -> Result<Next> {
		let Offer::Send { name , sent , size , .. } = &offer else { bail!( "nothing is sent" ) };
		// A break can leave a part of it there, which must not be forgotten.
		let ( next , sent ) = ( Next::Send( name.clone() , *size ) , sent.clone() );
		self.database().update( |tx| {
			// It can arrive without the host ever hearing of that, and then it is the last word until
			// there is another one. So one has to come after it, also if all is as it was before.
			if let What::Access( _ ) = sent.what {
				let rest = tx.get::<Rest>( BACKUPS , REST )?.unwrap_or_default();
				tx.put( BACKUPS , REST , &Rest { owner: String::new() , ..rest } )?;
			}
			put_file( tx , name , &sent )
		})?;
		let mut state = lock( &self.state );
		state.files.insert( name.clone() , sent );
		state.offer = Some( offer );
		Ok( next )
	}

	/// Finds out what a backup of now would need, unless that is known.
	fn look( &self ) -> Result<()> {
		{
			let state = lock( &self.state );
			let good_for = if state.queue.is_empty() { LOOK_AGAIN } else { LOOKED_FOR };
			if state.looked.is_some_and( |looked| looked.elapsed() < good_for ) {
				return Ok( () );
			}
		}
		let needs = moment::needs_now(
			&self.data_dir ,
			&self.config_file ,
			self.database() ,
			&self.instances() ,
		)?;
		let key = self.database().view( keys::current )?.context( "there are no keys" )?.id;
		let mut state = lock( &self.state );
		state.queue = state.missing( &needs , key );
		( state.needs , state.looked ) = ( needs , Some( Instant::now() ) );
		Ok( () )
	}

	/// Prepares to send something that is on the disk. There is nothing if it is gone meanwhile.
	fn offer_of( &self , what: &What , keys: &Known , now: Timestamp ) -> Result<Option<Offer>> {
		let name = {
			let state = lock( &self.state );
			if state.sent( what , keys.id ).is_some_and( |( _ , sent )| sent.is_there ) {
				return Ok( None );
			}
			// One that broke off goes to the same place again.
			state.sent( what , keys.id ).map( |( name , _ )| name.clone() )
		};
		let name = name.unwrap_or_else( || match what {
			What::File { instance , id } => file_name( *instance , *id ) ,
			What::Site( id ) => format!( "sites/{id}" ) ,
			// Another key makes another file of it.
			What::Version( id ) => {
				format!( "versions/{}" , short_hash( &format!( "{id} {}" , keys.id ) ) )
			}
			_ => format!( "repos/{}" , Uuid::random() ) ,
		});
		let path = match what {
			What::Repo { name: repo , .. } => {
				let path = self.folder().join( name.trim_start_matches( "repos/" ) );
				if !path.exists() {
					private_folder( &self.folder() )?;
					if let Err( error ) = crate::repos::bundle( &self.data_dir , repo , &path ) {
						log!( "[error] the repo {repo} is not in the backup: {error:#}" );
						let _ = fs::remove_file( &path );
						return Ok( None );
					}
				}
				Some( path )
			}
			_ => {
				let held = lock( &self.state ).held.as_ref().and_then( |held| held.path( what ) );
				held.or_else( || what.path( &self.data_dir ) )
			}
		};
		let path = path.context( "it is not on the disk" )?;
		if !path.exists() {
			return Ok( None );
		}
		self.send( name , what.clone() , Content::Disk( path ) , keys , now , None ).map( Some )
	}

	fn send(
		&self ,
		name: String ,
		what: What ,
		content: Content ,
		keys: &Known ,
		at: Timestamp ,
		access: Option<Said> ,
	) -> Result<Offer> {
		let own = content.size()?;
		let kind = what.kind();
		let size = kind.map_or( own , |_| sealed_size( own ) );
		let key = kind.map( |_| keys.id );
		let ( md5 , hash ) = ( String::new() , String::new() );
		let sent = Sent { what , at , is_there: false , size , md5 , hash , key };
		Ok( Offer::Send { name , sent , content , size , read: None , access } )
	}

	/// The one of the night, if it is time for that.
	fn nightly( &self , keys: &Known , now: Timestamp ) -> Result<Next> {
		if !self.is_due( now ) {
			return Ok( Next::Nothing );
		}
		let due = keep::last_due( now , self.settings.at , &self.zone );
		let ( is_checked , moment ) = {
			let mut state = lock( &self.state );
			if state.moment.as_ref().is_some_and( |( taken , _ )| taken.elapsed() > LONGEST_MOMENT ) {
				( state.moment , state.held ) = ( None , None );
			}
			let is_checked = state.checked.is_some_and( |checked| checked >= due );
			( is_checked , state.moment.as_ref().map( |( _ , moment )| Arc::clone( moment ) ) )
		};
		if !is_checked {
			return Ok( Next::List );
		}
		let moment = if let Some( moment ) = moment {
			moment
		} else {
			let Some( taken ) = self.take_moment( keys )? else { return Ok( Next::Nothing ) };
			taken
		};
		// Something can have come since the last look.
		let missing = lock( &self.state ).missing( &moment.needs , keys.id );
		for what in missing {
			if let Some( offer ) = self.offer_of( &what , keys , now )? {
				return self.offer( offer );
			}
			// A repo can be got again from where it came from, so one that is broken stops nothing.
			// Anything else was deleted since that moment. One of now can be whole.
			if matches!( what , What::Repo { .. } ) {
				continue;
			}
			if !lock( &self.state ).sent( &what , keys.id ).is_some_and( |( _ , sent )| sent.is_there ) {
				let mut state = lock( &self.state );
				( state.moment , state.held , state.looked ) = ( None , None , None );
				return Ok( Next::Nothing );
			}
		}
		let files = self.sent_of( &moment , keys.id );
		let list = Arc::new( moment.list( files ) );
		let name = moment.name();
		let ( what , at ) = ( What::Nightly( moment.backup ) , moment.at );
		let content = Content::Moment( moment , list );
		self.offer( self.send( name , what , content , keys , at , None )? )
	}

	/// Takes a moment, and holds what is not sent of it yet.
	fn take_moment( &self , keys: &Known ) -> Result<Option<Arc<Moment>>> {
		for _ in 0..TRIES {
			let held = Held::begin( &self.data_dir )?;
			let taken = Moment::take(
				&self.data_dir ,
				&self.config_file ,
				self.database() ,
				&self.instances() ,
				|| self.now() ,
			)?;
			let Some( taken ) = taken.map( Arc::new ) else { return Ok( None ) };
			let missing = lock( &self.state ).missing( &taken.needs , keys.id );
			if held.only( &self.data_dir , &missing )? {
				let mut state = lock( &self.state );
				state.moment = Some( ( Instant::now() , Arc::clone( &taken ) ) );
				state.held = Some( held );
				return Ok( Some( taken ) );
			}
		}
		Ok( None )
	}

	/// Writes a file as for the night to this disk, for the moment before an update. It is sealed
	/// with what `secret.key` gives, so nobody has to save keys for it. The attached files are not in
	/// it, and it goes once a later one was sent. Gives its size.
	///
	/// # Errors
	///
	/// Those of the disk, and if the databases are too busy all the time.
	pub fn local( &self , patience: Duration ) -> Result<u64> {
		let ends = Instant::now() + patience;
		let moment = loop {
			let taken = Moment::take(
				&self.data_dir ,
				&self.config_file ,
				self.database() ,
				&self.instances() ,
				|| self.now() ,
			)?;
			match taken {
				Some( taken ) => break taken ,
				None if Instant::now() >= ends => {
					bail!( "the databases are too busy for a backup" )
				}
				None => thread::sleep( Duration::from_millis( 500 ) ) ,
			}
		};
		// So that nothing is removed meanwhile.
		let _turn = lock( &self.turn );
		let ( list , name ) = ( moment.list( BTreeMap::new() ) , moment.name() );
		let folder = self.local_folder().join( "nightly" );
		private_folder( &folder )?;
		let draft = folder.join( ".draft" );
		let mut options = OpenOptions::new();
		let mut file =
			options.write( true ).create( true ).truncate( true ).mode( 0o600 ).open( &draft )?;
		let to = self.people.local_copies();
		let sealer = FileSealer::new( &to , Uuid::random() , SealedKind::Nightly );
		let mut out = Outgoing::sealed( &mut file , sealer )?;
		let mut slowly = io::BufWriter::with_capacity( AT_ONCE , &mut out );
		moment.write( &list , &mut slowly )?;
		slowly.flush()?;
		drop( slowly );
		let size = out.end()?.size;
		file.sync_all()?;
		for old in fs::read_dir( &folder )? {
			let old = old?.path();
			if old != draft {
				fs::remove_file( old )?;
			}
		}
		let made = folder.join( name.trim_start_matches( "nightly/" ) );
		fs::rename( &draft , &made )?;
		sync_folder( &made )?;
		// What the last restore put out of the way is older than this.
		match fs::remove_dir_all( self.local_folder().join( REPLACED ) ) {
			Err( error ) if error.kind() != io::ErrorKind::NotFound => Err( error.into() ) ,
			_ => Ok( size ) ,
		}
	}

	/// What a moment needs and is at the place of the backups.
	fn sent_of( &self , moment: &Moment , key: Uuid ) -> BTreeMap<String , Sent> {
		let state = lock( &self.state );
		let needed = moment.needs.iter().filter_map( |what| state.sent( what , key ) );
		let needed = needed.filter( |( _ , sent )| sent.is_there );
		needed.map( |( name , sent )| ( name.clone() , sent.clone() ) ).collect()
	}

	/// It is laid out like the place of the backups.
	fn local_folder( &self ) -> PathBuf {
		self.data_dir.join( LOCAL )
	}

	/// Removes what `local` wrote, once there is a later one at the place of the backups.
	fn forget_local( &self ) -> Result<()> {
		let folder = self.local_folder();
		let Ok( entries ) = fs::read_dir( folder.join( "nightly" ) ) else { return Ok( () ) };
		let newest = lock( &self.state ).newest().map( |backup| backup.name.clone() );
		for entry in entries {
			let name = format!( "nightly/{}" , entry?.file_name().to_string_lossy() );
			// The names are times, so they are in order.
			if newest.as_ref().is_none_or( |newest| *newest < name ) {
				return Ok( () );
			}
		}
		Ok( fs::remove_dir_all( folder )? )
	}

	/// What a restore has to know from after the backup, if there is something new.
	fn access( &self , keys: &Known , now: Timestamp ) -> Result<Option<Offer>> {
		let is_needed = {
			let state = lock( &self.state );
			let is_new = |( _ , sent ): &( &String , &Sent )| {
				let is_one = sent.is_there && matches!( sent.what , What::Access( _ ) );
				is_one && sent.at <= now && now.duration_since( sent.at ) < LISTS_APART
			};
			( !state.backups.is_empty() || state.moment.is_some() )
				&& state.files.iter().filter( is_new ).count() < LISTS_AT_ONCE
		};
		if !is_needed {
			return Ok( None );
		}
		let mut records = Vec::new();
		let rest = self.database().view( |tx| {
			for bucket in ACCESS {
				for ( place , value ) in tx.sealed( bucket , &[] , None , usize::MAX )? {
					moment::write_record( &mut records , bucket , &place , &value );
				}
			}
			let there = people::instances_there( tx )?;
			Ok( ( tx.get::<Rest>( BACKUPS , REST )? , Standing::of_host( tx )? , there ) )
		})?;
		let ( rest , mut standing , there ) = ( rest.0.unwrap_or_default() , rest.1 , rest.2 );
		let mut sum = Sum::default();
		sum.add( &records );
		sum.add( serde_json::to_string( &there )?.as_bytes() );
		let ( mut gone , mut back ) = ( Vec::new() , Vec::new() );
		let ( mut ids , mut lists ) = ( Vec::new() , Vec::new() );
		for instance in self.instances() {
			let mut own = Vec::new();
			instance.database.view( |tx| {
				for bucket in lists::BUCKETS {
					for ( place , value ) in tx.sealed( bucket , &[] , None , usize::MAX )? {
						moment::write_record( &mut own , bucket , &place , &value );
					}
				}
				let webhooks = (
					BTreeMap::clone( &instance.webhooks() ) ,
					BTreeMap::clone( &instance.hooks() ) ,
				);
				standing.add( instance.id , tx , &webhooks )
			})?;
			if !own.is_empty() {
				sum.add( &own );
				lists.push( ( format!( "{LISTS_IN}{}" , instance.id ) , own ) );
			}
			for ( id , early ) in instance.database.view( early::all )? {
				// The host can have stopped after it noted that here, and before it noted the file. The
				// next one then takes the place of that.
				if early.sent.is_none_or( |sent| sent > rest.access ) {
					let said = serde_json::json!( {
						"instance": instance.id , "collection": early.collection , "kind": early.kind , "id": id ,
					});
					if early.is_back {
						back.push( said )
					} else {
						gone.push( said )
					}
					ids.push( ( instance.id , id , early.at ) );
				}
			}
		}
		sum.add( serde_json::to_string( &standing )?.as_bytes() );
		let owner = sum.end().1;
		if owner == rest.owner && ids.is_empty() {
			return Ok( None );
		}
		let number = rest.access + 1;
		let about = serde_json::json!( {
			"number": number , "at": now , "gone": gone , "back": back , "standing": standing ,
			"instances": there ,
		})
		.to_string();
		let mut file = Vec::new();
		let lists = lists.iter().map( |( name , content )| ( name.as_str() , &content[ .. ] ) );
		let first = [ ( "access.json" , about.as_bytes() ) , ( HOST_FILE , &records[ .. ] ) ];
		for ( name , content ) in first.into_iter().chain( lists ) {
			let size = content.len() as u64;
			moment::entry( &mut file , name , size , |out| Ok( out.write_all( content )? ) )?;
		}
		moment::end( &mut file )?;
		let name = format!( "access/{number:012}" );
		let content = Content::Memory( Arc::new( file ) );
		self.send( name , What::Access( number ) , content , keys , now , Some( ( ids , owner ) ) ).map( Some )
	}

	/// One that no backup needs any more.
	fn unneeded( &self ) -> Option<String> {
		let state = lock( &self.state );
		let now: HashSet<_> = state.needs.iter().collect();
		let ( oldest , moment ) = ( state.oldest() , state.moment.as_ref().map( |( _ , moment )| moment ) );
		let then: HashSet<_> = moment.iter().flat_map( |moment| &moment.needs ).collect();
		let is_needed = |( name , sent ): &( &String , &Sent )| match &sent.what {
			What::Nightly( id ) => {
				state.backups.iter().any( |( own , _ )| own == id )
					|| moment.is_some_and( |moment| moment.backup == *id )
			}
			What::Access( _ ) => oldest.is_some_and( |oldest| sent.at >= oldest ) ,
			what => {
				state.listed.contains( *name )
					|| ( now.contains( what ) || then.contains( what ) )
						&& !state.is_replaced( name , sent )
			}
		};
		state.files.iter().find( |one| !is_needed( one ) ).map( |( name , _ )| name.clone() )
	}

	/// Forgets what was deleted before the oldest backup.
	fn forget_early( &self ) -> Result<()> {
		// Before the state is read, because a moment can only come after this.
		let now = self.now();
		let oldest = lock( &self.state ).oldest().unwrap_or( now );
		for instance in self.instances() {
			let all = instance.database.view( early::all )?;
			if all.iter().any( |( _ , Early { at , .. } )| *at < oldest ) {
				instance.database.update( |tx| early::forget( tx , oldest ) )?;
			}
		}
		Ok( () )
	}

	/// Gets what was handed out ready to be read.
	///
	/// # Errors
	///
	/// If it was something else, and those of the disk.
	pub fn read( &self , name: &str ) -> Result<Reading<'_>> {
		let keys = self.database().view( keys::current )?.context( "there are no keys" )?;
		let state = lock( &self.state );
		let Some( Offer::Send { name: own , sent , content , size , .. } ) = &state.offer else {
			bail!( "nothing is to be sent now" );
		};
		ensure!( own == name , "{name} is not what is to be sent now" );
		Ok( Reading {
			backups: self ,
			name: name.to_owned() ,
			what: sent.what.clone() ,
			content: content.clone() ,
			size: *size ,
			keys ,
		})
	}

	/// Hears what is there now under a name that was sent or deleted: what `rclone lsjson --stat`
	/// says, or nothing. The inner error says what is wrong with it.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn done( &self , name: &str , said: &str ) -> Result<Result<() , String>> {
		let _turn = lock( &self.turn );
		let offer = lock( &self.state ).offer.clone();
		let found = match said.trim() {
			"" | "null" => None ,
			said => match serde_json::from_str::<Value>( said ) {
				Ok( value ) => Some( value ) ,
				Err( _ ) => return Ok( Err( format!( "nobody can tell what is there as {name}" ) ) ) ,
			} ,
		};
		match offer {
			Some( Offer::Delete( own ) ) if own == name => {
				if found.is_some() {
					return Ok( Err( format!( "{name} is still there" ) ) );
				}
				self.database().update( |tx| tx.delete( BACKUP_FILES , name.as_bytes() ) )?;
				let mut state = lock( &self.state );
				state.files.remove( name );
				( state.offer , state.problem ) = ( None , None );
				Ok( Ok( () ) )
			}
			Some( Offer::Send { name: own , sent , content , read , access , .. } ) if own == name => {
				let Some( read ) = read else {
					return Ok( Err( format!( "{name} was not read to its end" ) ) );
				};
				let Some( found ) = found else { return Ok( Err( format!( "{name} is not there" ) ) ) };
				if let Err( problem ) = compare( &found , read.size , &read.md5 ) {
					return Ok( Err( format!( "{name} {problem}" ) ) );
				}
				let sent = Sent {
					is_there: true ,
					size: read.size ,
					md5: read.md5 ,
					hash: read.hash ,
					..sent
				};
				self.keep_sent( name , sent , &content , access )?;
				let mut state = lock( &self.state );
				if state.queue.front().is_some_and( |first| state.files[ name ].what == *first ) {
					state.queue.pop_front();
				}
				state.had_access = matches!( state.files[ name ].what , What::Access( _ ) );
				( state.offer , state.problem ) = ( None , None );
				Ok( Ok( () ) )
			}
			_ => Ok( Err( format!( "{name} is not what was asked for" ) ) ) ,
		}
	}

	/// Remembers that something was sent.
	fn keep_sent(
		&self ,
		name: &str ,
		sent: Sent ,
		content: &Content ,
		access: Option<Said> ,
	) -> Result<()> {
		if let ( What::Nightly( id ) , Content::Moment( moment , _ ) ) = ( &sent.what , content ) {
			return self.finish( *id , name , &sent , moment );
		}
		if let ( What::Access( number ) , Some( ( ids , owner ) ) ) = ( &sent.what , access ) {
			for instance in self.instances() {
				let own = ids.iter().filter( |( of , .. )| *of == instance.id );
				let own: HashSet<_> = own.map( |( _ , id , at )| ( *id , *at ) ).collect();
				if !own.is_empty() {
					instance.database.update( |tx| {
						for ( id , mut early ) in early::all( tx )? {
							// It can have come back, or gone again, while the file was on its way.
							if own.contains( &( id , early.at ) ) {
								early.sent = Some( *number );
								tx.put( GONE_EARLY , id.as_bytes() , &early )?;
							}
						}
						Ok( () )
					})?;
				}
			}
			let rest = Rest { access: *number , owner };
			self.database().update( |tx| {
				tx.replace( BACKUPS , REST , &rest )?;
				put_file( tx , name , &sent )
			})?;
		} else {
			self.database().update( |tx| put_file( tx , name , &sent ) )?;
			if let ( What::Repo { .. } , Content::Disk( path ) ) = ( &sent.what , content ) {
				let _ = fs::remove_file( path );
			}
		}
		lock( &self.state ).files.insert( name.to_owned() , sent );
		Ok( () )
	}

	/// A whole backup is there. Those that nobody needs any more are forgotten, and their files go
	/// after that.
	fn finish( &self , id: Uuid , name: &str , sent: &Sent , moment: &Moment ) -> Result<()> {
		let key = sent.key.context( "a backup is sealed" )?;
		let mut state = lock( &self.state );
		let mut files = Vec::new();
		let mut size = sent.size;
		for what in &moment.needs {
			let found = state.sent( what , key ).filter( |( _ , sent )| sent.is_there );
			if found.is_none() && matches!( what , What::Repo { .. } ) {
				continue;
			}
			let ( name , sent ) = found.context( "a file is gone that the backup needs" )?;
			size += sent.size;
			files.push( name.clone() );
		}
		let backup = Backup {
			at: moment.at ,
			name: name.to_owned() ,
			key ,
			files: files.len() as u64 ,
			size ,
		};
		let mut all = state.backups.clone();
		all.push( ( id , backup.clone() ) );
		let is_there = |one: &( Uuid , Backup )| one.0 == id || state.is_there( &one.1 );
		let times = |only: &dyn Fn( &( Uuid , Backup ) ) -> bool| {
			all.iter().filter( |one| only( one ) ).map( |( id , one )| ( *id , one.at ) ).collect::<Vec<_>>()
		};
		// One that is lost may only be out of reach. It takes no other's place, and stays as long as
		// it would if it were there.
		let mut kept = keep::kept( &times( &is_there ) , self.settings.keep , &self.zone );
		let would_be = keep::kept( &times( &|_| true ) , self.settings.keep , &self.zone );
		let lost = all.iter().filter( |one| !is_there( one ) && would_be.contains( &one.0 ) );
		kept.extend( lost.map( |( id , _ )| *id ) );
		// The one just made always stays, also if the clock was ahead before.
		kept.insert( id );
		let ( backups , listed ) = self.database().update( |tx| {
			put_file( tx , name , sent )?;
			tx.put( BACKUPS , &backup_place( BACKUP , id ) , &backup )?;
			tx.put( BACKUPS , &backup_place( LISTED , id ) , &files )?;
			for ( old , _ ) in all.iter().filter( |( id , _ )| !kept.contains( id ) ) {
				tx.delete( BACKUPS , &backup_place( BACKUP , *old ) )?;
				tx.delete( BACKUPS , &backup_place( LISTED , *old ) )?;
			}
			let backups = read_backups( tx )?;
			for known in keys::known( tx )? {
				if backups.iter().all( |( _ , backup )| backup.key != known.id ) {
					keys::forget( tx , known.id )?;
				}
			}
			Ok( ( backups , read_listed( tx )? ) )
		})?;
		state.files.insert( name.to_owned() , sent.clone() );
		( state.backups , state.listed ) = ( backups , listed );
		( state.moment , state.held , state.before , state.is_wanted ) = ( None , None , None , false );
		log!( "[backup] made {name}, with {} files" , files.len() );
		Ok( () )
	}

	/// Hears everything that is there, as `rclone lsjson` says it. What is lost is sent again, and
	/// what is there again counts again.
	///
	/// # Errors
	///
	/// If it cannot be read, and those of the disk.
	pub fn listed( &self , said: &str ) -> Result<()> {
		let _turn = lock( &self.turn );
		let said: Vec<Value> = serde_json::from_str( said ).context( "the list of the backups" )?;
		let found: HashMap<_ , _> =
			said.iter().filter_map( |one| Some( ( one[ "Path" ].as_str()? , one ) ) ).collect();
		let mut state = lock( &self.state );
		let mut changed = Vec::new();
		for ( name , sent ) in &state.files {
			// Of one that broke off nobody knows how it should be.
			let is_there = !sent.md5.is_empty()
				&& found
					.get( name.as_str() )
					.is_some_and( |one| compare( one , sent.size , &sent.md5 ).is_ok() );
			if is_there != sent.is_there {
				changed.push( ( name.clone() , Sent { is_there , ..sent.clone() } ) );
			}
		}
		let lost = changed.iter().filter( |( _ , sent )| !sent.is_there ).count();
		if lost > 0 {
			log!( "[backup] {lost} files are not there any more, or were changed" );
		}
		if !changed.is_empty() {
			let lost_access: HashSet<_> = changed
				.iter()
				.filter_map( |( _ , sent )| match sent.what {
					What::Access( number ) if !sent.is_there => Some( number ) ,
					_ => None ,
				})
				.collect();
			self.say_again( &lost_access )?;
			self.database().update( |tx| {
				changed.iter().try_for_each( |( name , sent )| put_file( tx , name , sent ) )
			})?;
			state.files.extend( changed );
		}
		( state.checked , state.looked , state.problem ) = ( Some( self.now() ) , None , None );
		Ok( () )
	}

	/// Has the next file about access say what these said, because they are lost.
	fn say_again( &self , lost: &HashSet<u64> ) -> Result<()> {
		if lost.is_empty() {
			return Ok( () );
		}
		for instance in self.instances() {
			instance.database.update( |tx| {
				for ( id , mut early ) in early::all( tx )? {
					if early.sent.is_some_and( |number| lost.contains( &number ) ) {
						early.sent = None;
						tx.put( GONE_EARLY , id.as_bytes() , &early )?;
					}
				}
				Ok( () )
			})?;
		}
		self.database().update( |tx| {
			let rest = tx.get::<Rest>( BACKUPS , REST )?.unwrap_or_default();
			tx.put( BACKUPS , REST , &Rest { owner: String::new() , ..rest } )
		})
	}

	/// Hears why the script did not get further.
	pub fn failed( &self , problem: &str ) {
		let problem: String = problem
			.trim()
			.chars()
			.filter( |sign| !sign.is_control() )
			.take( LONGEST_PROBLEM )
			.collect();
		log!( "[backup] it did not work: {problem}" );
		lock( &self.state ).problem = Some( ( self.now() , problem ) );
	}

	/// Has the next one made as soon as the script asks.
	///
	/// # Errors
	///
	/// Those of the disk. The inner error says why there can be none.
	pub fn want( &self ) -> Result<Result<() , &'static str>> {
		Ok( match self.needs()? {
			Needs::Keys => Err( "The keys have to be saved first." ) ,
			Needs::Place => Err( "backups.to in config.yaml has to say where backups go." ) ,
			_ => {
				lock( &self.state ).is_wanted = true;
				Ok( () )
			}
		})
	}

	/// Takes the public halves of new keys, which count once their code is typed in.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn new_keys( &self , public: Public ) -> Result<()> {
		self.database().update( |tx| keys::offer( tx , public ) )
	}

	/// Takes the new keys into use, if this is their code.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn confirm( &self , code: &str ) -> Result<bool> {
		let _turn = lock( &self.turn );
		let is_right = self.database().update( |tx| keys::confirm( tx , code ) )?;
		if is_right {
			let mut state = lock( &self.state );
			// All that is sealed is sent again for the new key.
			( state.moment , state.held , state.offer , state.looked ) = ( None , None , None , None );
			state.queue.clear();
		}
		Ok( is_right )
	}

	/// What the owner has to do.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn needs( &self ) -> Result<Needs> {
		if self.settings.to.is_empty() {
			return Ok( Needs::Place );
		}
		let Some( keys ) = self.database().view( keys::current )? else { return Ok( Needs::Keys ) };
		let state = lock( &self.state );
		let since = state.newest().map_or( keys.at.max( self.started ) , |newest| newest.at );
		if since + self.settings.late_after >= self.now() {
			return Ok( Needs::Nothing );
		}
		Ok( Needs::Late( state.problem.as_ref().map( |( _ , problem )| problem.clone() ) ) )
	}

	/// Takes what the restore test says.
	///
	/// # Errors
	///
	/// If it is not from there, or an old one.
	pub fn tested( &self , text: &[ u8 ] ) -> Result<()> {
		self.database().update( |tx| {
			let all = keys::current( tx )?.into_iter().chain( keys::known( tx )? );
			let checkers =
				all.map( |known| known.public.checker() ).collect::<Result<Vec<_>>>()?;
			let last: Option<Report> = tx.get( BACKUPS , TESTED )?;
			let report = Report::read( text , &checkers , last.map( |last| last.at ) , self.now() )?;
			tx.put( BACKUPS , TESTED , &report )
		})
	}

	/// What the owner has to do about the restore test. Without backups there is nothing to test.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn test_needs( &self ) -> Result<TestNeeds> {
		let oldest = lock( &self.state ).backups.first().map( |( _ , backup )| backup.at );
		let Some( oldest ) = oldest else { return Ok( TestNeeds::Nothing ) };
		// Neither backups nor the test are a must.
		if self.settings.to.is_empty() || self.test.machine.is_empty() {
			return Ok( TestNeeds::Nothing );
		}
		let last: Option<Report> = self.database().view( |tx| tx.get( BACKUPS , TESTED ) )?;
		let since = last.as_ref().map_or( oldest.max( self.started ) , |last| last.at );
		if since + self.test.every + TEST_SLACK < self.now() {
			return Ok( TestNeeds::Late );
		}
		Ok( match last {
			Some( Report { problem: Some( problem ) , .. } ) => TestNeeds::Failed( problem ) ,
			Some( last ) if last.seconds > self.test.longest.as_secs() => TestNeeds::Slow ,
			_ => TestNeeds::Nothing ,
		})
	}

	/// Everything for the screen.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn show( &self ) -> Result<Json> {
		let ( current , offered , known ) = self
			.database()
			.view( |tx| Ok( ( keys::current( tx )? , keys::offered( tx )? , keys::known( tx )? ) ) )?;
		let ( tested , restored ) = self
			.database()
			.view( |tx| Ok( ( tx.get::<Report>( BACKUPS , TESTED )? , restored( tx )? ) ) )?;
		let tested = tested.map( |report| {
			Json::object( [
				( "at" , report.at.into() ) ,
				( "minutes" , report.seconds.div_ceil( 60 ).into() ) ,
				( "problem" , report.problem.into() ) ,
			])
		});
		let state = lock( &self.state );
		let times: Vec<_> = state.backups.iter().map( |( id , backup )| ( *id , backup.at ) ).collect();
		let older = known.iter().filter_map( |known| {
			let own = state.backups.iter().filter( |( _ , backup )| backup.key == known.id );
			let own: HashSet<_> = own.map( |( id , _ )| *id ).collect();
			if own.is_empty() {
				return None;
			}
			let until = keep::last_day_of( &own , &times , self.settings.keep , &self.zone );
			Some( Json::object( [ ( "since" , known.at.into() ) , ( "until" , until.into() ) ] ) )
		});
		let shown = |( _ , backup ): &( Uuid , Backup )| {
			Json::object( [
				( "at" , backup.at.into() ) ,
				( "files" , backup.files.into() ) ,
				( "bytes" , backup.size.into() ) ,
				( "is_there" , state.is_there( backup ).into() ) ,
			])
		};
		let bytes: u64 =
			state.files.values().filter( |sent| sent.is_there ).map( |sent| sent.size ).sum();
		Ok( Json::object( [
			( "to" , self.settings.to.as_str().into() ) ,
			( "keys_since" , current.map( |keys| keys.at ).into() ) ,
			( "is_code_wanted" , offered.is_some().into() ) ,
			( "older_keys" , Json::List( older.collect() ) ) ,
			( "is_wanted" , state.is_wanted.into() ) ,
			( "asked_at" , state.asked.into() ) ,
			( "test_machine" , self.test.machine.as_str().into() ) ,
			( "tested" , tested.into() ) ,
			( "restored" , restored.map( |restored| restored.to_json() ).into() ) ,
			( "waiting" , ( state.queue.len() as u64 ).into() ) ,
			( "bytes" , bytes.into() ) ,
			( "problem" , state.problem.as_ref().map( |( _ , problem )| problem.clone() ).into() ) ,
			( "items" , Json::List( state.backups.iter().rev().map( shown ).collect() ) ) ,
		]))
	}
}

impl State {
	/// What there is, or was meant to be, of something.
	fn sent( &self , what: &What , key: Uuid ) -> Option<( &String , &Sent )> {
		let is_it = |sent: &Sent| sent.what == *what && sent.key.is_none_or( |own| own == key );
		if let What::File { instance , id } = what {
			// Only the ID was in the names of the first ones, and somebody can choose the same ID in
			// another instance.
			let names = [ file_name( *instance , *id ) , format!( "files/{id}" ) ];
			let mut found = names.iter().filter_map( |name| self.files.get_key_value( name ) );
			return found.find( |( _ , sent )| sent.what == *what );
		}
		if let What::Site( id ) = what {
			return self.files.get_key_value( &format!( "sites/{id}" ) );
		}
		let folder = match what {
			What::Version( _ ) => "versions/" ,
			What::Repo { .. } => "repos/" ,
			What::Nightly( _ ) => "nightly/" ,
			_ => "access/" ,
		};
		let mut own = self
			.files
			.range( folder.to_owned().. )
			.take_while( |( name , _ )| name.starts_with( folder ) );
		own.find( |( _ , sent )| is_it( sent ) )
	}

	fn missing( &self , needs: &[ What ] , key: Uuid ) -> VecDeque<What> {
		let is_missing =
			|what: &&What| !self.sent( what , key ).is_some_and( |( _ , sent )| sent.is_there );
		needs.iter().filter( is_missing ).cloned().collect()
	}

	/// Whether the same thing is there once more, sealed to a newer key.
	fn is_replaced( &self , name: &str , sent: &Sent ) -> bool {
		sent.key.is_some()
			&& self.files.iter().any( |( other , one )| {
				other != name && one.what == sent.what && one.is_there && one.at > sent.at
			})
	}

	fn is_there( &self , backup: &Backup ) -> bool {
		self.files.get( &backup.name ).is_some_and( |sent| sent.is_there )
	}

	/// The newest one that is there.
	fn newest( &self ) -> Option<&Backup> {
		self.backups.iter().rev().map( |( _ , backup )| backup ).find( |backup| self.is_there( backup ) )
	}

	/// From when on something matters that a backup does not know.
	fn oldest( &self ) -> Option<Timestamp> {
		let moment = self.moment.as_ref().map( |( _ , moment )| moment.at );
		self.backups.iter().map( |( _ , backup )| backup.at ).chain( moment ).min()
	}
}

/// The name of an attached file at the place of the backups. It does not say in which instance it is.
pub( crate ) fn file_name( instance: Uuid , id: Uuid ) -> String {
	format!( "files/{}" , short_hash( &format!( "{instance} {id}" ) ) )
}

/// Compares what rclone says of a file with how it should be. Not every place knows the MD5 of
/// what it has. Then only the size counts.
fn compare( found: &Value , size: u64 , md5: &str ) -> Result<() , String> {
	let own = found[ "Size" ].as_i64();
	if own != i64::try_from( size ).ok() {
		return Err( format!( "has {} bytes there instead of {size}" , own.unwrap_or( -1 ) ) );
	}
	match found[ "Hashes" ][ "md5" ].as_str().filter( |own| !own.is_empty() ) {
		Some( own ) if own != md5 => Err( "has another checksum there".to_owned() ) ,
		_ => Ok( () ) ,
	}
}

/// Something that is ready to be read.
pub struct Reading<'a> {
	backups: &'a Backups ,
	name: String ,
	what: What ,
	content: Content ,
	/// How many bytes `send` gives.
	pub size: u64 ,
	keys: Known ,
}

impl Reading<'_> {
	/// Writes all of it.
	///
	/// # Errors
	///
	/// Those of `to`, and those of the disk.
	pub fn send( self , to: &mut dyn Write ) -> Result<()> {
		let mut out = match self.what.kind() {
			None => Outgoing::plain( to ) ,
			Some( kind ) => {
				let file = Uuid::random();
				Outgoing::sealed( to , FileSealer::new( &self.keys.public.seal_to()? , file , kind ) )?
			}
		};
		let own = self.content.size()?;
		let mut slowly = io::BufWriter::with_capacity( AT_ONCE , &mut out );
		self.content.write( own , &mut slowly )?;
		slowly.flush()?;
		drop( slowly );
		let done = out.end()?;
		ensure!( done.size == self.size , "{} has another size than before" , self.name );
		let mut state = lock( &self.backups.state );
		if let Some( Offer::Send { name , read , .. } ) = &mut state.offer
			&& *name == self.name
		{
			*read = Some( done );
		}
		Ok( () )
	}
}
