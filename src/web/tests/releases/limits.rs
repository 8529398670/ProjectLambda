//! What one repo cannot take from the host, or from the others.

use std::io::Write as _;
use std::net::TcpListener;
use std::process::Stdio;
use std::thread;
use std::time::Duration;

use super::*;

/// Gives Git something on stdin.
fn give( repo: &Repo , words: &[ &str ] , input: &[ u8 ] ) -> String {
	let mut child = Command::new( "git" )
		.env( "GIT_CONFIG_GLOBAL" , "/dev/null" )
		.arg( "-C" )
		.arg( repo.folder.path() )
		.args( words )
		.stdin( Stdio::piped() )
		.stdout( Stdio::piped() )
		.spawn()
		.unwrap();
	child.stdin.take().unwrap().write_all( input ).unwrap();
	let output = child.wait_with_output().unwrap();
	assert!( output.status.success() );
	String::from_utf8( output.stdout ).unwrap().trim().to_owned()
}

fn first() -> ( Repo , Releasing ) {
	let repo = Repo::new();
	repo.lambda( "good" , "one" );
	repo.commit();
	let host = Releasing::new( &repo );
	host.turn();
	( repo , host )
}

fn from( name: &str , address: String ) -> config::Repo {
	config::Repo {
		name: name.to_owned() ,
		source: Source::Git { address , token: None } ,
		check_every: HOUR ,
		webhook_secret: None ,
	}
}

#[ test ]
fn a_small_repo_with_countless_files() {
	let ( repo , host ) = first();
	let before = host.commit( "lambdas/good" );
	let file = give( &repo , &[ "hash-object" , "-w" , "--stdin" ] , b"x" );
	let folder = |mode: &str , object: &str| {
		let lines: String = ( 0..100 ).map( |at| format!( "{mode} {object}\tn{at:03}\n" ) ).collect();
		give( &repo , &[ "mktree" ] , lines.as_bytes() )
	};
	let mut tree = folder( "100644 blob" , &file );
	for _ in 0..4 {
		tree = folder( "040000 tree" , &tree );
	}
	let top = give( &repo , &[ "mktree" ] , format!( "040000 tree {tree}\tlambdas\n" ).as_bytes() );
	let commit = repo.git( &[ "commit-tree" , &top , "-p" , "HEAD" , "-m" , "x" ] );
	repo.git( &[ "update-ref" , "HEAD" , &commit ] );
	host.turn();
	assert_eq!( host.status()[ "problem" ] , "it has too many files" );
	assert_eq!( host.commit( "lambdas/good" ) , before );
}

#[ test ]
fn files_that_are_too_large_to_be_read() {
	let ( repo , host ) = first();
	let long = give( &repo , &[ "hash-object" , "-w" , "--stdin" ] , &vec![ b'a'; 5000 ] );
	let line = format!( "120000 {long}\tlambdas/good/link\0" );
	give( &repo , &[ "update-index" , "-z" , "--index-info" ] , line.as_bytes() );
	repo.git( &[ "commit" , "--quiet" , "--message=test" ] );
	host.turn();
	assert_eq!( host.state( "lambdas/good" ) , "failed the link link is too long" );

	repo.git( &[ "rm" , "--quiet" , "--cached" , "lambdas/good/link" ] );
	repo.write( "config.yaml" , &format!( "# {}\n" , "a".repeat( 1_000_000 ) ) );
	repo.commit();
	host.turn();
	assert_eq!( host.state( "lambdas/good" ) , "failed config.yaml is larger than 1 MB" );
}

#[ test ]
fn pages_that_take_too_much_memory() {
	let ( repo , host ) = first();
	for name in [ "a" , "b" , "c" , "d" , "e" ] {
		repo.page( name , "<p>" , "" );
		fs::write( repo.folder.path().join( format!( "pages/{name}/x" ) ) , vec![ 0; 45_000_000 ] )
			.unwrap();
	}
	repo.commit();
	host.turn();
	let live = [ "a" , "b" , "c" , "d" ].map( |name| host.live( &format!( "pages/{name}" ) ).is_some() );
	assert_eq!( live , [ true; 4 ] );
	assert_eq!(
		host.state( "pages/e" ) ,
		"failed the pages of its repo are larger than 200 MB together"
	);
}

#[ test ]
fn a_name_belongs_to_the_repo_and_the_folder_that_has_it() {
	let ( evil , apps ) = ( Repo::new() , Repo::new() );
	evil.lambda( "mine" , "evil" );
	evil.write( "lambdas/mine/config.yaml" , "alias: apps/lambdas/pay\nhealth: {}\n" );
	evil.commit();
	apps.lambda( "good" , "one" );
	apps.commit();
	let host = Releasing::new( &apps );
	host.engine()
		.set_repos_for_test( vec![ from( "apps" , apps.address() ) , from( "evil" , evil.address() ) ] );
	host.turn();
	let pieces = host.host.apps.pieces();
	assert_eq!( pieces.id_of( "apps/lambdas/pay" ) , None );
	let problem = pieces.find( "evil/lambdas/mine" , PieceKind::Lambda ).unwrap_err();
	assert!( problem.contains( "must be a name in the same repo" ) , "{problem}" );

	// The old name leads to it until there is a folder with that name again.
	let old = pieces.id_of( "apps/lambdas/good" );
	apps.git( &[ "mv" , "lambdas/good" , "lambdas/older" ] );
	apps.commit();
	host.turn();
	assert_eq!( pieces.id_of( "apps/lambdas/good" ) , old );
	assert_eq!( pieces.id_of( "apps/lambdas/older" ) , old );
	apps.lambda( "good" , "new" );
	apps.page( "shop" , "<p>" , "lambdas/good" );
	let commit = apps.commit();
	host.turn();
	assert_eq!( pieces.id_of( "apps/lambdas/older" ) , old );
	assert_ne!( pieces.id_of( "apps/lambdas/good" ) , old );
	assert_eq!( host.commit( "lambdas/good" ) , commit );
	assert_eq!( host.live( "lambdas/good" ).unwrap().name , "apps/lambdas/good" );

	// A folder also gets its name back from an alias.
	apps.write( "lambdas/older/config.yaml" , "alias: lambdas/pay\nhealth: {}\n" );
	apps.commit();
	host.turn();
	assert_eq!( pieces.id_of( "apps/lambdas/pay" ) , old );
	apps.lambda( "pay" , "real" );
	apps.commit();
	host.turn();
	assert_ne!( pieces.id_of( "apps/lambdas/pay" ) , old );
	assert_eq!( host.live( "lambdas/pay" ).unwrap().name , "apps/lambdas/pay" );
	let before = pieces.by_id( old.unwrap() ).unwrap();
	assert_eq!( before.name , before.id.to_string() );
}

#[ test ]
fn a_repo_that_always_has_something_new() {
	let ( repo , other ) = ( Repo::new() , Repo::new() );
	repo.lambda( "slow" , "one" );
	repo.lambda( "slower" , "one" );
	let commit = repo.commit();
	other.lambda( "b" , "b" );
	other.commit();
	let host = Releasing::new( &repo );
	let mut busy = from( "a-busy" , other.address() );
	busy.check_every = Duration::ZERO;
	host.engine().set_repos_for_test( vec![ busy , from( "apps" , repo.address() ) ] );
	// Whenever a lambda is checked, the other repo has a new commit.
	*host.seen.moment.lock().unwrap() = Some( Box::new( move |what| {
		if what == "start" {
			other.commit();
		}
	} ) );
	let now: ZonedDateTime = "2026-01-01T12:00:00+00:00[UTC]".parse().unwrap();
	for _ in 0..3 {
		host.engine().turn( &now ).unwrap();
	}
	for name in [ "lambdas/slow" , "lambdas/slower" ] {
		assert_eq!( host.commit( name ) , commit );
	}
}

#[ test ]
fn a_server_that_says_nothing() {
	let ( repo , host ) = first();
	let listener = TcpListener::bind( "127.0.0.1:0" ).unwrap();
	let address = format!( "https://{}/a.git" , listener.local_addr().unwrap() );
	thread::spawn( move || {
		let mut kept = Vec::new();
		for stream in listener.incoming() {
			kept.push( stream );
		}
	} );
	host.engine().set_repos_for_test( vec![ from( "a-slow" , address ) , from( "apps" , repo.address() ) ] );
	repo.lambda( "good" , "two" );
	let commit = repo.commit();
	let now: ZonedDateTime = "2026-01-01T12:00:00+00:00[UTC]".parse().unwrap();
	let before = std::time::Instant::now();
	for _ in 0..5 {
		host.engine().turn( &now ).unwrap();
	}
	assert!( before.elapsed() < Duration::from_secs( 60 ) );
	assert_eq!( host.commit( "lambdas/good" ) , commit );
}

#[ test ]
fn what_a_piece_can_have() {
	let ( repo , host ) = first();
	repo.lambda( "both" , "both" );
	repo.write( "lambdas/both/config.yaml" , "shared: [shared/dates]\nhealth: {}\n" );
	repo.write( "lambdas/both/shared" , "a file" );
	repo.write( "shared/dates/a.py" , "a" );
	repo.page( "p" , "<p>" , "" );
	let many: String = ( 0..101 ).map( |at| format!( "  c{at}: read\n" ) ).collect();
	repo.write( "pages/p/config.yaml" , &format!( "collections:\n{many}" ) );
	repo.commit();
	host.turn();
	assert!( host.state( "lambdas/both" ).contains( "cannot have something called shared itself" ) );
	assert!( host.state( "pages/p" ).contains( "one more than the 100" ) );
}
