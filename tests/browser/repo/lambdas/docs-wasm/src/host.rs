//! Everything that talks to the host. The rest of the lambda never sees how.

use serde_json::{ Value , json };

// The functions that the host gives a `main.wasm`.
#[ link( wasm_import_module = "lambda_host" ) ]
unsafe extern "C" {
	/// Sends a request, which is one line of JSON and after it the bytes of a file, if it has any.
	/// Gives its number. The host checks that the text is inside of this memory.
	safe fn start( text: *const u8 , length: usize ) -> u32;
	/// Waits for the next part of its answer and gives the length. 0 means that there is no more.
	safe fn wait( request: u32 ) -> usize;
	/// Copies that part, and gives how much of it there was.
	fn read( to: *mut u8 , length: usize ) -> usize;
}

/// An error for the caller, in the form that the host takes.
pub struct Failure( pub Value );

impl Failure {
	pub fn new( status: u16 , code: &str , message: &str ) -> Self {
		Self( json!( { "status": status , "code": code , "message": message } ) )
	}
}

/// The next part of the answer to a request.
fn part_of( request: u32 ) -> Option<Vec<u8>> {
	let mut part = vec![ 0; wait( request ) ];
	// SAFETY: the host writes at most as many bytes as there is room for.
	let length = unsafe { read( part.as_mut_ptr() , part.len() ) };
	part.truncate( length );
	( length > 0 ).then_some( part )
}

/// Uses a verb of the host and gives its result.
pub fn send( verb: &str , input: &Value ) -> Result<Value , Failure> {
	let lost = || Failure::new( 500 , "host_unreachable" , "The host did not answer." );
	let line = json!( { "verb": verb , "input": input } ).to_string();
	let answer = part_of( start( line.as_ptr() , line.len() ) ).ok_or_else( lost )?;
	let mut envelope: Value = serde_json::from_slice( &answer ).map_err( |_| lost() )?;
	match envelope.get_mut( "error" ).map( Value::take ) {
		None => Ok( envelope[ "result" ].take() ) ,
		Some( mut error ) => {
			error[ "status" ] = envelope[ "status" ].take();
			Err( Failure( error ) )
		}
	}
}
