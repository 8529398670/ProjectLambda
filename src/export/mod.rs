//! One app, or a part of its data, as one sealed file that another host can take in. Inside it is a
//! small instance of its own, under a secret that only this file has, so whoever opens it finds
//! docs, files and actions as any host has them.

mod code;
mod commands;
mod imports;
mod moving;
mod stage;
mod write;

use std::fs;
use std::io;
use std::path::{ Path , PathBuf };

use anyhow::Result;
use jiff::Timestamp;
use serde::{ Deserialize , Serialize };

pub use self::imports::ForApp;
pub use self::moving::{ Moving , PATH , check_phrase };
pub use self::stage::{ Stage , unpack };
pub use self::write::{ Export , Wanted };
use crate::encryption::Uuid;
use crate::log;
use crate::people::Along;
use crate::pieces::PieceKind;
use crate::store::{
	ACCOUNT_KEYS , ACCOUNT_PUBLIC , ACTION_NOTES , ACTION_NUMBERS , ACTION_PARTS , ACTION_STACKS ,
	ACTIONS , ACTIONS_BY , ACTIONS_OF_DOC , BOX_ENTRIES , BOX_TIMES , BOXES , Bucket , COLLECTIONS ,
	COPIES , COPY_BODY , DOC_BODY , DOC_CHANGES , DOC_IDS , DOC_INDEX , DOC_META , FILES , FILES_OF_DOC ,
	HOLDERS , HOST_FILE , KNOWN_PEOPLE , LIST_CHANGES , LIST_HEADS , LIST_KEYS , LIST_NUMBERS ,
	LIST_OLDER , LISTS , LISTS_OF , OWNER_LISTS , OWNER_RECOVERY , PERMITS , PERSON_HOLDERS ,
	PERSON_KEYS , PERSON_LISTS , PERSON_PUBLIC , PERSON_RECOVERY , RIGHTS , RIGHTS_LISTS , STANDS ,
	TO_DELETE , VOUCHERS , WENT , private_folder ,
};

/// What it says about itself, as the first thing in it.
const ABOUT: &str = "export.json";
/// The app's own `config.yaml`.
const APP: &str = "app.yaml";
/// The records of the instance.
const INSTANCE: &str = "instance.db";

/// Which records of `host.db` come along: whatever says who the owner is, and the keys of the
/// accounts, which only the owner's devices, passkeys and recovery key open.
const HOST_RECORDS: [ Bucket; 13 ] = [
	OWNER_LISTS ,
	HOLDERS ,
	ACCOUNT_KEYS ,
	ACCOUNT_PUBLIC ,
	OWNER_RECOVERY ,
	WENT ,
	PERSON_LISTS ,
	PERSON_HOLDERS ,
	PERSON_KEYS ,
	PERSON_RECOVERY ,
	PERSON_PUBLIC ,
	KNOWN_PEOPLE ,
	VOUCHERS ,
];
/// The same for the instance.
const INSTANCE_RECORDS: [ Bucket; 32 ] = [
	COLLECTIONS ,
	DOC_META ,
	DOC_BODY ,
	DOC_IDS ,
	DOC_INDEX ,
	DOC_CHANGES ,
	COPIES ,
	COPY_BODY ,
	TO_DELETE ,
	FILES ,
	FILES_OF_DOC ,
	PERMITS ,
	RIGHTS ,
	RIGHTS_LISTS ,
	ACTIONS ,
	ACTION_PARTS ,
	ACTION_NOTES ,
	ACTIONS_BY ,
	ACTIONS_OF_DOC ,
	ACTION_STACKS ,
	ACTION_NUMBERS ,
	LISTS ,
	LIST_HEADS ,
	LIST_KEYS ,
	LIST_OLDER ,
	LISTS_OF ,
	LIST_NUMBERS ,
	LIST_CHANGES ,
	STANDS ,
	BOXES ,
	BOX_ENTRIES ,
	BOX_TIMES ,
];

/// What an export says about itself.
#[ derive( Clone , Debug , Serialize , Deserialize ) ]
pub struct About {
	pub id: Uuid ,
	/// The moment that it shows.
	pub at: Timestamp ,
	/// The commit of the host that made it.
	pub commit: String ,
	/// What its databases are sealed with. It is as secret as what is in them.
	secret: String ,
	pub instance: Of ,
	/// Who has it, with the accounts.
	pub( crate ) owner: Along ,
	/// The account of which it has the docs, if it is for somebody who goes to another host.
	#[ serde( default ) ]
	pub account: Option<OfAccount> ,
	/// Whether all of an app is in it, and not only some of its data.
	pub app: Option<OfApp> ,
	pub collections: Vec<OfCollection> ,
	pub pieces: Vec<OfPiece> ,
	/// The names of the secrets that its lambdas list. What they are is never in it.
	pub secrets: Vec<String> ,
	/// Everything that comes after this, in its order, with how large it is.
	parts: Vec<( String , u64 )> ,
}

/// The instance that it is from.
#[ derive( Clone , Debug , Serialize , Deserialize ) ]
pub struct Of {
	pub id: Uuid ,
	pub name: String ,
}

#[ derive( Clone , Debug , Serialize , Deserialize ) ]
pub struct OfAccount {
	pub id: Uuid ,
	pub name: String ,
}

#[ derive( Clone , Debug , Serialize , Deserialize ) ]
pub struct OfApp {
	pub id: Uuid ,
	pub slug: String ,
	pub name: String ,
}

#[ derive( Clone , Debug , Serialize , Deserialize ) ]
pub struct OfCollection {
	pub id: Uuid ,
	pub name: String ,
	/// Whether its docs are in it. Those of a collection for throwaway docs are not.
	pub has_docs: bool ,
}

/// One version of a page or a lambda.
#[ derive( Clone , Debug , Serialize , Deserialize ) ]
pub struct OfPiece {
	pub repo: String ,
	/// Inside the repo, such as `pages/todo-board`.
	pub path: String ,
	pub kind: PieceKind ,
	pub version: Uuid ,
	pub commit: String ,
	/// The settings of its repo.
	pub defaults: String ,
}

impl About {
	/// The names of everything that has to come after it. There is nothing in a file that is not
	/// in here, so no name can lead anywhere else.
	fn names( &self , files: &[ Uuid ] ) -> Vec<String> {
		let mut names = Vec::new();
		names.extend( self.app.iter().map( |_| APP.to_owned() ) );
		names.extend( self.collections.iter().map( |one| format!( "collections/{}.yaml" , one.id ) ) );
		let mut versions: Vec<_> = self.pieces.iter().map( |one| one.version ).collect();
		versions.sort_unstable();
		versions.dedup();
		names.extend( versions.iter().map( |id| format!( "versions/{id}.tar" ) ) );
		names.extend( [ HOST_FILE.to_owned() , INSTANCE.to_owned() ] );
		names.extend( files.iter().map( |id| format!( "files/{id}" ) ) );
		names
	}

	/// The attached files that it has, each with how large it is on the disk.
	fn files( &self ) -> Vec<( Uuid , u64 )> {
		let read = |( name , size ): &( String , u64 )| {
			Some( ( name.strip_prefix( "files/" )?.parse().ok()? , *size ) )
		};
		self.parts.iter().filter_map( read ).collect()
	}
}

/// A folder that is only needed for a while. It goes with this.
#[ derive( Debug ) ]
struct Room( PathBuf );

impl Room {
	/// What an earlier run has left there goes first.
	fn new( path: PathBuf ) -> Result<Self> {
		remove_folder( &path )?;
		private_folder( &path )?;
		Ok( Self( path ) )
	}

	fn path( &self ) -> &Path {
		&self.0
	}

	/// Leaves the folder there.
	fn keep( mut self ) -> PathBuf {
		std::mem::take( &mut self.0 )
	}
}

impl Drop for Room {
	fn drop( &mut self ) {
		if !self.0.as_os_str().is_empty()
			&& let Err( error ) = remove_folder( &self.0 )
		{
			log!( "[error] {} is still there: {error}" , self.0.display() );
		}
	}
}

fn remove_folder( path: &Path ) -> io::Result<()> {
	match fs::remove_dir_all( path ) {
		Err( error ) if error.kind() != io::ErrorKind::NotFound => Err( error ) ,
		_ => Ok( () ) ,
	}
}
