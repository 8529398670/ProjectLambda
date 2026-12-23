//! The apps: which pages each has, who may open them, and what opening one gives.

mod file;
mod open;
mod paths;
#[ cfg( test ) ]
mod tests;

use std::collections::{ BTreeMap , BTreeSet };
use std::fs;
use std::path::{ Path , PathBuf };
use std::sync::{ Arc , Mutex , PoisonError , RwLock };

use anyhow::{ Context as _ , Result };
use serde::{ Deserialize , Serialize };

use crate::encryption::Uuid;
use crate::files::{ write_new , write_over };
use crate::json::Json;
use crate::log;
use crate::people::People;
use crate::pieces::{ Piece , PieceKind , Pieces };
use crate::store::{ APPS , private_folder };
use crate::yaml::Problem;

/// One app, with everything its file names already found.
#[ derive( Debug ) ]
struct App {
     name: String ,
     /// No other app has it.
     slug: String ,
     icon: Option<String> ,
     color: Option<String> ,
     description: Option<String> ,
     /// Whether the home screen shows it.
     listed: bool ,
     /// Who has it. A plain address means the first.
     instances: Vec<Uuid> ,
     /// By their paths in the app.
     pages: BTreeMap<String , Arc<Piece>> ,
     /// Those the file lists. Its pages can list others.
     lambdas: Vec<Arc<Piece>> ,
}

/// What `host.db` has of an app. The rest is in the app's own `config.yaml`.
#[ derive( Debug , PartialEq , Eq , Serialize , Deserialize ) ]
struct Record {
     slug: String ,
}

/// Every app of the host.
pub struct Apps {
     people: Arc<People> ,
     pieces: Pieces ,
     /// Has one folder for each app.
     folder: PathBuf ,
     /// By their slugs.
     all: RwLock<BTreeMap<String , Arc<App>>> ,
     /// Lets one app be added at a time.
     adding: Mutex<()> ,
}

/// What `host add-app` did.
#[ derive( Debug , PartialEq , Eq ) ]
pub struct Added {
     pub name: String ,
     pub slug: String ,
     /// Whether there was an app with this slug.
     pub replaced: bool ,
     /// The collections it made, each with the short name of its instance in front,
     /// such as `home/cards`.
     pub collections: Vec<String> ,
}

impl From<Added> for Json {
     fn from( added: Added ) -> Self {
          Self::object( [
               ( "name" , added.name.into() ) ,
               ( "slug" , added.slug.into() ) ,
               ( "replaced" , added.replaced.into() ) ,
               ( "collections" , added.collections.into() ) ,
          ] )
     }
}

impl Apps {
     /// Reads every app. One that cannot be opened, such as after a page was
     /// removed, is named in the log and stops nothing else.
     ///
     /// # Errors
     ///
     /// Those of the database.
     pub fn open( data_dir: &Path , people: Arc<People> , pieces: Pieces ) -> Result<Self> {
          let folder = data_dir.join( "apps" );
          let instances = people.instance_names();
          let database = people.database();
          let mut all: BTreeMap<String , Arc<App>> = BTreeMap::new();
          for ( place , record ) in database.view( |tx| tx.all::<Record>( APPS ) )? {
               let path = file_of( &folder , Uuid::from_slice( &place )? );
               let read = fs::read_to_string( &path ).map_err( |error| error.to_string() );
               let parsed = read.and_then( |text| {
                    file::parse( &text , &pieces , &instances ).map_err( |problems| lines( &problems ) )
               } );
               let app = match parsed {
                    Ok( ( app , _ ) ) if all.contains_key( &app.slug ) => {
                         let slug = &app.slug;
                         log!(
                              "[apps] {} is left out: another app has the slug {slug}" ,
                              path.display()
                         );
                         continue;
                    }
                    Ok( ( app , _ ) ) => app ,
                    Err( reason ) => {
                         log!( "[apps] {} is left out: {reason}" , path.display() );
                         continue;
                    }
               };
               if record.slug != app.slug {
                    let record = Record { slug: app.slug.clone() };
                    database.update( |tx| tx.put( APPS , &place , &record ) )?;
               }
               all.insert( app.slug.clone() , Arc::new( app ) );
          }
          let ( all , adding ) = ( RwLock::new( all ) , Mutex::default() );
          Ok( Self { people , pieces , folder , all , adding } )
     }

     /// Every page and lambda there is.
     #[ must_use ]
     pub fn pieces( &self ) -> &Pieces {
          &self.pieces
     }

     fn find( &self , slug: &str ) -> Option<Arc<App>> {
          self.all.read().expect( "nothing panics with this lock" ).get( slug ).cloned()
     }

     /// All apps, by slug.
     fn list( &self ) -> Vec<Arc<App>> {
          self.all.read().expect( "nothing panics with this lock" ).values().cloned().collect()
     }

     /// Adds an app from the text of its `config.yaml`, or replaces the one with the
     /// same slug, and makes the collections that it needs and are not there. If the
     /// file names no instance, the app is for the host's first one, and that is
     /// written into it.
     ///
     /// The inner error has everything that is wrong in the file. Then nothing was
     /// changed.
     ///
     /// # Errors
     ///
     /// Those of the disk. Adding the app again carries on where it stopped.
     ///
     /// # Panics
     ///
     /// If another thread panicked while it changed the list.
     pub fn add( &self , text: &str ) -> Result<Result<Added , Vec<Problem>>> {
          // Nothing is kept inside the lock, so a panic leaves nothing broken in it.
          let _one_at_a_time = self.adding.lock().unwrap_or_else( PoisonError::into_inner );
          let instances = self.people.instance_names();
          let mut text = text.to_owned();
          if !file::names_instances( &text ) {
               // Setup makes one, and nothing makes a second one yet.
               let Some( first ) = instances.keys().next() else {
                    let message = "the host has no instance yet. Finish setup first".to_owned();
                    return Ok( Err( vec![ Problem { line: 0 , message } ] ) );
               };
               if !text.is_empty() && !text.ends_with( '\n' ) {
                    text.push( '\n' );
               }
               text += &format!( "instances: [{first}]\n" );
          }
          let ( app , warnings ) = match file::parse( &text , &self.pieces , &instances ) {
               Ok( parsed ) => parsed ,
               Err( problems ) => return Ok( Err( problems ) ) ,
          };
          for warning in warnings {
               log!( "[apps] warning: {}: {warning}" , app.slug );
          }

          // They come first, so that an app that can be opened has all of them.
          let collections = self.make_collections( &app )?;
          let replaced = self.save( &app.slug , &text )?;
          let ( name , slug ) = ( app.name.clone() , app.slug.clone() );
          let mut all = self.all.write().expect( "nothing panics with this lock" );
          all.insert( slug.clone() , Arc::new( app ) );
          Ok( Ok( Added { name , slug , replaced , collections } ) )
     }

     /// Makes the collections that the app's pages and lambdas list, in each of its
     /// instances. Gives the names of the new ones.
     fn make_collections( &self , app: &App ) -> Result<Vec<String>> {
          let mut names = BTreeSet::new();
          let called = app.pages.values().flat_map( |page| &page.lambdas );
          let called = called.filter_map( |name| self.pieces.find( name , PieceKind::Lambda ).ok() );
          for piece in app.pages.values().chain( &app.lambdas ).chain( called ) {
               names.extend( piece.collections.keys() );
          }
          let mut made = Vec::new();
          for id in &app.instances {
               let instance = self.people.instance( *id ).context( "an instance is gone" )?;
               for name in &names {
                    if instance.collections.find( name ).is_none() {
                         // In quotes, because a name such as null is something else.
                         let name = Json::from( name.as_str() );
                         let text =
                              format!( "name: {name}\nnew_docs: {{encryption: host-readable}}\n" );
                         let new = instance.collections.add( &text , &instance.database )?;
                         made.push( format!( "{}/{}" , instance.short_name , new.name ) );
                    }
               }
          }
          Ok( made )
     }

     /// Writes an app's file, and says whether it took the place of another one.
     fn save( &self , slug: &str , text: &str ) -> Result<bool> {
          let database = self.people.database();
          // Also finds an app that was left out at the start, so that it can be mended.
          let known = database.view( |tx| tx.all::<Record>( APPS ) )?;
          if let Some( ( place , _ ) ) = known.iter().find( |( _ , record )| record.slug == slug ) {
               write_over( &file_of( &self.folder , Uuid::from_slice( place )? ) , text.as_bytes() )?;
               return Ok( true );
          }
          let id = Uuid::random();
          let path = file_of( &self.folder , id );
          // The file comes first. If the host stops before host.db knows it, a folder
          // without use is left.
          private_folder( path.parent().context( "it has no folder" )? )?;
          write_new( &path , text.as_bytes() )?;
          let record = Record { slug: slug.to_owned() };
          database.update( |tx| tx.put( APPS , id.as_bytes() , &record ) )?;
          Ok( false )
     }
}

fn file_of( folder: &Path , id: Uuid ) -> PathBuf {
     folder.join( id.to_string() ).join( "config.yaml" )
}

fn lines( problems: &[ Problem ] ) -> String {
     problems.iter().map( Problem::to_string ).collect::<Vec<_>>().join( "; " )
}
