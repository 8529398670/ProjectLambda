//! The contents of files, as a lambda reads and writes them.

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::{ Value , json };

use super::backups::{ self , ask , attach };
use super::client::Answer;
use super::{ Host , Setup };
use crate::encryption::Uuid;
use crate::store::FILES;

const LAMBDA: ( &str , &str ) = ( "Authorization" , "Bearer lambda-key" );

/// Something that is different everywhere.
fn contents( size: usize ) -> Vec<u8> {
	( 0..size ).map( |at| ( at * 7 + at / 251 ) as u8 ).collect()
}

fn started() -> Host {
	let host = Host::start_with( Setup::Pretended , |settings| settings.piece_size = 1000 );
	host.people.add_test_member( Uuid( [ 1; 16 ] ) , host.instance );
	let input = json!( { "collection": "cards" , "id": "a" , "data": {} } );
	let body = json!( { "verb": "docs.create" , "input": input } ).to_string();
	let headers = [ ( "Content-Type" , "application/json" ) , LAMBDA ];
	assert_eq!( host.send_as_lambda( "POST" , "/_host/api" , &headers , body.as_bytes() ).status , 200 );
	host
}

fn write( host: &Host , about: &Value , bytes: &[ u8 ] ) -> Answer {
	let about = URL_SAFE_NO_PAD.encode( about.to_string() );
	host.send_as_lambda( "POST" , "/_host/file" , &[ LAMBDA , ( "Host-File" , &about ) ] , bytes )
}

fn about( name: &str ) -> Value {
	json!( { "collection": "cards" , "doc": "a" , "name": name , "type": "text/html" } )
}

fn id_of( answer: &Answer ) -> String {
	answer.envelope()[ "result" ][ "id" ].as_str().unwrap().to_owned()
}

fn records( host: &Host ) -> usize {
	let instance = host.people.instance( host.instance ).unwrap();
	instance.database.view( |tx| Ok( tx.all::<Value>( FILES )?.len() ) ).unwrap()
}

#[ test ]
fn a_lambda_reads_ranges() {
	let host = started();
	let bytes = contents( 3500 );
	let made = write( &host , &about( "Ünlocked 🔑.html" ) , &bytes );
	assert_eq!( made.status , 200 , "{}" , made.text() );
	let path = format!( "/_host/file/{}" , id_of( &made ) );
	let tag = format!( "\"{}\"" , id_of( &made ) );
	let read = |headers: &[ ( &str , &str ) ]| {
		host.send_as_lambda( "GET" , &path , &[ &[ LAMBDA ] , headers ].concat() , b"" )
	};
	let whole = read( &[] );
	assert!( whole.status == 200 && whole.body == bytes );
	for ( name , value ) in [
		( "Content-Length" , "3500" ) ,
		( "Accept-Ranges" , "bytes" ) ,
		( "ETag" , &*tag ) ,
		( "Content-Range" , "" ) ,
		// It never runs as a page, whatever it says it is.
		( "Content-Type" , "application/octet-stream" ) ,
		( "Content-Disposition" , "attachment" ) ,
	] {
		assert_eq!( whole.header( name ) , value , "{name}" );
	}
	let known: Value =
		serde_json::from_slice( &URL_SAFE_NO_PAD.decode( whole.header( "Host-File" ) ).unwrap() )
			.unwrap();
	assert_eq!( ( &known[ "name" ] , &known[ "size" ] ) , ( &json!( "Ünlocked 🔑.html" ) , &json!( 3500 ) ) );

	// What RFC 9110 says for each, over the ends of pieces too.
	for ( range , start , end ) in [
		( "0-0" , 0 , 1 ) ,
		( "0-999" , 0 , 1000 ) ,
		( "999-1000" , 999 , 1001 ) ,
		( "1000-1999" , 1000 , 2000 ) ,
		( "500-3200" , 500 , 3201 ) ,
		( "3499-" , 3499 , 3500 ) ,
		( "0-" , 0 , 3500 ) ,
		( "-1" , 3499 , 3500 ) ,
		( "-1500" , 2000 , 3500 ) ,
		( "-9999" , 0 , 3500 ) ,
		( "3000-9999" , 3000 , 3500 ) ,
	] {
		let part = read( &[ ( "Range" , &format!( "bytes={range}" ) ) ] );
		assert_eq!( ( part.status , part.body.len() ) , ( 206 , end - start ) , "{range}" );
		assert!( part.body == bytes[ start..end ] , "{range}" );
		assert_eq!( part.header( "Content-Range" ) , format!( "bytes {start}-{}/3500" , end - 1 ) );
	}
	for range in [ "3500-" , "9999-10000" , "-0" ] {
		let none = read( &[ ( "Range" , &format!( "bytes={range}" ) ) ] );
		assert_eq!( ( none.status , none.header( "Content-Range" ) ) , ( 416 , "bytes */3500" ) );
	}
	assert_eq!( read( &[ ( "Range" , "bytes=0-1" ) , ( "If-Range" , &tag ) ] ).status , 206 );
	assert_eq!( read( &[ ( "Range" , "bytes=0-1" ) , ( "If-Range" , "\"other\"" ) ] ).status , 200 );
}

#[ test ]
fn a_lambda_writes_files() {
	let host = started();
	for size in [ 0 , 1 , 1000 , 1001 , 2_000_000 ] {
		let bytes = contents( size );
		let made = write( &host , &about( "a" ) , &bytes );
		let path = format!( "/_host/file/{}" , id_of( &made ) );
		let read = host.send_as_lambda( "GET" , &path , &[ LAMBDA ] , b"" );
		assert!( read.status == 200 && read.body == bytes , "{size}" );
	}
	assert_eq!( records( &host ) , 5 );

	// Each of these leaves nothing.
	let mut elsewhere = about( "a" );
	elsewhere[ "doc" ] = "none".into();
	let mut read_only = about( "a" );
	read_only[ "collection" ] = "reports".into();
	for ( about , bytes , status , code ) in [
		( &about( "a/b" ) , 10 , 400 , "bad_input" ) ,
		( &elsewhere , 3_000_000 , 404 , "not_found" ) ,
		( &read_only , 10 , 403 , "not_allowed" ) ,
	] {
		let refused = write( &host , about , &contents( bytes ) );
		assert_eq!( ( refused.status , &*refused.code() ) , ( status , code ) );
	}
	let post =
		|headers: &[ ( &str , &str ) ]| host.send_as_lambda( "POST" , "/_host/file" , headers , b"abc" );
	assert_eq!( post( &[ LAMBDA ] ).code() , "bad_request" );
	assert_eq!( post( &[ LAMBDA , ( "Host-File" , "e30!" ) ] ).code() , "bad_request" );
	let good = URL_SAFE_NO_PAD.encode( about( "a" ).to_string() );
	assert_eq!( post( &[ ( "Host-File" , &good ) ] ).code() , "not_signed_in" );
	assert_eq!(
		post( &[ ( "Authorization" , "Bearer page-key" ) , ( "Host-File" , &good ) ] ).code() ,
		"not_allowed"
	);
	let get = |path: &str| host.send_as_lambda( "GET" , path , &[ LAMBDA ] , b"" );
	assert_eq!( get( &format!( "/_host/file/{}" , Uuid::random() ) ).code() , "no_file" );
	assert_eq!( get( "/_host/file/abc" ).code() , "bad_input" );
	assert_eq!( get( "/_host/file" ).status , 405 );
	// Only lambdas have this address.
	assert_ne!( super::client::get( &host , "/_host/file/abc" , &[] ).header( "Accept-Ranges" ) , "bytes" );
	assert_eq!( records( &host ) , 5 );
}

/// A repeat says that it is done only once the file is there.
#[ test ]
fn a_file_that_did_not_come_whole_can_come_again() {
	let ( host , _ ) = backups::started();
	attach( &host , "first" , b"small" );
	let one = Uuid( [ 1; 16 ] );
	host.people.limit_test_storage( one , 1000 );
	let about =
		json!( { "collection": "cards" , "doc": "a" , "name": "big" , "type": "text/plain" } );
	let about = URL_SAFE_NO_PAD.encode( about.to_string() );
	let headers = [
		( "Authorization" , "Bearer lambda-key" ) ,
		( "Host-File" , &about[ .. ] ) ,
		( "Idempotency-Key" , "k1" ) ,
	];
	let bytes = b"readable".repeat( 1000 );
	let send = || host.send_as_lambda( "POST" , "/_host/file" , &headers , &bytes ).envelope();
	assert_eq!( send()[ "error" ][ "code" ] , "storage_full" );
	host.people.limit_test_storage( one , 1_000_000 );
	let done = send();
	assert_eq!( ( &done[ "error" ] , &done[ "result" ][ "size" ] ) , ( &Value::Null , &json!( 8000 ) ) );
	assert_eq!( send()[ "result" ] , done[ "result" ] );
	let files = ask( &host , "files.list" , &json!( { "collection": "cards" , "doc": "a" } ) );
	assert_eq!( files[ "items" ].as_array().unwrap().len() , 2 );
}
