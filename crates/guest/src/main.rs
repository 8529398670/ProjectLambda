//! The first program in a virtual machine. It sets the machine up, runs the lambda's
//! `main` as an ordinary user, and passes its bytes to the host and back.

mod doors;
mod machine;
mod sys;

use std::fs::File;
use std::io::{ self , Read , Write as _ };
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt as _;
use std::process::{ ChildStdin , Command , Stdio };
use std::sync::{ Arc , Mutex , PoisonError };
use std::thread;

use link::frame::{ self , Kind };
use link::{ Ended , FRAMES_PORT , Settings };
use rustix::process::{ Pid , WaitOptions , WaitStatus , wait };
use rustix::system::{ RebootCommand , reboot };

use machine::Group;

/// The user that the lambda runs as.
const USER: u32 = 1000;

type Link = Arc<Mutex<UnixStream>>;

fn main() {
	// Without this connection there is nobody to tell what is wrong.
	if let Ok( mut link ) = machine::mount_basics().and_then( |()| sys::connect( FRAMES_PORT ) )
		&& let Ok( to_host ) = link.try_clone()
	{
		let to_host = Arc::new( Mutex::new( to_host ) );
		let ended = run( &mut link , &to_host ).unwrap_or_else( |error| Ended {
			not_started: Some( error.to_string() ) ,
			..Ended::default()
		} );
		if let Ok( ended ) = serde_json::to_vec( &ended ) {
			let _ = send( &to_host , Kind::Ended , &ended );
		}
		// The runner ends the machine as soon as the host has read that.
		let _ = io::copy( &mut link , &mut io::sink() );
	}
	let _ = reboot( RebootCommand::Restart );
}

fn send( link: &Link , kind: Kind , bytes: &[ u8 ] ) -> io::Result<()> {
	frame::write( &mut *link.lock().unwrap_or_else( PoisonError::into_inner ) , kind , bytes )
}

fn run( link: &mut UnixStream , to_host: &Link ) -> io::Result<Ended> {
	let mut bytes = Vec::new();
	if frame::read( link , &mut bytes )? != Some( Kind::Settings ) {
		return Err( io::Error::other( "the first frame has to be the settings" ) );
	}
	let settings: Settings = serde_json::from_slice( &bytes )?;
	let group = Arc::new( machine::set_up()? );
	let watched = Arc::clone( &group );
	thread::spawn( move || watched.watch() );
	sys::bring_up_loopback().map_err( |error| machine::what( "the loopback address" , error ) )?;
	doors::open()?;
	machine::enter()?;

	let mut command = Command::new( "/lambda/main" );
	command
		.current_dir( "/lambda" )
		.env_clear()
		.env( "PATH" , "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin" )
		.env( "LANG" , "C.UTF-8" )
		.envs( &settings.env )
		.envs( [ ( "HOME" , "/tmp" ) , ( "TMPDIR" , "/tmp" ) ] )
		.envs( doors::variables() )
		.uid( USER )
		.gid( USER )
		.stdin( Stdio::piped() )
		.stdout( Stdio::piped() )
		.stderr( Stdio::piped() );
	machine::give_up_rights()?;
	// A new process starts in the group of the one that made it.
	group.enter()?;
	let started = command.spawn();
	group.leave()?;
	let mut child = started.map_err( |error| machine::what( "main cannot be run" , error ) )?;
	send( to_host , Kind::Ready , b"" )?;

	let ( stdin , from_host ) = ( child.stdin.take() , link.try_clone()? );
	thread::spawn( move || feed( from_host , stdin ) );
	let outputs = [
		child.stdout.take().map( |from| pass_on( from , Kind::Stdout , to_host ) ) ,
		child.stderr.take().map( |from| pass_on( from , Kind::Stderr , to_host ) ) ,
	];
	let status = wait_for( Pid::from_child( &child ) )?;
	// What it left behind ends too, and with it the last one who could still write.
	group.kill()?;
	for output in outputs.into_iter().flatten() {
		let _ = output.join();
	}
	Ok( report( &group , status ) )
}

fn report( group: &Group , status: WaitStatus ) -> Ended {
	Ended {
		code: status.exit_status() ,
		signal: status.terminating_signal() ,
		not_started: None ,
		out_of_memory: group.ran_out_of_memory() ,
		memory: group.most_memory() ,
	}
}

/// Waits for one process, and lets go of all others that end before it. They have
/// no parent any more, so they belong to the first program.
fn wait_for( main: Pid ) -> io::Result<WaitStatus> {
	loop {
		match wait( WaitOptions::empty() ) {
			Ok( Some( ( process , status ) ) ) if process == main => return Ok( status ) ,
			Ok( _ ) | Err( rustix::io::Errno::INTR ) => {}
			Err( error ) => return Err( error.into() ) ,
		}
	}
}

/// Writes what the host sends to the stdin of `main`.
fn feed( mut from: UnixStream , mut stdin: Option<ChildStdin> ) {
	let mut bytes = Vec::new();
	while let Ok( Some( kind ) ) = frame::read( &mut from , &mut bytes ) {
		// One that does not read its input is free to. The rest is thrown away.
		let taken =
			kind == Kind::Input && stdin.as_mut().is_some_and( |to| to.write_all( &bytes ).is_ok() );
		if !taken {
			stdin = None;
		}
	}
	// The host has gone, and nobody wants an answer any more.
	let _ = reboot( RebootCommand::Restart );
}

fn pass_on(
	mut from: impl Read + Send + 'static ,
	kind: Kind ,
	to_host: &Link ,
) -> thread::JoinHandle<()> {
	let to_host = Arc::clone( to_host );
	thread::spawn( move || {
		let mut part = vec![ 0; 64 * 1024 ];
		while let Ok( count @ 1.. ) = from.read( &mut part ) {
			if send( &to_host , kind , &part[ ..count ] ).is_err() {
				return;
			}
		}
	} )
}

/// Reads a small file of the kernel.
fn read_text( path: &str ) -> io::Result<String> {
	let mut text = String::new();
	File::open( path )?.read_to_string( &mut text )?;
	Ok( text )
}
