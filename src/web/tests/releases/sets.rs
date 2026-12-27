use std::fs;

use serde_json::json;

use super::super::client::get;
use super::super::sign_in::Browser;
use super::super::{ HOME , sign_in };
use super::{ Releasing , Repo };

/// A page with the lambda that it calls, and another lambda that has nothing to do with them.
fn usual() -> Repo {
	let repo = Repo::new();
	repo.page( "todo-board" , "one" , "lambdas/add-card" );
	repo.lambda( "add-card" , "one" );
	repo.lambda( "send-report" , "a report" );
	repo
}

#[ test ]
fn what_calls_one_another_goes_live_together() {
	let repo = usual();
	let first = repo.commit();
	let all = Releasing::new( &repo );
	assert!( all.live( "pages/todo-board" ).is_none() );
	all.turn();
	let names = [ "pages/todo-board" , "lambdas/add-card" , "lambdas/send-report" ];
	assert_eq!( names.map( |name| all.commit( name ) ) , [ (); 3 ].map( |()| first.clone() ) );
	assert_eq!( names.map( |name| all.state( name ) ) , [ "live"; 3 ] );

	repo.page( "todo-board" , "two" , "lambdas/add-card" );
	repo.broken( "add-card" );
	repo.lambda( "send-report" , "two" );
	let second = repo.commit();
	all.turn();
	assert_eq!( names.map( |name| all.commit( name ) ) , [ &first[ .. ] , &first , &second ] );
	assert_eq!( all.state( names[ 0 ] ) , "waiting it waits for apps/lambdas/add-card" );
	assert_eq!(
		all.state( names[ 1 ] ) ,
		"failed its check failed: it ended with the exit code 7. It wrote: no luck"
	);
	assert_eq!( all.status()[ "commit" ] , second.as_str() );

	// Nothing is tried twice, and an unrelated commit changes nothing.
	*all.seen.moment.lock().unwrap() = Some( Box::new( |what| assert_ne!( what , "start" ) ) );
	repo.write( "README.md" , "new" );
	repo.commit();
	all.turn();
	assert_eq!(
		all.state( names[ 1 ] ) ,
		"failed its check failed: it ended with the exit code 7. It wrote: no luck"
	);
	*all.seen.moment.lock().unwrap() = None;

	repo.lambda( "add-card" , "three" );
	let third = repo.commit();
	all.turn();
	assert_eq!( names.map( |name| all.commit( name ) ) , [ &second[ .. ] , &third , &second ] );
	assert_eq!( all.state( names[ 1 ] ) , "live" );
}

#[ test ]
fn a_page_that_lists_what_is_not_there() {
	let repo = usual();
	repo.page( "todo-board" , "one" , "lambdas/add-card, lambdas/none" );
	repo.commit();
	let all = Releasing::new( &repo );
	all.turn();
	let state = all.state( "pages/todo-board" );
	assert!( state.starts_with( "failed it lists a lambda that it cannot call" ) , "{state}" );
	assert!( state.contains( "lambdas/none" ) , "{state}" );
	assert_eq!( all.state( "lambdas/add-card" ) , "waiting it waits for apps/pages/todo-board" );
	// It counts as soon as that is there.
	repo.lambda( "none" , "one" );
	repo.commit();
	all.turn();
	assert_eq!( all.state( "pages/todo-board" ) , "live" );
}

#[ test ]
fn a_new_name_keeps_the_id() {
	let repo = usual();
	repo.write( "pages/todo-board/app.js" , "let a = 1;" );
	repo.write( "pages/todo-board/style.css" , "a {}" );
	repo.commit();
	let all = Releasing::new( &repo );
	all.turn();
	let id = |name: &str| all.live( name ).unwrap().id;
	let ( page , lambda ) = ( id( "pages/todo-board" ) , id( "lambdas/add-card" ) );
	repo.git( &[ "mv" , "pages/todo-board" , "pages/board" ] );
	repo.git( &[ "mv" , "lambdas/add-card" , "lambdas/new-card" ] );
	// It changes a little at the same time.
	repo.page( "board" , "one" , "lambdas/new-card" );
	repo.git( &[ "rm" , "--quiet" , "-r" , "lambdas/send-report" ] );
	let commit = repo.commit();
	all.turn();
	assert_eq!( ( id( "pages/board" ) , id( "lambdas/new-card" ) ) , ( page , lambda ) );
	assert_eq!( all.commit( "pages/board" ) , commit );
	assert!( all.live( "lambdas/send-report" ).is_none() );
	assert_eq!( all.state( "lambdas/send-report" ) , "gone its folder is gone" );
	// Its old name still finds it, for apps that have that.
	assert_eq!( id( "pages/todo-board" ) , page );

	// One that comes back is the one from before.
	repo.lambda( "send-report" , "two" );
	repo.commit();
	all.turn();
	assert_eq!( all.state( "lambdas/send-report" ) , "live" );
}

#[ test ]
fn a_shared_folder_releases_everyone_who_lists_it() {
	let repo = Repo::new();
	repo.write( "shared/cards/check.sh" , "exit 0\n" );
	for ( name , rest ) in [
		( "one" , "" ) ,
		( "two" , "" ) ,
		( "strict" , "if test -e shared/cards/new; then echo too new >&2; exit 3; fi\n" ) ,
	] {
		let main = format!(
			"#!/bin/sh\nset -e\nsh shared/cards/check.sh\n{rest}cat >/dev/null\necho '{{\"result\": 1}}'\n"
		);
		repo.write( &format!( "lambdas/{name}/main" ) , &main );
		repo.write(
			&format!( "lambdas/{name}/config.yaml" ) ,
			"shared: [shared/cards]\nhealth: {}\n" ,
		);
	}
	repo.lambda( "other" , "one" );
	let first = repo.commit();
	let all = Releasing::new( &repo );
	all.turn();
	assert!( all.states().values().all( |one| one.0 == "live" ) , "{:?}" , all.states() );

	repo.write( "shared/cards/new" , "" );
	let second = repo.commit();
	all.turn();
	let commits =
		[ "one" , "two" , "strict" , "other" ].map( |name| all.commit( &format!( "lambdas/{name}" ) ) );
	assert_eq!( commits , [ &second[ .. ] , &second , &first , &first ] );
	assert_eq!(
		all.state( "lambdas/strict" ) ,
		"failed its check failed: it ended with the exit code 3. It wrote: too new"
	);
}

#[ test ]
fn a_page_that_is_open_keeps_its_files() {
	let repo = usual();
	repo.commit();
	let mut all = Releasing::new( &repo );
	all.turn();
	all.host = sign_in::finish( all.host );
	let app = "name: Todo\nslug: todo\ninstance: home\npages: {/: apps/pages/todo-board}\n";
	all.host.apps.add( app ).unwrap().unwrap();
	let owner = Browser::signed_in( &all.host );
	let open = || {
		let input = json!( { "path": "/todo" } );
		let opened = owner.send( &all.host , HOME , "session.open_page" , &input ).envelope();
		let files = opened[ "result" ][ "files" ].as_str().unwrap().to_owned();
		( files , opened[ "result" ][ "piece" ].clone() )
	};
	let read = |files: &str| get( &all.host , &format!( "{files}index.html" ) , &[] ).text().to_owned();
	let ( before , piece ) = open();
	assert_eq!( read( &before ) , "one" );
	repo.page( "todo-board" , "two" , "lambdas/add-card" );
	repo.commit();
	all.turn();
	let ( after , same ) = open();
	assert_eq!( ( read( &before ).as_str() , read( &after ).as_str() ) , ( "one" , "two" ) );
	// So does the form that browsers keep.
	let kept = |files: &str| get( &all.host , &format!( "{files}?saved" ) , &[] ).text().to_owned();
	assert!( kept( &before ).contains( "one" ) && kept( &after ).contains( "two" ) );
	assert_eq!( get( &all.host , &format!( "{after}?saved=1" ) , &[] ).status , 404 );
	assert_eq!( get( &all.host , "/_host/files/none/?saved" , &[] ).status , 404 );
	assert_eq!( piece , same );
}

#[ test ]
fn an_app_whose_page_comes_back() {
	let repo = usual();
	repo.commit();
	let mut all = Releasing::new( &repo );
	all.turn();
	all.host = sign_in::finish( all.host );
	let app = "name: Todo\nslug: todo\ninstance: home\npages: {/: apps/pages/todo-board}\n";
	all.host.apps.add( app ).unwrap().unwrap();
	fs::remove_dir_all( repo.folder.path().join( "pages" ) ).unwrap();
	repo.commit();
	all.turn();
	// A host that starts without the page does not have the app either.
	let again = super::crashes::again( &all , &repo.address() );
	let owner = Browser::signed_in( &again.host );
	let open = || {
		let input = json!( { "path": "/todo" } );
		owner.send( &again.host , HOME , "session.open_page" , &input ).code()
	};
	again.turn();
	assert_eq!( open() , "not_found" );
	repo.page( "todo-board" , "back" , "lambdas/add-card" );
	repo.commit();
	again.turn();
	assert_eq!( open() , "" );
}

#[ test ]
fn what_can_be_wrong_with_a_repo() {
	let repo = usual();
	let first = repo.commit();
	let all = Releasing::new( &repo );
	all.turn();
	repo.lambda( "send-report" , "two" );
	repo.commit();
	all.turn();
	// A forced push takes the last commit away.
	repo.git( &[ "reset" , "--quiet" , "--hard" , &first ] );
	repo.page( "todo-board" , "forced" , "lambdas/add-card" );
	let forced = repo.commit();
	all.turn();
	let commits = [ "pages/todo-board" , "lambdas/send-report" ].map( |name| all.commit( name ) );
	assert_eq!( commits , [ &forced[ .. ] , &first ] );

	// What is live stays when the repo cannot be read, also after a restart.
	repo.git( &[ "update-ref" , "-d" , "HEAD" ] );
	all.turn();
	let problem = all.status()[ "problem" ].as_str().unwrap().to_owned();
	assert!( problem.contains( "its main branch is gone" ) , "{problem}" );
	assert_eq!( all.commit( "pages/todo-board" ) , forced );
	let away = repo.folder.path().join( "away" );
	fs::rename( repo.folder.path().join( ".git" ) , &away ).unwrap();
	all.turn();
	let problem = all.status()[ "problem" ].as_str().unwrap().to_owned();
	assert!( problem.contains( "there is no such repo" ) , "{problem}" );
	let again = super::crashes::again( &all , &repo.address() );
	again.turn();
	assert_eq!( again.commit( "pages/todo-board" ) , forced );

	// Neither does a commit without any pages and lambdas end everything.
	fs::rename( &away , repo.folder.path().join( ".git" ) ).unwrap();
	for folder in [ "pages" , "lambdas" ] {
		fs::remove_dir_all( repo.folder.path().join( folder ) ).unwrap();
	}
	repo.commit();
	all.turn();
	let problem = all.status()[ "problem" ].as_str().unwrap().to_owned();
	assert!( problem.contains( "no pages and no lambdas" ) , "{problem}" );
	assert_eq!( all.commit( "pages/todo-board" ) , forced );
}
