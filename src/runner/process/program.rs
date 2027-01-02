//! Lambdas that are WebAssembly or JavaScript, on a machine for development. Each is a process of
//! this same program, as in the runner's container, but without a wall around it.

use std::collections::BTreeMap;
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::process::Child;

use link::client::Machine;
use wasm::{ Kind , Run };

use super::super::firecracker::listen;
use super::*;

/// Where what was compiled is kept, in the home folder.
const COMPILED: &str = ".cache/projectlambda/wasm";

impl ProcessRunner {
	pub( super ) fn start_program( &self , what: &Start ) -> Result<Box<dyn Sandbox>> {
		let ( near , far ) = UnixStream::pair()?;
		let ( talk , ends ) = Talk::new( what.is_warm );
		let events = ends.events.clone();
		// Nothing starts after a stop, because that takes the same lock.
		let mut running = lock( &self.0 );
		ensure!( !running.is_stopped , "the host stops" );
		let code = running.code_of( what ).context( "the files of a lambda" )?;
		let run = Run {
			kind: kind_of( &code.0.join( "code" ) , what.package )? ,
			memory: what.memory ,
			longest: what.longest.as_secs() ,
			doors: None ,
		};
		let child = command( &run )?
			.env( "PATH" , PATH )
			.stdin( OwnedFd::from( far ) )
			.stdout( Stdio::null() )
			.process_group( 0 )
			.spawn()?;
		let group = Pid::from_child( &child );
		running.groups.insert( group );
		drop( running );

		let all = Arc::clone( &self.0 );
		let begin = || -> Result<JoinHandle<()>> {
			let machine = Machine::over( near , &BTreeMap::new() )?;
			let mut input = machine.input()?;
			feed( ends , what.is_warm , move |bytes| match bytes {
				Some( bytes ) => input.write( bytes ) ,
				None => input.end() ,
			})?;
			let work = move || {
				listen( machine , &events );
				end( child , group , &all );
				drop( code );
			};
			Ok( thread::Builder::new().name( "lambda".to_owned() ).spawn( work )? )
		};
		let last = begin().inspect_err( |_| kill( group ) )?;
		let running = Arc::clone( &self.0 );
		Ok( Box::new( Process { talk , group: Some( group ) , running , last: Some( last ) } ) )
	}
}

/// Ends the process if it has not, once it has said all.
fn end( mut child: Child , group: Pid , running: &Mutex<Running> ) {
	{
		// Before it is reaped, its number cannot be somebody else's.
		let mut running = lock( running );
		kill( group );
		running.groups.remove( &group );
	}
	if let Err( error ) = child.wait() {
		log!( "[error] a lambda could not be waited for: {error}" );
	}
}

/// What to run of an unpacked lambda.
fn kind_of( folder: &Path , package: &Path ) -> Result<Kind> {
	let main = folder.join( "main.wasm" );
	if !main.exists() {
		return match compiled( wasm::javascript() )? {
			Ok( engine ) => Ok( Kind::JavaScript( engine , package.to_owned() ) ) ,
			Err( why ) => bail!( "the engine for JavaScript {why}" ) ,
		};
	}
	Ok( match compiled( &fs::read( main )? )? {
		Ok( code ) => Kind::Wasm( code ) ,
		Err( why ) => Kind::Broken( format!( "main.wasm {why}" ) ) ,
	})
}

/// Compiles this code, once for each version of the compiler. Gives what is wrong with it if it
/// cannot be.
fn compiled( code: &[ u8 ] ) -> Result<Result<PathBuf , String>> {
	let folder = env::home_dir().context( "this user has no home folder" )?.join( COMPILED );
	let stamp = code_hash( wasm::stamp()?.as_bytes() );
	let kept = folder.join( format!( "{}-{stamp}" , code_hash( code ) ) );
	if !kept.exists() {
		let made = match wasm::compile( code ) {
			Ok( made ) => made ,
			Err( why ) => return Ok( Err( format!( "{why:#}" ) ) ) ,
		};
		fs::create_dir_all( &folder )?;
		// Another host can do the same now, and nobody may find half of it.
		let new = folder.join( format!( "new-{}" , Uuid::random() ) );
		fs::write( &new , made )?;
		fs::rename( new , &kept )?;
	}
	Ok( Ok( kept ) )
}

/// This program once more, as the process of one lambda.
#[ cfg( not( test ) ) ]
fn command( run: &Run ) -> Result<Command> {
	let mut command = Command::new( env::current_exe()? );
	command.args( run.words() ).env_clear();
	Ok( command )
}

/// In the tests this program is the tests, and one of them is that process.
#[ cfg( test ) ]
fn command( run: &Run ) -> Result<Command> {
	let mut command = Command::new( env::current_exe()? );
	let name = "runner::process::tests::one_program";
	command.args( [ name , "--exact" , "--ignored" , "--nocapture" , "--test-threads=1" ] );
	command.env_clear().env( "LAMBDA_WORDS" , serde_json::to_string( &run.words() )? );
	Ok( command )
}
