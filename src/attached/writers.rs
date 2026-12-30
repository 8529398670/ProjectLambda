//! The files that scripts send through a sealed connection, one piece after the other. What
//! takes them stays in memory between two requests. After a restart the script begins again.

use std::collections::HashMap;
use std::sync::{ Arc , Mutex , MutexGuard , PoisonError };
use std::time::{ Duration , Instant };

use anyhow::Result;

use super::stream::FileWriter;
use crate::encryption::Uuid;
use crate::wire::{ Failure , Reach };

/// How long one is kept to which nothing comes.
const LASTS: Duration = Duration::from_secs( 10 * 60 );

/// How many one key can have, all of one account, and all of them.
const MOST_OF_KEY: usize = 8;
const MOST_OF_ACCOUNT: usize = 16;
const MOST: usize = 64;

#[ derive( Default ) ]
pub( super ) struct Writers( Mutex<HashMap<Uuid , Waiting>> );

struct Waiting {
	key: Option<Uuid> ,
	account: Uuid ,
	used: Instant ,
	writer: Arc<Mutex<Option<FileWriter>>> ,
}

impl Waiting {
	fn is_of( &self , reach: &Reach ) -> bool {
		( self.key , self.account ) == ( reach.key , reach.account )
	}
}

/// How many bytes each account has in files that are not whole yet. Each of them knows only what the
/// account had when it began.
#[ derive( Default ) ]
pub( super ) struct Open( Mutex<HashMap<Uuid , u64>> );

impl Open {
	/// Counts some more, if all of them together fit into `room`. If not, it gives what is left.
	pub fn take( &self , account: Uuid , more: u64 , room: Option<u64> ) -> Result<() , u64> {
		let mut all = self.lock();
		let open = all.get( &account ).copied().unwrap_or( 0 );
		if let Some( room ) = room.filter( |room| open.saturating_add( more ) > *room ) {
			return Err( room.saturating_sub( open ) );
		}
		all.insert( account , open.saturating_add( more ) );
		Ok( () )
	}

	pub fn give_back( &self , account: Uuid , bytes: u64 ) {
		let mut all = self.lock();
		if let Some( open ) = all.get_mut( &account ) {
			*open = open.saturating_sub( bytes );
			if *open == 0 {
				all.remove( &account );
			}
		}
	}

	fn lock( &self ) -> MutexGuard<'_ , HashMap<Uuid , u64>> {
		self.0.lock().unwrap_or_else( PoisonError::into_inner )
	}
}

impl Writers {
	pub fn add( &self , id: Uuid , mut writer: FileWriter ) -> Result<()> {
		// What opens docs is there only while a request runs.
		writer.reach.opener = None;
		let ( key , account ) = ( writer.reach.key , writer.reach.account );
		let mut all = self.lock();
		// They wait for the disk when they go, so not under the lock.
		let old = take_old( &mut all );
		let own = all.values().filter( |one| one.is_of( &writer.reach ) ).count();
		let same = all.values().filter( |one| one.account == account ).count();
		if own >= MOST_OF_KEY || same >= MOST_OF_ACCOUNT || all.len() >= MOST {
			drop( all );
			drop( ( old , writer ) );
			return Err( Failure::no_room().into() );
		}
		let writer = Arc::new( Mutex::new( Some( writer ) ) );
		all.insert( id , Waiting { key , account , used: Instant::now() , writer } );
		drop( all );
		drop( old );
		Ok( () )
	}

	/// Saves a piece, and gives how many are there. One that came before is not saved again.
	pub fn push( &self , id: Uuid , reach: &Reach , number: u64 , bytes: &[ u8 ] ) -> Result<u64> {
		let wrong = |message: &str| anyhow::Error::from( Failure::bad_file( message ) );
		let found = {
			let all = self.lock();
			let found = all.get( &id ).filter( |one| one.is_of( reach ) );
			let found = found.ok_or_else( Failure::no_file )?;
			Arc::clone( &found.writer )
		};
		let mut writer = found.lock().unwrap_or_else( PoisonError::into_inner );
		let writer = writer.as_mut().ok_or_else( Failure::no_file )?;
		let next = writer.arrived();
		if number < next {
			return Ok( next );
		}
		let is_last = !writer.is_whole();
		if number > next || is_last || bytes.is_empty() || bytes.len() as u64 > writer.piece() {
			return Err( wrong( "This piece does not fit into its file." ) );
		}
		if let Err( error ) = writer.push( bytes ) {
			// The same piece can come again, such as once there is room for it.
			writer.forget_rest();
			return Err( error );
		}
		let arrived = writer.arrived();
		// Only what brings a file further keeps its place.
		if let Some( found ) = self.lock().get_mut( &id ) {
			found.used = Instant::now();
		}
		Ok( arrived )
	}

	/// Gives the one that takes a file, if it is still there.
	pub fn take( &self , id: Uuid , reach: &Reach ) -> Option<FileWriter> {
		let mut all = self.lock();
		if !all.get( &id )?.is_of( reach ) {
			return None;
		}
		let found = all.remove( &id )?;
		drop( all );
		let mut taken = found.writer.lock().unwrap_or_else( PoisonError::into_inner ).take()?;
		taken.reach = reach.clone();
		Some( taken )
	}

	/// Drops those that nobody goes on with.
	pub fn sweep( &self ) {
		let old = take_old( &mut self.lock() );
		drop( old );
	}

	fn lock( &self ) -> MutexGuard<'_ , HashMap<Uuid , Waiting>> {
		self.0.lock().unwrap_or_else( PoisonError::into_inner )
	}
}

fn take_old( all: &mut HashMap<Uuid , Waiting> ) -> Vec<Waiting> {
	let now = Instant::now();
	all.extract_if( |_ , one| now.duration_since( one.used ) >= LASTS ).map( |( _ , one )| one ).collect()
}
