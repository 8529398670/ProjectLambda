//! Puts the shell, the library for pages and the host's texts into the binary.

use std::fmt::Write as _;
use std::path::Path;
use std::{ env , fs };

fn main() {
     let root = env::var( "CARGO_MANIFEST_DIR" ).expect( "cargo sets it" );
     let mut files = Vec::new();
     for name in [ "shell" , "lib" , "config/language.yaml" ] {
          println!( "cargo::rerun-if-changed={name}" );
          collect( Path::new( &root ) , name , &mut files );
     }
     files.sort();

     let mut code = String::from( "&[\n" );
     for name in files {
          let path = format!( "{root}/{name}" );
          writeln!( code , "    ({name:?}, include_bytes!({path:?}))," ).expect( "a String takes it" );
     }
     code.push_str( "]\n" );
     let out = env::var( "OUT_DIR" ).expect( "cargo sets it" );
     fs::write( Path::new( &out ).join( "own_files.rs" ) , code ).expect( "OUT_DIR can be written" );

     // The scripts that build the host say which commit it is.
     println!( "cargo::rerun-if-env-changed=HOST_COMMIT" );
}

fn collect( root: &Path , name: &str , files: &mut Vec<String> ) {
     let path = root.join( name );
     if !path.is_dir() {
          files.push( name.to_owned() );
          return;
     }
     for entry in fs::read_dir( &path ).expect( "the folder can be read" ) {
          let entry = entry.expect( "the folder can be read" ).file_name();
          let entry = entry.to_str().expect( "file names are UTF-8" );
          if !entry.starts_with( '.' ) {
               collect( root , &format!( "{name}/{entry}" ) , files );
          }
     }
}
