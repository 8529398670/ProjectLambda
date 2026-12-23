use std::{ fs , io };

use anyhow::{ Context as _ , Result , bail };

use super::Settings;
use crate::encryption::Key;
use crate::files::write_new;
use crate::store::HOST_FILE;

/// Reads `secret.key`, and makes it on the first start. The second value is
/// whether it was made.
///
/// It never makes a new one beside a database that exists: a new key cannot open
/// it, and a start that seemed to work would hide that the key is lost.
///
/// # Errors
///
/// If it is missing beside a database, or is not a key.
pub fn load_secret( settings: &Settings ) -> Result<( Key , bool )> {
     let path = &settings.secret_file;
     let shown = path.display();
     match fs::read_to_string( path ) {
          Ok( text ) => match Key::from_hex( text.trim() ) {
               Some( key ) => Ok( ( key , false ) ) ,
               None => bail!( "{shown} must hold 64 hex characters and nothing else" ) ,
          } ,
          Err( error ) if error.kind() == io::ErrorKind::NotFound => {
               let database = settings.data_dir.join( HOST_FILE );
               // A folder that cannot be read may hold one, so that is an error too.
               if database.try_exists().with_context( || database.display().to_string() )? {
                    bail!(
                         "{shown} is missing, but {} exists, and only that key can open it. Put the \
                          key back from a backup" ,
                         database.display()
                    );
               }
               let key = Key::random();
               write_new( path , format!( "{}\n" , key.to_hex() ).as_bytes() )
                    .with_context( || shown.to_string() )?;
               Ok( ( key , true ) )
          }
          Err( error ) => Err( error ).with_context( || shown.to_string() ) ,
     }
}
