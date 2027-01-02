//! The same as the lambda docs, as WebAssembly: it sends requests to the host, one after the other,
//! and gives back the answers.

mod host;

use std::io;

use host::Failure;
use serde_json::{ Value , json };

fn main() {
	let mut got: Value = serde_json::from_reader( io::stdin() ).expect( "the call is JSON" );
	let requests = got[ "input" ][ "requests" ].take();
	let ( mut answers , mut number ) = ( Vec::new() , Value::Null );
	for mut sent in requests.as_array().cloned().unwrap_or_default() {
		if let Some( seconds ) = sent[ "sleep" ].as_f64() {
			std::thread::sleep( std::time::Duration::from_secs_f64( seconds ) );
			continue;
		}
		let verb = sent[ "verb" ].as_str().unwrap_or_default().to_owned();
		if sent[ "with_lock" ] == true {
			let name = if verb.starts_with( "locks." ) { "number" } else { "lock" };
			sent[ "input" ][ name ] = number.clone();
		}
		let input = sent.get( "input" ).cloned().unwrap_or_else( || json!( {} ) );
		answers.push( match host::send( &verb , &input ) {
			Ok( result ) => {
				if let Some( taken ) = result.get( "number" ) {
					number = taken.clone();
				}
				json!( { "status": 200 , "result": result } )
			}
			Err( Failure( mut error ) ) => {
				let status = error.as_object_mut().and_then( |error| error.remove( "status" ) );
				json!( { "status": status , "error": error } )
			}
		});
	}
	println!( "{}" , json!( { "result": { "answers": answers , "context": got[ "context" ] } } ) );
}
