//! A collection's own `config.yaml`.

use crate::config::reader::Reader;
use crate::names;
use crate::yaml::{ self , Problem };

const NOT_YET: [ &str; 12 ] = [
     "written_by" ,
     "can_add" ,
     "indexes" ,
     "storage" ,
     "join_saves" ,
     "keep_copies" ,
     "keep_undo" ,
     "keep_trash" ,
     "delete_after" ,
     "throwaway" ,
     "offline" ,
     "clash" ,
];
const NOT_YET_NEW_DOCS: [ &str; 3 ] = [ "seen_by" , "others_can" , "group" ];

/// Reads the name of the collection, and gives the warnings about the file too.
///
/// A setting this host does not have yet is a mistake and not a warning. Whoever
/// wrote it counts on it.
///
/// # Errors
///
/// With everything that is wrong in the file.
pub( super ) fn parse( text: &str ) -> Result<( String , Vec<Problem> ) , Vec<Problem>> {
     let node = yaml::parse( text ).map_err( |problem| vec![ problem ] )?;
     let reader = Reader::default();
     let top = reader.open( "" , Some( &node ) );
     let new_docs = top.child( "new_docs" );
     for ( section , later ) in [ ( &top , &NOT_YET[ .. ] ) , ( &new_docs , &NOT_YET_NEW_DOCS ) ] {
          for ( key , _ ) in section.keys().filter( |( key , _ )| later.contains( key ) ) {
               section.wrong( key , "is not supported yet" );
          }
     }

     let name = top.text( "name" , "" );
     if !names::is_plain( &name ) {
          top.wrong( "name" , "must be a name with only lowercase letters, digits, - and _" );
     }
     match new_docs.text( "encryption" , "end-to-end" ).as_str() {
          "host-readable" => {}
          "end-to-end" => new_docs.wrong(
               "encryption" ,
               "must be host-readable. Without it, new docs are end-to-end, which this host cannot \
                do yet" ,
          ) ,
          other => {
               let help = format!( "must be end-to-end or host-readable, not {other:?}" );
               new_docs.wrong( "encryption" , &help );
          }
     }
     new_docs.finish();
     top.finish();
     let ( warnings , problems ) = reader.finish();
     if problems.is_empty() { Ok( ( name , warnings ) ) } else { Err( problems ) }
}

#[ cfg( test ) ]
mod tests {
     use super::*;

     #[ test ]
     fn good_files() {
          let ( name , warnings ) =
               parse( "name: cards\nnew_docs: {encryption: host-readable}\n" ).unwrap();
          assert_eq!( ( name.as_str() , warnings.len() ) , ( "cards" , 0 ) );
          let ( _ , warnings ) = parse(
               "name: my-cards_2\nother: 1\nnew_docs:\n  encryption: host-readable\n  more: 1" ,
          )
          .unwrap();
          let mut lines: Vec<_> = warnings.iter().map( |warning| warning.line ).collect();
          lines.sort_unstable();
          assert_eq!( lines , [ 2 , 5 ] );
     }

     #[ test ]
     fn every_mistake_names_its_line() {
          const GOOD: &str = "new_docs: {encryption: host-readable}\n";
          for ( text , line , says ) in [
               ( GOOD.to_owned() , 0 , "name must be" ) ,
               ( format!( "{GOOD}name: My Cards" ) , 2 , "name must be" ) ,
               ( format!( "{GOOD}name: [a]" ) , 2 , "name must be" ) ,
               ( "name: cards".to_owned() , 0 , "end-to-end" ) ,
               ( "name: cards\nnew_docs: {encryption: end-to-end}".to_owned() , 2 , "cannot do yet" ) ,
               ( "name: cards\nnew_docs: {encryption: none}".to_owned() , 2 , "not \"none\"" ) ,
               (
                    format!( "{GOOD}name: cards\nwritten_by: [a]" ) ,
                    3 ,
                    "written_by is not supported yet" ,
               ) ,
               ( format!( "{GOOD}name: cards\nindexes: {{text: [a]}}" ) , 3 , "not supported yet" ) ,
               (
                    "name: cards\nnew_docs:\n  encryption: host-readable\n  seen_by: group"
                         .to_owned() ,
                    4 ,
                    "new_docs.seen_by is not supported yet" ,
               ) ,
               ( "name: a\nname: b".to_owned() , 2 , "twice" ) ,
               ( "- a".to_owned() , 1 , "keys and values" ) ,
          ] {
               let problems = parse( &text ).unwrap_err();
               let found =
                    problems.iter().any( |one| one.line == line && one.message.contains( says ) );
               assert!( found , "{text}: {problems:?}" );
          }
     }
}
