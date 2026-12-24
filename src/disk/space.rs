//! How much room is left, and what stops first when there is little of it.

use std::path::{ Path , PathBuf };
use std::sync::{ Arc , Mutex , PoisonError };
use std::time::{ Duration , Instant };

use anyhow::{ Context as _ , Result };

use super::used;
use crate::runner::Runner;

/// How long what was measured counts, while there is enough room. Looking at every file takes
/// longer the more there are, and that would be in the way of each change.
const MEASURED_FOR: Duration = Duration::from_secs( 2 );

/// What the host still does. Saving docs is the last thing to stop.
#[ derive( Clone , Copy , Debug , PartialEq , Eq , PartialOrd , Ord ) ]
pub enum Stage {
	/// Only reading and deleting.
	Full ,
	/// Docs are saved, but there are no new files and no builds.
	OnlyDocs ,
	/// Everything, but what is not needed goes.
	Low ,
	Good ,
}

impl Stage {
	/// The least that is left in it, in hundredths of the most that all data can take.
	fn least( self ) -> u64 {
		match self {
			Self::Full => 0 ,
			Self::OnlyDocs => 1 ,
			Self::Low => 5 ,
			Self::Good => 15 ,
		}
	}
}

/// The room for everything that the host stores.
#[ derive( Clone ) ]
pub struct Space {
	data_dir: PathBuf ,
	/// The most that all of it can take, in bytes.
	most: u64 ,
	/// What takes room in the part of the data folder that the host cannot look into.
	runner: Arc<dyn Runner> ,
	/// What all of it took, and when.
	measured: Arc<Mutex<Option<( Instant , u64 )>>> ,
}

impl Space {
	#[ must_use ]
	pub fn new( data_dir: &Path , most: u64 , runner: Arc<dyn Runner> ) -> Self {
		Self { data_dir: data_dir.to_owned() , most , runner , measured: Arc::default() }
	}

	/// The most that all data can take, in bytes.
	#[ must_use ]
	pub fn most( &self ) -> u64 {
		self.most
	}

	/// How many bytes can still be written. Other programs can fill the disk too.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn left( &self ) -> Result<u64> {
		let used = self.used()?;
		let real = rustix::fs::statvfs( &self.data_dir ).context( "the room on the disk" )?;
		Ok( self.most.saturating_sub( used ).min( real.f_bavail.saturating_mul( real.f_frsize ) ) )
	}

	fn used( &self ) -> Result<u64> {
		let mut measured = self.measured.lock().unwrap_or_else( PoisonError::into_inner );
		// Nobody can write so much in that time that this matters, unless there is little left.
		let enough = self.most.saturating_sub( self.least( Stage::Low ) );
		if let Some( ( at , used ) ) = *measured
			&& at.elapsed() < MEASURED_FOR
			&& used < enough
		{
			return Ok( used );
		}
		let used = used( &self.data_dir )? + self.runner.usage().disk;
		*measured = Some( ( Instant::now() , used ) );
		Ok( used )
	}

	/// How many bytes can still be written until this stage is over.
	///
	/// # Errors
	///
	/// As `left`.
	pub fn left_in( &self , stage: Stage ) -> Result<u64> {
		Ok( self.left()?.saturating_sub( self.least( stage ) ) )
	}

	/// # Errors
	///
	/// As `left`.
	pub fn stage( &self ) -> Result<Stage> {
		let left = self.left()?;
		let stages = [ Stage::Good , Stage::Low , Stage::OnlyDocs ];
		let found = stages.into_iter().find( |stage| left >= self.least( *stage ) );
		Ok( found.filter( |_| left > 0 ).unwrap_or( Stage::Full ) )
	}

	fn least( &self , stage: Stage ) -> u64 {
		self.most / 100 * stage.least()
	}
}

#[ cfg( test ) ]
mod tests {
	use std::fs;

	use super::*;
	use crate::runner::ProcessRunner;

	#[ test ]
	fn stages() {
		let folder = tempfile::tempdir().unwrap();
		fs::write( folder.path().join( "data" ) , vec![ 1; 1_000_000 ] ).unwrap();
		let taken = used( folder.path() ).unwrap();
		let space = |most| Space::new( folder.path() , most , Arc::new( ProcessRunner::default() ) );
		for ( left , stage ) in [
			( 0 , Stage::Full ) ,
			( 5 , Stage::Full ) ,
			( 20 , Stage::OnlyDocs ) ,
			( 100 , Stage::Low ) ,
			( 200 , Stage::Good ) ,
		] {
			// Of a thousand.
			let space = space( taken * 1000 / ( 1000 - left ) + 1000 );
			assert_eq!( space.stage().unwrap() , stage , "{left}" );
			let has_room = space.left_in( Stage::OnlyDocs ).unwrap() > 0;
			assert_eq!( has_room , stage > Stage::Full , "{left}" );
			assert_eq!(
				space.left_in( Stage::Low ).unwrap() > 0 ,
				stage > Stage::OnlyDocs ,
				"{left}"
			);
		}
		assert_eq!( space( 0 ).stage().unwrap() , Stage::Full );
	}
}
