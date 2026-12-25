//! The first program in a virtual machine. It sets the machine up, runs the lambda's
//! `main` as an ordinary user, and passes its bytes to the host and back. In the machine of a
//! build it runs the program that builds an image, as root.

mod doors;
mod machine;
mod sys;

use std::fs::File;
use std::io::{ self , Read as _ };
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt as _;
use std::process::{ Command , Stdio };
use std::sync::{ Arc , Mutex };
use std::thread;

use link::frame::{ self , Kind };
use link::program::{ ToHost , feed , pass_on , send , variables , wait_for };
use link::{ Ended , FRAMES_PORT , HOST_PORT , OUTSIDE_PORT , Settings };
use rustix::fs::sync;
use rustix::process::{ Pid , WaitStatus };
use rustix::system::{ RebootCommand , reboot };

use machine::Group;

/// The user that the lambda runs as.
const USER: u32 = 1000;

/// What builds an image, from docker/builder/.
const BUILDER: &str = "/usr/local/bin/build-image";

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

fn run( link: &mut UnixStream , to_host: &ToHost ) -> io::Result<Ended> {
	let mut bytes = Vec::new();
	if frame::read( link , &mut bytes )? != Some( Kind::Settings ) {
		return Err( io::Error::other( "the first frame has to be the settings" ) );
	}
	let settings: Settings = serde_json::from_slice( &bytes )?;
	let group = Arc::new( machine::set_up()? );
	let watched = Arc::clone( &group );
	thread::spawn( move || watched.watch() );
	sys::bring_up_loopback().map_err( |error| machine::what( "the loopback address" , error ) )?;
	let is_build = machine::is_build();
	// A build has no call, so it has nothing to ask the host for.
	doors::open( if is_build { &[ OUTSIDE_PORT ] } else { &[ HOST_PORT , OUTSIDE_PORT ] } )?;
	let ( program , folder ) =
		if is_build { ( BUILDER , "/context" ) } else { ( "/lambda/main" , "/lambda" ) };
	machine::enter( program )?;

	let mut command = Command::new( program );
	command
		.current_dir( folder )
		.env_clear()
		.env( "PATH" , "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin" )
		.env( "LANG" , "C.UTF-8" )
		.envs( &settings.env )
		.envs( [ ( "HOME" , "/tmp" ) , ( "TMPDIR" , "/tmp" ) ] )
		.envs( variables( OUTSIDE_PORT ) )
		.stdin( Stdio::piped() )
		.stdout( Stdio::piped() )
		.stderr( Stdio::piped() );
	if !is_build {
		command.uid( USER ).gid( USER );
		machine::give_up_rights()?;
	}
	// A new process starts in the group of the one that made it.
	group.enter()?;
	let started = command.spawn();
	group.leave()?;
	let mut child = started.map_err( |error| machine::what( "main cannot be run" , error ) )?;
	send( to_host , Kind::Ready , b"" )?;

	let ( stdin , from_host ) = ( child.stdin.take() , link.try_clone()? );
	thread::spawn( move || {
		feed( from_host , stdin );
		// The host has gone, and nobody wants an answer any more.
		let _ = reboot( RebootCommand::Restart );
	} );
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
	if is_build {
		// Its two disks are used again after this machine.
		sync();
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

/// Reads a small file of the kernel.
fn read_text( path: &str ) -> io::Result<String> {
	let mut text = String::new();
	File::open( path )?.read_to_string( &mut text )?;
	Ok( text )
}
