use anyhow::Result;
use jiff::{ SignedDuration , Timestamp };
use serde::{ Deserialize , Serialize };

use super::{ People , ROLE_OWNER , read_person };
use crate::encryption::{ SecretHash , Uuid , csrf_token };
use crate::json::Json;
use crate::keys::{ Credential , HOST_SCOPE };
use crate::store::{ SESSIONS , Tx , WriteTx };
use crate::wire::Call;

/// One browser that is signed in. It has no end of its own.
#[ derive( Clone , Debug , Serialize , Deserialize ) ]
pub( super ) struct Session {
     pub person: Uuid ,
     pub hash: SecretHash ,
     made: Timestamp ,
     used: Timestamp ,
     browser: String ,
}

/// How many characters are kept of what a browser calls itself.
const LONGEST_BROWSER: usize = 300;

/// How old a cookie gets before the browser is sent it again. Browsers drop one
/// after 400 days.
const RENEW_AFTER: SignedDuration = SignedDuration::from_hours( 24 );

impl People {
     /// Gives the cookie.
     pub( super ) fn new_session( &self , tx: &WriteTx , person: Uuid , browser: &str ) -> Result<String> {
          let credential = Credential::new( HOST_SCOPE );
          let now = ( self.now )();
          let session = Session {
               person ,
               hash: credential.hash() ,
               made: now ,
               used: now ,
               browser: browser.chars().take( LONGEST_BROWSER ).collect() ,
          };
          tx.put( SESSIONS , credential.id.as_bytes() , &session )?;
          Ok( credential.reveal() )
     }

     /// Finds a session that has not been noted as in use for a day.
     fn old_session( &self , tx: &Tx , id: Uuid ) -> Result<Option<Session>> {
          let session: Option<Session> = tx.get( SESSIONS , id.as_bytes() )?;
          Ok( session.filter( |session| ( self.now )().duration_since( session.used ) >= RENEW_AFTER ) )
     }

     /// Notes that a session is in use and sends its cookie again, once a day.
     ///
     /// # Errors
     ///
     /// Those of the disk.
     pub fn renew( &self , call: &mut Call ) -> Result<()> {
          let id = call.signed_in()?.session;
          if self.database.view( |tx| self.old_session( tx , id ) )?.is_none() {
               return Ok( () );
          }
          let renewed = self.database.update( |tx| {
               // Read again, because it may have ended in between.
               let Some( mut session ) = self.old_session( tx , id )? else { return Ok( false ) };
               session.used = ( self.now )();
               tx.put( SESSIONS , id.as_bytes() , &session )?;
               Ok( true )
          } )?;
          if renewed {
               call.set_cookie = Some( call.cookie.clone() );
          }
          Ok( () )
     }

     pub( super ) fn sign_out( &self , call: &mut Call ) -> Result<Json> {
          let id = call.signed_in()?.session;
          self.database.update( |tx| tx.delete( SESSIONS , id.as_bytes() ) )?;
          call.set_cookie = Some( String::new() );
          Ok( Json::Null )
     }

     pub( super ) fn me( &self , call: &mut Call ) -> Result<Json> {
          let signed_in = call.signed_in()?;
          let person = self.database.view( |tx| read_person( tx , signed_in.person ) )?;
          self.renew( call )?;
          Ok( Json::object( [
               ( "name" , person.name.into() ) ,
               ( "role" , ROLE_OWNER.into() ) ,
               ( "setup_done" , person.setup_done.into() ) ,
               ( "csrf" , csrf_token( &self.keys.csrf , signed_in.session ).into() ) ,
          ] ) )
     }
}
