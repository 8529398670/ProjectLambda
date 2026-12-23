use std::io::{ BufRead as _ , BufReader , Read as _ , Write as _ };
use std::net::TcpStream;
use std::time::Duration;

use serde_json::Value;

use super::{ HOME , Host };

/// A small HTTP client that sends exactly what a test says.
pub struct Connection( BufReader<TcpStream> );

pub struct Answer {
     pub status: u16 ,
     headers: Vec<( String , String )> ,
     pub body: Vec<u8> ,
}

impl Answer {
     /// A header's value, or nothing.
     pub fn header( &self , name: &str ) -> &str {
          let found = self.headers.iter().find( |( found , _ )| found.eq_ignore_ascii_case( name ) );
          found.map_or( "" , |( _ , value )| value )
     }

     pub fn text( &self ) -> &str {
          str::from_utf8( &self.body ).unwrap()
     }

     /// Checks what is true of every envelope, and gives it.
     pub fn envelope( &self ) -> Value {
          assert_eq!( self.header( "Content-Type" ) , "application/json" , "{}" , self.status );
          assert_eq!( self.header( "Access-Control-Allow-Origin" ) , "" );
          let envelope: Value = serde_json::from_slice( &self.body ).unwrap();
          assert_eq!( envelope[ "status" ] , self.status );
          let parts = envelope.as_object().unwrap();
          let count = [ "result" , "job" , "error" ].iter().filter( |name| parts.contains_key( **name ) );
          assert_eq!( ( count.count() , parts.len() ) , ( 1 , 3 ) , "{envelope}" );
          assert_eq!( envelope[ "request_id" ].as_str().unwrap().len() , 36 );
          envelope
     }

     /// The code of a failed call, or nothing.
     pub fn code( &self ) -> String {
          self.envelope()[ "error" ][ "code" ].as_str().unwrap_or_default().to_owned()
     }
}

impl Connection {
     pub fn open( host: &Host ) -> Self {
          Self::open_port( host.port )
     }

     fn open_port( port: u16 ) -> Self {
          let stream = TcpStream::connect( ( "127.0.0.1" , port ) ).unwrap();
          stream.set_read_timeout( Some( Duration::from_secs( 20 ) ) ).unwrap();
          Self( BufReader::new( stream ) )
     }

     pub fn stream( &mut self ) -> &mut TcpStream {
          self.0.get_mut()
     }

     pub fn write( &mut self , bytes: &[ u8 ] ) {
          self.stream().write_all( bytes ).unwrap();
     }

     pub fn read( &mut self ) -> Answer {
          let mut line = String::new();
          self.0.read_line( &mut line ).unwrap();
          let status = line.split( ' ' ).nth( 1 ).unwrap_or_else( || panic!( "no answer: {line:?}" ) );
          let status = status.parse().unwrap();
          let mut headers = Vec::new();
          loop {
               let mut line = String::new();
               self.0.read_line( &mut line ).unwrap();
               let Some( ( name , value ) ) = line.trim_end().split_once( ": " ) else { break };
               headers.push( ( name.to_owned() , value.to_owned() ) );
          }
          let mut answer = Answer { status , headers , body: Vec::new() };
          let length = if status == 304 { "" } else { answer.header( "Content-Length" ) };
          answer.body = vec![ 0; length.parse().unwrap_or( 0 ) ];
          self.0.read_exact( &mut answer.body ).unwrap();
          answer
     }
}

/// Sends one request with a body. A header in `headers` replaces the usual one, and
/// one without a value removes it.
pub fn send( host: &Host , method: &str , path: &str , headers: &[ ( &str , &str ) ] , body: &str ) -> Answer {
     send_to( host.port , method , path , headers , body )
}

/// As `send`, to any port of a host.
pub fn send_to(
     port: u16 ,
     method: &str ,
     path: &str ,
     headers: &[ ( &str , &str ) ] ,
     body: &str ,
) -> Answer {
     let mut request = format!( "{method} {path} HTTP/1.1\r\nHost: x\r\n" );
     if !body.is_empty() {
          request += &format!( "Content-Length: {}\r\n" , body.len() );
     }
     for ( name , value ) in headers.iter().filter( |( _ , value )| !value.is_empty() ) {
          request += &format!( "{name}: {value}\r\n" );
     }
     let mut connection = Connection::open_port( port );
     connection.write( format!( "{request}\r\n{body}" ).as_bytes() );
     connection.read()
}

pub fn get( host: &Host , path: &str , headers: &[ ( &str , &str ) ] ) -> Answer {
     send( host , "GET" , path , headers , "" )
}

/// Calls the API. Without other headers it is a page of the host itself.
pub fn call( host: &Host , headers: &[ ( &str , &str ) ] , body: &str ) -> Answer {
     let usual = [ ( "Content-Type" , "application/json" ) , ( "Origin" , HOME ) ];
     let mut all: Vec<_> = usual
          .into_iter()
          .filter( |( name , _ )| !headers.iter().any( |( other , _ )| other == name ) )
          .collect();
     all.extend( headers );
     send( host , "POST" , "/_host/api" , &all , body )
}

pub fn call_as_page( host: &Host , body: &str ) -> Answer {
     call( host , &[ ( "Authorization" , "Bearer page-key" ) ] , body )
}
