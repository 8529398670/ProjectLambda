//! Walks the file and collects everything wrong with it, so that one start names
//! every mistake and not just the first.

use std::cell::RefCell;
use std::time::Duration;

use super::units;
use crate::yaml::{ Entry , Node , Problem , Value };

#[ derive( Default ) ]
pub struct Reader {
     problems: RefCell<Vec<Problem>> ,
     warnings: RefCell<Vec<Problem>> ,
}

/// One level of the file: its keys, and which of them were read.
pub struct Section<'a> {
     reader: &'a Reader ,
     path: String ,
     entries: &'a [ Entry ] ,
     read: RefCell<Vec<String>> ,
}

impl Reader {
     pub fn add( &self , problem: Problem ) {
          self.problems.borrow_mut().push( problem );
     }

     /// Reads a node as a section. A missing or empty one has no keys, so
     /// everything in it gets its default.
     pub fn open<'a>( &'a self , path: &str , node: Option<&'a Node> ) -> Section<'a> {
          let entries: &[ Entry ] = match node.map( |node| ( &node.value , node.line ) ) {
               None | Some( ( Value::Empty , _ ) ) => &[] ,
               Some( ( Value::Map( entries ) , _ ) ) => entries ,
               Some( ( _ , line ) ) => {
                    let name = if path.is_empty() { "the file" } else { path };
                    self.add( Problem {
                         line ,
                         message: format!( "{name} must have keys and values under it" ) ,
                    } );
                    &[]
               }
          };
          Section { reader: self , path: path.to_owned() , entries , read: RefCell::default() }
     }

     /// Gives the warnings and the problems.
     pub fn finish( self ) -> ( Vec<Problem> , Vec<Problem> ) {
          ( self.warnings.into_inner() , self.problems.into_inner() )
     }
}

impl<'a> Section<'a> {
     pub fn reader( &self ) -> &'a Reader {
          self.reader
     }

     fn name( &self , key: &str ) -> String {
          if self.path.is_empty() { key.to_owned() } else { format!( "{}.{key}" , self.path ) }
     }

     /// Every key with its line, in the order of the file.
     pub fn keys( &self ) -> impl Iterator<Item = ( &'a str , usize )> + use<'a> {
          self.entries.iter().map( |entry| ( entry.key.as_str() , entry.line ) )
     }

     /// Gives a key's node and marks it as read. There is none when the key is
     /// missing or has no value.
     fn take( &self , key: &str ) -> Option<&'a Node> {
          self.read.borrow_mut().push( key.to_owned() );
          let entry = self.entries.iter().find( |entry| entry.key == key )?;
          ( !matches!( entry.node.value , Value::Empty ) ).then_some( &entry.node )
     }

     pub fn child( &self , key: &str ) -> Section<'a> {
          self.reader.open( &self.name( key ) , self.take( key ) )
     }

     /// Where a key's value is, or 0 if it is not in the file.
     pub fn line( &self , key: &str ) -> usize {
          self.entries.iter().find( |entry| entry.key == key ).map_or( 0 , |entry| entry.node.line )
     }

     pub fn wrong( &self , key: &str , what: &str ) {
          let message = format!( "{} {what}" , self.name( key ) );
          self.reader.add( Problem { line: self.line( key ) , message } );
     }

     /// Warns about every key that nothing read.
     pub fn finish( &self ) {
          let read = self.read.borrow();
          for entry in self.entries.iter().filter( |entry| !read.contains( &entry.key ) ) {
               let name = self.name( &entry.key );
               self.reader.warnings.borrow_mut().push( Problem {
                    line: entry.line ,
                    message: format!( "{name} is not a setting of this host, so it is ignored" ) ,
               } );
          }
     }

     /// Gives a key's value as it was written.
     fn scalar( &self , key: &str ) -> Option<&'a str> {
          match &self.take( key )?.value {
               Value::Text( text ) => Some( text ) ,
               _ => {
                    self.wrong( key , "must be a single value" );
                    None
               }
          }
     }

     pub fn text( &self , key: &str , fallback: &str ) -> String {
          self.scalar( key ).unwrap_or( fallback ).to_owned()
     }

     pub fn flag( &self , key: &str , fallback: bool ) -> bool {
          match self.scalar( key ) {
               None => fallback ,
               Some( "true" ) => true ,
               Some( "false" ) => false ,
               Some( other ) => {
                    self.wrong( key , &format!( "must be true or false, not {other:?}" ) );
                    fallback
               }
          }
     }

     pub fn number( &self , key: &str , fallback: u64 , least: u64 , most: u64 ) -> u64 {
          let Some( value ) = self.scalar( key ) else { return fallback };
          let digits = value.bytes().all( |byte| byte.is_ascii_digit() );
          match value.parse() {
               Ok( number ) if digits && ( least..=most ).contains( &number ) => number ,
               _ => {
                    let help =
                         format!( "must be a whole number from {least} to {most}, not {value:?}" );
                    self.wrong( key , &help );
                    fallback
               }
          }
     }

     pub fn size( &self , key: &str , fallback: u64 , least: u64 , most: u64 ) -> u64 {
          let kind = "a size such as 500KB, 1MB or 2GB";
          self.measure( key , fallback , ( least , most ) , kind , units::parse_size , units::size_text )
     }

     pub fn duration(
          &self ,
          key: &str ,
          fallback: Duration ,
          least: Duration ,
          most: Duration ,
     ) -> Duration {
          let kind = "a time such as 30s, 30m, 12h or 7d";
          self.measure( key , fallback , ( least , most ) , kind , units::parse_time , units::time_text )
     }

     fn measure<T: Copy + PartialOrd>(
          &self ,
          key: &str ,
          fallback: T ,
          ( least , most ): ( T , T ) ,
          kind: &str ,
          parse: fn( &str ) -> Option<T> ,
          write: fn( T ) -> String ,
     ) -> T {
          let Some( value ) = self.scalar( key ) else { return fallback };
          let help = match parse( value ) {
               Some( found ) if least <= found && found <= most => return found ,
               Some( _ ) => {
                    format!( "must be from {} to {}, not {value:?}" , write( least ) , write( most ) )
               }
               None => format!( "must be {kind}, not {value:?}" ) ,
          };
          self.wrong( key , &help );
          fallback
     }

     /// Gives the values of a list, each with its line. There is none when the key is
     /// missing or its value is wrong.
     pub fn list( &self , key: &str ) -> Option<Vec<( String , usize )>> {
          let Value::List( list ) = &self.take( key )?.value else {
               self.wrong( key , "must be a list, such as [one, two]" );
               return None;
          };
          let texts = list.iter().map( |item| match &item.value {
               Value::Text( text ) => Some( ( text.clone() , item.line ) ) ,
               _ => None ,
          } );
          let texts: Option<_> = texts.collect();
          if texts.is_none() {
               self.wrong( key , "must be a list of single values" );
          }
          texts
     }

     pub fn texts( &self , key: &str , fallback: &[ &str ] ) -> Vec<String> {
          match self.list( key ) {
               Some( list ) => list.into_iter().map( |( text , _ )| text ).collect() ,
               None => fallback.iter().map( |&text| text.to_owned() ).collect() ,
          }
     }
}
