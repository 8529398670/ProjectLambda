use std::io::Write;
use std::path::Path;
use std::{ env , fs , io };

use anyhow::{ Context as _ , Result , bail };

use super::{ LAYOUT , load , load_secret , parse };
use crate::disk::write_new;
use crate::json::Json;
use crate::yaml;

/// What `run` takes.
pub const USAGE: &str =
	"  host config init [address]   make config.yaml and secret.key where they are missing
  host config check            check config.yaml
  host config shell            print the settings for the scripts in docker/ and scripts/
  host config watch            print what scripts/watch.sh needs, with the token of Pushover
";

/// Is `host config ...`. `example` is the text of config.example.yaml.
///
/// # Errors
///
/// If there is no such command, or it did not work.
pub fn run( arguments: &[ &str ] , example: &str , out: &mut dyn Write ) -> Result<()> {
	match arguments {
		[ "init" ] => init( Path::new( LAYOUT.config_file ) , None , example , out ) ,
		[ "init" , address ] => init( Path::new( LAYOUT.config_file ) , Some( address ) , example , out ) ,
		[ "check" ] => check( out ) ,
		[ "shell" ] => shell( out ) ,
		[ "watch" ] => watch( out ) ,
		_ => bail!( "usage:\n{USAGE}" ) ,
	}
}

/// Makes the files that are missing and leaves the others alone.
pub( super ) fn init(
	path: &Path ,
	address: Option<&str> ,
	example: &str ,
	out: &mut dyn Write ,
) -> Result<()> {
	let path = &env::current_dir()?.join( path );
	let mut content = example.to_owned();
	if let Some( address ) = address {
		let line = format!( "address: {}" , Json::from( address ) );
		content = content.replacen( "address: \"\"" , &line , 1 );
		if let Some( problem ) = parse( &content , path ).problems.into_iter().next() {
			bail!( problem.message );
		}
	}
	fs::create_dir_all( path.parent().context( "the settings have no folder" )? )?;
	match write_new( path , content.as_bytes() ) {
		Ok( () ) => writeln!( out , "Made {}" , path.display() )? ,
		Err( error ) if error.kind() == io::ErrorKind::AlreadyExists => {
			writeln!( out , "Kept {}" , path.display() )?;
		}
		Err( error ) => return Err( error ).with_context( || path.display().to_string() ) ,
	}

	// The data folder decides whether a new key is safe to make. Without an
	// address the file does not pass its checks yet, so that is read leniently.
	let raw = fs::read_to_string( path )?;
	if yaml::parse( &raw ).is_err() {
		bail!( "{} is not valid YAML, so secret.key was not made" , path.display() );
	}
	let settings = parse( &raw , path ).settings;
	let ( _ , made ) = load_secret( &settings )?;
	let word = if made { "Made" } else { "Kept" };
	writeln!( out , "{word} {}" , settings.secret_file.display() )?;
	Ok( () )
}

fn check( out: &mut dyn Write ) -> Result<()> {
	let ( settings , warnings ) = load()?;
	let file = settings.file.display();
	for warning in warnings {
		writeln!( out , "warning: {file}: {warning}" )?;
	}
	writeln!( out , "{file} is fine" )?;
	Ok( () )
}

/// Prints the settings as shell assignments, so that no script has to read YAML.
fn shell( out: &mut dyn Write ) -> Result<()> {
	let ( settings , _ ) = load()?;
	let docker = settings.docker;
	let runner = settings.sandboxes.runner;
	let runner = super::RUNNERS.iter().find( |( _ , kind )| *kind == runner );
	for ( name , value ) in [
		( "address" , settings.address ) ,
		( "port" , settings.port.to_string() ) ,
		( "docker_bind_address" , docker.bind_address ) ,
		( "docker_network" , docker.network ) ,
		( "docker_subnet" , docker.subnet ) ,
		( "docker_gateway" , docker.gateway ) ,
		( "docker_memory" , docker.memory.to_string() ) ,
		( "docker_cpus" , docker.cpus ) ,
		( "docker_pids" , docker.pids.to_string() ) ,
		( "docker_data_dir" , docker.data_dir ) ,
		( "sandboxes_runner" , runner.map_or( "" , |( name , _ )| name ).to_owned() ) ,
		( "sandboxes_memory" , settings.sandboxes.memory.to_string() ) ,
		( "sandboxes_cpu" , settings.sandboxes.cpu.to_string() ) ,
		( "sites_port" , settings.sites.port.to_string() ) ,
		( "sites_memory" , settings.sites.memory.to_string() ) ,
		( "sites_cpus" , settings.sites.cpus ) ,
		( "sites_speed" , settings.sites.speed.to_string() ) ,
		( "sites_requests" , settings.sites.requests.to_string() ) ,
		( "backups_to" , settings.backups.to ) ,
		( "restore_test_machine" , settings.restore_test.machine ) ,
		( "restore_test_every" , settings.restore_test.every.as_secs().to_string() ) ,
		( "restore_test_keep" , settings.restore_test.keep.to_string() ) ,
		( "updating_check" , settings.updating.check.as_secs().to_string() ) ,
		( "updating_free" , settings.updating.free.to_string() ) ,
		( "tests_machine" , settings.test_machine ) ,
	] {
		writeln!( out , "{name}={}" , quote( &value ) )?;
	}
	Ok( () )
}

/// The same for the machine that watches the host. Only this has something secret in it.
fn watch( out: &mut dyn Write ) -> Result<()> {
	let ( settings , _ ) = load()?;
	let Some( sender ) = settings.alerts.to.iter().find( |sender| sender.kind == "pushover" ) else {
		bail!( "alerts.to has no pushover, and a machine that watches the host needs it" );
	};
	for ( name , value ) in [
		( "address" , settings.address.as_str() ) ,
		( "watched_by" , settings.alerts.watched_by.as_str() ) ,
		( "sender" , sender.address.as_str() ) ,
		( "token" , sender.token.reveal() ) ,
		( "user" , sender.user.reveal() ) ,
	] {
		writeln!( out , "{name}={}" , quote( value ) )?;
	}
	Ok( () )
}

/// Makes a value safe to eval in a shell, whatever is in it.
pub( super ) fn quote( value: &str ) -> String {
	format!( "'{}'" , value.replace( '\'' , r"'\''" ) )
}
