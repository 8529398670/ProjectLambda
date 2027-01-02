//! `host check --run`: calls the lambdas that changed with their samples. It starts a second host
//! in a folder of its own, which has nothing but these lambdas, and has that release them. So they
//! are checked by the code that also decides what goes live.

use std::collections::{ BTreeMap , BTreeSet };
use std::env;
use std::fs::{ self , DirBuilder , File , Permissions };
use std::io::Write;
use std::net::TcpListener;
use std::os::unix::fs::{ DirBuilderExt as _ , PermissionsExt as _ };
use std::path::{ Path , PathBuf };
use std::process::{ Child , Command , Stdio };
use std::thread::sleep;
use std::time::{ Duration , Instant };

use anyhow::{ Context as _ , Result , bail };
use rustix::process::{ Pid , Signal , kill_process };

use super::{ BEFORE , Checked , Good , REPO };
use crate::control::{ self , PartStatus };
use crate::encryption::Uuid;
use crate::lambdas::ONLY_STARTED;
use crate::pieces::{ Code , PieceKind };
use crate::repos::SETTINGS;
use crate::runner::{ Compiled , compile };

/// Short, because the path of a socket cannot be long.
const PLACE: &str = "/tmp";
/// How long the second host may take to start, and to stop.
const LONGEST_START: Duration = Duration::from_secs( 30 );
const LONGEST_STOP: Duration = Duration::from_secs( 10 );
const LOOK_AGAIN: Duration = Duration::from_millis( 50 );

pub fn run( checked: &mut Checked , out: &mut dyn Write ) -> Result<()> {
	if cfg!( feature = "container" ) {
		bail!( "--run works only on a machine for development" );
	}
	let changed = changed( checked )?;
	let wanted = with_called( &checked.good , &changed );
	if wanted.is_empty() {
		writeln!( out , "No lambda has changed since the last push, so none was run" )?;
		return Ok( () );
	}
	let place = Place::make()?;
	let mut ready = BTreeSet::new();
	for path in &wanted {
		match prepare( checked , path , &place.0 )? {
			Prepared::Ready => {
				ready.insert( path.clone() );
			}
			Prepared::Not( why ) => {
				checked.unknown.insert( format!( "whether {path} runs, because {why}" ) );
			}
			Prepared::Broken( why ) => checked.find( true , path , 0 , &why ) ,
		}
	}
	if ready.is_empty() {
		return Ok( () );
	}
	for part in release( checked , &place.0 )? {
		let path = part.name.strip_prefix( BEFORE ).unwrap_or( &part.name ).to_owned();
		let one = checked.good.iter().find( |one| one.path == path );
		let has_image = one.is_some_and( |one| one.code.files.contains_key( "Dockerfile" ) );
		let has_sample = one.is_some_and( |one| one.declared.health.is_some() );
		match ( part.state.as_str() , part.reason ) {
			( "live" , Some( reason ) ) if reason.contains( ONLY_STARTED ) => {
				let why =
					format!( "whether {path} answers its sample, because it needs a secret" );
				checked.unknown.insert( why );
			}
			// What else is said about it is known from the check before.
			( "live" , _ ) if has_sample => writeln!( out , "{path} answered its sample" )? ,
			( "live" , _ ) => {
				writeln!(
					out ,
					"{path} starts. With a sample as health in its config.yaml it would be called too"
				)?;
			}
			// This machine is not the image, so it can lack what that has.
			( "failed" , Some( reason ) ) if has_image => {
				let message = format!( "on this machine, and not in its image, {reason}" );
				checked.find( false , &path , 0 , &message );
			}
			( "failed" , reason ) => checked.find( true , &path , 0 , &reason.unwrap_or_default() ) ,
			( state , reason ) => {
				let why = reason.unwrap_or_else( || format!( "it is {state}" ) );
				checked.unknown.insert( format!( "whether {path} runs, because {why}" ) );
			}
		}
	}
	Ok( () )
}

/// The lambdas that differ from what was pushed last, or all of them if nothing was.
fn changed( checked: &Checked ) -> Result<BTreeSet<String>> {
	let changed = match &checked.work.tree {
		Some( tree ) => tree.changed()? ,
		None => None ,
	};
	let is_changed = |one: &&Good| {
		let Some( changed ) = &changed else { return true };
		let shared = one.declared.shared.values().filter_map( |name| name.strip_prefix( BEFORE ) );
		let folders: Vec<_> =
			shared.chain( [ one.path.as_str() ] ).map( |path| format!( "{path}/" ) ).collect();
		changed.contains( SETTINGS )
			|| changed.iter().any( |path| folders.iter().any( |folder| path.starts_with( folder ) ) )
	};
	let lambdas = checked.good.iter().filter( |one| one.kind == PieceKind::Lambda );
	Ok( lambdas.filter( is_changed ).map( |one| one.path.clone() ).collect() )
}

/// Adds the lambdas that these call.
fn with_called( good: &[ Good ] , first: &BTreeSet<String> ) -> BTreeSet<String> {
	let ( mut all , mut left ) = ( first.clone() , first.iter().cloned().collect::<Vec<_>>() );
	while let Some( path ) = left.pop() {
		let Some( one ) = good.iter().find( |one| one.path == path ) else { continue };
		for name in &one.declared.lambdas {
			let called = good.iter().find( |other| {
				other.kind == PieceKind::Lambda
					&& ( name.strip_prefix( BEFORE ) == Some( &other.path )
						|| other.declared.alias.as_ref() == Some( name ) )
			});
			if let Some( called ) = called
				&& all.insert( called.path.clone() )
			{
				left.push( called.path.clone() );
			}
		}
	}
	all
}

enum Prepared {
	Ready ,
	/// This machine cannot say anything about it.
	Not( String ) ,
	Broken( String ) ,
}

/// Puts a lambda into the repo of the second host, with a `main` that this machine can run.
fn prepare( checked: &Checked , path: &str , place: &Path ) -> Result<Prepared> {
	let one = checked.good.iter().find( |one| one.path == path ).context( "a lambda is gone" )?;
	if let Some( name ) = one.unknown.first() {
		return Ok( Prepared::Not( format!( "it needs {name}, which is in another repo" ) ) );
	}
	if one.declared.pin.is_some() {
		return Ok( Prepared::Not( "it is pinned to an earlier commit".to_owned() ) );
	}
	let mut main = None;
	if one.code.files.contains_key( "Dockerfile" ) && !one.code.files.contains_key( "main" ) {
		let folder = place.join( "build" ).join( path );
		write( &one.code , &folder )?;
		match compile( &folder )? {
			Compiled::Main( program ) => main = Some( program ) ,
			Compiled::Not( why ) => return Ok( Prepared::Not( why ) ) ,
			Compiled::Broken( why ) => return Ok( Prepared::Broken( why ) ) ,
		}
	}
	let ( repo , mut own ) = ( place.join( "repo" ) , Code::default() );
	for ( file , body ) in &one.code.files {
		// The second host puts the shared folders there itself.
		let shared = one.declared.shared.iter().find_map( |( last , name )| {
			Some( ( name.strip_prefix( BEFORE )? , file.strip_prefix( &format!( "shared/{last}/" ) )? ) )
		});
		if let Some( ( name , rest ) ) = shared {
			let only = Code {
				files: BTreeMap::from( [ ( rest.to_owned() , body.clone() ) ] ) ,
				..Code::default()
			};
			write( &only , &repo.join( name ) )?;
		} else if file != "Dockerfile" || main.is_none() {
			own.files.insert( file.clone() , body.clone() );
		}
	}
	let folder = repo.join( path );
	write( &own , &folder )?;
	if let Some( main ) = main {
		fs::copy( main , folder.join( "main" ) )?;
	}
	Ok( Prepared::Ready )
}

fn write( code: &Code , folder: &Path ) -> Result<()> {
	for ( path , file ) in &code.files {
		let path = folder.join( path );
		fs::create_dir_all( path.parent().context( "a file without a folder" )? )?;
		fs::write( &path , &file.body )?;
		let mode = if file.runs { 0o755 } else { 0o644 };
		fs::set_permissions( &path , Permissions::from_mode( mode ) )?;
	}
	Ok( () )
}

/// Has the second host release everything in its repo, and gives how that went.
fn release( checked: &Checked , place: &Path ) -> Result<Vec<PartStatus>> {
	let defaults = checked.work.snapshot.defaults().map_err( anyhow::Error::msg )?;
	fs::write( place.join( "repo" ).join( SETTINGS ) , defaults )?;
	// Whoever takes the port in between makes the start fail, and nothing else.
	let port = TcpListener::bind( "127.0.0.1:0" )?.local_addr()?.port();
	let settings = format!(
		"address: http://localhost:{port}\nlisten: {{port: {port}}}\nsandboxes: {{runner: process}}\n\
		 repos:\n  {REPO}: {{folder: ./repo}}\n"
	);
	fs::create_dir( place.join( "config" ) )?;
	fs::write( place.join( "config" ).join( SETTINGS ) , settings )?;
	let log = place.join( "log" );
	let file = File::create( &log )?;
	let child = Command::new( env::current_exe()? )
		.arg( "serve" )
		.current_dir( place )
		.stdin( Stdio::null() )
		.stdout( file.try_clone()? )
		.stderr( file )
		.spawn()?;
	let mut host = Second( child );
	let ( folder , started ) = ( place.join( "data/control" ) , Instant::now() );
	let look = loop {
		if let Ok( look ) = control::look( &folder ) {
			break look;
		}
		if host.0.try_wait()?.is_some() || started.elapsed() > LONGEST_START {
			let said = fs::read_to_string( &log ).unwrap_or_default();
			bail!( "the host that would run them did not start: {}" , said.trim() );
		}
		sleep( LOOK_AGAIN );
	};
	loop {
		let status = control::releases( &folder , look )?;
		if status.is_done {
			let repo = status.repos.into_iter().next().context( "the second host has no repo" )?;
			if let Some( problem ) = repo.problem {
				bail!( "the host that would run them cannot read them: {problem}" );
			}
			return Ok( repo.parts );
		}
		if host.0.try_wait()?.is_some() {
			bail!( "the host that ran them ended" );
		}
		sleep( LOOK_AGAIN );
	}
}

/// The host that runs only for this. It ends with this.
struct Second( Child );

impl Drop for Second {
	fn drop( &mut self ) {
		if let Some( id ) = i32::try_from( self.0.id() ).ok().and_then( Pid::from_raw ) {
			// It can have ended by itself.
			let _ = kill_process( id , Signal::TERM );
		}
		let started = Instant::now();
		while matches!( self.0.try_wait() , Ok( None ) ) {
			if started.elapsed() > LONGEST_STOP {
				let _ = self.0.kill();
				let _ = self.0.wait();
				return;
			}
			sleep( LOOK_AGAIN );
		}
	}
}

/// A folder that goes with everything in it.
pub( super ) struct Place( pub PathBuf );

impl Place {
	pub fn make() -> Result<Self> {
		let path = Path::new( PLACE ).join( format!( "host-check-{}" , Uuid::random() ) );
		DirBuilder::new().mode( 0o700 ).create( &path )?;
		let place = Self( path );
		fs::create_dir( place.0.join( "repo" ) )?;
		Ok( place )
	}
}

impl Drop for Place {
	fn drop( &mut self ) {
		if let Err( error ) = fs::remove_dir_all( &self.0 ) {
			eprintln!( "{} is still there: {error}" , self.0.display() );
		}
	}
}
