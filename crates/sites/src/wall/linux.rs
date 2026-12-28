//! The wall, with Landlock.

use std::path::Path;

use anyhow::{ Context as _ , Result , bail };
use landlock::{
	ABI , Access as _ , AccessFs , AccessNet , CompatLevel , Compatible as _ , PathBeneath , PathFd ,
	Ruleset , RulesetAttr as _ , RulesetCreatedAttr as _ , RulesetStatus , Scope ,
};

pub fn around( folder: &Path ) -> Result<bool> {
	let folder = PathFd::new( folder ).with_context( || folder.display().to_string() )?;
	// The port is open already, so nothing has to be allowed for it.
	let done = Ruleset::default()
		.set_compatibility( CompatLevel::HardRequirement )
		.handle_access( AccessFs::from_all( ABI::V5 ) )?
		.handle_access( AccessNet::BindTcp | AccessNet::ConnectTcp )?
		.scope( Scope::AbstractUnixSocket | Scope::Signal )?
		.create()?
		.add_rule( PathBeneath::new( folder , AccessFs::ReadFile | AccessFs::ReadDir ) )?
		.restrict_self()?;
	match done.ruleset {
		RulesetStatus::FullyEnforced => Ok( true ) ,
		_ => bail!( "this kernel cannot put a wall around the sites" ) ,
	}
}

#[ cfg( test ) ]
mod tests {
	use std::fs;
	use std::net::{ TcpListener , TcpStream };
	use std::thread;

	use super::*;

	#[ test ]
	fn only_the_folder_is_left() {
		let all = tempfile::tempdir().unwrap();
		let ( inside , outside ) = ( all.path().join( "live" ) , all.path().join( "secret" ) );
		fs::create_dir( &inside ).unwrap();
		fs::write( inside.join( "page" ) , "page" ).unwrap();
		fs::write( &outside , "secret" ).unwrap();
		std::os::unix::fs::symlink( &outside , inside.join( "way-out" ) ).unwrap();
		let there = TcpListener::bind( "127.0.0.1:0" ).unwrap();
		let address = there.local_addr().unwrap();
		// It is around one thread and what that one starts, so the other tests go on without it.
		let behind = thread::spawn( move || {
			assert!( fs::read( &outside ).is_ok() && TcpStream::connect( address ).is_ok() );
			assert!( around( &inside ).unwrap() );
			assert_eq!( fs::read( inside.join( "page" ) ).unwrap() , b"page" );
			assert_eq!( fs::read_dir( &inside ).unwrap().count() , 2 );
			for path in [ &outside , &inside.join( "way-out" ) , &inside.join( "../secret" ) ] {
				assert!( fs::read( path ).is_err() , "{}" , path.display() );
			}
			assert!( fs::read( "/etc/passwd" ).is_err() );
			assert!( fs::write( inside.join( "new" ) , "x" ).is_err() );
			assert!( fs::remove_file( inside.join( "page" ) ).is_err() );
			assert!( TcpStream::connect( address ).is_err() );
			assert!( TcpListener::bind( "127.0.0.1:0" ).is_err() );
			// Nor from a thread that it starts later.
			let later = thread::spawn( move || TcpStream::connect( address ).is_err() );
			assert!( later.join().unwrap() );
		});
		behind.join().unwrap();
	}
}
