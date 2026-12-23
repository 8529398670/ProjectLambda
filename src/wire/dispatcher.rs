use std::panic::{ AssertUnwindSafe , catch_unwind };
use std::sync::Arc;
use std::time::Instant;

use jiff::Timestamp;

use super::registry::{ Call , Caller , Callers , Kind , Registered , Registry , Verb };
use super::request::{ self , Request , Sent };
use super::{ Envelope , Failure };
use crate::encryption::Uuid;
use crate::json::Json;
use crate::log;

/// Takes a request and gives back an envelope, whatever happens.
pub struct Dispatcher {
     registry: Registry ,
     callers: Arc<dyn Callers> ,
     /// The host's own address, which is the only good Origin.
     address: String ,
}

impl Dispatcher {
     #[ must_use ]
     pub fn new( registry: Registry , callers: Arc<dyn Callers> , address: &str ) -> Self {
          Self { registry , callers , address: address.to_owned() }
     }

     /// Handles one request. It can wait for the disk or for a lambda.
     #[ must_use ]
     pub fn answer( &self , sent: Sent ) -> Envelope {
          let started = Instant::now();
          let ( id , request ) = request::read( &sent );
          // A verb the host does not know is the caller's own text, so it is not
          // written down.
          let mut name = "-";
          let envelope = match request {
               Err( failure ) => Envelope::failed( id , failure ) ,
               Ok( request ) => {
                    let found = self.registry.find( &request.verb );
                    name = found.map_or( name , |found| found.verb.name );
                    // The hook of `log::hide_panics` has written where it was.
                    catch_unwind( AssertUnwindSafe( || self.run( id , sent , &request , found ) ) )
                         .unwrap_or_else( |_| {
                              log!( "[error] {id} panic" );
                              Envelope::failed( id , Failure::host_failed() )
                         } )
               }
          };
          let code = envelope.outcome.as_ref().err().map_or( "-" , |failure| &failure.code );
          let took = started.elapsed().as_secs_f64() * 1000.0;
          log!( "[call] {id} {name} {} {code} {took:.1}ms" , envelope.status() );
          envelope
     }

     fn run(
          &self ,
          id: Uuid ,
          sent: Sent ,
          request: &Request ,
          found: Option<&Registered> ,
     ) -> Envelope {
          let caller = match self.admit( id , &sent , request , found.map( |found| &found.verb ) ) {
               Ok( caller ) => caller ,
               Err( failure ) => return Envelope::failed( id , failure ) ,
          };
          let Some( found ) = found else { return Envelope::failed( id , Failure::unknown_verb() ) };
          if request.deadline.is_some_and( |deadline| deadline <= Timestamp::now() ) {
               return Envelope::failed( id , Failure::timed_out() );
          }
          let mut call = Call {
               request_id: id ,
               action_id: request.action_id ,
               caller ,
               cookie: sent.cookie ,
               browser: sent.browser ,
               deadline: request.deadline ,
               set_cookie: None ,
          };
          let outcome: Result<Json , Failure> =
               ( found.run )( &mut call , &request.input ).map_err( |error| as_failure( id , error ) );
          // A verb that failed gives no cookie.
          let set_cookie = call.set_cookie.filter( |_| outcome.is_ok() );
          Envelope { request_id: id , outcome , set_cookie }
     }

     /// Decides whether this request may use this verb, and as whom.
     fn admit(
          &self ,
          id: Uuid ,
          sent: &Sent ,
          request: &Request ,
          verb: Option<&Verb> ,
     ) -> Result<Caller , Failure> {
          // Another site is refused first, whatever it asks for and with what.
          // "null" is another site too: it is what a locked page has.
          if sent.origin.as_ref().is_some_and( |origin| *origin != self.address ) {
               return Err( Failure::wrong_origin() );
          }
          let verb = verb.ok_or_else( Failure::unknown_verb )?;
          let for_anyone = verb.is_for( Kind::Anyone );
          let set_up = self.callers.is_set_up();
          if !set_up && !for_anyone && ( !verb.before_setup || request.key.is_some() ) {
               return Err( Failure::not_set_up() );
          }

          // A key beats a cookie: with one, the cookie is not looked at, so a page can
          // never reach a verb that is for the shell.
          if let Some( key ) = &request.key {
               let caller = self.callers.by_key( key )?;
               let kind = caller.kind();
               if sent.from_lambda && kind != Kind::Lambda {
                    return Err( Failure::not_allowed( "Only a lambda can use this address." ) );
               }
               if !matches!( kind , Kind::Page | Kind::Lambda ) || !verb.is_for( kind ) {
                    return Err( Failure::not_allowed( "This key cannot use that verb." ) );
               }
               return Ok( caller );
          }
          if sent.from_lambda || ( !for_anyone && !verb.is_for( Kind::Session ) ) {
               return Err( Failure::not_signed_in() );
          }
          // A browser adds the cookie by itself, so it has to say where the request
          // came from.
          if sent.origin.is_none() {
               return Err( Failure::wrong_origin() );
          }
          if for_anyone
               && let Some( take_try ) = &sent.take_try
               && let Some( wait ) = take_try()
          {
               return Err( Failure::too_many_requests( wait ) );
          }
          let found =
               self.callers.by_cookie( &sent.cookie ).map_err( |error| as_failure( id , error ) )?;
          if for_anyone {
               return Ok( Caller::Anyone( found ) );
          }
          let Some( signed_in ) = found else {
               return Err( if set_up { Failure::not_signed_in() } else { Failure::not_set_up() } );
          };
          if verb.changes && !self.callers.good_csrf( &signed_in , &request.csrf ) {
               return Err( Failure::bad_csrf() );
          }
          Ok( Caller::Session( signed_in ) )
     }
}

/// Turns any error into one the caller may see.
fn as_failure( id: Uuid , error: anyhow::Error ) -> Failure {
     error.downcast().unwrap_or_else( |error| {
          log!( "[error] {id} {error:#}" );
          Failure::host_failed()
     } )
}
