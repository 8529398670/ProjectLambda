//! The collections of one instance. Each is a `config.yaml` in a folder of its own,
//! and a record in the instance's database that finds that folder.

mod file;

use std::collections::BTreeMap;
use std::collections::btree_map::Entry;
use std::fs;
use std::path::PathBuf;
use std::sync::{ Arc , RwLock };
use std::time::Duration;

use anyhow::{ Context as _ , Result , anyhow , bail };
use jiff::Timestamp;
use serde::{ Deserialize , Serialize };

use crate::actions;
use crate::backup::early;
use crate::config::reader::Section;
use crate::config::units::DAY;
use crate::disk::{ write_new , write_over };
use crate::docs::paths::Path;
use crate::encryption::Uuid;
use crate::indexes::Fields;
use crate::json::Json;
use crate::lists::text::Can;
use crate::log;
use crate::store::{ COLLECTIONS , Database , Tx , WriteTx , private_folder };
use crate::wire::{ Failure , Reach };
use crate::yaml::Problem;

use self::file::Settings;

/// Whether a collection can be saved that only lambdas write. The version before the one that first
/// has this on reads them already, so that going back a version loses nothing.
pub( crate ) const ARE_WRITTEN: bool = cfg!( test );

/// A group of docs with settings of its own.
#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub struct Collection {
	pub id: Uuid ,
	/// No other in the instance has it.
	pub name: String ,
	/// Which fields of its docs the host keeps for queries.
	pub indexes: Fields ,
	/// What its new docs are.
	pub encryption: Encryption ,
	/// Who sees its new docs.
	pub sharing: Sharing ,
	pub offline: Offline ,
	pub clash: Clash ,
	pub keep: Keep ,
	/// The full names of the only lambdas that can change docs here, if there is such a list. Each
	/// has the UUID that it had when it was listed, so that another one that gets the name later does
	/// not write here. One without a UUID is not there yet.
	pub written_by: Option<BTreeMap<String , Option<Uuid>>> ,
	/// How many bytes such a collection can store, if that is not what one person can.
	pub storage: Option<u64> ,
	/// Another one each time that its settings change, so that nothing in memory is mixed up.
	pub stamp: Uuid ,
}

/// Who sees a new doc if its maker does not say so, and who can make one.
#[ derive( Clone , Debug , Default , PartialEq , Eq ) ]
pub struct Sharing {
	pub seen_by: SeenBy ,
	/// What people other than the maker can do with it. Without this it is what the group lets
	/// each of them do, and for everyone it is reading.
	pub others_can: Option<Can> ,
	/// The name of the group that it goes to if it names none.
	pub group: Option<String> ,
	/// Roles and names of groups. Without this it is everybody but viewers.
	pub can_add: Option<Vec<String>> ,
}

#[ derive( Clone , Copy , Debug , Default , PartialEq , Eq ) ]
pub enum SeenBy {
	#[ default ]
	Maker ,
	Group ,
	Everyone ,
	/// Only the lambdas that write the collection.
	Nobody ,
}

impl SeenBy {
	#[ must_use ]
	pub fn as_str( self ) -> &'static str {
		match self {
			Self::Maker => "maker" ,
			Self::Group => "group" ,
			Self::Everyone => "everyone" ,
			Self::Nobody => "nobody" ,
		}
	}
}

/// What can be done with docs while the host is away. The strictest of several counts, which is
/// the least one.
#[ derive( Clone , Copy , Debug , Default , PartialEq , Eq , PartialOrd , Ord ) ]
pub enum Offline {
	/// Nothing, and no doc stays on a device.
	Off ,
	Read ,
	#[ default ]
	Edit ,
}

impl Offline {
	#[ must_use ]
	pub fn as_str( self ) -> &'static str {
		match self {
			Self::Off => "off" ,
			Self::Read => "read" ,
			Self::Edit => "edit" ,
		}
	}

	pub( crate ) fn read( section: &Section<'_> , key: &str , usual: Self ) -> Self {
		match section.text( key , usual.as_str() ).as_str() {
			"off" => Self::Off ,
			"read" => Self::Read ,
			"edit" => Self::Edit ,
			other => {
				section.wrong( key , &format!( "must be edit, read or off, not {other:?}" ) );
				usual
			}
		}
	}
}

/// What becomes of a change that waited, if somebody else changed the same field meanwhile.
#[ derive( Clone , Copy , Debug , Default , PartialEq , Eq ) ]
pub enum Clash {
	/// The person chooses.
	#[ default ]
	Ask ,
	/// The one that waited is written.
	Last ,
	/// The other one stays.
	First ,
}

impl Clash {
	#[ must_use ]
	pub fn as_str( self ) -> &'static str {
		match self {
			Self::Ask => "ask" ,
			Self::Last => "last" ,
			Self::First => "first" ,
		}
	}
}

/// How long what is not there any more can come back.
#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub struct Keep {
	/// For how long the saves of one person become one old copy.
	pub join_saves: Duration ,
	/// For how long every old copy stays.
	pub all_copies: Duration ,
	/// For how long the last one of each day stays.
	pub daily_copies: Duration ,
	pub undo: Duration ,
	pub trash: Duration ,
	/// How long after its last change a doc is deleted, if it is.
	pub delete_after: Option<Duration> ,
	/// Whether nothing of its docs is kept, and deleting is final.
	pub is_throwaway: bool ,
	/// Which field says what a doc is called.
	pub name_field: Option<Path> ,
}

impl Default for Keep {
	fn default() -> Self {
		Self {
			join_saves: Duration::from_secs( 5 * 60 ) ,
			all_copies: 30 * DAY ,
			daily_copies: 365 * DAY ,
			undo: 30 * DAY ,
			trash: 30 * DAY ,
			delete_after: None ,
			is_throwaway: false ,
			name_field: None ,
		}
	}
}

impl Keep {
	/// How long the trash has something. An undo can need it too.
	#[ must_use ]
	pub fn in_trash( &self ) -> Duration {
		self.trash.max( self.undo )
	}
}

/// Who can read a doc.
#[ derive( Clone , Copy , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
#[ serde( rename_all = "kebab-case" ) ]
pub enum Encryption {
	/// The host and its lambdas can.
	HostReadable ,
	/// Only the devices of its owner can.
	EndToEnd ,
}

impl Encryption {
	#[ must_use ]
	pub fn as_str( self ) -> &'static str {
		match self {
			Self::HostReadable => "host-readable" ,
			Self::EndToEnd => "end-to-end" ,
		}
	}
}

/// What the database has of a collection. The rest is in its file.
#[ derive( Debug , PartialEq , Serialize , Deserialize ) ]
struct Record {
	name: String ,
	state: State ,
	/// When it was removed, while it can still come back.
	removed_at: Option<Timestamp> ,
	/// Whether it is being deleted for good, which takes a while.
	#[ serde( default , skip_serializing_if = "std::ops::Not::not" ) ]
	is_going: bool ,
	/// The UUIDs of the lambdas that its file names as the only ones that write there.
	#[ serde( default , skip_serializing_if = "BTreeMap::is_empty" ) ]
	writers: BTreeMap<String , Uuid> ,
}

/// A collection that was removed and can come back.
#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub struct Removed {
	pub id: Uuid ,
	pub name: String ,
	pub at: Timestamp ,
	/// Whether some of it is gone for good already.
	pub is_going: bool ,
}

/// What changes in a collection while the host runs.
#[ derive( Clone , Debug , Default , PartialEq , Eq , Serialize , Deserialize ) ]
pub struct State {
	/// Counts every write of a doc.
	pub newest_change: u64 ,
	/// Whether an end-to-end doc was ever saved in it.
	pub has_sealed: bool ,
	/// What each account said about who can read its docs there. Its devices write nothing
	/// in the open without that.
	pub modes: BTreeMap<Uuid , SavedMode> ,
}

/// The mode of a collection as an account signed it.
#[ derive( Clone , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
pub struct SavedMode {
	/// The one with the highest number is the one that counts.
	pub number: u64 ,
	pub encryption: Encryption ,
	/// Which key of the account signed it.
	pub key_number: u64 ,
	/// In Base64url.
	pub signature: String ,
	/// The hash of the signature, made with a key of this collection. Whoever has the account's
	/// signing key and not that one cannot make it, such as a browser at another app's address.
	pub proof: String ,
}

impl SavedMode {
	/// What the shell needs to check it.
	#[ must_use ]
	pub fn to_json( &self , account: Uuid ) -> Json {
		Json::object( [
			( "number" , self.number.into() ) ,
			( "mode" , self.encryption.as_str().into() ) ,
			( "account" , account.into() ) ,
			( "key_number" , self.key_number.into() ) ,
			( "signature" , self.signature.as_str().into() ) ,
			( "proof" , self.proof.as_str().into() ) ,
		])
	}
}

impl Collection {
	fn new( id: Uuid , settings: Settings , writers: &BTreeMap<String , Uuid> ) -> Self {
		let Settings { name , indexes , encryption , sharing , keep , offline , clash , .. } = settings;
		let with_id = |name: String| {
			let id = writers.get( &name ).copied();
			( name , id )
		};
		let written_by = settings.written_by.map( |all| all.into_iter().map( with_id ).collect() );
		Self {
			id ,
			name ,
			indexes ,
			encryption ,
			sharing ,
			offline ,
			clash ,
			keep ,
			written_by ,
			storage: settings.storage ,
			stamp: Uuid::random() ,
		}
	}

	/// Whether only lambdas that it lists change docs here.
	#[ must_use ]
	pub fn is_written( &self ) -> bool {
		self.written_by.is_some()
	}

	/// Whether it lists this lambda.
	#[ must_use ]
	pub fn is_writer( &self , lambda: Uuid ) -> bool {
		self.written_by.iter().flat_map( BTreeMap::values ).any( |one| *one == Some( lambda ) )
	}

	/// The account whose rights count here for a call. All docs of a collection that only lambdas
	/// write belong to the collection, and its lambdas act for that one. Everybody else is who they
	/// are, and so is a lambda that another one called.
	#[ must_use ]
	pub fn standing( &self , reach: &Reach ) -> Uuid {
		if reach.run.is_some() && self.is_writer( reach.piece ) { self.id } else { reach.account }
	}

	/// # Errors
	///
	/// Those of the disk, or that there is no such collection.
	pub fn state( tx: &Tx , id: Uuid ) -> Result<State> {
		Ok( Record::read( tx , id )?.state )
	}

	/// The same of one that can be gone for good by now.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn find_state( tx: &Tx , id: Uuid ) -> Result<Option<State>> {
		Ok( tx.get::<Record>( COLLECTIONS , id.as_bytes() )?.map( |record| record.state ) )
	}

	/// Gives a write of a doc its number.
	///
	/// # Errors
	///
	/// As `state`.
	pub fn next_change( tx: &WriteTx , id: Uuid , is_sealed: bool ) -> Result<u64> {
		let mut record = Record::read( tx , id )?;
		record.state.newest_change += 1;
		record.state.has_sealed |= is_sealed;
		tx.put( COLLECTIONS , id.as_bytes() , &record )?;
		Ok( record.state.newest_change )
	}

	/// Saves the mode of an account, unless it has one with the same or a higher number. It
	/// says whether it did.
	///
	/// # Errors
	///
	/// As `state`.
	pub fn save_mode( tx: &WriteTx , id: Uuid , account: Uuid , mode: SavedMode ) -> Result<bool> {
		let mut record = Record::read( tx , id )?;
		if record.state.modes.get( &account ).is_some_and( |old| old.number >= mode.number ) {
			return Ok( false );
		}
		record.state.modes.insert( account , mode );
		tx.put( COLLECTIONS , id.as_bytes() , &record )?;
		Ok( true )
	}
}

impl Record {
	fn read( tx: &Tx , id: Uuid ) -> Result<Self> {
		tx.get( COLLECTIONS , id.as_bytes() )?.context( "there is no record of a collection" )
	}
}

/// Every collection of an instance, by its name.
#[ derive( Debug ) ]
pub struct Collections {
	/// Has one folder for each.
	folder: PathBuf ,
	all: RwLock<BTreeMap<String , Arc<Collection>>> ,
}

impl Collections {
	/// Reads the file of every collection in the database, and copies the names from
	/// there.
	///
	/// # Errors
	///
	/// If a file is missing or wrong. It names the file.
	pub fn open( folder: PathBuf , database: &Database ) -> Result<Self> {
		let mut all: BTreeMap<String , Arc<Collection>> = BTreeMap::new();
		for ( place , record ) in database.view( |tx| tx.all::<Record>( COLLECTIONS ) )? {
			if record.removed_at.is_some() {
				continue;
			}
			let id = Uuid::from_slice( &place )?;
			let path = folder.join( id.to_string() ).join( "config.yaml" );
			let settings = fs::read_to_string( &path )
				.map_err( Into::into )
				.and_then( |text| read( &text , true ) )
				.with_context( || path.display().to_string() )?;
			let name = settings.name.clone();
			if record.name != name {
				database.update( |tx| {
					tx.change( COLLECTIONS , &place , |one: &mut Record| {
						one.name.clone_from( &name )
					})
				})?;
			}
			match all.entry( name ) {
				Entry::Occupied( other ) => bail!(
					"the collections {} and {id} both have the name {}" ,
					other.get().id ,
					other.key()
				) ,
				Entry::Vacant( free ) => {
					free.insert( Arc::new( Collection::new( id , settings , &record.writers ) ) );
				}
			}
		}
		Ok( Self { folder , all: RwLock::new( all ) } )
	}

	/// Finds a collection by its name.
	///
	/// # Panics
	///
	/// If another thread panicked while it changed the list.
	#[ must_use ]
	pub fn find( &self , name: &str ) -> Option<Arc<Collection>> {
		self.all.read().expect( "nothing panics with this lock" ).get( name ).cloned()
	}

	/// Every collection.
	///
	/// # Panics
	///
	/// As `find`.
	#[ must_use ]
	pub fn all( &self ) -> Vec<Arc<Collection>> {
		self.all.read().expect( "nothing panics with this lock" ).values().cloned().collect()
	}

	/// Makes a collection from the text of its `config.yaml`. `database` is the one
	/// of the same instance.
	///
	/// # Errors
	///
	/// If the text is wrong or the name is taken.
	///
	/// # Panics
	///
	/// As `find`.
	pub fn add( &self , text: &str , database: &Database ) -> Result<Arc<Collection>> {
		self.add_as( Uuid::random() , text , BTreeMap::new() , database )
	}

	/// The same with a UUID that no other one here has, and with what the accounts said about
	/// who can read their docs.
	///
	/// # Errors
	///
	/// As `add`.
	///
	/// # Panics
	///
	/// As `find`.
	pub fn add_as(
		&self ,
		id: Uuid ,
		text: &str ,
		modes: BTreeMap<Uuid , SavedMode> ,
		database: &Database ,
	) -> Result<Arc<Collection>> {
		let settings = read( text , false )?;
		let name = settings.name.clone();
		let folder = self.folder.join( id.to_string() );
		// Nobody else writes during this, so two with one name cannot be made at once.
		let taken = || anyhow!( "there is a collection with the UUID {id} already" );
		if database.view( |tx| tx.get::<Record>( COLLECTIONS , id.as_bytes() ) )?.is_some() {
			return Err( taken() );
		}
		let made = database.update( |tx| {
			// What could be undone in one with this UUID is still being forgotten.
			if actions::is_going( tx , id )? {
				return Err( Failure::too_busy( Duration::from_secs( 1 ) ).into() );
			}
			let mut all = self.all.write().expect( "nothing panics with this lock" );
			if all.contains_key( &name ) {
				bail!( "there is already a collection with the name {name}" );
			}
			// The file comes first. If the host stops before the database knows it, a
			// folder without use is left.
			private_folder( &folder )?;
			write_new( &folder.join( "config.yaml" ) , text.as_bytes() )?;
			let record = Record {
				name: name.clone() ,
				state: State { modes , ..State::default() } ,
				removed_at: None ,
				is_going: false ,
				writers: BTreeMap::new() ,
			};
			tx.put( COLLECTIONS , id.as_bytes() , &record )?;
			early::come_back( tx , id , id )?;
			let made = Arc::new( Collection::new( id , settings , &record.writers ) );
			all.insert( name.clone() , Arc::clone( &made ) );
			Ok( made )
		});
		if made.is_err() {
			let mut all = self.all.write().expect( "nothing panics with this lock" );
			all.retain( |_ , one| one.id != id );
			drop( all );
			if folder.exists()
				&& let Err( left ) = fs::remove_dir_all( &folder )
			{
				log!( "[error] the unfinished collection {id} is still there: {left}" );
			}
		}
		made
	}

	/// Finds one by its UUID.
	#[ must_use ]
	pub fn by_id( &self , id: Uuid ) -> Option<Arc<Collection>> {
		self.all().into_iter().find( |one| one.id == id )
	}

	/// Finds the lambdas that the collections name as their writers and that had no UUID yet. Each
	/// keeps the one that it gets here, whatever has its name later. `find` gives that of a name.
	///
	/// # Errors
	///
	/// Those of the disk.
	///
	/// # Panics
	///
	/// As `find`.
	pub fn find_writers(
		&self ,
		database: &Database ,
		find: impl Fn( &str ) -> Option<Uuid> ,
	) -> Result<()> {
		for one in self.all() {
			let names = one.written_by.iter().flatten().filter( |( _ , id )| id.is_none() );
			let found: BTreeMap<_ , _> =
				names.filter_map( |( name , _ )| Some( ( name.clone() , find( name )? ) ) ).collect();
			if found.is_empty() {
				continue;
			}
			database.update( |tx| {
				let mut all = self.all.write().expect( "nothing panics with this lock" );
				let Some( now ) = all.get( &one.name ).filter( |now| now.stamp == one.stamp ) else {
					return Ok( () );
				};
				let mut record = Record::read( tx , one.id )?;
				for ( name , id ) in &found {
					record.writers.entry( name.clone() ).or_insert( *id );
				}
				tx.put( COLLECTIONS , one.id.as_bytes() , &record )?;
				// Nothing that is in memory of its docs depends on this, so the stamp stays.
				let mut new = Collection::clone( now );
				for ( name , id ) in new.written_by.iter_mut().flatten() {
					*id = record.writers.get( name ).copied();
				}
				all.insert( new.name.clone() , Arc::new( new ) );
				Ok( () )
			})?;
		}
		Ok( () )
	}

	/// Whether its settings are still these. Whoever writes asks this inside the transaction, and
	/// a change of the settings happens in one too.
	#[ must_use ]
	pub fn is_current( &self , collection: &Collection ) -> bool {
		self.find( &collection.name ).is_some_and( |now| now.stamp == collection.stamp )
	}

	/// Until when things in its trash are over at `now`, if its settings are still these. Whoever
	/// deletes asks this inside the transaction, because the owner can have made that time longer.
	#[ must_use ]
	pub fn trash_end( &self , collection: &Collection , now: Timestamp ) -> Option<Timestamp> {
		self.is_current( collection ).then( || now - collection.keep.in_trash() )
	}

	/// The text of its settings.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn text( &self , id: Uuid ) -> Result<String> {
		let path = self.file_of( id );
		fs::read_to_string( &path ).with_context( || path.display().to_string() )
	}

	fn file_of( &self , id: Uuid ) -> PathBuf {
		self.folder.join( id.to_string() ).join( "config.yaml" )
	}

	/// Gives one other settings. What is wrong with them is in the inner error.
	///
	/// # Errors
	///
	/// Those of the disk, and `changed` if `old` is not what is there now.
	///
	/// # Panics
	///
	/// As `find`.
	pub fn change(
		&self ,
		old: &Collection ,
		text: &str ,
		database: &Database ,
	) -> Result<Result<Arc<Collection> , String>> {
		database.update( |tx| self.change_in( tx , old , text ) )
	}

	/// The same as a part of a transaction that does more. If that fails later, the settings have to
	/// be put back with `put_back`.
	///
	/// # Errors
	///
	/// As `change`.
	///
	/// # Panics
	///
	/// As `find`.
	pub fn change_in(
		&self ,
		tx: &WriteTx ,
		old: &Collection ,
		text: &str ,
	) -> Result<Result<Arc<Collection> , String>> {
		let settings = match read( text , false ) {
			Ok( settings ) => settings ,
			Err( error ) => return Ok( Err( format!( "{error:#}" ) ) ) ,
		};
		let mut all = self.all.write().expect( "nothing panics with this lock" );
		check_same( &all , old )?;
		let name = settings.name.clone();
		if name != old.name && all.contains_key( &name ) {
			return Ok( Err( format!( "There is already a collection with the name {name}." ) ) );
		}
		let mut record = Record::read( tx , old.id )?;
		record.name.clone_from( &name );
		// One that is taken off the list and put there again is looked for anew.
		let listed = settings.written_by.as_deref().unwrap_or_default();
		record.writers.retain( |name , _| listed.contains( name ) );
		tx.put( COLLECTIONS , old.id.as_bytes() , &record )?;
		// If the transaction fails after this, the next start copies the name again.
		write_over( &self.file_of( old.id ) , text.as_bytes() )?;
		all.remove( &old.name );
		let new = Arc::new( Collection::new( old.id , settings , &record.writers ) );
		all.insert( name , Arc::clone( &new ) );
		Ok( Ok( new ) )
	}

	/// Gives one the settings again that it had before a change that failed.
	///
	/// # Errors
	///
	/// Those of the disk.
	///
	/// # Panics
	///
	/// As `find`.
	pub fn put_back( &self , old: &Arc<Collection> , text: &str ) -> Result<()> {
		let mut all = self.all.write().expect( "nothing panics with this lock" );
		write_over( &self.file_of( old.id ) , text.as_bytes() )?;
		all.retain( |_ , one| one.id != old.id );
		all.insert( old.name.clone() , Arc::clone( old ) );
		Ok( () )
	}

	/// The settings of one for another instance, where docs from here go. Who writes here says nothing
	/// about there.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn text_for_others( &self , one: &Collection ) -> Result<String> {
		let mut text = self.text( one.id )?;
		if one.is_written() {
			for place in [ &[ "written_by" ][ .. ] , &[ "storage" ] , &[ "new_docs" , "seen_by" ] ] {
				text = crate::config::edit::change( &text , place , None )?;
			}
		}
		Ok( text )
	}

	/// Puts one out of reach, with all that is in it. It can come back.
	///
	/// # Errors
	///
	/// Those of the disk, and `changed` if `old` is not what is there now.
	///
	/// # Panics
	///
	/// As `find`.
	pub fn remove( &self , old: &Collection , database: &Database , now: Timestamp ) -> Result<()> {
		let mut gone = None;
		let done = database.update( |tx| {
			let mut all = self.all.write().expect( "nothing panics with this lock" );
			check_same( &all , old )?;
			let record = Record { removed_at: Some( now ) , ..Record::read( tx , old.id )? };
			tx.put( COLLECTIONS , old.id.as_bytes() , &record )?;
			// Whoever waits to write there finds that it is gone.
			gone = all.remove( &old.name );
			Ok( () )
		});
		if let Some( one ) = gone.filter( |_| done.is_err() ) {
			self.all
				.write()
				.expect( "nothing panics with this lock" )
				.insert( one.name.clone() , one );
		}
		done
	}

	/// Those that were removed and can come back.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn removed( database: &Database ) -> Result<Vec<Removed>> {
		let all = database.view( |tx| tx.all::<Record>( COLLECTIONS ) )?.into_iter();
		all.filter_map( |( place , record )| Some( ( place , record.removed_at? , record ) ) )
			.map( |( place , at , Record { name , is_going , .. } )| {
				Ok( Removed { id: Uuid::from_slice( &place )? , name , at , is_going } )
			})
			.collect()
	}

	/// Brings one back as it was. The inner error says why it cannot.
	///
	/// # Errors
	///
	/// Those of the disk.
	///
	/// # Panics
	///
	/// As `find`.
	pub fn bring_back(
		&self ,
		id: Uuid ,
		database: &Database ,
	) -> Result<Result<Arc<Collection> , String>> {
		let settings = read( &self.text( id )? , true )?;
		database.update( |tx| {
			let mut all = self.all.write().expect( "nothing panics with this lock" );
			let name = settings.name.clone();
			if all.contains_key( &name ) {
				return Ok( Err( format!( "There is already a collection with the name {name}." ) ) );
			}
			let record = Record::read( tx , id )?;
			if record.is_going {
				return Ok( Err( "It is being deleted for good already.".to_owned() ) );
			}
			let record = Record { removed_at: None , ..record };
			tx.put( COLLECTIONS , id.as_bytes() , &record )?;
			let back = Arc::new( Collection::new( id , settings , &record.writers ) );
			all.insert( name , Arc::clone( &back ) );
			Ok( Ok( back ) )
		})
	}

	/// Begins to delete one for good, so that it does not come back any more. `work` runs in the same
	/// transaction, once for each. It does nothing and says so if the one that was `removed` at some
	/// moment came back since. Without a moment it goes, wherever it is.
	///
	/// # Errors
	///
	/// Those of the disk and of `work`.
	///
	/// # Panics
	///
	/// As `find`.
	pub fn begin_purge(
		&self ,
		id: Uuid ,
		database: &Database ,
		removed: Option<Timestamp> ,
		work: impl FnOnce( &WriteTx ) -> Result<()> ,
	) -> Result<bool> {
		database.update( |tx| {
			let mut record = Record::read( tx , id )?;
			if record.is_going {
				return Ok( true );
			}
			if removed.is_some() && record.removed_at != removed {
				return Ok( false );
			}
			work( tx )?;
			record.is_going = true;
			record.removed_at = record.removed_at.or_else( || Some( Timestamp::now() ) );
			tx.put( COLLECTIONS , id.as_bytes() , &record )?;
			// After a restore it can still be in use.
			let mut all = self.all.write().expect( "nothing panics with this lock" );
			all.retain( |_ , one| one.id != id );
			Ok( true )
		})
	}

	/// Deletes a removed one for good, with everything that `work` deletes in the same
	/// transaction.
	///
	/// # Errors
	///
	/// Those of the disk and of `work`.
	pub fn purge<T>(
		&self ,
		id: Uuid ,
		database: &Database ,
		work: impl FnOnce( &WriteTx ) -> Result<T> ,
	) -> Result<T> {
		let done = database.update( |tx| {
			let done = work( tx )?;
			tx.delete( COLLECTIONS , id.as_bytes() )?;
			Ok( done )
		})?;
		if let Err( error ) = fs::remove_dir_all( self.folder.join( id.to_string() ) ) {
			log!( "[error] the folder of a collection that is gone is still there: {error}" );
		}
		Ok( done )
	}
}

/// Reads the text of a collection's settings, and gives its name and the warnings.
///
/// # Errors
///
/// With what is wrong with it.
pub fn check( text: &str ) -> Result<( String , Keep , Vec<Problem> ) , Vec<Problem>> {
	file::parse( text , false ).map( |( settings , warnings )| ( settings.name , settings.keep , warnings ) )
}

/// The lambdas that a text names as the only ones that write the collection, and how much it can store.
/// A text with a mistake names none.
#[ must_use ]
pub fn written_in( text: &str ) -> ( Option<Vec<String>> , Option<u64> ) {
	file::parse( text , true )
		.map_or( ( None , None ) , |( settings , _ )| ( settings.written_by , settings.storage ) )
}

/// Reads a collection's file, and logs the warnings about it.
/// Refuses a collection that was changed or removed since somebody looked at it.
fn check_same( all: &BTreeMap<String , Arc<Collection>> , old: &Collection ) -> Result<()> {
	if all.get( &old.name ).is_some_and( |now| now.stamp == old.stamp ) {
		return Ok( () );
	}
	Err( Failure::changed( None ).into() )
}

fn read( text: &str , is_saved: bool ) -> Result<Settings> {
	let lines = |problems: Vec<Problem>| {
		problems.iter().map( ToString::to_string ).collect::<Vec<_>>().join( "\n  " )
	};
	let ( settings , warnings ) =
		file::parse( text , is_saved ).map_err( |problems| anyhow!( lines( problems ) ) )?;
	for warning in warnings {
		log!( "[config] warning: the collection {}: {warning}" , settings.name );
	}
	Ok( settings )
}

#[ cfg( test ) ]
mod tests {
	use std::thread;

	use tempfile::TempDir;

	use super::*;
	use crate::encryption::{ HostKeys , Key };

	fn text( name: &str ) -> String {
		format!( "name: {name}\nnew_docs: {{encryption: host-readable}}\n" )
	}

	fn database( folder: &TempDir ) -> Database {
		let id = Uuid( [ 1; 16 ] );
		let keys = HostKeys::new( Key::from_hex( &"07".repeat( 32 ) ).unwrap() ).instance( id );
		Database::open_instance( folder.path() , id , &keys ).unwrap()
	}

	fn open( folder: &TempDir , database: &Database ) -> Result<Collections> {
		Collections::open( folder.path().join( "collections" ) , database )
	}

	#[ test ]
	fn they_are_there_after_a_restart() {
		let folder = TempDir::new().unwrap();
		let database = database( &folder );
		let collections = open( &folder , &database ).unwrap();
		let cards = collections.add( &text( "cards" ) , &database ).unwrap();
		let boards = collections.add( &text( "boards" ) , &database ).unwrap();
		assert!( collections.add( &text( "cards" ) , &database ).is_err() );
		assert!( collections.add( "name: Other" , &database ).is_err() );
		assert_eq!( fs::read_dir( &collections.folder ).unwrap().count() , 2 );

		let state = |collection: &Collection| {
			database.view( |tx| Collection::state( tx , collection.id ) ).unwrap()
		};
		database
			.update( |tx| {
				assert_eq!( Collection::next_change( tx , cards.id , false )? , 1 );
				assert_eq!( Collection::next_change( tx , cards.id , true )? , 2 );
				assert_eq!( Collection::next_change( tx , cards.id , false )? , 3 );
				let tries = [ ( 3 , 2 , true ) , ( 3 , 2 , false ) , ( 3 , 1 , false ) , ( 3 , 5 , true ) ];
				// What another account has makes no difference.
				for ( account , number , saves ) in tries.into_iter().chain( [ ( 4 , 1 , true ) ] ) {
					let mode = SavedMode {
						number ,
						encryption: Encryption::HostReadable ,
						key_number: 1 ,
						signature: String::new() ,
						proof: String::new() ,
					};
					assert_eq!(
						Collection::save_mode( tx , cards.id , Uuid( [ account; 16 ] ) , mode )? ,
						saves
					);
				}
				Ok( () )
			})
			.unwrap();
		assert_eq!( state( &boards ) , State::default() );
		let kept = state( &cards );
		assert_eq!( ( kept.newest_change , kept.has_sealed ) , ( 3 , true ) );

		let again = open( &folder , &database ).unwrap();
		assert_eq!( again.find( "cards" ).unwrap().id , cards.id );
		assert_eq!( ( again.find( "other" ) , again.find( "" ) ) , ( None , None ) );

		// The name in the file is the one that counts.
		let file = again.folder.join( cards.id.to_string() ).join( "config.yaml" );
		fs::write( &file , text( "tasks" ) ).unwrap();
		let renamed = open( &folder , &database ).unwrap();
		assert_eq!( renamed.find( "tasks" ).unwrap().id , cards.id );
		assert!( renamed.find( "cards" ).is_none() );
		let record: Option<Record> =
			database.view( |tx| tx.get( COLLECTIONS , cards.id.as_bytes() ) ).unwrap();
		assert_eq!(
			record ,
			Some( Record {
				name: "tasks".to_owned() ,
				state: kept.clone() ,
				removed_at: None ,
				is_going: false ,
				writers: BTreeMap::new() ,
			})
		);

		// A removed one gives its name free, and comes back as it was.
		let now = Timestamp::now();
		renamed.remove( &renamed.find( "tasks" ).unwrap() , &database , now ).unwrap();
		assert!( renamed.find( "tasks" ).is_none() && renamed.by_id( cards.id ).is_none() );
		let renamed = open( &folder , &database ).unwrap();
		assert!( renamed.find( "tasks" ).is_none() );
		let removed =
			Removed { id: cards.id , name: "tasks".to_owned() , at: now , is_going: false };
		assert_eq!( Collections::removed( &database ).unwrap() , [ removed ] );
		let other = renamed.add( &text( "tasks" ) , &database ).unwrap();
		assert!( renamed.bring_back( cards.id , &database ).unwrap().is_err() );
		renamed.remove( &other , &database , now ).unwrap();
		let mut begun = 0;
		for _ in 0..2 {
			let work = |_: &WriteTx| {
				begun += 1;
				Ok( () )
			};
			assert!( renamed.begin_purge( other.id , &database , Some( now ) , work ).unwrap() );
		}
		assert_eq!( begun , 1 );
		assert!( Collections::removed( &database ).unwrap().iter().any( |one| one.is_going ) );
		assert!( renamed.bring_back( other.id , &database ).unwrap().is_err() );
		renamed.purge( other.id , &database , |_| Ok( () ) ).unwrap();
		assert!( !renamed.folder.join( other.id.to_string() ).exists() );
		assert_eq!( renamed.bring_back( cards.id , &database ).unwrap().unwrap().id , cards.id );
		assert_eq!( ( state( &cards ) , Collections::removed( &database ).unwrap() ) , ( kept , vec![] ) );

		fs::write( &file , text( "boards" ) ).unwrap();
		let error = open( &folder , &database ).unwrap_err().to_string();
		assert!( error.contains( &boards.id.to_string() ) && error.contains( &cards.id.to_string() ) );
		fs::remove_file( &file ).unwrap();
		assert!( format!( "{:#}" , open( &folder , &database ).unwrap_err() ).contains( "config.yaml" ) );
	}

	#[ test ]
	fn one_name_made_at_once_is_made_once() {
		let folder = TempDir::new().unwrap();
		let database = database( &folder );
		let collections = open( &folder , &database ).unwrap();
		let made = thread::scope( |scope| {
			let add = || collections.add( &text( "cards" ) , &database ).is_ok();
			let threads: Vec<_> = ( 0..8 ).map( |_| scope.spawn( add ) ).collect();
			threads.into_iter().map( |one| one.join().unwrap() ).filter( |ok| *ok ).count()
		});
		assert_eq!( made , 1 );
	}

	#[ test ]
	fn an_old_copy_changes_nothing() {
		let folder = TempDir::new().unwrap();
		let database = database( &folder );
		let all = open( &folder , &database ).unwrap();
		let old = all.add( &text( "cards" ) , &database ).unwrap();
		let now = Timestamp::now;

		// Somebody else saved it since.
		let newer = text( "cards" ) + "# newer\n";
		let named = all.change( &old , &newer , &database ).unwrap().unwrap();
		all.change( &old , &text( "cards" ) , &database ).unwrap_err();
		assert_eq!( all.text( old.id ).unwrap() , newer );

		// It has another name since.
		let last = all.change( &named , &text( "tasks" ) , &database ).unwrap().unwrap();
		all.change( &named , &newer , &database ).unwrap_err();
		all.remove( &named , &database , now() ).unwrap_err();
		assert!( all.find( "cards" ).is_none() && all.find( "tasks" ).is_some() );

		// It was removed since.
		all.remove( &last , &database , now() ).unwrap();
		all.change( &last , &text( "tasks" ) , &database ).unwrap_err();
		assert!( all.find( "tasks" ).is_none() );
		assert!( open( &folder , &database ).unwrap().find( "tasks" ).is_none() );
	}
}
