//! The collections of one instance. Each is a `config.yaml` in a folder of its own,
//! and a record in the instance's database that finds that folder.

mod file;

use std::collections::BTreeMap;
use std::collections::btree_map::Entry;
use std::fs;
use std::path::PathBuf;
use std::sync::{ Arc , RwLock };

use anyhow::{ Context as _ , Result , anyhow , bail };
use serde::{ Deserialize , Serialize };

use crate::encryption::Uuid;
use crate::files::write_new;
use crate::indexes::Fields;
use crate::log;
use crate::store::{ COLLECTIONS , Database , Tx , WriteTx , private_folder };
use crate::yaml::Problem;

use self::file::Settings;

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

impl Collection {
	/// # Errors
	///
	/// Those of the disk, or that there is no such collection.
	pub fn state( tx: &Tx , id: Uuid ) -> Result<State> {
		Ok( Record::read( tx , id )?.state )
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
			let id = Uuid::from_slice( &place )?;
			let path = folder.join( id.to_string() ).join( "config.yaml" );
			let Settings { name , indexes , encryption } = fs::read_to_string( &path )
				.map_err( Into::into )
				.and_then( |text| read( &text ) )
				.with_context( || path.display().to_string() )?;
			if record.name != name {
				database.update( |tx| {
					tx.put(
						COLLECTIONS ,
						&place ,
						&Record { name: name.clone() , state: record.state } ,
					)
				} )?;
			}
			match all.entry( name ) {
				Entry::Occupied( other ) => bail!(
					"the collections {} and {id} both have the name {}" ,
					other.get().id ,
					other.key()
				) ,
				Entry::Vacant( free ) => {
					let name = free.key().clone();
					free.insert( Arc::new( Collection { id , name , indexes , encryption } ) );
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
		let Settings { name , indexes , encryption } = read( text )?;
		// Held to the end, so that two with one name cannot be made at once.
		let mut all = self.all.write().expect( "nothing panics with this lock" );
		if all.contains_key( &name ) {
			bail!( "there is already a collection with the name {name}" );
		}
		let id = Uuid::random();
		let folder = self.folder.join( id.to_string() );
		// The file comes first. If the host stops before the database knows it, a
		// folder without use is left.
		let make = || {
			private_folder( &folder )?;
			write_new( &folder.join( "config.yaml" ) , text.as_bytes() )?;
			let record = Record { name: name.clone() , state: State::default() };
			database.update( |tx| tx.put( COLLECTIONS , id.as_bytes() , &record ) )
		};
		if let Err( error ) = make() {
			if let Err( left ) = fs::remove_dir_all( &folder ) {
				log!( "[error] the unfinished collection {id} is still there: {left}" );
			}
			return Err( error );
		}
		let made = Arc::new( Collection { id , name: name.clone() , indexes , encryption } );
		all.insert( name , Arc::clone( &made ) );
		Ok( made )
	}
}

/// Reads a collection's file, and logs the warnings about it.
fn read( text: &str ) -> Result<Settings> {
	let lines = |problems: Vec<Problem>| {
		problems.iter().map( ToString::to_string ).collect::<Vec<_>>().join( "\n  " )
	};
	let ( settings , warnings ) = file::parse( text ).map_err( |problems| anyhow!( lines( problems ) ) )?;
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
			} )
			.unwrap();
		assert_eq!( state( &boards ) , State::default() );
		let kept = state( &cards );
		assert_eq!( ( kept.newest_change , kept.has_sealed ) , ( 3 , true ) );

		let again = open( &folder , &database ).unwrap();
		assert_eq!( again.find( "cards" ) , Some( cards.clone() ) );
		assert_eq!( ( again.find( "other" ) , again.find( "" ) ) , ( None , None ) );

		// The name in the file is the one that counts.
		let file = again.folder.join( cards.id.to_string() ).join( "config.yaml" );
		fs::write( &file , text( "tasks" ) ).unwrap();
		let renamed = open( &folder , &database ).unwrap();
		assert_eq!( renamed.find( "tasks" ).unwrap().id , cards.id );
		assert!( renamed.find( "cards" ).is_none() );
		let record: Option<Record> =
			database.view( |tx| tx.get( COLLECTIONS , cards.id.as_bytes() ) ).unwrap();
		assert_eq!( record , Some( Record { name: "tasks".to_owned() , state: kept } ) );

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
		} );
		assert_eq!( made , 1 );
	}
}
