//! Reads the folder of a page into memory. What is not taken here can never be
//! served, however its address is written.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{ Component , Path };

use bytes::Bytes;

/// The most that the files of one page take. They stay in memory.
const LARGEST_PAGE: u64 = 50_000_000;

/// The settings of a page are not one of its files.
pub( super ) const SETTINGS: &str = "config.yaml";

#[ derive( Debug , Default ) ]
pub( super ) struct PageFolder {
     /// By their paths inside the folder, such as `js/app.js`.
     pub files: BTreeMap<String , Bytes> ,
     pub warnings: Vec<String> ,
     size: u64 ,
}

/// Reads every file of a page. Names that start with a dot and `config.yaml` are
/// left out, and so is a link that leaves the folder.
///
/// # Errors
///
/// With a reason for the owner.
pub( super ) fn read( folder: &Path ) -> Result<PageFolder , String> {
     let mut found = PageFolder::default();
     let read = || {
          let root = folder.canonicalize()?;
          found.add( &root , &root , "" )?;
          Ok( () )
     };
     let outcome: io::Result<()> = { read }();
     outcome.map_err( |error| match error.kind() {
          io::ErrorKind::FileTooLarge => {
               format!( "its files are larger than {} MB together" , LARGEST_PAGE / 1_000_000 )
          }
          _ => format!( "its files cannot be read: {error}" ) ,
     } )?;
     Ok( found )
}

fn is_left_out( name: &str ) -> bool {
     name.starts_with( '.' ) || name.eq_ignore_ascii_case( SETTINGS )
}

impl PageFolder {
     /// Adds what is in `folder`, which is `root` or inside it. `before` is its path
     /// there, with a / at the end.
     fn add( &mut self , root: &Path , folder: &Path , before: &str ) -> io::Result<()> {
          for entry in fs::read_dir( folder )? {
               let entry = entry?;
               let Ok( name ) = entry.file_name().into_string() else {
                    self.warnings.push( format!( "a file in /{before} has a name that is not UTF-8" ) );
                    continue;
               };
               if is_left_out( &name ) {
                    continue;
               }
               let ( path , name ) = ( entry.path() , format!( "{before}{name}" ) );
               let kind = entry.file_type()?;
               if kind.is_dir() {
                    self.add( root , &path , &format!( "{name}/" ) )?;
               } else if kind.is_file() || ( kind.is_symlink() && is_good_link( root , &path ) ) {
                    self.size += fs::metadata( &path )?.len();
                    if self.size > LARGEST_PAGE {
                         return Err( io::ErrorKind::FileTooLarge.into() );
                    }
                    self.files.insert( name , fs::read( &path )?.into() );
               } else {
                    self.warnings.push( format!(
                         "{name} is not served, because it is not a file or a link to one of the page"
                    ) );
               }
          }
          Ok( () )
     }
}

/// Whether a link ends at a file that would be served itself.
fn is_good_link( root: &Path , link: &Path ) -> bool {
     let Ok( target ) = link.canonicalize() else { return false };
     let Ok( inside ) = target.strip_prefix( root ) else { return false };
     let good = |part: Component| part.as_os_str().to_str().is_some_and( |name| !is_left_out( name ) );
     target.is_file() && inside.components().all( good )
}
