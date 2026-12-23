//! Reads the host's `config.yaml` and its `secret.key`.
//!
//! An unknown key is a warning and a wrong value stops the start, each with its
//! line number. Nothing reads environment variables.

mod command;
mod network;
pub( crate ) mod reader;
mod secret;
#[ cfg( test ) ]
mod tests;
mod units;

use std::net::{ IpAddr , Ipv4Addr };
use std::path::{ Path , PathBuf };
use std::time::Duration;
use std::{ env , fs , io };

use anyhow::{ Context as _ , Result , bail };

pub use command::{ USAGE , run };
pub use network::Network;
pub use secret::load_secret;

use crate::names::is_plain;
use crate::yaml::{ self , Problem };
use reader::{ Reader , Section };
use units::{ DAY , GB , KB , MB , MINUTE };

/// The whole `config.yaml`, checked, with its defaults filled in and its paths
/// made absolute.
#[ derive( Clone , Debug , PartialEq ) ]
pub struct Settings {
     /// `config.yaml` itself.
     pub file: PathBuf ,
     pub secret_file: PathBuf ,
     pub data_dir: PathBuf ,
     /// The folder of the socket that commands use.
     pub control_dir: PathBuf ,
     /// Such as `https://lambda.example.com`, with no / at the end.
     pub address: String ,
     /// Read from the address, never from a request.
     pub https: bool ,
     pub listen_host: IpAddr ,
     pub port: u16 ,
     pub trusted_proxies: Vec<Network> ,
     pub repos: Vec<Repo> ,
     pub sign_in_tries: u32 ,
     pub link_lasts: Duration ,
     pub doc_size: u64 ,
     pub call_size: u64 ,
     pub batch_size: u64 ,
     pub disk: u64 ,
     pub docker: Docker ,
}

/// A folder with pages and lambdas.
#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub struct Repo {
     pub name: String ,
     pub folder: PathBuf ,
}

/// What the scripts in docker/ need. The host itself does not use it.
#[ derive( Clone , Debug , PartialEq ) ]
pub struct Docker {
     pub bind_address: String ,
     pub network: String ,
     pub subnet: String ,
     pub gateway: String ,
     pub memory: u64 ,
     pub cpus: String ,
     pub pids: u64 ,
     /// As it is written, because the scripts run where relative paths start at the
     /// project's own folder, and a container has a fixed path of its own.
     pub data_dir: String ,
}

/// What differs between a container and any other machine.
struct Layout {
     config_file: &'static str ,
     listen_host: Ipv4Addr ,
     /// Where these are fixed. Otherwise the settings decide.
     data_dir: Option<&'static str> ,
     control_dir: Option<&'static str> ,
}

/// The paths that docker/run.sh mounts into, so they are not settings.
///
/// The host listens on every address of the container, because Docker's published
/// port arrives there from outside. What can be reached from outside the container
/// is decided by `docker.bind_address`. The socket is not in the data folder,
/// because a folder shared with the machine may not be able to hold one. /tmp is
/// the container's own.
#[ cfg( feature = "container" ) ]
const LAYOUT: Layout = Layout {
     config_file: "/app/config/config.yaml" ,
     listen_host: Ipv4Addr::UNSPECIFIED ,
     data_dir: Some( "/app/data" ) ,
     control_dir: Some( "/tmp/control" ) ,
};

/// The settings are in the folder the command runs in, the data is where they
/// say, and only this machine can reach the port.
#[ cfg( not( feature = "container" ) ) ]
const LAYOUT: Layout = Layout {
     config_file: "config/config.yaml" ,
     listen_host: Ipv4Addr::LOCALHOST ,
     data_dir: None ,
     control_dir: None ,
};

/// Reads the `config.yaml` this build uses.
///
/// # Errors
///
/// As `load_file`.
pub fn load() -> Result<( Settings , Vec<Problem> )> {
     load_file( Path::new( LAYOUT.config_file ) )
}

/// Reads one `config.yaml`, and gives the warnings about it too. Relative paths in
/// it start at the folder above the one it is in, which is the project's own.
///
/// # Errors
///
/// Every mistake in the file at once, or that there is none.
pub fn load_file( path: &Path ) -> Result<( Settings , Vec<Problem> )> {
     let path = env::current_dir()?.join( path );
     let shown = path.display();
     let raw = match fs::read_to_string( &path ) {
          Err( error ) if error.kind() == io::ErrorKind::NotFound => {
               bail!( "there is no config.yaml at {shown}. Make one with: host config init" );
          }
          other => other.with_context( || shown.to_string() )? ,
     };
     let parsed = parse( &raw , &path );
     if !parsed.problems.is_empty() {
          let lines: String = parsed.problems.iter().map( |one| format!( "\n  {one}" ) ).collect();
          bail!( "{shown}:{lines}" );
     }
     Ok( ( parsed.settings , parsed.warnings ) )
}

struct Parsed {
     settings: Settings ,
     warnings: Vec<Problem> ,
     problems: Vec<Problem> ,
}

/// Checks the text of a `config.yaml`. `file` is where it is, and is not read.
/// Whatever is wrong has its default in the settings.
fn parse( raw: &str , file: &Path ) -> Parsed {
     let config_dir = file.parent().unwrap_or( file );
     let root = config_dir.parent().unwrap_or( config_dir );
     let reader = Reader::default();
     let node = yaml::parse( raw ).map_err( |problem| reader.add( problem ) ).ok();
     let top = reader.open( "" , node.as_ref() );
     // Without a tree there is nothing to check, and only its own mistake counts.
     let broken = node.is_none();

     let ( address , https ) = read_address( &top );

     let listen = top.child( "listen" );
     let port = u16::try_from( listen.number( "port" , 7363 , 1 , 65535 ) ).unwrap_or( 7363 );
     let mut trusted_proxies = Vec::new();
     for proxy in listen.texts( "trusted_proxies" , &[ "127.0.0.1" , "172.31.27.1" ] ) {
          match proxy.parse() {
               Ok( network ) => trusted_proxies.push( network ) ,
               Err( _ ) => listen.wrong(
                    "trusted_proxies" ,
                    &format!(
                         "must hold IP addresses or ranges such as 172.31.27.0/24, not {proxy:?}"
                    ) ,
               ) ,
          }
     }
     listen.finish();

     let repos = read_repos( &top.child( "repos" ) , root );

     let sandboxes = top.child( "sandboxes" );
     let runner = sandboxes.text( "runner" , "process" );
     if runner != "process" {
          let help = format!( "must be process, the only runner so far, not {runner:?}" );
          sandboxes.wrong( "runner" , &help );
     }
     sandboxes.finish();

     let signing_in = top.child( "signing_in" );
     let sign_in_tries =
          u32::try_from( signing_in.number( "tries" , 60 , 1 , 10_000 ) ).unwrap_or( u32::MAX );
     let link_lasts = signing_in.duration( "link_lasts" , 30 * MINUTE , MINUTE , 30 * DAY );
     signing_in.finish();

     let sizes = top.child( "sizes" );
     let doc_size = sizes.size( "doc" , MB , KB , 100 * MB );
     let call_size = sizes.size( "call" , 6 * MB , 10 * KB , 100 * MB );
     let batch_size = sizes.number( "batch" , 500 , 1 , 10_000 );
     if doc_size > call_size {
          // The line of whichever of the two is in the file.
          reader.add( Problem {
               line: sizes.line( "doc" ).max( sizes.line( "call" ) ) ,
               message: "sizes.doc must not be larger than sizes.call, or the largest docs could \
                           never be sent"
                    .to_owned() ,
          } );
     }
     sizes.finish();

     let disk = top.size( "disk" , GB , 10 * MB , 100_000 * GB );

     let docker_section = top.child( "docker" );
     let docker = read_docker( &docker_section );
     let data_dir = LAYOUT.data_dir.map_or_else( || join( root , &docker.data_dir ) , PathBuf::from );
     top.finish();

     let settings = Settings {
          file: file.to_owned() ,
          secret_file: config_dir.join( "secret.key" ) ,
          control_dir: LAYOUT.control_dir.map_or_else( || data_dir.join( "control" ) , PathBuf::from ) ,
          data_dir ,
          address ,
          https ,
          listen_host: LAYOUT.listen_host.into() ,
          port ,
          trusted_proxies ,
          repos ,
          sign_in_tries ,
          link_lasts ,
          doc_size ,
          call_size ,
          batch_size ,
          disk ,
          docker ,
     };
     let ( warnings , mut problems ) = reader.finish();
     if broken {
          problems.truncate( 1 );
     }
     Parsed { settings , warnings , problems }
}

/// Reads the host's one address. It is compared with the Origin that a browser
/// sends, so it has to be written exactly as a browser does.
fn read_address( top: &Section ) -> ( String , bool ) {
     let address = top.text( "address" , "" ).to_lowercase();
     let https = address.starts_with( "https://" );
     let good = match address.strip_prefix( "https://" ) {
          Some( name ) => is_host_name( name ) ,
          None => is_local( &address ) ,
     };
     if !good {
          top.wrong(
               "address" ,
               "must be the host's own address, such as https://lambda.example.com, with nothing \
                after the name. Only http://localhost and http://127.0.0.1, for development, can \
                start with http:// and have a port" ,
          );
     }
     // A browser leaves out port 80 in the Origin.
     let address = address.strip_suffix( ":80" ).unwrap_or( &address ).to_owned();
     ( address , https )
}

/// Whether it is a domain name with at least one dot, and not an IP address.
fn is_host_name( name: &str ) -> bool {
     let good_label = |label: &str| {
          ( 1..=63 ).contains( &label.len() )
               && !label.starts_with( '-' )
               && !label.ends_with( '-' )
               && label.bytes().all( |byte| matches!( byte , b'a'..=b'z' | b'0'..=b'9' | b'-' ) )
     };
     let last = name.rsplit( '.' ).next().unwrap_or_default();
     name.len() <= 253
          && name.contains( '.' )
          && name.split( '.' ).all( good_label )
          && last.starts_with( |letter: char| letter.is_ascii_lowercase() )
}

fn is_local( address: &str ) -> bool {
     let Some( rest ) = address
          .strip_prefix( "http://localhost" )
          .or_else( || address.strip_prefix( "http://127.0.0.1" ) )
     else {
          return false;
     };
     let Some( port ) = rest.strip_prefix( ':' ) else { return rest.is_empty() };
     !port.starts_with( [ '0' , '+' ] ) && port.parse::<u16>().is_ok()
}

/// Leaves out a `.` in between, so that messages show the path as people write it.
fn join( root: &Path , path: &str ) -> PathBuf {
     root.join( path ).components().collect()
}

fn read_repos( repos: &Section , root: &Path ) -> Vec<Repo> {
     let mut result = Vec::new();
     for ( name , line ) in repos.keys() {
          let repo = repos.child( name );
          let folder = repo.text( "folder" , "" );
          let wrong = |message: String| repos.reader().add( Problem { line , message } );
          if !is_plain( name ) {
               wrong( format!(
                    "repos.{name}: a repo's name has only lowercase letters, digits, - and _"
               ) );
          } else if folder.is_empty() {
               wrong( format!(
                    "repos.{name} needs a folder. Repos from an address are not supported yet"
               ) );
          } else {
               result.push( Repo { name: name.to_owned() , folder: join( root , &folder ) } );
          }
          repo.finish();
     }
     result
}

fn read_docker( docker: &Section ) -> Docker {
     let bind_address = docker.text( "bind_address" , "127.0.0.1" );
     if bind_address.parse::<IpAddr>().is_err() {
          docker.wrong( "bind_address" , &format!( "must be an IP address, not {bind_address:?}" ) );
     }
     let network = docker.text( "network" , "projectlambda-net" );
     if !is_plain( &network ) {
          let help = format!( "has only lowercase letters, digits, - and _, not {network:?}" );
          docker.wrong( "network" , &help );
     }
     let subnet = docker.text( "subnet" , "172.31.27.0/24" );
     let gateway = docker.text( "gateway" , "172.31.27.1" );
     match subnet.parse::<Network>() {
          Ok( range ) if subnet.contains( '/' ) && range.is_start() => {
               if !gateway.parse().is_ok_and( |address| range.contains( address ) ) {
                    let help = format!( "must be an address inside {subnet}, not {gateway:?}" );
                    docker.wrong( "gateway" , &help );
               }
          }
          _ => {
               let help =
                    format!( "must be a range of addresses such as 172.31.27.0/24, not {subnet:?}" );
               docker.wrong( "subnet" , &help );
          }
     }
     let memory = docker.size( "memory" , 512 * MB , 64 * MB , 1000 * GB );
     let cpus = docker.text( "cpus" , "1" );
     if !cpus.parse::<f64>().is_ok_and( |cpus| ( 0.1..=1024.0 ).contains( &cpus ) ) {
          docker.wrong( "cpus" , &format!( "must be a number from 0.1 to 1024, not {cpus:?}" ) );
     }
     let pids = docker.number( "pids" , 128 , 16 , 100_000 );
     let data_dir = docker.text( "data_dir" , "./data" );
     docker.finish();
     Docker { bind_address , network , subnet , gateway , memory , cpus , pids , data_dir }
}
