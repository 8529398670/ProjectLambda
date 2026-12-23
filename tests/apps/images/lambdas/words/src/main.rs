//! Counts the words of a text.

use std::io;

use serde_json::{ Value , json };

fn main() {
	let given: Value = serde_json::from_reader( io::stdin() ).unwrap();
	let count = given[ "input" ][ "text" ].as_str().unwrap().split_whitespace().count();
	println!( "{}" , json!( { "result": count } ) );
}
