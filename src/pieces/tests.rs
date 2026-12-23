use std::fs::{ self , Permissions };
use std::os::unix::fs::symlink;

use tempfile::TempDir;

use super::*;
use crate::encryption::{ HostKeys , Key };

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
          fs::set_permissions( main , Permissions::from_mode( 0o755 ) ).unwrap();
     }

     fn read( &self ) -> Pieces {
          let folder = self.folder.path().join( "repo" );
          Pieces::read( &[ Repo { name: "test".to_owned() , folder } ] , &self.database ).unwrap()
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
     let pieces = setup.read();
     let names: Vec<_> = pieces.iter().map( |piece| piece.name.as_str() ).collect();
     assert_eq!( names , [ "test/lambdas/add" , "test/pages/bare" , "test/pages/todo" ] );
     assert_eq!( pieces.refused , BTreeMap::new() );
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
          ( "later" , "a: 1\nshared: [shared/cards]\nbrowser: [camera]" ) ,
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
     setup.write( "lambdas/wasm/main.wasm" , "" );
     setup.write( "lambdas/js/main.js" , "" );
     setup.lambda( "two" , "" );
     setup.write( "lambdas/two/main.js" , "" );
     setup.lambda( "warm" , "run: warm" );

     let pieces = setup.read();
     assert_eq!( pieces.iter().count() , 0 );
     let want = [
          ( "pages/no-index" , "it has no index.html" ) ,
          ( "pages/index-folder" , "it has no index.html" ) ,
          ( "pages/Capital" , "its name can have only lowercase" ) ,
          ( "pages/a b" , "its name can have only lowercase" ) ,
          ( "pages/broken" , "config.yaml: line 2: " ) ,
          (
               "pages/later" ,
               "config.yaml: line 2: shared is not supported yet; line 3: browser is not supported yet" ,
          ) ,
          ( "pages/access" , "config.yaml: line 1: collections.cards must be read or write" ) ,
          ( "pages/texts" , "language.yaml: line 2: " ) ,
          ( "pages/large" , "its files are larger than 50 MB together" ) ,
          ( "pages/link" , "it is a link and not a folder" ) ,
          ( "lambdas/no-main" , "it has no main" ) ,
          ( "lambdas/not-executable" , "its main is not executable. Run: chmod +x main" ) ,
          ( "lambdas/wasm" , "main.wasm is not supported yet" ) ,
          ( "lambdas/js" , "main.js is not supported yet" ) ,
          ( "lambdas/two" , "it has more than one of main, main.js" ) ,
          ( "lambdas/warm" , "config.yaml: line 1: run warm is not supported yet" ) ,
     ];
     assert_eq!( pieces.refused.len() , want.len() , "{:?}" , pieces.refused );
     for ( name , says ) in want {
          let reason = &pieces.refused[ &format!( "test/{name}" ) ];
          assert!( reason.starts_with( says ) , "{name}: {reason}" );
     }
     let error = pieces.find( "test/pages/no-index" , PieceKind::Page ).unwrap_err();
     assert_eq!( error , "test/pages/no-index is not imported: it has no index.html" );
}

#[ test ]
fn a_repo_that_cannot_be_read() {
     let setup = Setup::new();
     let reason = || setup.read().find( "test/pages/a" , PieceKind::Page ).unwrap_err();
     assert!( reason().contains( "there is no folder" ) , "{}" , reason() );
     setup.write( "README.md" , "" );
     assert!( reason().contains( "has no folder pages/ or lambdas/" ) , "{}" , reason() );
     setup.write( "pages/a/index.html" , "" );
     setup.read().find( "test/pages/a" , PieceKind::Page ).unwrap();
     setup.write( "config.yaml" , "timeout: 5s" );
     assert!( reason().contains( "for the whole repo is not supported yet" ) , "{}" , reason() );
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
          ( "../../secret" , "out" ) ,
          ( "../other/index.html" , "other.html" ) ,
          ( "../other" , "folder" ) ,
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
     assert_eq!( names , [ "a b" , "good.js" , "index.html" , "js/a.js" ] );
     assert_eq!( files[ "good.js" ] , "text: js/a.js" );
}
