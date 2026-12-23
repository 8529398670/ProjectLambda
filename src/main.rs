//! ProjectLambda's host. This file only reads the command and puts the parts
//! together. Everything of substance is in the library.

use std::env;
use std::fs;
use std::io::{ self , Write };
use std::net::Ipv4Addr;
use std::process::{ ExitCode , exit };
use std::sync::Arc;
use std::time::Duration;

use anyhow::{ Context as _ , Result , bail };
use jiff::tz::TimeZone;
use projectlambda::apps::Apps;
use projectlambda::control::Command;
use projectlambda::docs::{ self , Docs };
use projectlambda::encryption::HostKeys;
use projectlambda::json::Json;
use projectlambda::lambdas::{ self , Lambdas };
use projectlambda::people::{ self , People };
use projectlambda::pieces::Pieces;
use projectlambda::runner::{ ProcessRunner , Runner };
use projectlambda::store::Database;
use projectlambda::web::{
     Files , OWN_FILES , Server , THREADS , address_for_lambdas , check_health , serve_lambdas ,
};
use projectlambda::wire::{ Callers as _ , Dispatcher , Limits , Registry };
use projectlambda::{ config , control , log };
use tokio::net::TcpListener;
use tokio::signal::unix::{ Signal , SignalKind , signal };
use tokio::sync::oneshot;

const EXAMPLE_SETTINGS: &str = include_str!( "../config/config.example.yaml" );

/// Set by the scripts that build the host.
const COMMIT: &str = match option_env!( "HOST_COMMIT" ) {
     Some( commit ) => commit ,
     None => "unknown" ,
};

/// How long a stop waits for work that nobody waits for any more.
const LAST_WAIT: Duration = Duration::from_secs( 2 );

fn main() -> ExitCode {
     let arguments: Vec<String> = env::args().skip( 1 ).collect();
     let arguments: Vec<&str> = arguments.iter().map( String::as_str ).collect();
     match run( &arguments ) {
          Ok( () ) => ExitCode::SUCCESS ,
          Err( error ) => {
               eprintln!( "error: {error:#}" );
               ExitCode::FAILURE
          }
     }
}

fn run( arguments: &[ &str ] ) -> Result<()> {
     let out = &mut io::stdout();
     match arguments {
          [ "config" , rest @ .. ] => config::run( rest , EXAMPLE_SETTINGS , out ) ,
          [ "serve" ] => serve() ,
          [ "health" ] => check_health( config::load()?.0.port ) ,
          [ "owner-link" ] => owner_link() ,
          [ "add-app" , file ] => add_app( file , out ) ,
          [ "version" ] => Ok( writeln!( out , "{COMMIT}" )? ) ,
          [ "help" | "-h" | "--help" ] => usage( out ) ,
          // A mistyped command must not start the host by accident.
          _ => {
               usage( &mut io::stderr() )?;
               bail!( "there is no such command" );
          }
     }
}

fn usage( out: &mut dyn Write ) -> Result<()> {
     write!(
          out ,
          "Usage:
  host serve                   run the host
  host health                  check that the host on this machine is up
  host owner-link              print a sign-in link for the owner; the host has to be running
  host add-app <file>          add an app, or replace the one with the same slug; the host has
                               to be running
{}  host version                 print the commit it was built from
" ,
          config::USAGE
     )?;
     Ok( () )
}

fn owner_link() -> Result<()> {
     let ( settings , _ ) = config::load()?;
     let link = control::owner_link( &settings.control_dir )?;
     println!( "{}" , link.address );
     let ends = link.ends.to_zoned_datetime( TimeZone::system() );
     eprintln!(
          "\nOpen it and press the button. It works once, until {}, and earlier ones that were not \
           used have ended." ,
          ends.strftime( "%H:%M on %-d %B" )
     );
     Ok( () )
}

fn add_app( file: &str , out: &mut dyn Write ) -> Result<()> {
     let ( settings , _ ) = config::load()?;
     let text = fs::read_to_string( file ).with_context( || file.to_owned() )?;
     let added = control::add_app( &settings.control_dir , &text )?;
     let done = if added.replaced { "Replaced" } else { "Added" };
     writeln!( out , "{done} {} at {}/{}" , added.name , settings.address , added.slug )?;
     for collection in added.collections {
          writeln!( out , "Made the collection {collection}" )?;
     }
     Ok( () )
}

fn serve() -> Result<()> {
     log::hide_panics();
     let ( settings , warnings ) = config::load()?;
     for warning in warnings {
          log!( "[config] warning: {warning}" );
     }
     let ( secret , made ) = config::load_secret( &settings )?;
     if made {
          let file = settings.secret_file.display();
          log!( "[secret] made {file}. Back it up: nothing else can open the data" );
     }

     let keys = HostKeys::new( secret );
     let database = Database::open_host( &settings.data_dir , &keys )?;
     let pieces = Pieces::read( &settings.repos , &database )?;
     let people_settings = people::Settings {
          address: settings.address.clone() ,
          data_dir: settings.data_dir.clone() ,
          link_lasts: settings.link_lasts ,
     };
     let people = Arc::new( People::open( people_settings , database , keys )? );
     let mut files = Files::read( OWN_FILES )?;
     files.add_pages( &pieces )?;
     let apps = Arc::new( Apps::open( &settings.data_dir , Arc::clone( &people ) , pieces )? );

     let runtime = tokio::runtime::Builder::new_multi_thread()
          .enable_all()
          .max_blocking_threads( THREADS )
          .build()?;
     // Only this machine can reach it, and only the lambdas are told where it is.
     let for_lambdas = runtime
          .block_on( TcpListener::bind( ( Ipv4Addr::LOCALHOST , 0 ) ) )
          .context( "the port for lambdas" )?;
     let runner: Arc<dyn Runner> = Arc::new( ProcessRunner::new( runtime.handle().clone() ) );
     let lambdas = Arc::new( Lambdas::new(
          lambdas::Settings {
               address: address_for_lambdas( for_lambdas.local_addr()? ) ,
               call_size: settings.call_size ,
          } ,
          Arc::clone( &people ) ,
          Arc::clone( &apps ) ,
          runner ,
          runtime.handle().clone() ,
     ) );

     let mut registry = Registry::default();
     people.register( &mut registry );
     apps.register( &mut registry );
     lambdas.register( &mut registry );
     let limits =
          Limits { doc: settings.doc_size , call: settings.call_size , batch: settings.batch_size };
     let docs_settings =
          docs::Settings { data_dir: settings.data_dir.clone() , disk: settings.disk , limits };
     Docs::new( docs_settings , Arc::clone( &people ) ).register( &mut registry );
     registry.add_describe( limits );
     let dispatcher = Arc::new( Dispatcher::new( registry , people.clone() , &settings.address ) );

     runtime.block_on( async {
          let place = ( settings.listen_host , settings.port );
          let listener =
               TcpListener::bind( place ).await.with_context( || format!( "port {}" , settings.port ) )?;
          // Last, because from here on commands and signals work.
          let stop = [ signal( SignalKind::interrupt() )? , signal( SignalKind::terminate() )? ];
          let ( link_maker , adder ) = ( Arc::clone( &people ) , Arc::clone( &apps ) );
          let _control = control::listen( &settings.control_dir , move |command| match command {
               Command::OwnerLink => Ok( link_maker.owner_link()?.into() ) ,
               Command::AddApp( file ) => Ok( match adder.add( &file )? {
                    Ok( added ) => added.into() ,
                    Err( problems ) => {
                         let lines: Vec<_> = problems.iter().map( ToString::to_string ).collect();
                         Json::object( [ ( "problems" , lines.into() ) ] )
                    }
               } ) ,
          } )?;
          log!( "[start] {}, port {}, commit {COMMIT}" , settings.address , settings.port );
          log!( "[start] lambdas run without a sandbox, and can read all that this host can" );
          if !people.is_set_up() {
               log!( "[start] not set up yet. Get a link with: host owner-link" );
          }
          let ( finished , no_lambda_left ) = oneshot::channel::<()>();
          let serving_lambdas = tokio::spawn( serve_lambdas(
               for_lambdas ,
               Arc::clone( &dispatcher ) ,
               settings.call_size ,
               async { drop( no_lambda_left.await ) } ,
          ) );
          let at_once = Arc::clone( &lambdas );
          Arc::new( Server::new( settings , dispatcher , files , apps ) )
               .serve( listener , stopped( stop , move || at_once.stop() ) )
               .await;
          // Lambdas can use the host until the last call has ended.
          lambdas.stop();
          drop( finished );
          serving_lambdas.await?;
          anyhow::Ok( () )
     } )?;
     runtime.shutdown_timeout( LAST_WAIT );
     log!( "[stop] stopped" );
     Ok( () )
}

/// Ends at the first signal, so that the host stops cleanly. A second one stops it
/// at once, after `at_once`.
async fn stopped(
     [ mut interrupt , mut terminate ]: [ Signal; 2 ] ,
     at_once: impl FnOnce() + Send + 'static ,
) {
     async fn either( one: &mut Signal , other: &mut Signal ) {
          tokio::select! {
               _ = one.recv() => {}
               _ = other.recv() => {}
          }
     }
     either( &mut interrupt , &mut terminate ).await;
     log!( "[stop] finishing open requests" );
     tokio::spawn( async move {
          either( &mut interrupt , &mut terminate ).await;
          at_once();
          exit( 1 );
     } );
}
