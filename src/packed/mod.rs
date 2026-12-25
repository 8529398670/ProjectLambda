//! One app by itself, with the host in the same container. `write` makes such a pack on the host
//! that has the app, and `Pack` is what a host does with one that it finds beside itself.

mod start;
mod write;

use std::collections::BTreeMap;
use std::path::Path;

use jiff::Timestamp;
use serde::{ Deserialize , Serialize };

pub use self::start::Pack;
pub use self::write::Made;
use crate::encryption::Uuid;
use crate::pieces::PieceKind;

/// What it says about itself. A host that finds this file has only this app.
const ABOUT: &str = "pack.json";
/// The app's own `config.yaml`, without what is about the host that it is from.
const APP: &str = "app.yaml";
/// What the owner of the pack begins with.
const EXAMPLE: &str = "config.example.yaml";

#[ derive( Clone , Debug , Serialize , Deserialize ) ]
struct About {
	at: Timestamp ,
	/// The commit of the host that made it.
	commit: String ,
	app: OfApp ,
	collections: Vec<OfCollection> ,
	pieces: Vec<OfPiece> ,
}

#[ derive( Clone , Debug , Serialize , Deserialize ) ]
struct OfApp {
	id: Uuid ,
	slug: String ,
	name: String ,
}

#[ derive( Clone , Debug , Serialize , Deserialize ) ]
struct OfCollection {
	id: Uuid ,
	name: String ,
}

/// A page or a lambda, in the version that was live.
#[ derive( Clone , Debug , Serialize , Deserialize ) ]
struct OfPiece {
	repo: String ,
	/// Inside the repo, such as `pages/todo-board`.
	path: String ,
	kind: PieceKind ,
	version: Uuid ,
	commit: String ,
	/// The settings of its repo.
	defaults: String ,
	/// Every name that leads to it.
	names: Vec<String> ,
	image: Option<OfImage> ,
}

#[ derive( Clone , Debug , Serialize , Deserialize ) ]
struct OfImage {
	id: Uuid ,
	/// The variables that it sets.
	env: BTreeMap<String , String> ,
}

/// Whether a folder has a pack in it.
#[ must_use ]
pub fn is_pack( folder: &Path ) -> bool {
	folder.join( ABOUT ).is_file()
}

fn package( version: Uuid ) -> String {
	format!( "versions/{version}.tar" )
}

fn settings_of( collection: Uuid ) -> String {
	format!( "collections/{collection}.yaml" )
}
