//! Runs the example calls in `tests/contract/`, which any other client of the host
//! can use as well.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::thread;

use serde::Deserialize;
use serde_json::Value;

use super::client::send;
use super::sign_in::{ Browser , set_up , with_app };
use super::{ HOME , Host , Setup };

#[ derive( Deserialize ) ]
#[ serde( deny_unknown_fields ) ]
struct Example {
     about: String ,
     r#as: String ,
     /// Which host the example gets, if it needs a certain one. It is as if nobody had
     /// used it before:
     /// - `new` or `ready`, before or after setup, for an example that signs in.
     ///   `{link}`, `{cookie}` and `{csrf}` in the request stand for the ones of its
     ///   owner.
     /// - `app`, which is `ready` with the app in `tests/browser/app.yaml`. A `page` is
     ///   its first one there.
     /// - `docs`, for docs. It has the collections `cards` and `reports`. A page can
     ///   write in the first and read in the second, and lists `not-made` too, which
     ///   is not there. A doc can have 200 bytes, a call 10,000, and a batch 3
     ///   changes.
     /// - `full`, which is `docs` with no room left.
     #[ serde( default ) ]
     host: String ,
     /// Requests that go first. All of them have to work.
     #[ serde( default ) ]
     before: Vec<Before> ,
     #[ serde( default ) ]
     http: Http ,
     #[ serde( default ) ]
     request: Value ,
     body: Option<String> ,
     answer: Value ,
}

#[ derive( Deserialize ) ]
#[ serde( deny_unknown_fields ) ]
struct Before {
     r#as: String ,
     request: Value ,
}

#[ derive( Default , Deserialize ) ]
#[ serde( deny_unknown_fields ) ]
struct Http {
     #[ serde( default ) ]
     method: String ,
     #[ serde( default ) ]
     headers: BTreeMap<String , String> ,
}

#[ test ]
fn every_example_call() {
     let folder = Path::new( env!( "CARGO_MANIFEST_DIR" ) ).join( "tests/contract" );
     let paths: Vec<_> = folder.read_dir().unwrap().map( |entry| entry.unwrap().path() ).collect();
     assert!( paths.len() >= 213 , "{}" , paths.len() );
     let ( plain , full ) = ( Host::start( Setup::Pretended ) , with_docs( 0 ) );
     // Most of the time goes into waiting for the disk.
     thread::scope( |scope| {
          for some in paths.chunks( paths.len().div_ceil( 8 ) ) {
               let ( plain , full ) = ( &plain , &full );
               scope.spawn( move || {
                    let shared = Shared { plain , full , docs: with_docs( 1_000_000_000 ) };
                    some.iter().for_each( |path| check( &shared , path ) );
               } );
          }
     } );
}

/// Hosts that are used for more than one example, because making one takes long.
struct Shared<'a> {
     plain: &'a Host ,
     /// Nothing can be saved in it.
     full: &'a Host ,
     /// It is emptied before each example.
     docs: Host ,
}

fn check( shared: &Shared , path: &Path ) {
     let name = path.file_stem().unwrap().to_string_lossy().into_owned();
     let example: Example = serde_json::from_str( &fs::read_to_string( path ).unwrap() )
          .unwrap_or_else( |error| panic!( "{name}: {error}" ) );
     let answer = run( shared , &example , &name );
     if let Err( problem ) = compare( "answer" , &example.answer , &answer ) {
          panic!( "{name}: {}\n{problem}\ngot {answer}" , example.about );
     }
}

fn run( shared: &Shared , example: &Example , name: &str ) -> Value {
     let mut request = example.request.clone();
     let mut headers = BTreeMap::from( [ ( "Content-Type".to_owned() , "application/json".to_owned() ) ] );
     let mut set = |name: &str , value: &str| headers.insert( name.to_owned() , value.to_owned() );
     let own;
     let mut host = shared.plain;
     match example.host.as_str() {
          "" => {}
          "docs" => {
               shared.docs.remove_docs();
               host = &shared.docs;
          }
          "full" => host = shared.full ,
          "new" => {
               own = Host::start( Setup::New );
               host = &own;
          }
          "ready" => {
               own = set_up();
               host = &own;
          }
          "app" => {
               own = with_app();
               host = &own;
          }
          other => panic!( "{name}: no host is {other}" ) ,
     }
     for before in &example.before {
          let headers =
               [ ( "Content-Type" , "application/json" ) , ( "Authorization" , bearer( &before.r#as ) ) ];
          let answer = send( host , "POST" , "/_host/api" , &headers , &before.request.to_string() );
          let answer = answer.envelope();
          assert_eq!( answer[ "status" ] , 200 , "{name}: before it, {answer}" );
     }
     if matches!( example.host.as_str() , "new" | "ready" | "app" ) {
          let owner = if example.r#as.starts_with( "owner" ) {
               Browser::signed_in( host )
          } else {
               Browser::default()
          };
          let link = super::sign_in::link( host );
          let text = request
               .to_string()
               .replace( "{link}" , &link )
               .replace( "{cookie}" , &owner.cookie )
               .replace( "{csrf}" , &owner.csrf );
          request = serde_json::from_str( &text ).unwrap();
          if example.r#as == "owner" {
               request[ "csrf" ] = owner.csrf.into();
          }
          if !owner.cookie.is_empty() {
               set( "Cookie" , &format!( "__Host-lambda={}" , owner.cookie ) );
          }
     }
     match example.r#as.as_str() {
          "page" if example.host == "app" => {
               let input = serde_json::json!( { "path": "/test" } );
               let opened = Browser::signed_in( host ).send( host , HOME , "session.open_page" , &input );
               let key = opened.envelope()[ "result" ][ "key" ].as_str().unwrap().to_owned();
               set( "Origin" , HOME );
               set( "Authorization" , &format!( "Bearer {key}" ) );
          }
          who @ ( "page" | "other page" ) => {
               set( "Origin" , HOME );
               set( "Authorization" , bearer( who ) );
               // An example with another key in the header has the page's in the body.
               if example.http.headers.contains_key( "Authorization" ) {
                    request[ "key" ] = "page-key".into();
               }
          }
          "lambda" => drop( set( "Authorization" , bearer( "lambda" ) ) ) ,
          "nobody" => {}
          "visitor" | "owner" | "owner without csrf" => drop( set( "Origin" , HOME ) ) ,
          other => panic!( "{name}: nobody is called {other}" ) ,
     }
     headers.extend( example.http.headers.clone() );
     let headers: Vec<_> =
          headers.iter().map( |( name , value )| ( name.as_str() , value.as_str() ) ).collect();
     let method = if example.http.method.is_empty() { "POST" } else { &example.http.method };
     let body = example.body.clone().unwrap_or_else( || request.to_string() );
     send( host , method , "/_host/api" , &headers , &body ).envelope()
}

fn with_docs( disk: u64 ) -> Host {
     Host::start_with( Setup::Pretended , |settings| {
          ( settings.doc_size , settings.call_size , settings.batch_size ) = ( 200 , 10_000 , 3 );
          settings.disk = disk;
     } )
}

fn bearer( who: &str ) -> &'static str {
     match who {
          "page" => "Bearer page-key" ,
          "other page" => "Bearer other-page-key" ,
          "lambda" => "Bearer lambda-key" ,
          other => panic!( "no key is for {other}" ) ,
     }
}

/// Says where an answer is not what was wanted. "*" takes any value but null.
fn compare( path: &str , want: &Value , got: &Value ) -> Result<() , String> {
     match ( want , got ) {
          ( Value::String( any ) , got ) if any == "*" && !got.is_null() => Ok( () ) ,
          ( Value::Object( want ) , Value::Object( got ) ) => {
               if let Some( more ) = got.keys().find( |name| !want.contains_key( *name ) ) {
                    return Err( format!( "{path}.{more} should not be there" ) );
               }
               want.iter().try_for_each( |( name , value )| {
                    compare( &format!( "{path}.{name}" ) , value , got.get( name ).unwrap_or( &Value::Null ) )
               } )
          }
          ( Value::Array( want ) , Value::Array( got ) ) if want.len() == got.len() => {
               want.iter().zip( got ).enumerate().try_for_each( |( index , ( want , got ) )| {
                    compare( &format!( "{path}.{index}" ) , want , got )
               } )
          }
          _ if want == got => Ok( () ) ,
          _ => Err( format!( "{path}: want {want}, got {got}" ) ) ,
     }
}
