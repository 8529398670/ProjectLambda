//! Reads what a lambda answered.

use crate::json::{ Json , Object };
use crate::runner::{ End , Outcome };
use crate::wire::Failure;

/// Why there is no result.
#[ derive( Debug ) ]
pub( super ) struct Wrong {
     pub failure: Failure ,
     /// What the log should say about it. It holds nothing that the lambda wrote. An
     /// error that the lambda gave itself has none.
     pub reason: Option<String> ,
}

/// Gives the result of a run. `limit` is the most it could write.
pub( super ) fn read( outcome: &Outcome , limit: u64 ) -> Result<Json , Box<Wrong>> {
     let wrong = |failure , reason| Box::new( Wrong { failure , reason } );
     let failed = |reason| wrong( Failure::lambda_failed() , Some( reason ) );
     let code = match &outcome.end {
          End::TooMuchOutput( size ) => {
               let failure = Failure::too_big( limit , *size ).from_lambda();
               return Err( wrong( failure , Some( "wrote too much on stdout".to_owned() ) ) );
          }
          End::TimedOut => {
               let reason = format!( "was stopped after {:.1}s" , outcome.took.as_secs_f64() );
               return Err( wrong( Failure::timed_out().from_lambda() , Some( reason ) ) );
          }
          End::NotStarted( reason ) => return Err( failed( format!( "could not start: {reason}" ) ) ) ,
          End::Exited( code ) => code ,
     };
     let answer = parse( &outcome.stdout );
     // One that gave an error has said all there is to say.
     if let Ok( Err( failure ) ) = answer {
          return Err( wrong( failure , None ) );
     }
     match code {
          Some( 0 ) => {}
          Some( code ) => return Err( failed( format!( "ended with the exit code {code}" ) ) ) ,
          None => return Err( failed( "was ended by a signal".to_owned() ) ) ,
     }
     match answer {
          Ok( result ) => result.map_err( |failure| wrong( failure , None ) ) ,
          Err( problem ) => {
               let reason = format!( "gave a bad answer: {problem}" );
               Err( wrong( Failure::bad_lambda_answer() , Some( reason ) ) )
          }
     }
}

/// Reads the object on stdout: a result, or an error of the lambda's own.
fn parse( stdout: &[ u8 ] ) -> Result<Result<Json , Failure> , &'static str> {
     if stdout.trim_ascii().is_empty() {
          return Err( "it is empty" );
     }
     let Ok( Json::Object( mut answer ) ) = Json::parse( stdout ) else {
          return Err( "it is not one JSON object" );
     };
     match ( answer.remove( "result" ) , answer.remove( "error" ) ) {
          ( Some( result ) , None ) => Ok( Ok( result ) ) ,
          ( None , Some( Json::Object( error ) ) ) => parse_error( error ).map( Err ) ,
          ( None , Some( _ ) ) => Err( "its error is not an object" ) ,
          ( None , None ) => Err( "it has neither result nor error" ) ,
          ( Some( _ ) , Some( _ ) ) => Err( "it has both result and error" ) ,
     }
}

fn parse_error( mut error: Object ) -> Result<Failure , &'static str> {
     let code = match error.remove( "code" ) {
          Some( Json::Text( code ) ) if is_code( &code ) => code ,
          _ => return Err( "the code of its error is not lowercase words with _" ) ,
     };
     let message = match error.remove( "message" ) {
          Some( Json::Text( message ) ) if !message.trim().is_empty() => message ,
          _ => return Err( "its error has no message" ) ,
     };
     let status = match error.remove( "status" ) {
          None | Some( Json::Null ) => 500 ,
          Some( Json::Number( digits ) ) => match digits.parse() {
               // Cloudflare replaces the answers with these two by a page of its own.
               Ok( 502 | 504 ) => 500 ,
               Ok( status @ 400..=599 ) => status ,
               _ => 500 ,
          } ,
          Some( _ ) => return Err( "the status of its error is not a number" ) ,
     };
     let details = match error.remove( "details" ) {
          None | Some( Json::Null ) => Object::new() ,
          Some( Json::Object( details ) ) => details ,
          Some( _ ) => return Err( "the details of its error are not an object" ) ,
     };
     Ok( Failure::by_lambda( status , code , message , details ) )
}

/// Whether it is written as the host's own codes are. It is short, because it
/// reaches the log.
fn is_code( code: &str ) -> bool {
     code.len() <= 64
          && code.starts_with( |letter: char| letter.is_ascii_lowercase() )
          && code.bytes().all( |byte| matches!( byte , b'a'..=b'z' | b'0'..=b'9' | b'_' ) )
}
