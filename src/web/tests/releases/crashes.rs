use std::path::PathBuf;
use std::process::Command;
use std::sync::{ Arc , Mutex };

use tempfile::TempDir;

use super::{ Releasing , Repo };

const DOCS: &str = include_str!( "../../../../tests/browser/repo/lambdas/docs/main" );

/// Copies a data folder as it is now, as if the host had lost its power.
fn copy( data: &PathBuf ) -> TempDir {
	let copy = TempDir::new().unwrap();
	// On macOS this is one moment for each file.
	let words: &[ &str ] = if cfg!( target_os = "macos" ) { &[ "-Rc" ] } else { &[ "-R" ] };
	let status = Command::new( "cp" ).args( words ).arg( data ).arg( copy.path() ).status().unwrap();
	assert!( status.success() );
	copy
}

/// Starts a second host from what a first one has on the disk.
pub fn again( first: &Releasing , address: &str ) -> Releasing {
	let folder = Arc::new( copy( &first.host.settings.data_dir ) );
	Releasing::start_in( folder , address , first.host.key.clone() , Arc::default() )
}

/// A page, and a lambda with an image whose check writes a doc.
fn write( repo: &Repo , version: &str , more: &str ) {
	repo.page( "board" , version , "lambdas/add" );
	repo.write( "lambdas/add/main" , &format!( "{DOCS}\n# {version}\n" ) );
	repo.write( "lambdas/add/Dockerfile" , "FROM alpine\n" );
	let request =
		"{verb: docs.replace, input: {collection: cards, id: x, data: {a: 1}, create: true}}";
	let config = format!(
		"collections: {{cards: write}}\ntimeout: 30s\nhealth:\n  requests: [{request}]\n  say: true\n{more}"
	);
	repo.write( "lambdas/add/config.yaml" , &config );
}

#[ test ]
fn nothing_of_a_check_stays() {
	let repo = Repo::new();
	// The lambda says what it wrote, and fails after that.
	write( &repo , "one" , "  fail_below: 5\n" );
	repo.commit();
	let all = Releasing::new( &repo );
	all.turn();
	let state = all.state( "lambdas/add" );
	assert!( state.starts_with( "failed its check failed" ) , "{state}" );
	assert!( state.contains( "\"revision\": 1" ) , "{state}" );
	assert_eq!( all.left_docs() , 0 );
	write( &repo , "two" , "" );
	repo.commit();
	all.turn();
	assert_eq!( all.state( "lambdas/add" ) , "live" );
	assert_eq!( all.left_docs() , 0 );
}

#[ test ]
fn a_stop_at_any_moment() {
	let repo = Repo::new();
	write( &repo , "one" , "" );
	let first = repo.commit();
	let all = Releasing::new( &repo );
	all.turn();
	assert_eq!( all.state( "pages/board" ) , "live" );

	write( &repo , "two" , "" );
	let second = repo.commit();
	let copies = Arc::new( Mutex::new( Vec::new() ) );
	let ( to , data ) = ( Arc::clone( &copies ) , all.host.settings.data_dir.clone() );
	*all.seen.moment.lock().unwrap() =
		Some( Box::new( move |what| to.lock().unwrap().push( ( what.to_owned() , copy( &data ) ) ) ) );
	all.turn();
	*all.seen.moment.lock().unwrap() = None;
	let copies = std::mem::take( &mut *copies.lock().unwrap() );
	// Other threads start some that wait for later calls.
	let mut moments: Vec<_> = copies.iter().map( |( what , _ )| what.as_str() ).collect();
	moments.dedup();
	assert!( moments.starts_with( &[ "build" , "built" , "keep" , "start" , "keep" ] ) , "{moments:?}" );

	let mut started_with = Vec::new();
	for ( what , folder ) in copies {
		let key = all.host.key.clone();
		let new =
			Releasing::start_in( Arc::new( folder ) , &repo.address() , key , Arc::clone( &all.seen ) );
		// Either both are new or none is.
		let commits = [ "pages/board" , "lambdas/add" ].map( |name| new.commit( name ) );
		assert_eq!( commits[ 0 ] , commits[ 1 ] , "{what}" );
		started_with.push( if commits[ 0 ] == first { "old" } else { "new" } );
		new.turn();
		assert_eq!( new.commit( "pages/board" ) , second , "{what}" );
		assert_eq!( new.commit( "lambdas/add" ) , second , "{what}" );
		assert_eq!( new.state( "lambdas/add" ) , "live" , "{what}" );
		assert_eq!( new.left_docs() , 0 , "{what}" );
	}
	let new = started_with.iter().position( |one| *one == "new" ).unwrap();
	assert!( new >= 4 && started_with[ new.. ].iter().all( |one| *one == "new" ) , "{started_with:?}" );
}

/// A stop while something is built or checked is no fault of it.
#[ test ]
fn a_stop_in_order() {
	for at in [ "build" , "start" ] {
		let repo = Repo::new();
		write( &repo , "one" , "" );
		let commit = repo.commit();
		let all = Releasing::new( &repo );
		let engine = Arc::downgrade( all.host.engine.as_ref().unwrap() );
		*all.seen.moment.lock().unwrap() = Some( Box::new( move |what| {
			if what == at {
				engine.upgrade().unwrap().stop();
			}
		} ) );
		all.engine().ask();
		assert!(
			all.engine()
				.turn( &"2026-01-01T12:00:00+00:00[UTC]".parse().unwrap() )
				.unwrap()
				.is_zero()
		);
		assert!( all.live( "lambdas/add" ).is_none() , "{at}" );
		let new = again( &all , &repo.address() );
		new.turn();
		assert_eq!( new.commit( "lambdas/add" ) , commit , "{at}" );
	}
}
