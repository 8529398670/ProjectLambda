//! The first program in the container of a packed app. It is root there, with only the rights that
//! docs name for it: it hands out the data folder, starts the host as a user without any, and the
//! runner beside it. When one of them ends, it ends the other one too.
//!
//! It cannot end or read what belongs to another user. So a signal goes through a short program
//! that has that user.

use std::collections::HashMap;
use std::fs::{ self , DirBuilder , Permissions };
use std::io;
use std::os::unix::fs::{ DirBuilderExt as _ , MetadataExt as _ , PermissionsExt as _ , chown };
use std::os::unix::process::CommandExt as _;
use std::path::Path;
use std::process::{ self , Command , ExitCode , Stdio };
use std::time::Duration;

use anyhow::{ Context as _ , Result , bail , ensure };
use rustix::process::{ Pid , Signal , WaitOptions , geteuid , kill_process , wait };
use tokio::signal::unix::{ SignalKind , signal };
use tokio::time::{ Instant , sleep_until };

use crate::processes::system::{ Users , become_users , set_groups };
use crate::serve::{ self , Places };

const HOST: &str = "/app/host";
const HOST_USER: u32 = 10_001;
/// Who starts virtual machines.
const RUNNER_USER: u32 = 10_002;
const DATA: &str = "/app/data";
const CONFIG: &str = "/app/config/config.yaml";
const EXAMPLE: &str = "/app/pack/config.example.yaml";
const KVM: &str = "/dev/kvm";

/// How long the two have to end. Docker gives the container 10 seconds, unless it is told more.
const LONGEST_END: Duration = Duration::from_secs( 40 );

/// How lambdas run, as the settings say it.
#[ derive( Clone , Copy , Debug , PartialEq , Eq ) ]
enum Kind {
	Machines ,
	Processes ,
	/// They would need `/dev/kvm`, and there is none.
	None ,
}

/// Runs the packed app, or any other command of the host.
///
/// # Errors
///
/// It cannot be started like this.
pub fn run( words: &[ &str ] ) -> Result<ExitCode> {
	if words == [ "example-config" ] {
		print!( "{}" , fs::read_to_string( EXAMPLE ).context( EXAMPLE )? );
		return Ok( ExitCode::SUCCESS );
	}
	if words != [ "serve" ] {
		return Err( host( words ).exec() ).context( HOST );
	}
	ensure!(
		geteuid().is_root() ,
		"the container has to start as root. It gives up what it does not need"
	);
	prepare()?;
	let kind = kind_of( &settings()? );
	if kind == Kind::Machines {
		let vm = Path::new( DATA ).join( "vm" );
		own_folder( &vm , RUNNER_USER , 0o700 )?;
	}
	finish_data()?;
	let threads = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
	threads.block_on( watch( kind ) )
}

/// The host's program with these words, as the user without any rights.
fn host( words: &[ &str ] ) -> Command {
	let mut command = Command::new( HOST );
	command.args( words ).current_dir( "/app" ).uid( HOST_USER ).gid( HOST_USER );
	command
}

/// Hands out the folders. The data folder belongs to root until `finish_data`.
fn prepare() -> Result<()> {
	let data = Path::new( DATA );
	fs::create_dir_all( data )?;
	chown( data , Some( 0 ) , Some( 0 ) ).with_context( || {
		format!( "{DATA} cannot be handed over. On a Mac, use a volume of Docker for it" )
	})?;
	// Others can go through, but not see what is in it.
	fs::set_permissions( data , Permissions::from_mode( 0o711 ) )?;
	own_folder( &data.join( "roots" ) , 0 , 0o755 )?;
	let link = data.join( "link" );
	own_folder( &link , HOST_USER , 0o770 )?;
	// Both have to be able to use it: the host reads it, and writes some settings into it.
	let config = Path::new( CONFIG );
	let about = fs::metadata( config ).with_context( || {
		format!( "{CONFIG} is missing. Make one from: docker run --rm <image> example-config" )
	})?;
	ensure!(
		about.is_file() ,
		"{CONFIG} is a folder. The file has to be there before Docker starts"
	);
	if about.gid() != HOST_USER || about.mode() & 0o060 != 0o060 {
		// Only the one who has it can change this, and it goes back to them.
		let share = || -> io::Result<()> {
			chown( config , Some( 0 ) , Some( HOST_USER ) )?;
			fs::set_permissions( config , Permissions::from_mode( about.mode() & 0o777 | 0o060 ) )?;
			chown( config , Some( about.uid() ) , None )
		};
		// Folders of a Mac do not take this, and there everybody can read it.
		share().or_else( |error| if about.mode() & 0o004 == 0 { Err( error ) } else { Ok( () ) } )?;
	}
	Ok( () )
}

/// Makes a folder that belongs to a user. What is in it stays as it is.
fn own_folder( path: &Path , user: u32 , mode: u32 ) -> Result<()> {
	match DirBuilder::new().mode( 0o700 ).create( path ) {
		Err( error ) if error.kind() != io::ErrorKind::AlreadyExists => {
			return Err( error ).with_context( || path.display().to_string() );
		}
		_ => {}
	}
	ensure!( fs::symlink_metadata( path )?.is_dir() , "{} is no folder" , path.display() );
	chown( path , Some( 0 ) , Some( user ) )?;
	fs::set_permissions( path , Permissions::from_mode( mode ) )?;
	Ok( chown( path , Some( user ) , None )? )
}

/// The host makes everything else in it.
fn finish_data() -> Result<()> {
	Ok( chown( DATA , Some( HOST_USER ) , Some( HOST_USER ) )? )
}

/// What the host reads in its settings. It says itself what is wrong with them.
fn settings() -> Result<HashMap<String , String>> {
	let done =
		host( &[ "config" , "shell" ] ).stdin( Stdio::null() ).stderr( Stdio::inherit() ).output()?;
	ensure!( done.status.success() , "config.yaml has to be corrected first" );
	let text = String::from_utf8( done.stdout )?;
	let read = |line: &str| {
		let ( name , value ) = line.split_once( '=' )?;
		Some( ( name.to_owned() , value.trim_matches( '\'' ).to_owned() ) )
	};
	Ok( text.lines().filter_map( read ).collect() )
}

fn kind_of( settings: &HashMap<String , String> ) -> Kind {
	if settings.get( "sandboxes_runner" ).is_some_and( |kind| kind == "processes" ) {
		eprintln!(
			"[start] lambdas run as processes, without virtual machines. They share the kernel with everything \
			else here"
		);
		return Kind::Processes;
	}
	if Path::new( KVM ).exists() {
		return Kind::Machines;
	}
	eprintln!(
		"[start] warning: there is no {KVM} here, so no lambda can run. Start the container with \
		--device {KVM}, or write runner: processes under sandboxes: in config.yaml, which is weaker"
	);
	Kind::None
}

/// Becomes the runner of a packed app. It is in the group of the host, for the folder with the
/// sockets. The one for virtual machines gives up being root first.
///
/// # Errors
///
/// It cannot become that, or it cannot start.
pub fn serve( kind: &str ) -> Result<()> {
	if kind == "processes" {
		set_groups( &[ HOST_USER ] )?;
		return serve::serve( &places() , serve::Kind::Processes );
	}
	if geteuid().is_root() {
		set_groups( &[ HOST_USER , fs::metadata( KVM )?.gid() ] )?;
		become_users( Users::only( RUNNER_USER ) , RUNNER_USER )?;
		// So that nothing of what it was before is left.
		return Err( Command::new( std::env::current_exe()? ).args( [ "beside" , kind ] ).exec().into() );
	}
	serve::serve( &places() , serve::Kind::Machines )
}

/// One of the two, while it runs.
struct Part {
	name: &'static str ,
	process: Pid ,
	user: u32 ,
	is_there: bool ,
	/// Whether it was told to end.
	is_told: bool ,
}

impl Part {
	fn start( name: &'static str , command: &mut Command , user: u32 ) -> Result<Self> {
		let child = command.stdin( Stdio::null() ).spawn().context( name )?;
		// Everything that ends here is waited for in one place.
		Ok( Self { name , process: Pid::from_child( &child ) , user , is_there: true , is_told: false } )
	}

	fn end( &mut self ) -> Result<()> {
		if std::mem::replace( &mut self.is_told , true ) {
			return Ok( () );
		}
		if self.user == 0 {
			return Ok( kill_process( self.process , Signal::TERM )? );
		}
		let process = self.process.as_raw_nonzero().to_string();
		let mut command = Command::new( std::env::current_exe()? );
		command.args( [ "end" , &process ] ).uid( self.user ).gid( self.user ).spawn()?;
		Ok( () )
	}
}

/// Sends one process the signal to end, or ends it at once.
///
/// # Errors
///
/// This user may not, or there is no such process.
pub fn end( process: &str , at_once: bool ) -> Result<()> {
	let process = Pid::from_raw( process.parse()? ).context( "0 is no process" )?;
	Ok( kill_process( process , if at_once { Signal::KILL } else { Signal::TERM } )? )
}

/// Runs both until one ends or the container is stopped. The host ends first, because its last
/// calls need the runner.
async fn watch( kind: Kind ) -> Result<ExitCode> {
	let mut children = signal( SignalKind::child() )?;
	let mut stop = signal( SignalKind::terminate() )?;
	let mut interrupt = signal( SignalKind::interrupt() )?;
	let mut parts = Vec::new();
	let user = if kind == Kind::Machines { RUNNER_USER } else { 0 };
	parts.push( Part::start( "the host" , &mut host( &[ "serve" ] ) , HOST_USER )? );
	if kind != Kind::None {
		let word = if kind == Kind::Machines { "machines" } else { "processes" };
		let mut command = Command::new( std::env::current_exe()? );
		parts.push( Part::start( "the runner" , command.args( [ "beside" , word ] ) , user )? );
	}
	let mut code = 0;
	// When all of it has to be over.
	let mut ends: Option<Instant> = None;
	loop {
		let far = Instant::now() + Duration::from_secs( 3600 );
		tokio::select! {
			_ = children.recv() => {}
			_ = stop.recv() => { ends.get_or_insert( Instant::now() + LONGEST_END ); }
			_ = interrupt.recv() => { ends.get_or_insert( Instant::now() + LONGEST_END ); }
			() = sleep_until( ends.unwrap_or( far ) ) => {
				if ends.is_some() {
					bail!( "it did not end in time" );
				}
			}
		}
		while let Ok( Some( ( process , status ) ) ) = wait( WaitOptions::NOHANG ) {
			let Some( part ) =
				parts.iter_mut().find( |part| part.is_there && part.process == process )
			else {
				continue;
			};
			part.is_there = false;
			if ends.is_none() {
				eprintln!( "[error] {} has ended by itself: {status:?}" , part.name );
				code = 1;
				ends = Some( Instant::now() + LONGEST_END );
			}
		}
		if parts.iter().all( |part| !part.is_there ) {
			process::exit( code );
		}
		if ends.is_some()
			&& let Some( part ) = parts.iter_mut().find( |part| part.is_there )
		{
			part.end()?;
		}
	}
}

/// Where the runner of a packed app has everything.
#[ must_use ]
pub fn places() -> Places {
	let data = Path::new( DATA );
	Places {
		link: data.join( "link" ) ,
		disks: data.join( "vm" ) ,
		roots: data.join( "roots" ) ,
		given: Some( "/app/pack/disks".into() ) ,
		..Places::default()
	}
}
