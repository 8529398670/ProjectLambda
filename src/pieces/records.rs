//! What `host.db` has of the pages and lambdas, and of each of their versions.

use anyhow::Result;
use jiff::Timestamp;
use serde::{ Deserialize , Serialize };

use super::PieceKind;
use crate::encryption::Uuid;
use crate::store::{ Tx , VERSIONS , WriteTx };

/// A page or a lambda, by its UUID. It is kept when the folder is gone, so one that comes back
/// is still the same.
#[ derive( Clone , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
pub struct Record {
	pub repo: String ,
	/// Inside the repo, such as `pages/todo-board`.
	pub path: String ,
	pub kind: PieceKind ,
	/// The version that is used.
	#[ serde( default ) ]
	pub live: Option<Uuid> ,
	/// The one before it.
	#[ serde( default ) ]
	pub previous: Option<Uuid> ,
	/// Whether the owner went back, and new commits change nothing until they let them.
	#[ serde( default ) ]
	pub stays: bool ,
}

impl Record {
	/// What its folder is called, with the repo in front.
	#[ must_use ]
	pub fn folder( &self ) -> String {
		format!( "{}/{}" , self.repo , self.path )
	}
}

/// One version of a page or a lambda. Its files are in `data/versions/`.
#[ derive( Clone , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
pub struct Version {
	/// The first commit that had it.
	pub commit: String ,
	/// The settings of its repo at that time.
	pub defaults: String ,
	/// The image that its sandboxes use, if it needs one.
	#[ serde( default ) ]
	pub image: Option<Uuid> ,
	/// The one before that, after a rebuild.
	#[ serde( default ) ]
	pub previous_image: Option<Uuid> ,
	/// When the image was built.
	#[ serde( default ) ]
	pub built: Option<Timestamp> ,
	/// How large the files are together, in bytes.
	pub size: u64 ,
	pub found: Timestamp ,
	/// When it was live the last time.
	#[ serde( default ) ]
	pub lived: Option<Timestamp> ,
	/// Why it could not go live.
	#[ serde( default ) ]
	pub failed: Option<Failed> ,
}

/// Why a version could not go live. It is not tried again before something else changes.
#[ derive( Clone , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
pub struct Failed {
	pub reason: String ,
	/// Stands for everything that it was tried with.
	pub tried: Uuid ,
}

/// Where the record of a version is.
#[ must_use ]
pub fn place_of( piece: Uuid , version: Uuid ) -> Vec<u8> {
	[ piece.as_bytes() , version.as_bytes() ].concat()
}

/// Reads one version.
///
/// # Errors
///
/// Those of the database.
pub fn version( tx: &Tx , piece: Uuid , version: Uuid ) -> Result<Option<Version>> {
	tx.get( VERSIONS , &place_of( piece , version ) )
}

/// Reads every version of a page or a lambda, the newest first.
///
/// # Errors
///
/// Those of the database.
pub fn versions( tx: &Tx , piece: Uuid ) -> Result<Vec<( Uuid , Version )>> {
	let mut found = Vec::new();
	for ( place , version ) in tx.list::<Version>( VERSIONS , piece.as_bytes() , None , usize::MAX )? {
		found.push( ( Uuid::from_slice( &place[ 16.. ] )? , version ) );
	}
	found.sort_by_key( |( _ , version )| std::cmp::Reverse( version.lived.max( Some( version.found ) ) ) );
	Ok( found )
}

/// Writes one version.
///
/// # Errors
///
/// Those of the disk.
pub fn put_version( tx: &WriteTx , piece: Uuid , id: Uuid , version: &Version ) -> Result<()> {
	tx.put( VERSIONS , &place_of( piece , id ) , version )
}
