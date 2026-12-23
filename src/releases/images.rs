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
	/// When it was built, or was one of a lambda in a repo for the last time.
	used: Timestamp ,
}

/// Every image, by the version of its lambda.
pub struct Images {
	people: Arc<People> ,
	all: Mutex<HashMap<Uuid , Image>> ,
}

impl Images {
	/// Reads what there is. `live` are the versions in the repos.
	///
	/// # Errors
	///
	/// Those of the database.
	pub fn open( people: Arc<People> , live: &HashSet<Uuid> ) -> Result<Self> {
		let mut all = HashMap::new();
		for ( place , image ) in people.database().view( |tx| tx.all::<Image>( IMAGES ) )? {
			all.insert( Uuid::from_slice( &place )? , image );
		}
		let mut used = Vec::new();
		for ( version , image ) in all.iter_mut().filter( |( version , _ )| live.contains( version ) ) {
			image.used = Timestamp::now();
			used.push( ( *version , image.clone() ) );
		}
		if !used.is_empty() {
			people.database().update( |tx| {
				used.iter()
					.try_for_each( |( version , image )| tx.put( IMAGES , version.as_bytes() , image ) )
			} )?;
		}
		Ok( Self { people , all: Mutex::new( all ) } )
	}

	/// The variables that an image sets, if it is there.
	#[ must_use ]
	pub fn find( &self , version: Uuid ) -> Option<BTreeMap<String , String>> {
		self.lock().get( &version ).map( |image| image.env.clone() )
	}

	/// Every version that has an image, the one that was not used for the longest time first.
	#[ must_use ]
	pub fn oldest_first( &self ) -> Vec<Uuid> {
		let all = self.lock();
		let mut versions: Vec<_> =
			all.iter().map( |( version , image )| ( image.used , *version ) ).collect();
		versions.sort_unstable();
		versions.into_iter().map( |( _ , version )| version ).collect()
	}

	/// # Errors
	///
	/// Those of the database.
	pub fn add( &self , version: Uuid , env: BTreeMap<String , String> ) -> Result<()> {
		let image = Image { env , used: Timestamp::now() };
		self.people.database().update( |tx| tx.put( IMAGES , version.as_bytes() , &image ) )?;
		self.lock().insert( version , image );
		Ok( () )
	}

	/// Forgets one that is gone.
	///
	/// # Errors
	///
	/// Those of the database.
	pub fn remove( &self , version: Uuid ) -> Result<()> {
		self.lock().remove( &version );
		self.people.database().update( |tx| tx.delete( IMAGES , version.as_bytes() ) )
	}

	fn lock( &self ) -> MutexGuard<'_ , HashMap<Uuid , Image>> {
		// A panic cannot leave the list half changed.
		self.all.lock().unwrap_or_else( PoisonError::into_inner )
	}
}
