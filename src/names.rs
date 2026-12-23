//! Checks the names that people give to things, and makes the short ones that go
//! in addresses.

use unicode_normalization::UnicodeNormalization as _;
use unicode_normalization::char::is_combining_mark;

const LONGEST: usize = 80;
const LONGEST_SHORT: usize = 40;

/// Reads a name as someone typed it, without the spaces around it. There is none
/// if nothing can be seen of it, it is too long, or it has a line break or another
/// control character in it.
#[ must_use ]
pub fn clean( typed: &str ) -> Option<String> {
     let name = typed.trim();
     let breaks = |letter: char| letter.is_control() || matches!( letter , '\u{2028}' | '\u{2029}' );
     let good = name.chars().count() <= LONGEST && !name.contains( breaks ) && name.chars().any( seen );
     good.then( || name.to_owned() )
}

/// Whether a character shows. The ones named here are letters or marks to
/// Unicode, but take no space or are empty.
fn seen( letter: char ) -> bool {
     let hidden = matches!( letter ,
          '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}'
          | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}'
          | '\u{2060}'..='\u{206f}' | '\u{2800}' | '\u{3164}' | '\u{fe00}'..='\u{fe0f}'
          | '\u{feff}' | '\u{ffa0}' | '\u{e0000}'..='\u{e0fff}' );
     !hidden && !letter.is_whitespace()
}

/// Makes the name that goes in an address: lowercase letters, digits and dashes.
/// "Café Lab" becomes "cafe-lab". There is none for a name with nothing in it that
/// can be written so.
#[ must_use ]
pub fn short( name: &str ) -> Option<String> {
     let mut made = String::new();
     let mut dash = false;
     // This takes the accents off the letters, and they are dropped here.
     for letter in name.to_lowercase().nfkd() {
          if letter.is_ascii_lowercase() || letter.is_ascii_digit() {
               if dash && !made.is_empty() {
                    made.push( '-' );
               }
               dash = false;
               made.push( letter );
          } else if !is_combining_mark( letter ) && !matches!( letter , '\'' | '’' ) {
               dash = true;
          }
          if made.len() >= LONGEST_SHORT {
               break;
          }
     }
     ( !made.is_empty() ).then_some( made )
}

/// Whether it has only lowercase letters, digits, - and _, so that it is safe in a
/// path, in a `config.yaml` and for Docker.
#[ must_use ]
pub fn is_plain( name: &str ) -> bool {
     let plain = |byte: u8| matches!( byte , b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' );
     ( 1..=63 ).contains( &name.len() ) && name.bytes().all( plain ) && !name.starts_with( [ '-' , '_' ] )
}

#[ cfg( test ) ]
mod tests {
     use super::*;

     #[ test ]
     fn names() {
          for ( typed , want ) in [
               ( "Sam" , "Sam" ) ,
               ( "  Sam Lee\t" , "Sam Lee" ) ,
               ( "李雷" , "李雷" ) ,
               ( "👩‍🔬" , "👩‍🔬" ) ,
               ( &"é".repeat( 80 ) , &"é".repeat( 80 ) ) ,
          ] {
               assert_eq!( clean( typed ).as_deref() , Some( want ) );
          }
          for typed in
               [ "" , "   " , "a\nb" , "a\0b" , "a\u{2028}b" , &"a".repeat( 81 ) , "\u{200b}\u{3164}" ]
          {
               assert_eq!( clean( typed ) , None , "{typed:?}" );
          }
     }

     #[ test ]
     fn short_names() {
          for ( name , want ) in [
               ( "Lab" , "lab" ) ,
               ( "Café Lab" , "cafe-lab" ) ,
               ( "  The -- Big  One! " , "the-big-one" ) ,
               ( "Sam's" , "sams" ) ,
               ( "2nd" , "2nd" ) ,
               ( "Ünïcode" , "unicode" ) ,
               ( "a/b" , "a-b" ) ,
          ] {
               assert_eq!( short( name ).as_deref() , Some( want ) );
          }
          assert_eq!( ( short( "李雷" ) , short( "" ) ) , ( None , None ) );
          let long = short( &"ab ".repeat( 100 ) ).unwrap();
          assert!( long.len() <= 41 );
          assert_eq!( short( &long ) , Some( long ) );
     }
}
