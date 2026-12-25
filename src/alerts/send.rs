//! Brings one message to one sender. The host has no TLS of its own, so curl does it. What is
//! secret goes to its stdin, because everyone on a machine can see how a program was started.

use std::io::Write as _;
use std::process::{ Command , Stdio };

use anyhow::{ Context as _ , Result };

use crate::config::Sender;

/// How long one can take, in seconds.
const PATIENCE: &str = "20";

/// What a phone shows.
#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub struct Message {
	pub title: String ,
	pub text: String ,
	/// What a tap opens.
	pub link: String ,
}

/// How that went.
#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub enum Sent {
	Taken ,
	/// It can work later.
	NotNow( String ) ,
	/// It will never work, such as with a wrong token.
	Refused( String ) ,
}

/// Something that can send. Tests have one of their own.
pub trait Post: Send + Sync {
	fn send( &self , to: &Sender , message: &Message ) -> Sent;
}

/// The real one.
#[ derive( Clone , Copy , Debug , Default ) ]
pub struct Curl;

impl Post for Curl {
	fn send( &self , to: &Sender , message: &Message ) -> Sent {
		match run( to , message ) {
			Ok( status ) => read( status ) ,
			Err( error ) => Sent::NotNow( format!( "{error:#}" ) ) ,
		}
	}
}

fn read( status: u16 ) -> Sent {
	match status {
		200..=299 => Sent::Taken ,
		0 => Sent::NotNow( "it cannot be reached".to_owned() ) ,
		408 | 425 | 429 | 500.. => Sent::NotNow( format!( "it answered with {status}" ) ) ,
		_ => Sent::Refused( format!( "it answered with {status}. Is its token still good?" ) ) ,
	}
}

fn run( to: &Sender , message: &Message ) -> Result<u16> {
	let mut child = Command::new( "curl" )
		.args( [ "--disable" , "--config" , "-" , "--silent" , "--output" , "/dev/null" ] )
		.args( [ "--proto" , "=https,http" , "--max-time" , PATIENCE , "--write-out" , "%{http_code}" ] )
		.stdin( Stdio::piped() )
		.stdout( Stdio::piped() )
		.stderr( Stdio::null() )
		.spawn()
		.context( "curl" )?;
	let mut input = child.stdin.take().context( "the input of curl" )?;
	input.write_all( settings( to , message ).as_bytes() )?;
	drop( input );
	let output = child.wait_with_output()?;
	// It gives 000 if there was no answer.
	Ok( String::from_utf8_lossy( &output.stdout ).trim().parse().unwrap_or( 0 ) )
}

/// What curl reads.
fn settings( to: &Sender , message: &Message ) -> zeroize::Zeroizing<String> {
	let mut out = zeroize::Zeroizing::new( format!( "url = {}\n" , quoted( &to.address ) ) );
	for ( name , value ) in [
		( "token" , to.token.reveal() ) ,
		( "user" , to.user.reveal() ) ,
		( "title" , message.title.as_str() ) ,
		( "message" , message.text.as_str() ) ,
		( "url" , message.link.as_str() ) ,
	] {
		out.push_str( "data-urlencode = " );
		out.push_str( &quoted( &format!( "{name}={value}" ) ) );
		out.push( '\n' );
	}
	out
}

fn quoted( text: &str ) -> String {
	let mut out = String::from( "\"" );
	for sign in text.chars() {
		match sign {
			'"' | '\\' => out.extend( [ '\\' , sign ] ) ,
			'\n' => out.push_str( "\\n" ) ,
			sign if sign.is_control() => {}
			sign => out.push( sign ) ,
		}
	}
	out.push( '"' );
	out
}

#[ cfg( test ) ]
mod tests {
	use std::io::Read as _;
	use std::net::TcpListener;
	use std::thread;

	use super::*;
	use crate::config::Hidden;

	#[ test ]
	fn what_a_sender_gets() {
		let listener = TcpListener::bind( "127.0.0.1:0" ).unwrap();
		let address = format!( "http://{}/api/v1/messages" , listener.local_addr().unwrap() );
		let to = Sender {
			kind: "ipb".to_owned() ,
			address ,
			token: Hidden::new( "the-token".to_owned() ) ,
			user: Hidden::new( "the-user".to_owned() ) ,
		};
		let message = Message {
			title: "The \"host\"".to_owned() ,
			text: "a\\b\nurl = \"http://127.0.0.1/\"".to_owned() ,
			link: "https://lambda.example.com/_host/attention".to_owned() ,
		};
		let answers = [ 200 , 400 , 503 ];
		let serving = thread::spawn( move || {
			answers.map( |status| {
				let mut stream = listener.accept().unwrap().0;
				let mut got = String::new();
				let mut buffer = [ 0; 4096 ];
				while !got.contains( "attention" ) {
					let size = stream.read( &mut buffer ).unwrap();
					got.push_str( std::str::from_utf8( &buffer[ ..size ] ).unwrap() );
				}
				write!(
					stream ,
					"HTTP/1.1 {status} X\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
				)
				.unwrap();
				got
			} )
		} );
		assert_eq!( Curl.send( &to , &message ) , Sent::Taken );
		assert!( matches!( Curl.send( &to , &message ) , Sent::Refused( _ ) ) );
		assert!( matches!( Curl.send( &to , &message ) , Sent::NotNow( _ ) ) );
		// Nobody listens there any more.
		let got = serving.join().unwrap().map( |got| got.replace( '+' , "%20" ) );
		assert!( matches!( Curl.send( &to , &message ) , Sent::NotNow( _ ) ) );
		let body = "token=the-token&user=the-user&title=The%20%22host%22&message=\
			a%5Cb%0Aurl%20%3D%20%22http%3A%2F%2F127.0.0.1%2F%22&url=https%3A%2F%2Flambda.example.com%2F_host%2Fattention";
		assert!( got[ 0 ].starts_with( "POST /api/v1/messages " ) , "{}" , got[ 0 ] );
		assert!( got[ 0 ].ends_with( body ) , "{}" , got[ 0 ] );
	}
}
