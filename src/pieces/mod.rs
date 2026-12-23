//! The pages and lambdas in the repos. They are found once, when the host starts.

mod file;
mod folder;
#[ cfg( test ) ]
mod tests;

use std::collections::{ BTreeMap , BTreeSet , HashMap };
use std::fs;
use std::io;
use std::os::unix::fs::PermissionsExt as _;
use std::path::{ Path , PathBuf };
use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use bytes::Bytes;
use serde::{ Deserialize , Serialize };

pub( crate ) use file::{ LONGEST_CALL , full_name };

use crate::config::Repo;
use crate::encryption::Uuid;
use crate::json::Object;
use crate::store::{ Database , PIECES };
use crate::wire::Access;
use crate::yaml::Problem;
use crate::{ language , log , names };
use file::Declared;
use folder::SETTINGS;

#[ derive( Clone , Copy , Debug , PartialEq , Eq , Hash , Serialize , Deserialize ) ]
#[ serde( rename_all = "lowercase" ) ]
pub enum PieceKind {
     Page ,
     Lambda ,
}

impl PieceKind {
     /// The folder of a repo that has all of this kind.
     #[ must_use ]
     pub fn parent( self ) -> &'static str {
          match self {
               Self::Page => "pages" ,
               Self::Lambda => "lambdas" ,
          }
     }
}

/// A page or a lambda that can be used.
#[ derive( Debug ) ]
pub struct Piece {
     /// It stays the same for as long as the folder has its name.
     pub id: Uuid ,
     /// Such as `tools/pages/todo-board`.
     pub name: String ,
     pub kind: PieceKind ,
     pub folder: PathBuf ,
     /// The collections it lists.
     pub collections: BTreeMap<String , Access> ,
     /// The full names of the lambdas a page lists. They do not have to be there.
     pub lambdas: BTreeSet<String> ,
     /// How long one call of a lambda may take.
     pub timeout: Duration ,
     /// The texts of a page, by their dotted names.
     pub texts: Object ,
     /// The files of a page, by their paths in its folder.
     pub files: BTreeMap<String , Bytes> ,
}

impl Piece {
     /// The name of the repo it is in.
     #[ must_use ]
     pub fn repo( &self ) -> &str {
          self.name.split( '/' ).next().unwrap_or_default()
     }
}

/// What `host.db` has of a page or a lambda. It is kept when the folder is gone, so
/// one that comes back is still the same.
#[ derive( Clone , Debug , PartialEq , Eq , Hash , Serialize , Deserialize ) ]
struct Record {
     repo: String ,
     /// Inside the repo, such as `pages/todo-board`.
     path: String ,
     kind: PieceKind ,
}

/// Every page and lambda there is.
#[ derive( Debug , Default ) ]
pub struct Pieces {
     /// By their full names.
     all: BTreeMap<String , Arc<Piece>> ,
     /// Why the others are not here. A whole repo can be one too.
     refused: BTreeMap<String , String> ,
}

/// One folder, before it has its UUID.
struct Found {
     record: Record ,
     folder: PathBuf ,
     declared: Declared ,
     texts: Object ,
     files: BTreeMap<String , Bytes> ,
}

impl Pieces {
     /// Finds and checks everything in the folders of the repos. What is wrong with
     /// one of them goes to the log and stops nothing else.
     ///
     /// # Errors
     ///
     /// Those of the database.
     pub fn read( repos: &[ Repo ] , database: &Database ) -> Result<Self> {
          let mut refused = BTreeMap::new();
          let mut found = Vec::new();
          for repo in repos {
               if let Err( reason ) = read_repo( repo , &mut found , &mut refused ) {
                    refused.insert( repo.name.clone() , reason );
               }
          }
          for ( name , reason ) in &refused {
               log!( "[pieces] {name} is not imported: {reason}" );
          }

          let ids = give_ids( &found , database )?;
          let mut all = BTreeMap::new();
          for one in found {
               let Found { record , folder , declared , texts , files } = one;
               let ( id , name ) = ( ids[ &record ] , format!( "{}/{}" , record.repo , record.path ) );
               let Declared { collections , lambdas , timeout } = declared;
               let kind = record.kind;
               let piece =
                    Piece { id , name , kind , folder , collections , lambdas , timeout , texts , files };
               all.insert( piece.name.clone() , Arc::new( piece ) );
          }
          let pieces = Self { all , refused };
          for piece in pieces.all.values() {
               for lambda in &piece.lambdas {
                    if let Err( reason ) = pieces.find( lambda , PieceKind::Lambda ) {
                         log!( "[pieces] warning: {} lists a lambda, but {reason}" , piece.name );
                    }
               }
          }
          Ok( pieces )
     }

     /// Finds a page or a lambda by its full name.
     ///
     /// # Errors
     ///
     /// With the reason why it is not there, for the owner.
     pub fn find( &self , name: &str , kind: PieceKind ) -> Result<&Arc<Piece> , String> {
          if let Some( piece ) = self.all.get( name ).filter( |piece| piece.kind == kind ) {
               return Ok( piece );
          }
          let repo = name.split( '/' ).next().unwrap_or_default();
          let reason = [ name , repo ].iter().find_map( |name| self.refused.get( *name ) );
          Err( match reason {
               Some( reason ) => format!( "{name} is not imported: {reason}" ) ,
               None => format!( "there is no {name}" ) ,
          } )
     }

     /// Every page and lambda, by name.
     pub fn iter( &self ) -> impl Iterator<Item = &Arc<Piece>> {
          self.all.values()
     }
}

/// Gives a UUID to every folder that has none yet.
fn give_ids( found: &[ Found ] , database: &Database ) -> Result<HashMap<Record , Uuid>> {
     let mut ids = HashMap::new();
     for ( place , record ) in database.view( |tx| tx.all::<Record>( PIECES ) )? {
          ids.insert( record , Uuid::from_slice( &place )? );
     }
     let new: Vec<_> =
          found.iter().map( |one| &one.record ).filter( |one| !ids.contains_key( *one ) ).collect();
     if !new.is_empty() {
          let made: Vec<_> = new.into_iter().map( |one| ( one.clone() , Uuid::random() ) ).collect();
          database.update( |tx| {
               made.iter().try_for_each( |( record , id )| tx.put( PIECES , id.as_bytes() , record ) )
          } )?;
          ids.extend( made );
     }
     Ok( ids )
}

/// Reads one repo. An error is about all of it.
fn read_repo(
     repo: &Repo ,
     found: &mut Vec<Found> ,
     refused: &mut BTreeMap<String , String> ,
) -> Result<() , String> {
     let shown = repo.folder.display();
     if !repo.folder.is_dir() {
          return Err( format!( "there is no folder {shown}" ) );
     }
     if repo.folder.join( SETTINGS ).exists() {
          return Err( "a config.yaml for the whole repo is not supported yet".to_owned() );
     }
     let mut parents = 0;
     for kind in [ PieceKind::Page , PieceKind::Lambda ] {
          let parent = repo.folder.join( kind.parent() );
          let entries = match fs::read_dir( &parent ) {
               Err( error ) if error.kind() == io::ErrorKind::NotFound => continue ,
               other => other.map_err( |error| format!( "{}: {error}" , parent.display() ) )? ,
          };
          parents += 1;
          for entry in entries {
               let entry = entry.map_err( |error| format!( "{}: {error}" , parent.display() ) )?;
               let folder = entry.path();
               let name = entry.file_name().to_string_lossy().into_owned();
               // The host ignores everything but folders. A link to one was meant to be
               // one, so that is said.
               if name.starts_with( '.' ) || !folder.is_dir() {
                    continue;
               }
               let path = format!( "{}/{name}" , kind.parent() );
               let full = format!( "{}/{path}" , repo.name );
               let outcome = if names::is_plain( &name ) && !folder.is_symlink() {
                    read_piece( &repo.name , &full , kind , &folder )
               } else if folder.is_symlink() {
                    Err( "it is a link and not a folder".to_owned() )
               } else {
                    Err( "its name can have only lowercase letters, digits, - and _".to_owned() )
               };
               match outcome {
                    Err( reason ) => drop( refused.insert( full , reason ) ) ,
                    Ok( ( declared , texts , files ) ) => {
                         let record = Record { repo: repo.name.clone() , path , kind };
                         found.push( Found { record , folder , declared , texts , files } );
                    }
               }
          }
     }
     if parents == 0 {
          return Err( format!( "{shown} has no folder pages/ or lambdas/" ) );
     }
     Ok( () )
}

type Read = ( Declared , Object , BTreeMap<String , Bytes> );

/// Reads and checks the folder of one page or lambda.
fn read_piece( repo: &str , name: &str , kind: PieceKind , folder: &Path ) -> Result<Read , String> {
     let ( mut texts , mut files ) = ( Object::new() , BTreeMap::new() );
     match kind {
          PieceKind::Lambda => check_main( folder )? ,
          PieceKind::Page => {
               let found = folder::read( folder )?;
               if !found.files.contains_key( "index.html" ) {
                    return Err( "it has no index.html".to_owned() );
               }
               for warning in found.warnings {
                    log!( "[pieces] warning: {name}: {warning}" );
               }
               files = found.files;
               if let Some( raw ) = files.get( "language.yaml" ) {
                    let text = str::from_utf8( raw ).map_err( |_| "language.yaml is not UTF-8" )?;
                    texts = language::read( text ).map_err( |one| format!( "language.yaml: {one}" ) )?;
               }
          }
     }
     let text = match fs::read_to_string( folder.join( SETTINGS ) ) {
          Ok( text ) => text ,
          Err( error ) if error.kind() == io::ErrorKind::NotFound => {
               // Some .gitignore files skip every config.yaml.
               log!( "[pieces] warning: {name} has no config.yaml, so it reaches nothing" );
               String::new()
          }
          Err( error ) => return Err( format!( "config.yaml cannot be read: {error}" ) ) ,
     };
     let ( declared , warnings ) = file::parse( &text , kind , repo ).map_err( |problems| {
          let lines: Vec<_> = problems.iter().map( Problem::to_string ).collect();
          format!( "config.yaml: {}" , lines.join( "; " ) )
     } )?;
     for warning in warnings {
          log!( "[pieces] warning: {name}: config.yaml: {warning}" );
     }
     Ok( ( declared , texts , files ) )
}

/// Checks that a lambda has something to start.
fn check_main( folder: &Path ) -> Result<() , String> {
     let there = |name: &&str| folder.join( name ).is_file();
     let mains: Vec<_> = [ "main" , "main.wasm" , "main.js" ].into_iter().filter( there ).collect();
     match mains.as_slice() {
          [] => Err( "it has no main".to_owned() ) ,
          [ "main" ] => {
               let found = fs::metadata( folder.join( "main" ) )
                    .map_err( |error| format!( "main cannot be read: {error}" ) )?;
               if found.permissions().mode() & 0o111 == 0 {
                    return Err( "its main is not executable. Run: chmod +x main".to_owned() );
               }
               Ok( () )
          }
          [ one ] => Err( format!( "{one} is not supported yet" ) ) ,
          several => Err( format!( "it has more than one of {}" , several.join( ", " ) ) ) ,
     }
}
