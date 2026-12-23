use std::collections::{ BTreeMap , BTreeSet };
use std::sync::Arc;
use std::thread::sleep;
use std::time::Duration;

use anyhow::{ Result , bail };

use super::request::read;
use super::*;
use crate::encryption::{ Uuid , random };
use crate::json::Json;

const HOME: &str = "https://lambda.example.com";
const SOMEONE: SignedIn = SignedIn { session: Uuid( [ 1; 16 ] ) , person: Uuid( [ 2; 16 ] ) };

fn nothing() -> Arc<Reach> {
     let nobody = Uuid( [ 3; 16 ] );
     let ( collections , lambdas ) = ( BTreeMap::new() , BTreeSet::new() );
     Arc::new( Reach {
          instance: nobody ,
          account: nobody ,
          collections ,
          lambdas ,
          repo: String::new() ,
     } )
}

struct Fake {
     set_up: bool ,
}

impl Callers for Fake {
     fn by_key( &self , key: &str ) -> Result<Caller , Failure> {
          match key {
               "page" => Ok( Caller::Page( nothing() ) ) ,
               "lambda" => Ok( Caller::Lambda( nothing() ) ) ,
               _ => Err( Failure::key_expired() ) ,
          }
     }

     fn by_cookie( &self , cookie: &str ) -> Result<Option<SignedIn>> {
          match cookie {
               "session" => Ok( Some( SOMEONE ) ) ,
               "broken" => bail!( "private details" ) ,
               _ => Ok( None ) ,
          }
     }

     fn good_csrf( &self , _: &SignedIn , token: &str ) -> bool {
          token == "good"
     }

     fn is_set_up( &self ) -> bool {
          self.set_up
     }
}

fn fake( set_up: bool ) -> Dispatcher {
     use Kind::{ Anyone , Lambda , Page , Session };
     let mut registry = Registry::default();
     let verb =
          |name , callers , changes , before_setup| Verb { name , callers , changes , before_setup };
     registry
          .add( verb( "test.echo" , &[ Page ] , false , false ) , |_ , input| Ok( input.text( "text" )?.into() ) );
     registry.add( verb( "links.look" , &[ Anyone ] , false , false ) , |call , _| {
          Ok( call.signed_in().ok().map( |signed_in| signed_in.person ).into() )
     } );
     registry.add( verb( "session.me" , &[ Session ] , false , true ) , |_ , _| Ok( Json::Null ) );
     registry.add( verb( "session.end" , &[ Session ] , true , false ) , |_ , _| Ok( Json::Null ) );
     registry
          .add( verb( "docs.set" , &[ Page , Lambda ] , true , false ) , |call , _| Ok( call.action_id.into() ) );
     registry.add( verb( "test.wait" , &[ Page ] , false , false ) , |call , _| {
          while call.deadline.is_some_and( |deadline| deadline > jiff::Timestamp::now() ) {
               sleep( Duration::from_millis( 5 ) );
          }
          Err( Failure::timed_out().into() )
     } );
     registry.add( verb( "test.fail" , &[ Page ] , false , false ) , |call , _| {
          call.set_cookie = Some( "private".to_owned() );
          bail!( "private details" )
     } );
     registry.add_describe( Limits { doc: 1 , call: 2 , batch: 3 } );
     Dispatcher::new( registry , Arc::new( Fake { set_up } ) , HOME )
}

fn code( envelope: &Envelope ) -> &str {
     envelope.outcome.as_ref().err().map_or( "" , |failure| &failure.code )
}

fn with_key( key: &str , body: &str ) -> Envelope {
     let sent = Sent { body: body.into() , bearer: Some( key.to_owned() ) , ..Sent::default() };
     fake( true ).answer( sent )
}

/// One request: verb, key, cookie, origin, CSRF token, and the code it gets.
type Sample = ( &'static str , &'static str , &'static str , &'static str , &'static str , &'static str );

fn check( set_up: bool , samples: &[ Sample ] ) {
     const BAD: &str = "https://example.com";
     assert_ne!( HOME , BAD );
     let dispatcher = fake( set_up );
     for sample in samples {
          let ( verb , key , cookie , origin , csrf , want ) = *sample;
          let key = if key.is_empty() { "null".to_owned() } else { format!( "\"{key}\"" ) };
          let envelope = dispatcher.answer( Sent {
               body: format!( r#"{{"verb":"{verb}","key":{key},"csrf":"{csrf}"}}"# ).into() ,
               cookie: cookie.to_owned() ,
               origin: Some( origin ).filter( |origin| !origin.is_empty() ).map( str::to_owned ) ,
               ..Sent::default()
          } );
          assert_eq!( code( &envelope ) , want , "{sample:?}" );
          assert!( !envelope.write().contains( "private" ) );
     }
}

#[ test ]
fn who_may_use_what() {
     const BAD: &str = "https://example.com";
     check(
          true ,
          &[
               ( "docs.set" , "page" , "" , HOME , "" , "" ) ,
               ( "docs.set" , "lambda" , "" , "" , "" , "" ) ,
               ( "docs.set" , "page" , "" , BAD , "" , "wrong_origin" ) ,
               ( "docs.set" , "page" , "" , "null" , "" , "wrong_origin" ) ,
               ( "docs.set" , "old" , "session" , HOME , "good" , "key_expired" ) ,
               ( "docs.set" , "" , "session" , HOME , "good" , "not_signed_in" ) ,
               ( "test.echo" , "lambda" , "" , "" , "" , "not_allowed" ) ,
               ( "session.me" , "" , "session" , HOME , "" , "" ) ,
               ( "session.me" , "" , "session" , "" , "" , "wrong_origin" ) ,
               ( "session.me" , "" , "session" , BAD , "" , "wrong_origin" ) ,
               ( "session.me" , "" , "" , HOME , "" , "not_signed_in" ) ,
               ( "session.me" , "" , "broken" , HOME , "" , "host_failed" ) ,
               ( "session.me" , "page" , "session" , HOME , "good" , "not_allowed" ) ,
               ( "session.end" , "" , "session" , HOME , "good" , "" ) ,
               ( "session.end" , "" , "session" , HOME , "" , "bad_csrf" ) ,
               ( "session.end" , "" , "session" , HOME , "other" , "bad_csrf" ) ,
               ( "session.end" , "page" , "session" , HOME , "good" , "not_allowed" ) ,
               ( "links.look" , "" , "" , HOME , "" , "" ) ,
               ( "links.look" , "" , "" , "" , "" , "wrong_origin" ) ,
               ( "links.look" , "" , "" , "null" , "" , "wrong_origin" ) ,
               ( "links.look" , "page" , "" , HOME , "" , "not_allowed" ) ,
               ( "nothing.here" , "" , "" , "" , "" , "unknown_verb" ) ,
               ( "nothing.here" , "" , "" , BAD , "" , "wrong_origin" ) ,
               ( "test.fail" , "page" , "" , "" , "" , "host_failed" ) ,
          ] ,
     );
}

#[ test ]
fn before_setup() {
     check(
          false ,
          &[
               ( "docs.set" , "page" , "" , "" , "" , "not_set_up" ) ,
               ( "docs.set" , "old" , "" , "" , "" , "not_set_up" ) ,
               ( "links.look" , "" , "" , HOME , "" , "" ) ,
               ( "session.me" , "" , "session" , HOME , "" , "" ) ,
               ( "session.me" , "" , "" , HOME , "" , "not_set_up" ) ,
               ( "session.me" , "page" , "session" , HOME , "" , "not_set_up" ) ,
               ( "session.end" , "" , "session" , HOME , "good" , "not_set_up" ) ,
               ( "nothing.here" , "" , "" , "" , "" , "unknown_verb" ) ,
          ] ,
     );
}

#[ test ]
fn someone_signed_in_is_known_at_a_link() {
     let look = |cookie: &str| {
          let origin = Some( HOME.to_owned() );
          let body = br#"{"verb":"links.look"}"#.to_vec();
          fake( true ).answer( Sent { body , origin , cookie: cookie.to_owned() , ..Sent::default() } )
     };
     assert_eq!( look( "session" ).outcome , Ok( SOMEONE.person.into() ) );
     assert_eq!( look( "" ).outcome , Ok( Json::Null ) );
}

#[ test ]
fn tries_are_counted_only_for_anyone() {
     let send = |verb: &str| {
          fake( true ).answer( Sent {
               body: format!( r#"{{"verb":"{verb}"}}"# ).into() ,
               origin: Some( HOME.to_owned() ) ,
               cookie: "session".to_owned() ,
               take_try: Some( Box::new( || Some( Duration::from_millis( 1500 ) ) ) ) ,
               ..Sent::default()
          } )
     };
     assert_eq!( send( "links.look" ).outcome.unwrap_err().retry_after , Some( 2 ) );
     assert_eq!( code( &send( "session.me" ) ) , "" );
}

#[ test ]
fn input() {
     let echo =
          |input: &str| with_key( "page" , &format!( r#"{{"verb":"test.echo","input":{input}}}"# ) );
     let sent = r#"{"text":"<&>é\u00e9😀\ud83d\ude00","TEXT":1,"other":[]}"#;
     assert_eq!( echo( sent ).outcome , Ok( "<&>éé😀😀".into() ) );
     for bad in [ "{}" , r#"{"text":null}"# , r#"{"Text":"a"}"# , r#"{"text":1}"# , "null" ] {
          let failure = echo( bad ).outcome.unwrap_err();
          assert_eq!( ( &*failure.code , &failure.details[ "field" ] ) , ( "bad_input" , &"text".into() ) );
     }
     assert_eq!( code( &echo( "[]" ) ) , "bad_request" );
}

#[ test ]
fn requests() {
     let id = "0b8e7c9e-5a43-4a39-9f0c-0a4b6f1f2c11";
     for ( fields , want ) in [
          ( r#""action_id":"0B8E7C9E-5A43-4A39-9F0C-0A4B6F1F2C11""# , "bad_request" ) ,
          ( r#""action_id":1"# , "bad_request" ) ,
          ( r#""idempotency_key":null"# , "not_supported" ) ,
          ( r#""csrf":1"# , "bad_request" ) ,
          ( r#""key":"other""# , "bad_request" ) ,
          ( r#""key":"page","unknown":{}"# , "" ) ,
          ( r#""deadline":"2999-12-22T17:00:30Z""# , "" ) ,
          ( r#""deadline":"2999-12-22T17:00:30.25+00:00""# , "" ) ,
          ( r#""deadline":"2020-12-22T17:00:30Z""# , "timed_out" ) ,
          ( r#""deadline":"2999-12-22T17:00:30+01:00""# , "bad_request" ) ,
          ( r#""deadline":"2999-12-22 17:00:30Z""# , "bad_request" ) ,
          ( r#""deadline":"2999-12-22T17:00Z""# , "bad_request" ) ,
          ( r#""deadline":"2999-13-22T17:00:30Z""# , "bad_request" ) ,
          ( r#""deadline":"tomorrow""# , "bad_request" ) ,
     ] {
          let body = format!( r#"{{"verb":"docs.set","request_id":"{id}",{fields}}}"# );
          let envelope = with_key( "page" , &body );
          assert_eq!( ( code( &envelope ) , envelope.request_id.to_string().as_str() ) , ( want , id ) );
     }
     for verb in
          [ "docs" , "docs." , ".set" , "Docs.set" , "docs.set.all" , "docs-x.set" , "_docs.set" , "" ]
     {
          let envelope = with_key( "page" , &format!( r#"{{"verb":"{verb}"}}"# ) );
          assert_eq!( code( &envelope ) , "bad_request" , "{verb}" );
     }
     let action = with_key( "page" , &format!( r#"{{"verb":"docs.set","action_id":"{id}"}}"# ) );
     assert_eq!( action.outcome , Ok( id.into() ) );
}

#[ test ]
fn a_deadline_stops_the_work() {
     let deadline = jiff::Timestamp::now() + Duration::from_millis( 100 );
     let started = std::time::Instant::now();
     let envelope = with_key( "page" , &format!( r#"{{"verb":"test.wait","deadline":"{deadline}"}}"# ) );
     assert!( code( &envelope ) == "timed_out" && started.elapsed() < Duration::from_secs( 3 ) );
}

#[ test ]
fn a_retry_is_rounded_up() {
     for ( millis , want ) in [ ( 0 , 1 ) , ( 1 , 1 ) , ( 1000 , 1 ) , ( 1500 , 2 ) ] {
          let failure = Failure::too_many_requests( Duration::from_millis( millis ) );
          assert_eq!( failure.retry_after , Some( want ) );
     }
}

/// Whatever arrives, there is one envelope for it, and nothing panics.
#[ test ]
fn broken_requests_never_break_the_reader() {
     let good = r#"{"verb":"docs.set","input":{"a":[1,"\ud83d\ude00"]},"key":"page","request_id":"0b8e7c9e-5a43-4a39-9f0c-0a4b6f1f2c11","deadline":"2999-12-22T17:00:30Z"}"#;
     let mut refused = 0;
     for _ in 0..200_000 {
          let mut body = good.as_bytes().to_vec();
          let changes: [ u8; 13 ] = random();
          for change in changes[ 1.. ].as_chunks::<4>().0.iter().take( usize::from( changes[ 0 ] % 3 ) + 1 )
          {
               let at = usize::from( u16::from_be_bytes( [ change[ 0 ] , change[ 1 ] ] ) ) % ( body.len() + 1 );
               match change[ 2 ] % 4 {
                    0 => body.insert( at , change[ 3 ] ) ,
                    1 => body.truncate( at ) ,
                    2 => drop( body.drain( at..( at + usize::from( change[ 3 ] % 9 ) ).min( body.len() ) ) ) ,
                    _ if at < body.len() => body[ at ] = change[ 3 ] ,
                    _ => {}
               }
          }
          let ( _ , request ) = read( &Sent { body , ..Sent::default() } );
          if let Err( failure ) = request {
               assert!( matches!( &*failure.code , "bad_request" | "not_supported" ) );
               refused += 1;
          }
     }
     assert!( refused > 10_000 && refused < 200_000 , "{refused}" );
}
