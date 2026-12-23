//! Index records: a few fields of each doc and their words, kept beside the doc and, once
//! a query needs them, in memory. A query then opens only the docs that it shows.

use std::borrow::Cow;
use std::collections::{ BTreeMap , HashMap };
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
const MOST: u64 = 64 * 1024 * 1024;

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
		let texts = self.values.iter().flatten().chain( self.words.iter().flatten() );
		// A text has a size of its own besides its letters.
		let size = texts.map( |text| text.len() + 32 ).sum::<usize>() + AROUND;
		let read = |value: &Option<String>| {
			value.as_ref().map( |text| Json::parse( text.as_bytes() ) ).transpose()
		};
		let values = self.values.iter().map( read ).collect::<Result<_ , _>>();
		let values = values.map_err( |problem| anyhow!( "an index record: {problem}" ) )?;
		Ok( Entry { about , values , words: self.words , size: size as u64 } )
	}

	/// About how many bytes it takes on the disk.
	#[ must_use ]
	pub fn size( &self ) -> u64 {
		let texts = self.values.iter().flatten().chain( self.words.iter().flatten() );
		texts.chain( &self.fields ).map( |text| text.len() as u64 + 4 ).sum()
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
	entries: Entries<T> ,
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

	/// Runs `work` with the entries of a collection as they are on the disk at that
	/// moment. `load` reads them from there if they are not in memory. It gives none if
	/// some have to be made again first, and then so does this.
	///
	/// # Errors
	///
	/// Those of `load` and of `work`.
	///
	/// # Panics
	///
	/// If another thread panicked while it changed the memory.
	pub fn read<R>(
		&self ,
		collection: Uuid ,
		database: &Database ,
		load: impl FnOnce( &Tx ) -> Result<Option<Entries<T>>> ,
		work: impl FnOnce( &Tx , &Entries<T> ) -> Result<R> ,
	) -> Result<Option<R>> {
		let now = self.uses.fetch_add( 1 , Ordering::Relaxed );
		{
			let all = self.all.read().expect( "nothing panics with this lock" );
			if let Some( loaded ) = all.get( &collection ) {
				loaded.used.store( now , Ordering::Relaxed );
				return database.view( |tx| work( tx , &loaded.entries ) ).map( Some );
			}
		}
		// Nothing can be saved in between, so the entries stay as they were read.
		let mut all = self.all.write().expect( "nothing panics with this lock" );
		database.view( |tx| {
			let Some( entries ) = load( tx )? else { return Ok( None ) };
			let size = entries.values().map( |entry| entry.size ).sum();
			if size > self.most {
				drop( all );
				return work( tx , &entries ).map( Some );
			}
			all.insert( collection , Loaded { entries , size , used: now.into() } );
			make_room( &mut all , self.most );
			let all = RwLockWriteGuard::downgrade( all );
			work( tx , &all[ &collection ].entries ).map( Some )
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
		loaded.size += entry.as_ref().map_or( 0 , |entry| entry.size );
		let old = match entry {
			Some( entry ) => loaded.entries.insert( doc , entry ) ,
			None => loaded.entries.remove( &doc ) ,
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
			let load = |_: &Tx| {
				loads = true;
				Ok( Some( Entries::from( [ ( doc , entry( length ) ) ] ) ) )
			};
			let count =
				memory.read( Uuid( [ collection; 16 ] ) , &database , load , |_ , all| Ok( all.len() ) );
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
			// One that is too large is used all the same, and nothing goes.
			( 4 , 20_000 , true ) ,
			( 4 , 20_000 , true ) ,
			( 1 , 3000 , false ) ,
		] {
			assert_eq!( read( collection , length ) , ( 1 , loads ) , "{collection}" );
		}

		// One that grows makes room too.
		memory.hold().put( Uuid( [ 1; 16 ] ) , Uuid( [ 8; 16 ] ) , Some( entry( 5000 ) ) );
		assert_eq!( read( 1 , 0 ) , ( 2 , false ) );
		assert_eq!( read( 2 , 10 ) , ( 1 , true ) );
		memory.hold().put( Uuid( [ 1; 16 ] ) , doc , None );
		assert_eq!( read( 1 , 0 ) , ( 1 , false ) );
		memory.hold().forget( Uuid( [ 1; 16 ] ) );
		assert_eq!( read( 1 , 10 ) , ( 1 , true ) );
		let none = memory.read( doc , &database , |_| Ok( None ) , |_ , _| Ok( () ) ).unwrap();
		assert_eq!( none , None );
	}
}
