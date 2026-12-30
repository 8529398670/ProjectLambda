use std::fs;
use std::io::{ Read as _ , Write as _ };
use std::net::TcpListener;
use std::path::Path;
use std::process::{ Command , Stdio };
use std::thread;

use tempfile::TempDir;

use super::git::{ Git , Source };

/// Runs Git in a repo of a test.
fn git( folder: &Path , words: &[ &str ] , input: &[ u8 ] ) -> String {
	let mut command = Command::new( "git" );
	command.env_clear().env( "PATH" , std::env::var_os( "PATH" ).unwrap() );
	for name in [ "AUTHOR" , "COMMITTER" ] {
		command.env( format!( "GIT_{name}_NAME" ) , "Test" );
		command.env( format!( "GIT_{name}_EMAIL" ) , "test@example.com" );
	}
	command.env( "GIT_CONFIG_GLOBAL" , "/dev/null" ).env( "GIT_CONFIG_NOSYSTEM" , "1" );
	command.arg( "-C" ).arg( folder ).args( words );
	let mut child = command
		.stdin( Stdio::piped() )
		.stdout( Stdio::piped() )
		.stderr( Stdio::piped() )
		.spawn()
		.unwrap();
	child.stdin.take().unwrap().write_all( input ).unwrap();
	let output = child.wait_with_output().unwrap();
	assert!( output.status.success() , "{words:?}: {}" , String::from_utf8_lossy( &output.stderr ) );
	String::from_utf8( output.stdout ).unwrap().trim().to_owned()
}

/// A repo with one commit, and the address of it.
fn repo( folder: &Path ) -> String {
	git( folder , &[ "init" , "--quiet" , "--initial-branch=main" ] , b"" );
	fs::create_dir_all( folder.join( "pages/a" ) ).unwrap();
	fs::write( folder.join( "pages/a/index.html" ) , "<p>" ).unwrap();
	git( folder , &[ "add" , "--all" ] , b"" );
	git( folder , &[ "commit" , "--quiet" , "--message=one" ] , b"" );
	format!( "file://{}" , folder.display() )
}

fn fetch( git: &Git , address: &str ) -> Result<String , String> {
	git.fetch( Source { address , token: None } ).map_err( |error| format!( "{error:#}" ) )
}

#[ test ]
fn an_object_that_is_broken() {
	let folder = TempDir::new().unwrap();
	let ( from , to ) = ( folder.path().join( "from" ) , folder.path().join( "to" ) );
	fs::create_dir( &from ).unwrap();
	let address = repo( &from );
	let copy = Git::for_tests( to , 1_000_000_000 );
	let first = fetch( &copy , &address ).unwrap();
	// A name that Git itself would never make, because it could lead to another folder.
	let blob = git( &from , &[ "rev-parse" , "HEAD:pages/a/index.html" ] , b"" );
	let raw: Vec<u8> =
		( 0..20 ).map( |at| u8::from_str_radix( &blob[ at * 2..at * 2 + 2 ] , 16 ).unwrap() ).collect();
	let tree = [ &b"100644 ..\0"[ .. ] , &raw ].concat();
	let tree = git( &from , &[ "hash-object" , "-w" , "--literally" , "-t" , "tree" , "--stdin" ] , &tree );
	let commit = git( &from , &[ "commit-tree" , &tree , "-p" , "HEAD" , "-m" , "bad" ] , b"" );
	git( &from , &[ "update-ref" , "HEAD" , &commit ] , b"" );
	let error = fetch( &copy , &address ).unwrap_err();
	assert!( error.contains( "hasDotdot" ) , "{error}" );
	assert_eq!( copy.newest().unwrap() , Some( first ) );
}

#[ test ]
fn a_repo_that_is_too_large() {
	let folder = TempDir::new().unwrap();
	let ( from , to ) = ( folder.path().join( "from" ) , folder.path().join( "to" ) );
	fs::create_dir( &from ).unwrap();
	let address = repo( &from );
	let copy = Git::for_tests( to.clone() , 3_000_000 );
	fetch( &copy , &address ).unwrap();
	// Nothing in it can be made smaller.
	let mut noise = vec![ 0; 5_000_000 ];
	fs::File::open( "/dev/urandom" ).unwrap().read_exact( &mut noise ).unwrap();
	fs::write( from.join( "noise" ) , &noise[ ..2_000_000 ] ).unwrap();
	git( &from , &[ "add" , "--all" ] , b"" );
	git( &from , &[ "commit" , "--quiet" , "--message=fits" ] , b"" );
	fetch( &copy , &address ).unwrap();
	fs::write( from.join( "noise" ) , &noise ).unwrap();
	git( &from , &[ "add" , "--all" ] , b"" );
	git( &from , &[ "commit" , "--quiet" , "--message=large" ] , b"" );
	assert_eq!( fetch( &copy , &address ).unwrap_err() , "it takes more than 3 MB" );
	assert!( !to.exists() );
}

/// Takes one request and says that whoever sends it may not. Gives what the header said.
fn refuse( says: &'static str ) -> ( String , thread::JoinHandle<Option<String>> ) {
	let listener = TcpListener::bind( "127.0.0.1:0" ).unwrap();
	let address = format!( "http://{}/a.git" , listener.local_addr().unwrap() );
	let answer = move || {
		let ( mut stream , _ ) = listener.accept().unwrap();
		let mut got = Vec::new();
		while !got.ends_with( b"\r\n\r\n" ) {
			let mut one = [ 0 ];
			stream.read_exact( &mut one ).unwrap();
			got.push( one[ 0 ] );
		}
		let head = "Content-Length: 0\r\nConnection: close\r\n";
		write!( stream , "HTTP/1.1 {says}\r\n{head}\r\n" ).unwrap();
		let got = String::from_utf8( got ).unwrap();
		let found = got.lines().find_map( |line| line.strip_prefix( "Authorization: " ) );
		found.map( str::to_owned )
	};
	( address , thread::spawn( answer ) )
}

#[ test ]
fn a_token_that_is_wrong() {
	let folder = TempDir::new().unwrap();
	let copy = Git::for_tests( folder.path().join( "to" ) , 1_000_000 );
	for ( says , token , want ) in [
		(
			"401 Unauthorized\r\nWWW-Authenticate: Basic realm=\"a\"" ,
			Some( "abc" ) ,
			"its token was refused" ,
		) ,
		( "403 Forbidden" , Some( "abc" ) , "its token was refused" ) ,
		(
			"401 Unauthorized\r\nWWW-Authenticate: Basic realm=\"a\"" ,
			None ,
			"it is private or is not there" ,
		) ,
		( "404 Not Found" , Some( "abc" ) , "there is no such repo" ) ,
		(
			"301 Moved Permanently\r\nLocation: http://127.0.0.1:1/b.git/info/refs" ,
			None ,
			"it has moved" ,
		) ,
	] {
		let ( address , asked ) = refuse( says );
		let error = copy.fetch( Source { address: &address , token } ).unwrap_err().to_string();
		assert!( error.starts_with( want ) , "{says}: {error}" );
		let sent = asked.join().unwrap();
		assert_eq!( sent.as_deref() , token.map( |_| "Basic eC1hY2Nlc3MtdG9rZW46YWJj" ) , "{says}" );
	}
	// Outside of tests nothing but https is used at all.
	let copy = Git::new( folder.path().join( "strict" ) );
	for address in [ "http://127.0.0.1:1/a.git" , "file:///tmp" , "ext::sh -c true" ] {
		let error = fetch( &copy , address ).unwrap_err();
		assert!( error.contains( "not allowed" ) , "{address}: {error}" );
	}
}

fn after_damage( damage: impl FnOnce( &Path , &str ) ) -> Vec<Result<bool , String>> {
	let folder = TempDir::new().unwrap();
	let ( from , to ) = ( folder.path().join( "from" ) , folder.path().join( "to" ) );
	fs::create_dir( &from ).unwrap();
	let address = repo( &from );
	let copy = Git::for_tests( to.clone() , 1_000_000_000 );
	fetch( &copy , &address ).unwrap();
	let commit = |words: &str| {
		fs::write( from.join( "pages/a/index.html" ) , words ).unwrap();
		git( &from , &[ "add" , "--all" ] , b"" );
		git( &from , &[ "commit" , "--quiet" , "--message=more" ] , b"" );
		git( &from , &[ "rev-parse" , "HEAD" ] , b"" )
	};
	let second = commit( "<p>two" );
	fetch( &copy , &address ).unwrap();
	damage( &to , &second );
	let third = commit( "<p>three" );
	( 0..3 )
		.map( |_| {
			let got = fetch( &copy , &address )?;
			copy.entries( &got ).map_err( |error| format!( "{error:#}" ) )?;
			Ok( got == third )
		})
		.collect()
}

#[ test ]
fn a_lock_that_a_killed_fetch_left_is_removed() {
	let got = after_damage( |to , _| fs::write( to.join( "refs/host/newest.lock" ) , "" ).unwrap() );
	assert_eq!( got.last() , Some( &Ok( true ) ) , "{got:?}" );
}

#[ test ]
fn a_copy_that_a_power_cut_broke_is_made_anew() {
	let got = after_damage( |to , _| fs::write( to.join( "refs/host/newest" ) , "" ).unwrap() );
	assert_eq!( got.last() , Some( &Ok( true ) ) , "{got:?}" );
}
