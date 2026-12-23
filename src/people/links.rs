use anyhow::Result;
use jiff::Timestamp;
use serde::{ Deserialize , Serialize };

use super::{ People , Person , find_owner , read_person };
use crate::encryption::{ SecretHash , Uuid };
use crate::json::Json;
use crate::keys::{ Credential , HOST_SCOPE };
use crate::store::{ LINKS , PEOPLE , SESSIONS , Tx };
use crate::wire::{ Call , Failure };

/// A sign-in link. It works once.
#[ derive( Clone , Debug , Serialize , Deserialize ) ]
pub( super ) struct Record {
     /// Who it signs in. A link from `host owner-link` has nobody: it is for whoever
     /// is the owner when it is used, or becomes it.
     person: Option<Uuid> ,
     hash: SecretHash ,
     ends: Timestamp ,
     used: bool ,
}

/// A new link, as it is shown to the person.
#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub struct Link {
     pub address: String ,
     pub ends: Timestamp ,
}

impl From<Link> for Json {
     fn from( link: Link ) -> Self {
          Self::object( [ ( "link" , link.address.into() ) , ( "expires_at" , link.ends.into() ) ] )
     }
}

/// The one answer for a link that is used, expired, unknown or wrong.
pub( super ) fn bad_link() -> Failure {
     Failure::not_found( "This link does not work any more. Ask for a new one." )
}

impl People {
     /// Makes a link for the owner, whoever that turns out to be. Every earlier one
     /// that is not used yet stops working.
     ///
     /// # Errors
     ///
     /// Those of the disk.
     pub fn owner_link( &self ) -> Result<Link> {
          self.new_link( None )
     }

     pub( super ) fn new_link( &self , person: Option<Uuid> ) -> Result<Link> {
          let credential = Credential::new( HOST_SCOPE );
          let now = ( self.now )();
          let ends = Timestamp::from_second( ( now + self.settings.link_lasts ).as_second() )?;
          let record = Record { person , hash: credential.hash() , ends , used: false };
          self.database.update( |tx| {
               // Links that are over are of no use to anyone, so they go now.
               for ( place , found ) in tx.all::<Record>( LINKS )? {
                    let replaced = person.is_none() && found.person.is_none() && !found.used;
                    if found.ends <= now || replaced {
                         tx.delete( LINKS , &place )?;
                    }
               }
               tx.put( LINKS , credential.id.as_bytes() , &record )
          } )?;
          let address =
               format!( "{}/_host/sign-in#link={}" , self.settings.address , credential.reveal() );
          Ok( Link { address , ends } )
     }

     /// Gives the record of a link that works now, and `bad_link` otherwise.
     fn find_link( &self , tx: &Tx , credential: &Credential ) -> Result<Record> {
          let found: Option<Record> = tx.get( LINKS , credential.id.as_bytes() )?;
          let works = |found: &Record| {
               credential.matches( &found.hash ) && !found.used && ( self.now )() < found.ends
          };
          Ok( found.filter( works ).ok_or_else( bad_link )? )
     }

     /// Says what a link would do, and uses nothing up.
     pub( super ) fn look( &self , text: &str , call: &Call ) -> Result<Json> {
          let credential = Credential::parse_host( text ).ok_or_else( bad_link )?;
          self.database.view( |tx| {
               let found = self.find_link( tx , &credential )?;
               let target = target( tx , &found )?;
               let setup_done = target.as_ref().is_some_and( |( _ , person )| person.setup_done );
               // Nobody is switched if it is the same person.
               let same = target.as_ref().map( |( id , _ )| *id );
               let current = match call.signed_in() {
                    Ok( current ) if Some( current.person ) != same => {
                         name_of( &read_person( tx , current.person )? )
                    }
                    _ => None ,
               };
               Ok( Json::object( [
                    ( "kind" , if setup_done { "sign_in" } else { "setup" }.into() ) ,
                    ( "name" , target.and_then( |( _ , person )| name_of( &person ) ).into() ) ,
                    ( "signed_in_as" , current.into() ) ,
               ] ) )
          } )
     }

     /// Signs in with a link. If there is no owner yet, a link from
     /// `host owner-link` makes one. The session that this browser had ends.
     ///
     /// All of it is one transaction, and only one of those runs at a time. So of two
     /// presses one wins, and there is never a second owner.
     pub( super ) fn use_link( &self , text: &str , call: &mut Call ) -> Result<Json> {
          let credential = Credential::parse_host( text ).ok_or_else( bad_link )?;
          let ( next , cookie ) = self.database.update( |tx| {
               let mut found = self.find_link( tx , &credential )?;
               let ( id , person ) = match target( tx , &found )? {
                    Some( target ) => target ,
                    None => {
                         let made = ( Uuid::random() , Person { owner: true , ..Person::default() } );
                         tx.put( PEOPLE , made.0.as_bytes() , &made.1 )?;
                         made
                    }
               };
               found.used = true;
               tx.put( LINKS , credential.id.as_bytes() , &found )?;
               if let Ok( old ) = call.signed_in() {
                    tx.delete( SESSIONS , old.session.as_bytes() )?;
               }
               let cookie = self.new_session( tx , id , &call.browser )?;
               Ok( ( if person.setup_done { "/" } else { "/_host/setup" } , cookie ) )
          } )?;
          call.set_cookie = Some( cookie );
          Ok( Json::object( [ ( "next" , next.into() ) ] ) )
     }
}

/// Who a link signs in, if there is anyone yet.
fn target( tx: &Tx , link: &Record ) -> Result<Option<( Uuid , Person )>> {
     match link.person {
          Some( id ) => Ok( Some( ( id , read_person( tx , id )? ) ) ) ,
          None => find_owner( tx ) ,
     }
}

/// There is none until setup has asked for it.
fn name_of( person: &Person ) -> Option<String> {
     Some( person.name.clone() ).filter( |name| !name.is_empty() )
}
