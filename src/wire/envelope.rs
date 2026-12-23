use super::Failure;
use crate::encryption::Uuid;
use crate::json::Json;

/// Every answer: a status, the request's ID, and either a result or an error.
#[ derive( Clone , Debug ) ]
pub struct Envelope {
     pub request_id: Uuid ,
     pub outcome: Result<Json , Failure> ,
     /// The browser's new sign-in cookie, or an empty text to remove the one it
     /// has. It is not part of what is written.
     pub set_cookie: Option<String> ,
}

impl Envelope {
     /// The envelope for a request that never got to a verb.
     #[ must_use ]
     pub fn failed( request_id: Uuid , failure: Failure ) -> Self {
          Self { request_id , outcome: Err( failure ) , set_cookie: None }
     }

     #[ must_use ]
     pub fn status( &self ) -> u16 {
          self.outcome.as_ref().map_or_else( |failure| failure.status , |_| 200 )
     }

     /// Writes the envelope.
     #[ must_use ]
     pub fn write( &self ) -> String {
          let ( name , value ) = match &self.outcome {
               Ok( result ) => ( "result" , result.to_string() ) ,
               Err( failure ) => ( "error" , failure.to_json().to_string() ) ,
          };
          let ( status , id ) = ( self.status() , self.request_id );
          format!( r#"{{"status":{status},"request_id":"{id}","{name}":{value}}}"# )
     }
}
