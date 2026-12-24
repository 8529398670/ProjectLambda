//! `host check --run`, with the real program, because it starts that a second time.

use std::fs::{ self , Permissions };
use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;
use std::process::Command;

use tempfile::TempDir;

fn write( folder: &Path , path: &str , text: &str ) {
	let path = folder.join( path );
	fs::create_dir_all( path.parent().unwrap() ).unwrap();
	fs::write( &path , text ).unwrap();
	if path.ends_with( "main" ) {
		fs::set_permissions( path , Permissions::from_mode( 0o755 ) ).unwrap();
	}
}

fn lambda( folder: &Path , name: &str , main: &str , config: &str ) {
	write( folder , &format!( "lambdas/{name}/main" ) , &format!( "#!/bin/sh\n{main}\n" ) );
	write( folder , &format!( "lambdas/{name}/config.yaml" ) , config );
}

fn git( folder: &Path , words: &[ &str ] ) {
	let mut command = Command::new( "git" );
	command.env( "GIT_CONFIG_GLOBAL" , "/dev/null" ).env( "GIT_CONFIG_NOSYSTEM" , "1" );
	for name in [ "AUTHOR" , "COMMITTER" ] {
		command.env( format!( "GIT_{name}_NAME" ) , "Test" );
		command.env( format!( "GIT_{name}_EMAIL" ) , "test@example.com" );
	}
	let output = command.arg( "-C" ).arg( folder ).args( words ).output().unwrap();
	assert!( output.status.success() , "{words:?}: {output:?}" );
}

fn check( folder: &Path ) -> ( bool , String ) {
	let host = env!( "CARGO_BIN_EXE_host" );
	let output = Command::new( host ).arg( "check" ).arg( folder ).arg( "--run" ).output().unwrap();
	let said = [ output.stdout , output.stderr ].concat();
	( output.status.success() , String::from_utf8( said ).unwrap() )
}

const ANSWER: &str = "cat >/dev/null; echo '{\"result\": 1}'";

#[ test ]
fn what_the_samples_say() {
	let folder = TempDir::new().unwrap();
	let folder = folder.path();
	git( folder , &[ "init" , "--quiet" , "--initial-branch=main" ] );
	write( folder , "shared/words/words.sh" , "word=two\n" );
	// The sample arrives, and a shared folder is where it belongs.
	let main = "grep -q '\"title\":\"one\"' && . shared/words/words.sh && echo \"{\\\"result\\\": \\\"$word\\\"}\"";
	lambda( folder , "good" , main , "health: {title: one}\nshared: [shared/words]\n" );
	lambda( folder , "bad" , "echo no luck >&2; exit 7" , "health: {}\n" );
	lambda( folder , "plain" , ANSWER , "" );
	lambda( folder , "secret" , ANSWER , "health: {}\nsecrets: [shop]\n" );
	lambda( folder , "image" , "exit 3" , "health: {}\n" );
	write( folder , "lambdas/image/Dockerfile" , "FROM alpine" );
	write( folder , "lambdas/unknown/Dockerfile" , "FROM alpine" );
	write( folder , "lambdas/unknown/config.yaml" , "" );
	let ( is_good , said ) = check( folder );
	assert!( !is_good , "{said}" );
	for want in [
		"lambdas/good answered its sample\n" ,
		"lambdas/plain starts. " ,
		"lambdas/bad: error: its check failed: it ended with the exit code 7. It wrote: no luck\n" ,
		"lambdas/image: warning: on this machine, and not in its image, its check failed" ,
		"not checked: whether lambdas/secret answers its sample, because it needs a secret\n" ,
		"not checked: whether lambdas/unknown runs, because only its image can make its main" ,
		"error: 1 error and 1 warning." ,
	] {
		assert!( said.contains( want ) , "{want}: {said}" );
	}
}

#[ test ]
fn only_what_changed() {
	let folder = TempDir::new().unwrap();
	let ( work , remote ) = ( folder.path().join( "work" ) , folder.path().join( "remote" ) );
	fs::create_dir( &work ).unwrap();
	git( &work , &[ "init" , "--quiet" , "--initial-branch=main" ] );
	lambda( &work , "first" , ANSWER , "health: {}\nlambdas: [lambdas/second]\n" );
	lambda( &work , "second" , ANSWER , "health: {}\n" );
	lambda( &work , "third" , ANSWER , "health: {}\n" );
	git( &work , &[ "add" , "--all" ] );
	git( &work , &[ "commit" , "--quiet" , "--message=one" ] );
	git( &work , &[ "init" , "--quiet" , "--bare" , remote.to_str().unwrap() ] );
	git( &work , &[ "remote" , "add" , "origin" , remote.to_str().unwrap() ] );
	git( &work , &[ "push" , "--quiet" , "--set-upstream" , "origin" , "main" ] );
	let ( is_good , said ) = check( &work );
	assert!( is_good && said.starts_with( "No lambda has changed" ) , "{said}" );
	// What it calls is there too.
	lambda( &work , "first" , "true;" , "health: {}\nlambdas: [lambdas/second]\n" );
	lambda( &work , "first" , ANSWER , "health: {a: 1}\nlambdas: [lambdas/second]\n" );
	let ( is_good , said ) = check( &work );
	assert!(
		is_good && said.contains( "first answered" ) && said.contains( "second answered" ) ,
		"{said}"
	);
	assert!( !said.contains( "third" ) , "{said}" );
}
