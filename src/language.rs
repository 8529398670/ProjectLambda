//! Reads a `language.yaml`, which holds the texts of a screen.

use crate::json::Object;
use crate::yaml::{ self , Node , Problem , Value };

/// Gives every text by its dotted name, so `add` under `board` is `board.add`. An
/// empty text stays, because it hides its element.
///
/// # Errors
///
/// If there is anything but names and texts in it.
pub fn read( text: &str ) -> Result<Object , Problem> {
     let mut texts = Object::new();
     let top = yaml::parse( text )?;
     if !matches!( top.value , Value::Empty ) {
          flatten( &mut texts , "" , &top )?;
     }
     Ok( texts )
}

fn flatten( texts: &mut Object , name: &str , node: &Node ) -> Result<() , Problem> {
     let text = match &node.value {
          Value::Map( entries ) => {
               for entry in entries {
                    let dot = if name.is_empty() { "" } else { "." };
                    flatten( texts , &format!( "{name}{dot}{}" , entry.key ) , &entry.node )?;
               }
               return Ok( () );
          }
          Value::Text( text ) if !name.is_empty() => text.as_str() ,
          Value::Empty if !name.is_empty() => "" ,
          _ => {
               let message = "only names and texts can be here".to_owned();
               return Err( Problem { line: node.line , message } );
          }
     };
     if texts.insert( name.to_owned() , text.into() ).is_some() {
          return Err( Problem { line: node.line , message: format!( "{name} is there twice" ) } );
     }
     Ok( () )
}

#[ cfg( test ) ]
mod tests {
     use super::*;
     use crate::json::Json;

     #[ test ]
     fn texts() {
          let file =
               "board:\n  add: Add a card\n  none:\n  empty: \"\"\n  deep: {er: 1}\ntop: Yes\n";
          let want = r#"{"board.add":"Add a card","board.deep.er":"1","board.empty":"","board.none":"","top":"Yes"}"#;
          assert_eq!( Json::Object( read( file ).unwrap() ).to_string() , want );
          assert!( read( "" ).unwrap().is_empty() );
          for bad in [ "a: [1]" , "a: 1\na: 2" , "- a" , "a" , "a: {" , "a: {b: 1}\na.b: 2" ] {
               assert!( read( bad ).is_err() , "took {bad}" );
          }
     }
}
