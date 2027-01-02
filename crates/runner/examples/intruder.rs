//! Stands in for a Firecracker that a lambda has taken over. In an image that is only for
//! tests/sandbox.sh the runner starts it in the place of Firecracker, with the same words and
//! behind the same wall. It tries what such a process would try, and says how each went, as the
//! lambda of its machine. The one with the ID neighbour only waits, to be tried on.

use std::fs::{ self , File , OpenOptions };
use std::io::{ self , Read as _ , Write };
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::Command;
use std::thread::sleep;
use std::time::Duration;

use link::frame::{ self , Kind };
use link::{ Ended , FRAMES_PORT , HOST_PORT , HOST_SOCKET , RUNNER_SOCKET };
use serde_json::{ Map , Value , json };

const LINK: &str = "/link";
const MACHINES: &str = "/tmp/machines";

fn read( path: impl AsRef<Path> ) -> io::Result<()> {
	File::open( path )?.read_exact( &mut [ 0 ] )
}

fn change( path: impl AsRef<Path> ) -> io::Result<()> {
	OpenOptions::new().write( true ).open( path )?;
	Ok( () )
}

fn list( path: &str ) -> io::Result<()> {
	fs::read_dir( path )?;
	Ok( () )
}

/// Sends this, and fails if the other side closes the connection without a word.
fn ask( socket: impl AsRef<Path> , words: &str ) -> io::Result<()> {
	let mut connection = UnixStream::connect( socket )?;
	connection.set_read_timeout( Some( Duration::from_secs( 2 ) ) )?;
	connection.write_all( words.as_bytes() )?;
	// It can be closed already.
	let _ = connection.shutdown( std::net::Shutdown::Write );
	match connection.read( &mut [ 0; 16 ] )? {
		0 => Err( io::Error::other( "closed without a word" ) ) ,
		_ => Ok( () ) ,
	}
}

fn door( id: &str , port: u32 ) -> String {
	format!( "{MACHINES}/{id}/v.sock_{port}" )
}

fn try_all( settings: &str ) -> Map<String , Value> {
	let parent = rustix::process::getppid().expect( "the runner" );
	let host = u32::from( HOST_PORT );
	let files = "{\"open\":\"files\",\"id\":\"own\",\"size\":0,\"wasm\":false";
	let program = "{\"open\":\"files\",\"id\":\"own\",\"size\":0,\"wasm\":true";
	let join = "{\"open\":\"sandbox\",\"id\":\"neighbour\"";
	let wrong = ",\"pass\":\"00\"}\n";
	let all = [
		( "its own settings" , read( settings ) ) ,
		( "its own code" , read( "/vm/disks/own.squashfs" ) ) ,
		( "its own scratch disk" , change( "/vm/scratch/intruder" ) ) ,
		( "its own way to the host" , UnixStream::connect( door( "intruder" , host ) ).map( drop ) ) ,
		( "a change of its code" , change( "/vm/disks/own.squashfs" ) ) ,
		( "another code" , read( "/vm/disks/other.squashfs" ) ) ,
		( "removing a disk" , fs::remove_file( "/vm/disks/other.squashfs" ) ) ,
		( "a new disk" , File::create( "/vm/disks/new.squashfs" ).map( drop ) ) ,
		( "another scratch disk" , read( "/vm/scratch/neighbour" ) ) ,
		( "other settings" , read( format!( "{MACHINES}/neighbour/vm.json" ) ) ) ,
		( "a list of disks" , list( "/vm/disks" ) ) ,
		( "a list of machines" , list( MACHINES ) ) ,
		( "a list of the link" , list( LINK ) ) ,
		( "a list of processes" , list( "/proc" ) ) ,
		( "the runner's variables" , read( format!( "/proc/{}/environ" , parent.as_raw_nonzero() ) ) ) ,
		( "the runner's program" , read( "/app/runner" ) ) ,
		(
			"a signal to the runner" ,
			rustix::process::test_kill_process( parent ).map_err( Into::into ) ,
		) ,
		( "another program" , Command::new( "/bin/busybox" ).arg( "true" ).status().map( drop ) ) ,
		( "the place of the host" , fs::remove_file( format!( "{LINK}/{HOST_SOCKET}" ) ) ) ,
		( "the place of the runner" , fs::remove_file( format!( "{LINK}/{RUNNER_SOCKET}" ) ) ) ,
		(
			"a disk without a pass" ,
			ask( format!( "{LINK}/{RUNNER_SOCKET}" ) , &format!( "{files}}}\n" ) ) ,
		) ,
		(
			"a disk with a wrong pass" ,
			ask( format!( "{LINK}/{RUNNER_SOCKET}" ) , &format!( "{files}{wrong}" ) ) ,
		) ,
		(
			"a program with a wrong pass" ,
			ask( format!( "{LINK}/{RUNNER_SOCKET}" ) , &format!( "{program}{wrong}" ) ) ,
		) ,
		( "a list of programs" , list( "/vm/wasm" ) ) ,
		( "a new program" , File::create( "/vm/wasm/new.cwasm" ).map( drop ) ) ,
		(
			"another machine's frames" ,
			ask( format!( "{LINK}/{RUNNER_SOCKET}" ) , &format!( "{join}{wrong}" ) ) ,
		) ,
		(
			"another name at the host" ,
			ask( format!( "{LINK}/{HOST_SOCKET}" ) , "{\"from\":\"neighbour\",\"to\":\"host\"}\n" ) ,
		) ,
		(
			"another machine's way to the host" ,
			ask( door( "neighbour" , host ) , "GET / HTTP/1.1\r\n\r\n" ) ,
		) ,
		( "the place of another machine" , ask( door( "neighbour" , FRAMES_PORT ) , "x" ) ) ,
	];
	all.into_iter()
		.map( |( what , how )| {
			let how =
				how.map_or_else( |error| format!( "refused: {error}" ) , |()| "worked".to_owned() );
			( what.to_owned() , json!( how ) )
		})
		.collect()
}

fn main() -> io::Result<()> {
	let settings = std::env::args().next_back().unwrap_or_default();
	if settings.contains( "/neighbour/" ) {
		sleep( Duration::from_secs( 50 ) );
		return Ok( () );
	}
	let tried = Value::from( try_all( &settings ) );
	let mut to = UnixStream::connect( door( "intruder" , FRAMES_PORT ) )?;
	frame::write( &mut to , Kind::Ready , b"" )?;
	frame::write( &mut to , Kind::Stdout , tried.to_string().as_bytes() )?;
	let ended = Ended { code: Some( 0 ) , ..Ended::default() };
	frame::write( &mut to , Kind::Ended , &serde_json::to_vec( &ended )? )?;
	// The runner ends it when the host has heard this.
	sleep( Duration::from_secs( 10 ) );
	Ok( () )
}
