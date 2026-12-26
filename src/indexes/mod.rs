//! Index records: a few fields of each doc and their words, kept beside the doc and, once
//! a query needs them, in memory. A query then opens only the docs that it shows.

use std::borrow::Cow;
use std::collections::{ BTreeMap , HashMap , hash_map };
use std::sync::atomic::{ AtomicU64 , Ordering };
use std::sync::{ RwLock , RwLockWriteGuard };

use anyhow::{ Result , anyhow };
use serde::{ Deserialize , Serialize };

use crate::docs::paths::Path;
use crate::encryption::Uuid;
use crate::json::{ Json , Object };
use crate::query::{ Row , words };
use crate::store::{ Database , Tx };

/// How much all indexes in memory can take together, in bytes.
///
/// One that is being read comes on top until the others made room, so it can be twice this.
const MOST: u64 = 40 * 1024 * 1024;

/// About what an entry takes besides its texts, in bytes.
const AROUND: usize = 512;

/// Which fields a collection keeps, as its `config.yaml` says.
#[ derive( Clone , Debug , Default , PartialEq , Eq ) ]
pub struct Fields {
	pub filter: Vec<Path> ,
	pub text: Vec<Path> ,
}

/// What is kept of one doc. The database holds it like this.
#[ derive( Clone , Debug , Serialize , Deserialize ) ]
pub struct Record {
	/// The fields it was made for, `text` last. They change with the settings.
	fields: Vec<String> ,
	/// How many of them are not for `text`.
	filters: usize ,
	/// The value of each as JSON, if the doc has it.
	values: Vec<Option<String>> ,
	/// The words of each that is for `text`.
	words: Vec<Vec<String>> ,
}

/// A record in memory, with whatever else is known of the doc.
#[ derive( Debug ) ]
pub struct Entry<T> {
	pub about: T ,
	values: Vec<Option<Json>> ,
	words: Vec<Vec<String>> ,
	size: u64 ,
}

/// An entry with the names of its fields, for a query.
pub struct Indexed<'a , T> {
	pub fields: &'a Fields ,
	pub entry: &'a Entry<T> ,
}

pub type Entries<T> = BTreeMap<Uuid , Entry<T>>;

/// What reading the entries of a collection gives.
pub enum Load<T> {
	Entries( Entries<T> ) ,
	/// They take more than there is for all of them.
	TooLarge ,
	/// Some have to be made again first.
	Missing ,
}

impl Fields {
	#[ must_use ]
	pub fn is_empty( &self ) -> bool {
		self.filter.is_empty() && self.text.is_empty()
	}

	fn all( &self ) -> impl Iterator<Item = &Path> {
		self.filter.iter().chain( &self.text )
	}

	#[ must_use ]
	pub fn has( &self , field: &Path ) -> bool {
		self.all().any( |one| one == field )
	}

	fn names( &self ) -> Vec<String> {
		self.all().map( ToString::to_string ).collect()
	}

	/// Makes the record of a doc.
	#[ must_use ]
	pub fn record( &self , data: &Object ) -> Record {
		Record {
			fields: self.names() ,
			filters: self.filter.len() ,
			values: self.all().map( |field| data.value( field ).map( ToString::to_string ) ).collect() ,
			words: self.text.iter().map( |field| data.words( field ).into_owned() ).collect() ,
		}
	}
}

impl Record {
	/// Whether it was made for these fields, and not before the settings changed.
	#[ must_use ]
	pub fn is_for( &self , fields: &Fields ) -> bool {
		self.filters == fields.filter.len() && self.fields == fields.names()
	}

	/// Gets it ready for memory.
	///
	/// # Errors
	///
	/// If a value is not JSON.
	pub fn open<T>( self , about: T ) -> Result<Entry<T>> {
		let read = |value: &Option<String>| {
			value.as_ref().map( |text| Json::parse( text.as_bytes() ) ).transpose()
		};
		let values = self.values.iter().map( read ).collect::<Result<Vec<_> , _>>();
		let values = values.map_err( |problem| anyhow!( "an index record: {problem}" ) )?;
		let texts = self.values.iter().flatten().chain( self.words.iter().flatten() );
		// A text has a size of its own besides its letters. A list of numbers takes far more
		// than its text.
		let size = texts.map( |text| text.len() + 32 ).sum::<usize>()
			+ values.iter().flatten().map( Json::takes ).sum::<usize>()
			+ AROUND;
		Ok( Entry { about , values , words: self.words , size: size as u64 } )
	}

	/// About how many bytes it takes on the disk.
	#[ must_use ]
	pub fn size( &self ) -> u64 {
		let texts = self.values.iter().flatten().chain( self.words.iter().flatten() );
		texts.chain( &self.fields ).map( |text| text.len() as u64 + 4 ).sum()
	}
}

impl<T> Entry<T> {
	/// About how many bytes it takes in memory.
	#[ must_use ]
	pub fn size( &self ) -> u64 {
		self.size
	}
}

impl<T> Row for Indexed<'_ , T> {
	fn value( &self , field: &Path ) -> Option<&Json> {
		let at = self.fields.all().position( |one| one == field )?;
		self.entry.values[ at ].as_ref()
	}

	fn words( &self , field: &Path ) -> Cow<'_ , [ String ]> {
		match self.fields.text.iter().position( |one| one == field ) {
			Some( at ) => self.entry.words[ at ].as_slice().into() ,
			// It is kept for filters only.
			None => match self.value( field ) {
				Some( Json::Text( text ) ) => words( text ).into() ,
				_ => Vec::new().into() ,
			} ,
		}
	}
}

/// The indexes that are in memory, by their collection.
pub struct Memory<T> {
	all: RwLock<HashMap<Uuid , Loaded<T>>> ,
	/// Goes up with each use, so that the one not used for the longest time is known.
	uses: AtomicU64 ,
	most: u64 ,
}

struct Loaded<T> {
	/// There are none if they are too large, so that not every query tries again.
	entries: Option<Entries<T>> ,
	size: u64 ,
	used: AtomicU64 ,
}

/// Keeps queries out while a change is saved, so that memory and disk always say the
/// same.
pub struct Held<'a , T> {
	all: RwLockWriteGuard<'a , HashMap<Uuid , Loaded<T>>> ,
	most: u64 ,
}

impl<T> Default for Memory<T> {
	fn default() -> Self {
		Self::with_room( MOST )
	}
}

impl<T> Memory<T> {
	fn with_room( most: u64 ) -> Self {
		Self { all: RwLock::default() , uses: AtomicU64::new( 0 ) , most }
	}

	/// Runs `look` with the entries of a collection as they are on the disk at that
	/// moment, unless they are too large, and then `finish` with what it gave. Nothing can be
	/// saved during `look`, but it can during `finish`, which still sees the same moment of the
	/// disk. `load` reads them from there if they are
	/// not in memory, and is told how much they can take. If some have to be made again first,
	/// this gives none.
	///
	/// # Errors
	///
	/// Those of `load`, `look` and `finish`.
	///
	/// # Panics
	///
	/// If another thread panicked while it changed the memory.
	pub fn read<L , R>(
		&self ,
		collection: Uuid ,
		database: &Database ,
		load: impl FnOnce( &Tx , u64 ) -> Result<Load<T>> ,
		look: impl FnOnce( &Tx , &Entries<T> ) -> Result<L> ,
		finish: impl FnOnce( &Tx , Option<L> ) -> Result<R> ,
	) -> Result<Option<R>> {
		let now = || self.uses.fetch_add( 1 , Ordering::Relaxed );
		{
			let all = self.all.read().expect( "nothing panics with this lock" );
			if all.contains_key( &collection ) {
				let work = |tx: &Tx| {
					let loaded = &all[ &collection ];
					loaded.used.store( now() , Ordering::Relaxed );
					let found = loaded
						.entries
						.as_ref()
						.map( |entries| look( tx , entries ) )
						.transpose()?;
					drop( all );
					finish( tx , found )
				};
				return database.view( work ).map( Some );
			}
		}
		// Nothing can be saved in between, so the entries stay as they were read.
		let mut all = self.all.write().expect( "nothing panics with this lock" );
		database.view( |tx| {
			// Another query can have read them while this one waited.
			if let hash_map::Entry::Vacant( place ) = all.entry( collection ) {
				let entries = match load( tx , self.most )? {
					Load::Entries( entries ) => Some( entries ) ,
					Load::TooLarge => None ,
					Load::Missing => return Ok( None ) ,
				};
				let size = entries.iter().flat_map( Entries::values ).map( Entry::size ).sum();
				// It is the newest use, so the others go first.
				place.insert( Loaded { entries , size , used: now().into() } );
				make_room( &mut all , self.most );
			}
			let all = RwLockWriteGuard::downgrade( all );
			let entries = all.get( &collection ).and_then( |loaded| loaded.entries.as_ref() );
			let found = entries.map( |entries| look( tx , entries ) ).transpose()?;
			drop( all );
			finish( tx , found ).map( Some )
		} )
	}

	/// To be called at the end of a transaction that writes, before it is over.
	///
	/// # Panics
	///
	/// As `read`.
	pub fn hold( &self ) -> Held<'_ , T> {
		let all = self.all.write().expect( "nothing panics with this lock" );
		Held { all , most: self.most }
	}
}

/// Drops those that were not used for the longest time.
fn make_room<T>( all: &mut HashMap<Uuid , Loaded<T>> , most: u64 ) {
	while all.values().map( |loaded| loaded.size ).sum::<u64>() > most {
		let oldest = all.iter().min_by_key( |( _ , loaded )| loaded.used.load( Ordering::Relaxed ) );
		let Some( oldest ) = oldest.map( |( id , _ )| *id ) else { return };
		all.remove( &oldest );
	}
}

impl<T> Held<'_ , T> {
	/// Puts what was saved in memory too, or takes out a doc without an entry. If the
	/// collection is not in memory, there is nothing to do.
	pub fn put( &mut self , collection: Uuid , doc: Uuid , entry: Option<Entry<T>> ) {
		let Some( loaded ) = self.all.get_mut( &collection ) else { return };
		let Some( entries ) = &mut loaded.entries else {
			// Without this doc they may fit.
			if entry.is_none() {
				self.forget( collection );
			}
			return;
		};
		loaded.size += entry.as_ref().map_or( 0 , Entry::size );
		let old = match entry {
			Some( entry ) => entries.insert( doc , entry ) ,
			None => entries.remove( &doc ) ,
		};
		loaded.size -= old.map_or( 0 , |entry| entry.size );
		make_room( &mut self.all , self.most );
	}

	/// Drops a collection, so that the next query reads it again.
	pub fn forget( &mut self , collection: Uuid ) {
		self.all.remove( &collection );
	}
}

#[ cfg( test ) ]
mod tests {
	use tempfile::TempDir;

	use super::*;
	use crate::encryption::{ HostKeys , Key };

	fn entry( length: usize ) -> Entry<()> {
		let fields = Fields { filter: vec![ Path::parse( "a" ).unwrap() ] , text: Vec::new() };
		let data = Object::from( [ ( "a".to_owned() , "a".repeat( length ).as_str().into() ) ] );
		fields.record( &data ).open( () ).unwrap()
	}

	#[ test ]
	fn a_list_counts_for_what_it_takes() {
		let fields = Fields { filter: vec![ Path::parse( "a" ).unwrap() ] , text: Vec::new() };
		let list = Json::List( vec![ 0.into(); 1000 ] );
		let record = fields.record( &Object::from( [ ( "a".to_owned() , list ) ] ) );
		assert!( record.size() < 3000 );
		assert!( record.open( () ).unwrap().size() > 1000 * size_of::<Json>() as u64 );
	}

	#[ test ]
	fn what_was_not_used_for_long_makes_room() {
		let folder = TempDir::new().unwrap();
		let id = Uuid( [ 1; 16 ] );
		let keys = HostKeys::new( Key::from_hex( &"07".repeat( 32 ) ).unwrap() ).instance( id );
		let database = Database::open_instance( folder.path() , id , &keys ).unwrap();
		let memory = Memory::with_room( 10_000 );
		let doc = Uuid( [ 9; 16 ] );
		// Gives how many entries there are and whether they had to be read.
		let read = |collection: u8 , length: usize| {
			let mut loads = false;
			let load = |_: &Tx , most: u64| {
				loads = true;
				let entry = entry( length );
				let fits = entry.size() <= most;
				Ok( if fits { Load::Entries( [ ( doc , entry ) ].into() ) } else { Load::TooLarge } )
			};
			let look = |_: &Tx , all: &Entries<()>| Ok( all.len() );
			let finish = |_: &Tx , count: Option<usize>| {
				// Something can be saved by now.
				drop( memory.hold() );
				Ok( count.unwrap_or( 0 ) )
			};
			let count = memory.read( Uuid( [ collection; 16 ] ) , &database , load , look , finish );
			( count.unwrap().unwrap() , loads )
		};
		for ( collection , length , loads ) in [
			( 1 , 3000 , true ) ,
			( 2 , 3000 , true ) ,
			( 1 , 3000 , false ) ,
			// The second one goes.
			( 3 , 3000 , true ) ,
			( 1 , 3000 , false ) ,
			( 3 , 3000 , false ) ,
			( 2 , 3000 , true ) ,
			( 1 , 3000 , true ) ,
			// Nothing goes for one that is too large, and it is not read again.
			( 4 , 20_000 , true ) ,
			( 4 , 20_000 , false ) ,
			( 1 , 3000 , false ) ,
		] {
			let count = usize::from( length <= 3000 );
			assert_eq!( read( collection , length ) , ( count , loads ) , "{collection}" );
		}
		let large = Uuid( [ 4; 16 ] );
		memory.hold().put( large , doc , Some( entry( 10 ) ) );
		assert_eq!( read( 4 , 10 ) , ( 0 , false ) );
		memory.hold().put( large , doc , None );
		assert_eq!( read( 4 , 10 ) , ( 1 , true ) );

		// One that grows makes room too.
		memory.hold().put( Uuid( [ 1; 16 ] ) , Uuid( [ 8; 16 ] ) , Some( entry( 5000 ) ) );
		assert_eq!( read( 1 , 0 ) , ( 2 , false ) );
		assert_eq!( read( 2 , 10 ) , ( 1 , true ) );
		memory.hold().put( Uuid( [ 1; 16 ] ) , doc , None );
		assert_eq!( read( 1 , 0 ) , ( 1 , false ) );
		memory.hold().forget( Uuid( [ 1; 16 ] ) );
		assert_eq!( read( 1 , 10 ) , ( 1 , true ) );
		let none = memory
			.read( doc , &database , |_ , _| Ok( Load::Missing ) , |_ , _| Ok( () ) , |_ , _| Ok( () ) )
			.unwrap();
		assert_eq!( none , None );
	}
}
