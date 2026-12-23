//! A strict reader for JSON.
//!
//! Most readers keep the last of two equal keys, and round a long number. Two
//! programs could then read the same bytes differently, and a doc would not come
//! back as it was sent. This one refuses the first and keeps the second.

use std::collections::BTreeMap;
use std::fmt::{ self , Write as _ };

use crate::encryption::Uuid;

/// How deep objects and lists can be inside each other.
const DEEPEST: usize = 128;

pub type Object = BTreeMap<String , Json>;

/// Any JSON value.
#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub enum Json {
     Null ,
     Bool( bool ) ,
     /// The digits as they were written.
     Number( String ) ,
     Text( String ) ,
     List( Vec<Json> ) ,
     Object( Object ) ,
}

impl Json {
     /// Reads one JSON value with nothing after it.
     ///
     /// # Errors
     ///
     /// With one sentence for the person who sent it.
     pub fn parse( raw: &[ u8 ] ) -> Result<Self , &'static str> {
          let text = str::from_utf8( raw ).map_err( |_| "The request is not valid UTF-8." )?;
          let mut reader = Reader { text , at: 0 };
          let value = reader.value( 0 )?;
          reader.space();
          if reader.at == text.len() { Ok( value ) } else { Err( NOT_JSON ) }
     }

     /// Makes an object from names and values.
     pub fn object<const SIZE: usize>( fields: [ ( &str , Json ); SIZE ] ) -> Self {
          Self::Object( fields.into_iter().map( |( name , value )| ( name.to_owned() , value ) ).collect() )
     }
}

const NOT_JSON: &str = "The request is not valid JSON.";

struct Reader<'a> {
     text: &'a str ,
     at: usize ,
}

impl Reader<'_> {
     fn peek( &self ) -> Option<u8> {
          self.text.as_bytes().get( self.at ).copied()
     }

     fn next( &mut self ) -> Option<u8> {
          let byte = self.peek()?;
          self.at += 1;
          Some( byte )
     }

     fn space( &mut self ) {
          while matches!( self.peek() , Some( b' ' | b'\n' | b'\r' | b'\t' ) ) {
               self.at += 1;
          }
     }

     /// Steps over a byte if it is next.
     fn skip( &mut self , wanted: u8 ) -> bool {
          let found = self.peek() == Some( wanted );
          self.at += usize::from( found );
          found
     }

     fn value( &mut self , depth: usize ) -> Result<Json , &'static str> {
          self.space();
          match self.peek() {
               Some( b'{' | b'[' ) if depth == DEEPEST => Err( "The request is nested too deep." ) ,
               Some( b'{' ) => self.object( depth ) ,
               Some( b'[' ) => self.list( depth ) ,
               Some( b'"' ) => self.string().map( Json::Text ) ,
               Some( b'-' | b'0'..=b'9' ) => self.number() ,
               _ => self.word() ,
          }
     }

     fn word( &mut self ) -> Result<Json , &'static str> {
          for ( word , value ) in
               [ ( "null" , Json::Null ) , ( "true" , Json::Bool( true ) ) , ( "false" , Json::Bool( false ) ) ]
          {
               if self.text[ self.at.. ].starts_with( word ) {
                    self.at += word.len();
                    return Ok( value );
               }
          }
          Err( NOT_JSON )
     }

     fn object( &mut self , depth: usize ) -> Result<Json , &'static str> {
          self.at += 1;
          let mut object = Object::new();
          self.space();
          if self.skip( b'}' ) {
               return Ok( Json::Object( object ) );
          }
          loop {
               self.space();
               if self.peek() != Some( b'"' ) {
                    return Err( NOT_JSON );
               }
               let key = self.string()?;
               self.space();
               if !self.skip( b':' ) {
                    return Err( NOT_JSON );
               }
               let value = self.value( depth + 1 )?;
               if object.insert( key , value ).is_some() {
                    return Err( "The request has the same key twice in one object." );
               }
               self.space();
               match self.next() {
                    Some( b',' ) => {}
                    Some( b'}' ) => return Ok( Json::Object( object ) ) ,
                    _ => return Err( NOT_JSON ) ,
               }
          }
     }

     fn list( &mut self , depth: usize ) -> Result<Json , &'static str> {
          self.at += 1;
          let mut list = Vec::new();
          self.space();
          if self.skip( b']' ) {
               return Ok( Json::List( list ) );
          }
          loop {
               list.push( self.value( depth + 1 )? );
               self.space();
               match self.next() {
                    Some( b',' ) => {}
                    Some( b']' ) => return Ok( Json::List( list ) ) ,
                    _ => return Err( NOT_JSON ) ,
               }
          }
     }

     fn digits( &mut self ) -> Result<() , &'static str> {
          let start = self.at;
          while matches!( self.peek() , Some( b'0'..=b'9' ) ) {
               self.at += 1;
          }
          if self.at > start { Ok( () ) } else { Err( NOT_JSON ) }
     }

     fn number( &mut self ) -> Result<Json , &'static str> {
          let start = self.at;
          self.skip( b'-' );
          // A 0 in front of other digits is not JSON.
          if !self.skip( b'0' ) {
               self.digits()?;
          }
          if self.skip( b'.' ) {
               self.digits()?;
          }
          if self.skip( b'e' ) || self.skip( b'E' ) {
               if !self.skip( b'+' ) {
                    self.skip( b'-' );
               }
               self.digits()?;
          }
          Ok( Json::Number( self.text[ start..self.at ].to_owned() ) )
     }

     fn string( &mut self ) -> Result<String , &'static str> {
          self.at += 1;
          let mut read = String::new();
          loop {
               let start = self.at;
               while !matches!( self.peek() , None | Some( b'"' | b'\\' | 0..=0x1f ) ) {
                    self.at += 1;
               }
               // Those bytes are never inside a longer character.
               read.push_str( &self.text[ start..self.at ] );
               match self.next() {
                    Some( b'"' ) => return Ok( read ) ,
                    Some( b'\\' ) => read.push( self.escape()? ) ,
                    _ => return Err( NOT_JSON ) ,
               }
          }
     }

     fn escape( &mut self ) -> Result<char , &'static str> {
          const HALF: &str = "The request has half of a character in it.";
          Ok( match self.next() {
               Some( letter @ ( b'"' | b'\\' | b'/' ) ) => char::from( letter ) ,
               Some( b'b' ) => '\u{8}' ,
               Some( b'f' ) => '\u{c}' ,
               Some( b'n' ) => '\n' ,
               Some( b'r' ) => '\r' ,
               Some( b't' ) => '\t' ,
               Some( b'u' ) => {
                    let first = self.unit()?;
                    // Two units in a row can stand for one character.
                    if !( 0xd800..0xdc00 ).contains( &first ) {
                         return char::from_u32( first ).ok_or( HALF );
                    }
                    if !( self.skip( b'\\' ) && self.skip( b'u' ) ) {
                         return Err( HALF );
                    }
                    let second = self.unit()?;
                    if !( 0xdc00..0xe000 ).contains( &second ) {
                         return Err( HALF );
                    }
                    let joined = 0x10000 + ( ( first - 0xd800 ) << 10 ) + ( second - 0xdc00 );
                    char::from_u32( joined ).ok_or( HALF )?
               }
               _ => return Err( NOT_JSON ) ,
          } )
     }

     /// Reads the four hex digits of a `\u` escape.
     fn unit( &mut self ) -> Result<u32 , &'static str> {
          let mut unit = 0;
          for _ in 0..4 {
               let digit = self.next().and_then( |digit| char::from( digit ).to_digit( 16 ) );
               unit = unit << 4 | digit.ok_or( NOT_JSON )?;
          }
          Ok( unit )
     }
}

/// Writes it without spaces, and with every character as itself where JSON allows
/// that.
impl fmt::Display for Json {
     fn fmt( &self , out: &mut fmt::Formatter<'_> ) -> fmt::Result {
          match self {
               Self::Null => out.write_str( "null" ) ,
               Self::Bool( value ) => write!( out , "{value}" ) ,
               Self::Number( digits ) => out.write_str( digits ) ,
               Self::Text( text ) => write_text( out , text ) ,
               Self::List( list ) => {
                    out.write_char( '[' )?;
                    for ( index , value ) in list.iter().enumerate() {
                         if index > 0 {
                              out.write_char( ',' )?;
                         }
                         write!( out , "{value}" )?;
                    }
                    out.write_char( ']' )
               }
               Self::Object( object ) => {
                    out.write_char( '{' )?;
                    for ( index , ( name , value ) ) in object.iter().enumerate() {
                         if index > 0 {
                              out.write_char( ',' )?;
                         }
                         write_text( out , name )?;
                         write!( out , ":{value}" )?;
                    }
                    out.write_char( '}' )
               }
          }
     }
}

fn write_text( out: &mut fmt::Formatter<'_> , text: &str ) -> fmt::Result {
     out.write_char( '"' )?;
     let mut plain = 0;
     for ( at , byte ) in text.bytes().enumerate() {
          if !matches!( byte , b'"' | b'\\' | 0..=0x1f ) {
               continue;
          }
          out.write_str( &text[ plain..at ] )?;
          plain = at + 1;
          match byte {
               b'"' => out.write_str( "\\\"" )? ,
               b'\\' => out.write_str( "\\\\" )? ,
               b'\n' => out.write_str( "\\n" )? ,
               b'\r' => out.write_str( "\\r" )? ,
               b'\t' => out.write_str( "\\t" )? ,
               _ => write!( out , "\\u{byte:04x}" )? ,
          }
     }
     out.write_str( &text[ plain.. ] )?;
     out.write_char( '"' )
}

impl From<&str> for Json {
     fn from( text: &str ) -> Self {
          Self::Text( text.to_owned() )
     }
}

impl From<String> for Json {
     fn from( text: String ) -> Self {
          Self::Text( text )
     }
}

impl From<bool> for Json {
     fn from( value: bool ) -> Self {
          Self::Bool( value )
     }
}

impl From<u64> for Json {
     fn from( value: u64 ) -> Self {
          Self::Number( value.to_string() )
     }
}

impl From<Uuid> for Json {
     fn from( id: Uuid ) -> Self {
          Self::Text( id.to_string() )
     }
}

impl From<jiff::Timestamp> for Json {
     fn from( time: jiff::Timestamp ) -> Self {
          Self::Text( time.to_string() )
     }
}

impl<T: Into<Json>> From<Option<T>> for Json {
     fn from( value: Option<T> ) -> Self {
          value.map_or( Self::Null , Into::into )
     }
}

impl<T: Into<Json>> From<Vec<T>> for Json {
     fn from( values: Vec<T> ) -> Self {
          Self::List( values.into_iter().map( Into::into ).collect() )
     }
}

#[ cfg( test ) ]
mod tests {
     use super::*;
     use crate::encryption::random;

     const GOOD: [ &str; 12 ] = [
          "{}" ,
          r#"{"a":{"a":{"a":1}},"b":[{"a":1},{"a":2}]}"# ,
          r#"{"a":["a","a","b"],"b":"a"}"# ,
          r#"[[],{},[{}],""]"# ,
          r#"{"a":"\\ud800"}"# ,
          r#"{"a":"\\\\","b":"\ud83d\ude00\n\""}"# ,
          r#" { "a" : [ ] , "b" : { } } "# ,
          r#"{"":1," ":2}"# ,
          "-0.5e+10" ,
          r#"{"a":-0,"b":1E5,"c":true,"d":false,"e":null}"# ,
          r#""\b\f\n\r\t\/\u00e9é😀""# ,
          "[0,10,1.25]" ,
     ];

     const BAD: [ &str; 38 ] = [
          "" ,
          " " ,
          "{" ,
          "{}{}" ,
          r#"{"a":1,}"# ,
          "[1,]" ,
          "[1 2]" ,
          r#"{"a" 1}"# ,
          "{a:1}" ,
          "01" ,
          "-" ,
          "1." ,
          ".5" ,
          "+1" ,
          "1e" ,
          "NaN" ,
          "nul" ,
          "'a'" ,
          r#""a"# ,
          r#""\x""# ,
          r#""\u12""# ,
          "\"\n\"" ,
          "\u{feff}{}" ,
          "1//" ,
          r#"{"a":1,"a":1}"# ,
          r#"{"a":[1,{"b":1,"b":2}]}"# ,
          r#"{"a":{},"a":{}}"# ,
          r#"{"a":[],"b":1,"a":2}"# ,
          r#"{"a":1,"\u0061":2}"# ,
          r#"{"a":"\ud800"}"# ,
          r#"{"a":"\udc00"}"# ,
          r#"{"a":"\ud800\ud800"}"# ,
          r#"{"a":"\ud800x"}"# ,
          r#"{"a":"\\\ud800"}"# ,
          r#"{"\ud800":1}"# ,
          r#"{"a":"\ud83d\n\ude00"}"# ,
          r#"{"a":{"b":"\udbff"}}"# ,
          r#""\u+123""# ,
     ];

     #[ test ]
     fn takes_what_is_json() {
          for text in GOOD {
               let read = Json::parse( text.as_bytes() ).unwrap_or_else( |_| panic!( "{text}" ) );
               let theirs: serde_json::Value = serde_json::from_str( text ).unwrap();
               let written = read.to_string();
               assert_eq!( serde_json::from_str::<serde_json::Value>( &written ).unwrap() , theirs );
               assert_eq!( Json::parse( written.as_bytes() ).unwrap() , read );
          }
     }

     #[ test ]
     fn refuses_everything_else() {
          for text in BAD {
               assert!( Json::parse( text.as_bytes() ).is_err() , "took {text}" );
          }
          assert!( Json::parse( b"{\"a\":\"\xff\"}" ).is_err() );
          assert!( Json::parse( "[".repeat( 3_000_000 ).as_bytes() ).is_err() );
          let nested = |depth: usize| format!( "{}{}" , "[".repeat( depth ) , "]".repeat( depth ) );
          assert!( Json::parse( nested( DEEPEST ).as_bytes() ).is_ok() );
          assert!( Json::parse( nested( DEEPEST + 1 ).as_bytes() ).is_err() );
     }

     #[ test ]
     fn keeps_every_digit_and_character() {
          for text in
               [ "12345678901234567890.10" , "1e999" , "-0" , "\"<&>\u{2028}é\"" , "\"\\u0001\\\"\\\\\"" ]
          {
               assert_eq!( Json::parse( text.as_bytes() ).unwrap().to_string() , text );
          }
     }

     /// Whatever this reader takes, `serde_json` reads as the same value, and what
     /// it refuses is refused there too or is one of the things named above.
     #[ test ]
     fn agrees_with_another_reader() {
          let mut taken = 0;
          for round in 0..200_000_usize {
               let samples = GOOD.len() + BAD.len();
               let sample = GOOD.iter().chain( &BAD ).nth( round % samples ).unwrap();
               let mut text = sample.as_bytes().to_vec();
               let [ what , place , value , more ] = random::<4>().map( usize::from );
               for step in 0..=more % 3 {
                    let at = ( place + step * 7 ) % ( text.len() + 1 );
                    let byte = b"{}[]\",:\\u0e.-1a d8\xff"[ ( value + step ) % 19 ];
                    match ( what + step ) % 3 {
                         0 => text.insert( at , byte ) ,
                         1 if at < text.len() => text[ at ] = byte ,
                         _ if at < text.len() => drop( text.remove( at ) ) ,
                         _ => {}
                    }
               }
               let theirs = serde_json::from_slice::<serde_json::Value>( &text );
               match Json::parse( &text ) {
                    Ok( ours ) => {
                         // It refuses numbers too large for it, which is its own limit.
                         let Ok( theirs ) = theirs else { continue };
                         let again: serde_json::Value =
                              serde_json::from_str( &ours.to_string() ).unwrap();
                         assert_eq!( again , theirs );
                         taken += 1;
                    }
                    Err( "The request has the same key twice in one object." ) => {}
                    Err( problem ) => {
                         let shown = String::from_utf8_lossy( &text );
                         assert!( theirs.is_err() , "{problem} {shown}" );
                    }
               }
          }
          assert!( taken > 1000 , "{taken}" );
     }
}
