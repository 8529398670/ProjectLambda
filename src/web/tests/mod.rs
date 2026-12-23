//! Everything here goes over a real connection, as a browser would.

mod client;
mod contract;
mod lambdas;
mod page_files;
mod pages;
mod shell;
mod sign_in;

use std::collections::BTreeSet;
use std::future::pending;
use std::path::Path;
use std::sync::Arc;
use std::sync::OnceLock;
use std::thread::sleep;
use std::time::Duration;

use anyhow::bail;
use serde_json::Value;
use tempfile::TempDir;
use tokio::runtime::Runtime;
use tokio::sync::oneshot;
use tokio::task::JoinHandle;

use super::{ Files , Server , address_for_lambdas , serve_lambdas };
use crate::apps::Apps;
use crate::config::{ Repo , Settings , load_file };
use crate::docs::{ self , Docs };
use crate::encryption::{ HostKeys , Key , Uuid };
use crate::json::Json;
use crate::lambdas::{ self as lambda_calls , Lambdas };
use crate::people::{ self , People };
use crate::pieces::Pieces;
use crate::runner::ProcessRunner;
use crate::store::{ DOC_BODY , DOC_IDS , DOC_META , Database , WriteTx };
use crate::wire::{
     Access , Caller , Callers , Dispatcher , Failure , Kind , Limits , Reach , Registry , SignedIn , Verb ,
};

const HOME: &str = "https://lambda.example.com";

/// All tests share its threads.
fn runtime() -> &'static Runtime {
     static RUNTIME: OnceLock<Runtime> = OnceLock::new();
     RUNTIME.get_or_init( || Runtime::new().unwrap() )
}

fn settings( folder: &TempDir ) -> Settings {
     let file = folder.path().join( "config/config.yaml" );
     std::fs::create_dir_all( file.parent().unwrap() ).unwrap();
     std::fs::write( &file , format!( "address: {HOME}\n" ) ).unwrap();
     let mut settings = load_file( &file ).unwrap().0;
     // In the container's build this is a fixed path.
     settings.data_dir = folder.path().join( "data" );
     settings
}

fn files() -> Files {
     let page = format!( "<!doctype html>{}" , "shell ".repeat( 200 ) );
     Files::read( &[
          ( "shell/index.html" , page.as_bytes() ) ,
          ( "shell/js/a.js" , "let a = 1;".repeat( 200 ).as_bytes() ) ,
          ( "lib/host.css" , b"@import url(\"vendor/b.css\");\na{}\n" ) ,
          ( "lib/vendor/b.css" , b"b{src:url(\"fonts/b.woff2?1f\")}" ) ,
          ( "config/language.yaml" , b"board:\n  add: Add\n" ) ,
     ] )
     .unwrap()
}

/// Real people with their real keys, and besides them two pages and a lambda. The other page is for
/// someone else.
struct TestCallers {
     people: Arc<People> ,
     pretends: bool ,
     instance: Uuid ,
}

impl TestCallers {
     fn reach( &self , account: u8 ) -> Arc<Reach> {
          let collections = [
               ( "cards" , Access::Write ) ,
               ( "reports" , Access::Read ) ,
               // Nobody has made this one.
               ( "not-made" , Access::Write ) ,
          ];
          let collections = collections.map( |( name , access )| ( name.to_owned() , access ) ).into();
          let ( instance , account , repo ) = ( self.instance , Uuid( [ account; 16 ] ) , "test".to_owned() );
          Arc::new( Reach { instance , account , collections , lambdas: BTreeSet::new() , repo } )
     }
}

impl Callers for TestCallers {
     fn by_key( &self , key: &str ) -> Result<Caller , Failure> {
          match key {
               "page-key" => Ok( Caller::Page( self.reach( 1 ) ) ) ,
               "other-page-key" => Ok( Caller::Page( self.reach( 2 ) ) ) ,
               "lambda-key" => Ok( Caller::Lambda( self.reach( 1 ) ) ) ,
               _ => self.people.by_key( key ) ,
          }
     }

     fn by_cookie( &self , cookie: &str ) -> anyhow::Result<Option<SignedIn>> {
          self.people.by_cookie( cookie )
     }

     fn good_csrf( &self , signed_in: &SignedIn , token: &str ) -> bool {
          self.people.good_csrf( signed_in , token )
     }

     fn is_set_up( &self ) -> bool {
          self.pretends || self.people.is_set_up()
     }
}

/// Makes an instance with the collections of the pages.
fn add_instance( people: &People ) -> Uuid {
     let instance = people.add_test_instance();
     for name in [ "cards" , "reports" ] {
          let text = format!( "name: {name}\nnew_docs: {{encryption: host-readable}}\n" );
          instance.collections.add( &text , &instance.database ).unwrap();
     }
     instance.id
}

/// A running host.
struct Host {
     port: u16 ,
     /// The one for lambdas.
     lambda_port: u16 ,
     people: Arc<People> ,
     apps: Arc<Apps> ,
     /// The one of the pages.
     instance: Uuid ,
     stop: Option<oneshot::Sender<()>> ,
     ended: Option<JoinHandle<()>> ,
     _folder: TempDir ,
}

/// How far a host is.
#[ derive( Clone , Copy , PartialEq ) ]
enum Setup {
     /// Nobody has used a link.
     New ,
     /// It says it is set up, though there is nobody. The pages and the lambda have
     /// their collections.
     Pretended ,
}

impl Host {
     fn start( setup: Setup ) -> Self {
          Self::start_with( setup , |_| {} )
     }

     fn start_with( setup: Setup , change: impl FnOnce( &mut Settings ) ) -> Self {
          let folder = TempDir::new().unwrap();
          let mut settings = settings( &folder );
          change( &mut settings );
          let keys = HostKeys::new( Key::random() );
          let database = Database::open_host( &settings.data_dir , &keys ).unwrap();
          let folder_of_repo = Path::new( env!( "CARGO_MANIFEST_DIR" ) ).join( "tests/browser/repo" );
          let repos = [ Repo { name: "test".to_owned() , folder: folder_of_repo } ];
          let pieces = Pieces::read( &repos , &database ).unwrap();
          let mut files = files();
          files.add_pages( &pieces ).unwrap();
          let people_settings = people::Settings {
               address: settings.address.clone() ,
               data_dir: settings.data_dir.clone() ,
               link_lasts: settings.link_lasts ,
          };
          let people = Arc::new( People::open( people_settings , database , keys ).unwrap() );

          let apps = Apps::open( &settings.data_dir , Arc::clone( &people ) , pieces ).unwrap();
          let apps = Arc::new( apps );

          let pretends = setup == Setup::Pretended;
          let instance = if pretends { add_instance( &people ) } else { Uuid::random() };

          let mut registry = Registry::default();
          people.register( &mut registry );
          apps.register( &mut registry );
          let limits = Limits {
               doc: settings.doc_size ,
               call: settings.call_size ,
               batch: settings.batch_size ,
          };
          let docs_settings =
               docs::Settings { data_dir: settings.data_dir.clone() , disk: settings.disk , limits };
          Docs::new( docs_settings , Arc::clone( &people ) ).register( &mut registry );
          let verb =
               |name| Verb { name , callers: &[ Kind::Page ] , changes: false , before_setup: false };
          registry.add( verb( "test.panic" ) , |_ , _| panic!( "private details" ) );
          registry.add( verb( "test.fail" ) , |_ , _| bail!( "private details" ) );
          registry.add( verb( "test.slow" ) , |_ , _| {
               sleep( Duration::from_millis( 300 ) );
               Ok( Json::from( "done" ) )
          } );
          let bind = || runtime().block_on( tokio::net::TcpListener::bind( "127.0.0.1:0" ) ).unwrap();
          let ( listener , for_lambdas ) = ( bind() , bind() );
          let place = for_lambdas.local_addr().unwrap();
          let lambda_settings = lambda_calls::Settings {
               address: address_for_lambdas( place ) ,
               call_size: settings.call_size ,
          };
          let handle = runtime().handle();
          let runner = Arc::new( ProcessRunner::new( handle.clone() ) );
          let ( some_people , some_apps ) = ( Arc::clone( &people ) , Arc::clone( &apps ) );
          Arc::new( Lambdas::new( lambda_settings , some_people , some_apps , runner , handle.clone() ) )
               .register( &mut registry );
          registry.add_describe( limits );
          let callers = TestCallers { people: Arc::clone( &people ) , pretends , instance };
          let dispatcher =
               Arc::new( Dispatcher::new( registry , Arc::new( callers ) , &settings.address ) );
          let call_size = settings.call_size;
          // It ends with the test.
          let serving = serve_lambdas( for_lambdas , Arc::clone( &dispatcher ) , call_size , pending() );
          runtime().spawn( serving );

          let server = Arc::new( Server::new( settings , dispatcher , files , Arc::clone( &apps ) ) );
          let port = listener.local_addr().unwrap().port();
          let ( stop , stopped ) = oneshot::channel();
          let ended = runtime().spawn( server.serve( listener , async { drop( stopped.await ) } ) );
          let ( stop , ended ) = ( Some( stop ) , Some( ended ) );
          let lambda_port = place.port();
          Self { port , lambda_port , people , apps , instance , stop , ended , _folder: folder }
     }

     /// Removes every doc, deleted ones too.
     fn remove_docs( &self ) {
          let instance = self.people.instance( self.instance ).unwrap();
          let docs = instance.database.view( |tx| tx.all::<Value>( DOC_META ) ).unwrap();
          if docs.is_empty() {
               return;
          }
          let remove = |tx: &WriteTx| {
               for ( place , _ ) in docs {
                    tx.delete( DOC_META , &place )?;
                    tx.delete( DOC_BODY , &place )?;
               }
               for ( place , _ ) in tx.all::<Uuid>( DOC_IDS )? {
                    tx.delete( DOC_IDS , &place )?;
               }
               Ok( () )
          };
          instance.database.update( remove ).unwrap();
     }

     /// Stops it and waits until it has.
     fn stop( &mut self ) {
          if let ( Some( stop ) , Some( ended ) ) = ( self.stop.take() , self.ended.take() ) {
               let _ = stop.send( () );
               runtime().block_on( ended ).unwrap();
          }
     }
}

impl Drop for Host {
     fn drop( &mut self ) {
          // Without waiting, because a test that failed should say why at once.
          drop( self.stop.take() );
     }
}
