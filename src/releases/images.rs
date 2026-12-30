//! What the host knows of each image that was built. The images themselves are with the runner.

use std::collections::{ BTreeMap , HashMap , HashSet };
use std::sync::{ Arc , Mutex , MutexGuard , PoisonError };

use anyhow::Result;
use jiff::Timestamp;
use serde::{ Deserialize , Serialize };

use crate::encryption::Uuid;
use crate::people::People;
use crate::store::IMAGES;

#[ derive( Clone , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
struct Image {
	/// The variables that it sets.
	env: BTreeMap<String , String> ,
	/// When it was built, or was needed at a start for the last time.
	used: Timestamp ,
}

/// Every image, by its ID.
pub struct Images {
	people: Arc<People> ,
	all: Mutex<HashMap<Uuid , Image>> ,
}

impl Images {
	/// Reads what there is. `live` are those that lambdas need.
	///
	/// # Errors
	///
	/// Those of the database.
	pub fn open( people: Arc<People> , live: &HashSet<Uuid> ) -> Result<Self> {
		let mut all = HashMap::new();
		for ( place , image ) in people.database().view( |tx| tx.all::<Image>( IMAGES ) )? {
			all.insert( Uuid::from_slice( &place )? , image );
		}
		let used: Vec<_> = all.iter_mut().filter( |( id , _ )| live.contains( id ) ).collect();
		if !used.is_empty() {
			people.database().update( |tx| {
				let now = Timestamp::now();
				for ( id , image ) in used {
					image.used = now;
					tx.change( IMAGES , id.as_bytes() , |one: &mut Image| one.used = now )?;
				}
				Ok( () )
			})?;
		}
		Ok( Self { people , all: Mutex::new( all ) } )
	}

	/// The variables that an image sets, if it is there.
	#[ must_use ]
	pub fn find( &self , id: Uuid ) -> Option<BTreeMap<String , String>> {
		self.lock().get( &id ).map( |image| image.env.clone() )
	}

	/// Every image, the one that was not used for the longest time first.
	#[ must_use ]
	pub fn oldest_first( &self ) -> Vec<Uuid> {
		let all = self.lock();
		let mut versions: Vec<_> = all.iter().map( |( id , image )| ( image.used , *id ) ).collect();
		versions.sort_unstable();
		versions.into_iter().map( |( _ , id )| id ).collect()
	}

	/// # Errors
	///
	/// Those of the database.
	pub fn add( &self , id: Uuid , env: BTreeMap<String , String> ) -> Result<()> {
		let image = Image { env , used: Timestamp::now() };
		self.people.database().update( |tx| tx.replace( IMAGES , id.as_bytes() , &image ) )?;
		self.lock().insert( id , image );
		Ok( () )
	}

	/// Forgets one that is gone.
	///
	/// # Errors
	///
	/// Those of the database.
	pub fn remove( &self , id: Uuid ) -> Result<()> {
		self.lock().remove( &id );
		self.people.database().update( |tx| tx.delete( IMAGES , id.as_bytes() ) )
	}

	fn lock( &self ) -> MutexGuard<'_ , HashMap<Uuid , Image>> {
		// A panic cannot leave the list half changed.
		self.all.lock().unwrap_or_else( PoisonError::into_inner )
	}
}
