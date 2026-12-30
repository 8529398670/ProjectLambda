//! The shell's side of a sealed connection.

use std::sync::Arc;
use std::sync::atomic::{ AtomicU64 , Ordering };

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::{ Value , json };

use super::client::{ Answer , get , send };
use super::sealed::is_ended;
use super::{ HOME , Host };
use crate::encryption::{
	BOX_PUBLIC_SIZE , BoxKey , BoxPublicKey , ConnectionKeys , SignKey , Statement , Uuid , Way ,
	open_message , seal_beside , seal_message ,
};

const BYTES: ( &str , &str ) = ( "Content-Type" , "application/octet-stream" );

pub struct Line {
	id: Uuid ,
	keys: ConnectionKeys ,
	next: AtomicU64 ,
}

impl Line {
	/// Makes a connection, and sends nothing on it yet.
	pub fn connect( host: &Host ) -> Self {
		Self::connect_from( host , &[ ( "Origin" , HOME ) ] ).unwrap()
	}

	/// As `connect`, from any address. There is none if the host refuses.
	pub fn connect_from( host: &Host , headers: &[ ( &str , &str ) ] ) -> Option<Self> {
		let key = BoxPublicKey::read( &get( host , "/_host/key" , &[] ).body ).unwrap();
		let one_time = BoxKey::random();
		let ( carrier , first ) = key.share();
		let sent = [ &[ 1 ] , one_time.public().as_bytes() , &carrier ].concat();
		assert_eq!( sent.len() , 1 + BOX_PUBLIC_SIZE + carrier.len() );
		let headers: Vec<_> = [ BYTES ].into_iter().chain( headers.iter().copied() ).collect();
		let answer = send( host , "POST" , "/_host/connect" , &headers , &sent );
		if answer.status != 200 {
			return None;
		}
		assert_eq!( answer.header( "Content-Type" ) , BYTES.1 );
		let ( id , carrier ) = answer.body.split_at( 16 );
		let second = one_time.receive( carrier ).unwrap();
		let keys = ConnectionKeys::new( &key , &sent , &answer.body , &first , &second );
		Some( Self { id: Uuid::from_slice( id ).unwrap() , keys , next: AtomicU64::new( 1 ) } )
	}

	/// Makes a connection for whoever has this cookie and this key.
	pub fn open( host: &Host , cookie: &str , device: Option<&SignKey> ) -> Self {
		let line = Self::connect( host );
		let signature = device.map( |device| line.sign( device ) );
		let answer = line.ask(
			host ,
			&[ ( "Cookie" , cookie ) ] ,
			&opening( &json!( { "signature": signature } ) ) ,
		);
		assert_eq!( answer.code() , "" );
		line
	}

	pub fn id( &self ) -> String {
		self.id.to_string()
	}

	/// What goes beside the message of a number.
	pub fn seal_beside( &self , number: u64 , bytes: &[ u8 ] ) -> Vec<u8> {
		seal_beside( &self.keys.to_host , self.id , number , bytes )
	}

	pub fn sign( &self , device: &SignKey ) -> String {
		URL_SAFE_NO_PAD.encode( device.sign( &Statement::connection_open( &self.keys.hash ) ) )
	}

	/// The next number and what is sent for it.
	pub fn seal( &self , body: &str ) -> ( u64 , Vec<u8> ) {
		let number = self.next.fetch_add( 1 , Ordering::Relaxed );
		let sealed =
			seal_message( &self.keys.to_host , Way::ToHost , self.id , number , body.as_bytes() );
		( number , [ self.id.as_bytes() , number.to_be_bytes().as_slice() , &sealed ].concat() )
	}

	/// Turns a sealed answer into what the API would have sent.
	pub fn read( &self , number: u64 , mut answer: Answer ) -> Answer {
		assert_eq!( ( answer.status , answer.header( "Content-Type" ) ) , ( 200 , BYTES.1 ) );
		answer.body =
			open_message( &self.keys.to_shell , Way::ToShell , self.id , number , &answer.body )
				.unwrap();
		let envelope: Value = serde_json::from_slice( &answer.body ).unwrap();
		answer.status = envelope[ "status" ].as_u64().unwrap().try_into().unwrap();
		answer.set_header( "Content-Type" , "application/json" );
		answer
	}

	/// Sends one request and opens its answer.
	pub fn ask( &self , host: &Host , headers: &[ ( &str , &str ) ] , body: &str ) -> Answer {
		let ( number , message ) = self.seal( body );
		let answer = send_sealed( host , headers , &message );
		// Without room for the message, nothing in it was opened.
		// The session can also have ended a moment ago.
		if answer.status == 429 || is_ended( &answer ) { answer } else { self.read( number , answer ) }
	}
}

/// Sends the bytes as they are.
pub fn send_sealed( host: &Host , headers: &[ ( &str , &str ) ] , message: &[ u8 ] ) -> Answer {
	let all: Vec<_> = [ BYTES ].into_iter().chain( headers.iter().copied() ).collect();
	send( host , "POST" , "/_host/sealed" , &all , message )
}

/// The first request of a connection.
pub fn opening( input: &Value ) -> String {
	let mut input = input.clone();
	input.as_object_mut().unwrap().retain( |_ , value| !value.is_null() );
	json!( { "verb": "connection.open" , "input": input } ).to_string()
}

/// Asks as a page of the tests, which belongs to nobody who is signed in.
pub fn ask_as_page( host: &Host , body: &str ) -> Answer {
	let body = with_key( body , "page-key" );
	Line::open( host , "" , None ).ask( host , &[ ( "Origin" , HOME ) ] , &body )
}

/// Puts a key into a request, as the shell does for a page.
pub fn with_key( body: &str , key: &str ) -> String {
	body.replacen( "{\"" , &format!( "{{\"key\":\"{key}\",\"" ) , 1 )
}

/// A key of a device, and what the host is told about it.
pub fn new_device() -> ( Arc<SignKey> , Value ) {
	let ( seal , sign ) = ( BoxKey::random() , SignKey::random() );
	let text = |raw: &[ u8 ]| URL_SAFE_NO_PAD.encode( raw );
	let told = json!( {
		"box": text( seal.public().as_bytes() ) ,
		"sign": text( sign.public().as_bytes() ) ,
		"name": "Safari on iPhone" ,
	});
	( Arc::new( sign ) , told )
}
