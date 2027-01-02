use std::fs::{ self , Permissions };
use std::os::unix::fs::{ PermissionsExt as _ , symlink };

use tempfile::TempDir;

use super::*;
use crate::encryption::{ HostKeys , Key };
use crate::repos::{ Snapshot , Snapshots };

/// Makes a file one that can run.
pub fn make_executable( path: &Path ) {
	fs::set_permissions( path , Permissions::from_mode( 0o755 ) ).unwrap();
}

/// Opens the pages and lambdas, and makes everything live that is in these folders, each with the
/// name of its repo. Why the others are not is in `problems`.
pub fn import( data_dir: &Path , database: &Database , repos: &[ ( &str , &Path ) ] ) -> Arc<Pieces> {
	let pieces = Pieces::open( data_dir , database ).unwrap();
	let mut snapshots = Snapshots::new();
	for ( name , folder ) in repos {
		match Snapshot::of_folder( folder ) {
			Ok( snapshot ) => drop( snapshots.insert( ( *name ).to_owned() , Arc::new( snapshot ) ) ) ,
			Err( error ) => pieces.set_problem( name , Some( format!( "{error:#}" ) ) ) ,
		}
	}
	let mut live = HashSet::new();
	for ( repo , snapshot ) in &snapshots {
		for kind in PieceKind::ALL {
			for ( name , reason ) in snapshot.folders( kind.parent() ) {
				let path = format!( "{}/{name}" , kind.parent() );
				let found = reason.map_or_else(
					|| gather( &snapshots , repo , &path , kind ).map_err( |why| why.to_string() ) ,
					|why| Err( why.to_owned() ) ,
				);
				match found {
					Ok( package ) => {
						let place = ( &repo[ .. ] , &path[ .. ] , kind );
						let kept = pieces
							.keep( database , place , &snapshot.commit , &package )
							.unwrap();
						live.insert( kept.0.id );
						pieces.go_live( database , &[ Arc::new( kept.0 ) ] ).unwrap();
					}
					Err( reason ) => pieces.set_problem( &format!( "{repo}/{path}" ) , Some( reason ) ) ,
				}
			}
		}
	}
	let gone: Vec<_> =
		pieces.all().iter().map( |piece| piece.id ).filter( |id| !live.contains( id ) ).collect();
	pieces.end( database , &gone ).unwrap();
	Arc::new( pieces )
}

struct Setup {
	folder: TempDir ,
	database: Database ,
}

impl Setup {
	fn new() -> Self {
		let folder = TempDir::new().unwrap();
		let keys = HostKeys::new( Key::random() );
		let database = Database::open_host( &folder.path().join( "data" ) , &keys ).unwrap();
		Self { folder , database }
	}

	fn write( &self , path: &str , text: &str ) {
		let path = self.folder.path().join( "repo" ).join( path );
		fs::create_dir_all( path.parent().unwrap() ).unwrap();
		fs::write( path , text ).unwrap();
	}

	fn lambda( &self , name: &str , config: &str ) {
		self.write( &format!( "lambdas/{name}/main" ) , "#!/bin/sh\n" );
		self.write( &format!( "lambdas/{name}/config.yaml" ) , config );
		let main = self.folder.path().join( format!( "repo/lambdas/{name}/main" ) );
		make_executable( &main );
	}

	fn read( &self ) -> Arc<Pieces> {
		let folder = self.folder.path().join( "repo" );
		import( &self.folder.path().join( "data" ) , &self.database , &[ ( "test" , &folder ) ] )
	}
}

#[ test ]
fn what_is_found() {
	let setup = Setup::new();
	let config = "lambdas: [lambdas/add]\ncollections: {cards: write}\n";
	setup.write( "pages/todo/index.html" , "<p>" );
	setup.write( "pages/todo/config.yaml" , config );
	setup.write( "pages/todo/language.yaml" , "board: {add: Add}" );
	setup.write( "pages/bare/index.html" , "<p>" );
	// None of these is a page.
	setup.write( "pages/README.md" , "" );
	setup.write( "pages/.hidden/index.html" , "<p>" );
	setup.lambda( "add" , "timeout: 5s" );
	// Its main comes from the build.
	setup.write( "lambdas/film/Dockerfile" , "FROM alpine" );
	let pieces = setup.read();
	let names: Vec<_> = pieces.all().iter().map( |piece| piece.name.clone() ).collect();
	let want = [ "test/lambdas/add" , "test/lambdas/film" , "test/pages/bare" , "test/pages/todo" ];
	assert_eq!( names , want );
	assert_eq!( pieces.all().iter().filter( |piece| piece.has_dockerfile ).count() , 1 );
	assert_eq!( pieces.problems() , BTreeMap::new() );
	let todo = pieces.find( "test/pages/todo" , PieceKind::Page ).unwrap();
	assert_eq!( todo.collections.get( "cards" ) , Some( &Access::Write ) );
	assert!( todo.lambdas.contains( "test/lambdas/add" ) );
	assert_eq!( todo.texts.get( "board.add" ) , Some( &"Add".into() ) );
	let add = pieces.find( "test/lambdas/add" , PieceKind::Lambda ).unwrap();
	assert_eq!( ( add.timeout , add.files.len() ) , ( Duration::from_secs( 5 ) , 0 ) );
	assert!( pieces.find( "test/pages/todo" , PieceKind::Lambda ).is_err() );
	let missing = pieces.find( "test/pages/none" , PieceKind::Page ).unwrap_err();
	assert_eq!( missing , "there is no test/pages/none" );

	// The UUID stays after a restart, and after the folder was away for a while.
	let ( first , folder ) = ( todo.id , setup.folder.path().join( "repo/pages/todo" ) );
	assert_eq!( setup.read().find( "test/pages/todo" , PieceKind::Page ).unwrap().id , first );
	let away = setup.folder.path().join( "away" );
	fs::rename( &folder , &away ).unwrap();
	assert!( setup.read().find( "test/pages/todo" , PieceKind::Page ).is_err() );
	fs::rename( &away , &folder ).unwrap();
	let again = setup.read();
	assert_eq!( again.find( "test/pages/todo" , PieceKind::Page ).unwrap().id , first );
	assert_ne!( again.find( "test/pages/bare" , PieceKind::Page ).unwrap().id , first );
}

#[ test ]
fn every_reason_a_folder_is_not_imported() {
	let setup = Setup::new();
	setup.write( "pages/no-index/app.js" , "" );
	setup.write( "pages/index-folder/index.html/a" , "" );
	setup.write( "pages/Capital/index.html" , "" );
	setup.write( "pages/a b/index.html" , "" );
	for ( name , config ) in [
		( "broken" , "a: [" ) ,
		( "later" , "a: 1\nruns_on: computer" ) ,
		( "access" , "collections: {cards: all}" ) ,
	] {
		setup.write( &format!( "pages/{name}/index.html" ) , "" );
		setup.write( &format!( "pages/{name}/config.yaml" ) , config );
	}
	setup.write( "pages/texts/index.html" , "" );
	setup.write( "pages/texts/language.yaml" , "\na: [1]" );
	let large = setup.folder.path().join( "repo/pages/large" );
	setup.write( "pages/large/index.html" , "" );
	fs::File::create( large.join( "film.mp4" ) ).unwrap().set_len( 50_000_001 ).unwrap();
	let pages = setup.folder.path().join( "repo/pages" );
	symlink( pages.join( "texts" ) , pages.join( "link" ) ).unwrap();

	setup.write( "lambdas/no-main/other" , "" );
	setup.write( "lambdas/not-executable/main" , "" );
	setup.write( "lambdas/wasm/main.wasm" , "#!/bin/sh" );
	setup.write( "lambdas/component/main.wasm" , "\0asm\u{d}\0\u{1}\0" );
	setup.write( "lambdas/image/main.wasm" , "\0asm\u{1}\0\0\0" );
	setup.write( "lambdas/image/Dockerfile" , "" );
	setup.write( "lambdas/js/main.js" , "" );
	setup.write( "lambdas/js/config.yaml" , "scratch: 1GB" );
	setup.lambda( "two" , "" );
	setup.write( "lambdas/two/main.js" , "" );
	setup.lambda( "always" , "run: always\nretries: 2" );

	let pieces = setup.read();
	assert_eq!( pieces.all().len() , 0 );
	let want = [
		( "pages/no-index" , "it has no index.html" ) ,
		( "pages/index-folder" , "it has no index.html" ) ,
		( "pages/Capital" , "its name can have only lowercase" ) ,
		( "pages/a b" , "its name can have only lowercase" ) ,
		( "pages/broken" , "config.yaml: line 2: " ) ,
		( "pages/later" , "config.yaml: line 2: runs_on is not supported yet" ) ,
		( "pages/access" , "config.yaml: line 1: collections.cards must be read or write" ) ,
		( "pages/texts" , "language.yaml: line 2: " ) ,
		( "pages/large" , "its files are larger than 50 MB together" ) ,
		( "pages/link" , "it is a link and not a folder" ) ,
		( "lambdas/no-main" , "it has no main" ) ,
		( "lambdas/not-executable" , "its main is not executable. Run: chmod +x main" ) ,
		( "lambdas/wasm" , "its main.wasm is not WebAssembly" ) ,
		( "lambdas/component" , "its main.wasm is a component" ) ,
		( "lambdas/image" , "it has a main.wasm, which runs without an image" ) ,
		( "lambdas/js" , "config.yaml: line 1: scratch cannot be there" ) ,
		( "lambdas/two" , "it has more than one of main, main.js" ) ,
		( "lambdas/always" , "config.yaml: line 2: retries is about calls" ) ,
	];
	let problems = pieces.problems();
	assert_eq!( problems.len() , want.len() , "{problems:?}" );
	// The check before a push finds the same ones, and no other.
	let refused = crate::check::tests::refused( &setup.folder.path().join( "repo" ) );
	assert_eq!( refused , want.iter().map( |( name , _ )| ( *name ).to_owned() ).collect() );
	for ( name , says ) in want {
		let reason = &problems[ &format!( "test/{name}" ) ];
		assert!( reason.starts_with( says ) , "{name}: {reason}" );
	}
	let error = pieces.find( "test/pages/no-index" , PieceKind::Page ).unwrap_err();
	assert!( error.starts_with( "test/pages/no-index is not live: it has no index.html" ) );
}

#[ test ]
fn a_repo_that_cannot_be_read() {
	let setup = Setup::new();
	let reason = || setup.read().find( "test/pages/a" , PieceKind::Page ).unwrap_err();
	assert!( reason().contains( "No such file" ) , "{}" , reason() );
	setup.write( "pages/a/index.html" , "" );
	setup.read().find( "test/pages/a" , PieceKind::Page ).unwrap();
	// What is there for the whole repo counts where a lambda says nothing.
	setup.lambda( "own" , "timeout: 7s" );
	setup.lambda( "usual" , "" );
	setup.write( "config.yaml" , "timeout: 5s" );
	let pieces = setup.read();
	let timeout = |name: &str| pieces.find( name , PieceKind::Lambda ).unwrap().timeout.as_secs();
	assert_eq!( ( timeout( "test/lambdas/own" ) , timeout( "test/lambdas/usual" ) ) , ( 7 , 5 ) );
	setup.write( "config.yaml" , "timeout: long" );
	let pieces = setup.read();
	let problem = pieces.problems()[ "test/lambdas/usual" ].clone();
	assert!( problem.contains( "line 1" ) && problem.contains( "timeout" ) , "{problem}" );
}

/// Only these can ever be served.
#[ test ]
fn the_files_of_a_page() {
	let setup = Setup::new();
	for name in [
		"index.html" ,
		"js/a.js" ,
		"js/config.yaml" ,
		"Config.YAML" ,
		".env" ,
		".git/a" ,
		"js/.b" ,
		"a b" ,
	] {
		// macOS takes Config.YAML for config.yaml, so it has to be a good one.
		setup.write( &format!( "pages/todo/{name}" ) , &format!( "text: {name}" ) );
	}
	setup.write( "pages/other/index.html" , "secret" );
	setup.write( "secret" , "secret" );
	let page = setup.folder.path().join( "repo/pages/todo" );
	for ( target , link ) in [
		( "js/a.js" , "good.js" ) ,
		( "good.js" , "again.js" ) ,
		( "js" , "inside" ) ,
		( ".env" , "env" ) ,
		( "js/config.yaml" , "settings" ) ,
		( "none" , "broken" ) ,
	] {
		symlink( target , page.join( link ) ).unwrap();
	}
	let pieces = setup.read();
	let files = &pieces.find( "test/pages/todo" , PieceKind::Page ).unwrap().files;
	let names: Vec<_> = files.keys().map( String::as_str ).collect();
	assert_eq!( names , [ "a b" , "again.js" , "good.js" , "index.html" , "js/a.js" ] );
	for name in [ "again.js" , "good.js" ] {
		assert_eq!( files[ name ] , "text: js/a.js" );
	}

	let out = page.join( "out" );
	for target in [ "../../secret" , "../other/index.html" , "../other" , "/etc/passwd" , "out" ] {
		symlink( target , &out ).unwrap();
		let problem = setup.read().problems().remove( "test/pages/todo" ).unwrap();
		assert!( problem.starts_with( "the link out leads " ) , "{target}: {problem}" );
		fs::remove_file( &out ).unwrap();
	}
	assert_eq!( setup.read().problems() , BTreeMap::new() );
}
