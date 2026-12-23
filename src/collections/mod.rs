//! The collections of one instance. Each is a `config.yaml` in a folder of its own,
//! and a record in the instance's database that finds that folder.

mod file;

use std::collections::BTreeMap;
use std::collections::btree_map::Entry;
use std::fs;
use std::path::PathBuf;
use std::sync::{ Arc , RwLock };

use anyhow::{ Context as _ , Result , anyhow , bail };
use serde::{ Deserialize , Serialize };

use crate::encryption::Uuid;
use crate::files::write_new;
use crate::log;
use crate::store::{ COLLECTIONS , Database , private_folder };
use crate::yaml::Problem;

/// A group of docs with settings of its own.
#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub struct Collection {
     pub id: Uuid ,
     /// No other in the instance has it.
     pub name: String ,
}

/// What the database has of a collection. The rest is in its file.
#[ derive( Debug , PartialEq , Serialize , Deserialize ) ]
struct Record {
     name: String ,
}

/// Every collection of an instance, by its name.
#[ derive( Debug ) ]
pub struct Collections {
     /// Has one folder for each.
     folder: PathBuf ,
     all: RwLock<BTreeMap<String , Arc<Collection>>> ,
}

impl Collections {
     /// Reads the file of every collection in the database, and copies the names from
     /// there.
     ///
     /// # Errors
     ///
     /// If a file is missing or wrong. It names the file.
     pub fn open( folder: PathBuf , database: &Database ) -> Result<Self> {
          let mut all: BTreeMap<String , Arc<Collection>> = BTreeMap::new();
          for ( place , record ) in database.view( |tx| tx.all::<Record>( COLLECTIONS ) )? {
               let id = Uuid::from_slice( &place )?;
               let path = folder.join( id.to_string() ).join( "config.yaml" );
               let name = fs::read_to_string( &path )
                    .map_err( Into::into )
                    .and_then( |text| read( &text ) )
                    .with_context( || path.display().to_string() )?;
               if record.name != name {
                    database.update( |tx| {
                         tx.put( COLLECTIONS , &place , &Record { name: name.clone() } )
                    } )?;
               }
               match all.entry( name ) {
                    Entry::Occupied( other ) => bail!(
                         "the collections {} and {id} both have the name {}" ,
                         other.get().id ,
                         other.key()
                    ) ,
                    Entry::Vacant( free ) => {
                         let name = free.key().clone();
                         free.insert( Arc::new( Collection { id , name } ) );
                    }
               }
          }
          Ok( Self { folder , all: RwLock::new( all ) } )
     }

     /// Finds a collection by its name.
     ///
     /// # Panics
     ///
     /// If another thread panicked while it changed the list.
     #[ must_use ]
     pub fn find( &self , name: &str ) -> Option<Arc<Collection>> {
          self.all.read().expect( "nothing panics with this lock" ).get( name ).cloned()
     }

     /// Makes a collection from the text of its `config.yaml`. `database` is the one
     /// of the same instance.
     ///
     /// # Errors
     ///
     /// If the text is wrong or the name is taken.
     ///
     /// # Panics
     ///
     /// As `find`.
     pub fn add( &self , text: &str , database: &Database ) -> Result<Arc<Collection>> {
          let name = read( text )?;
          // Held to the end, so that two with one name cannot be made at once.
          let mut all = self.all.write().expect( "nothing panics with this lock" );
          if all.contains_key( &name ) {
               bail!( "there is already a collection with the name {name}" );
          }
          let id = Uuid::random();
          let folder = self.folder.join( id.to_string() );
          // The file comes first. If the host stops before the database knows it, a
          // folder without use is left.
          let make = || {
               private_folder( &folder )?;
               write_new( &folder.join( "config.yaml" ) , text.as_bytes() )?;
               database
                    .update( |tx| tx.put( COLLECTIONS , id.as_bytes() , &Record { name: name.clone() } ) )
          };
          if let Err( error ) = make() {
               if let Err( left ) = fs::remove_dir_all( &folder ) {
                    log!( "[error] the unfinished collection {id} is still there: {left}" );
               }
               return Err( error );
          }
          let made = Arc::new( Collection { id , name: name.clone() } );
          all.insert( name , Arc::clone( &made ) );
          Ok( made )
     }
}

/// Reads the name from a collection's file, and logs the warnings about it.
fn read( text: &str ) -> Result<String> {
     let lines = |problems: Vec<Problem>| {
          problems.iter().map( ToString::to_string ).collect::<Vec<_>>().join( "\n  " )
     };
     let ( name , warnings ) = file::parse( text ).map_err( |problems| anyhow!( lines( problems ) ) )?;
     for warning in warnings {
          log!( "[config] warning: the collection {name}: {warning}" );
     }
     Ok( name )
}

#[ cfg( test ) ]
mod tests {
     use std::thread;

     use tempfile::TempDir;

     use super::*;
     use crate::encryption::{ HostKeys , Key };

     fn text( name: &str ) -> String {
          format!( "name: {name}\nnew_docs: {{encryption: host-readable}}\n" )
     }

     fn database( folder: &TempDir ) -> Database {
          let id = Uuid( [ 1; 16 ] );
          let keys = HostKeys::new( Key::from_hex( &"07".repeat( 32 ) ).unwrap() ).instance( id );
          Database::open_instance( folder.path() , id , &keys ).unwrap()
     }

     fn open( folder: &TempDir , database: &Database ) -> Result<Collections> {
          Collections::open( folder.path().join( "collections" ) , database )
     }

     #[ test ]
     fn they_are_there_after_a_restart() {
          let folder = TempDir::new().unwrap();
          let database = database( &folder );
          let collections = open( &folder , &database ).unwrap();
          let cards = collections.add( &text( "cards" ) , &database ).unwrap();
          let boards = collections.add( &text( "boards" ) , &database ).unwrap();
          assert!( collections.add( &text( "cards" ) , &database ).is_err() );
          assert!( collections.add( "name: other" , &database ).is_err() );
          assert_eq!( fs::read_dir( &collections.folder ).unwrap().count() , 2 );

          let again = open( &folder , &database ).unwrap();
          assert_eq!( again.find( "cards" ) , Some( cards.clone() ) );
          assert_eq!( ( again.find( "other" ) , again.find( "" ) ) , ( None , None ) );

          // The name in the file is the one that counts.
          let file = again.folder.join( cards.id.to_string() ).join( "config.yaml" );
          fs::write( &file , text( "tasks" ) ).unwrap();
          let renamed = open( &folder , &database ).unwrap();
          assert_eq!( renamed.find( "tasks" ).unwrap().id , cards.id );
          assert!( renamed.find( "cards" ).is_none() );
          let record: Option<Record> =
               database.view( |tx| tx.get( COLLECTIONS , cards.id.as_bytes() ) ).unwrap();
          assert_eq!( record , Some( Record { name: "tasks".to_owned() } ) );

          fs::write( &file , text( "boards" ) ).unwrap();
          let error = open( &folder , &database ).unwrap_err().to_string();
          assert!( error.contains( &boards.id.to_string() ) && error.contains( &cards.id.to_string() ) );
          fs::remove_file( &file ).unwrap();
          assert!( format!( "{:#}" , open( &folder , &database ).unwrap_err() ).contains( "config.yaml" ) );
     }

     #[ test ]
     fn one_name_made_at_once_is_made_once() {
          let folder = TempDir::new().unwrap();
          let database = database( &folder );
          let collections = open( &folder , &database ).unwrap();
          let made = thread::scope( |scope| {
               let add = || collections.add( &text( "cards" ) , &database ).is_ok();
               let threads: Vec<_> = ( 0..8 ).map( |_| scope.spawn( add ) ).collect();
               threads.into_iter().map( |one| one.join().unwrap() ).filter( |ok| *ok ).count()
          } );
          assert_eq!( made , 1 );
     }
}
