use super::Failure;
use crate::attached::{ FileReader , FileWriter };
use crate::encryption::Uuid;
use crate::jobs::Follower;
use crate::json::Json;
use crate::room::{ Held , HeldBytes };

/// What goes with an answer and is not JSON.
#[ derive( Debug ) ]
pub enum Beside {
	/// A sealed piece of a file, for a shell.
	Piece( HeldBytes ) ,
	/// The contents of a file, for a lambda.
	Reader( Box<FileReader> ) ,
	/// What takes the contents of a new file from a lambda. The answer is not the last one yet.
	Writer( Box<FileWriter> ) ,
	/// What happens in a job, for a shell.
	Follow( Box<Follower> ) ,
}

/// Every answer: a status, the request's ID, and either a result or an error.
#[ derive( Debug ) ]
pub struct Envelope {
	pub request_id: Uuid ,
	pub outcome: Result<Json , Failure> ,
	/// The browser's new sign-in cookie, or an empty text to remove the one it
	/// has. It is not part of what is written.
	pub set_cookie: Option<String> ,
	/// The memory that the result takes, until it is sent.
	pub held: Option<Held> ,
	pub beside: Option<Beside> ,
	/// Whether the result is the ID of a job, which goes on after this.
	pub is_job: bool ,
}

impl Envelope {
	/// The envelope for a request that never got to a verb.
	#[ must_use ]
	pub fn failed( request_id: Uuid , failure: Failure ) -> Self {
		Self {
			request_id ,
			outcome: Err( failure ) ,
			set_cookie: None ,
			held: None ,
			beside: None ,
			is_job: false ,
		}
	}

	#[ must_use ]
	pub fn status( &self ) -> u16 {
		self.outcome
			.as_ref()
			.map_or_else( |failure| failure.status , |_| if self.is_job { 202 } else { 200 } )
	}

	/// Writes the envelope.
	#[ must_use ]
	pub fn write( &self ) -> String {
		let ( name , value ) = match &self.outcome {
			Ok( result ) => ( if self.is_job { "job" } else { "result" } , result.to_string() ) ,
			Err( failure ) => ( "error" , failure.to_json().to_string() ) ,
		};
		let ( status , id ) = ( self.status() , self.request_id );
		format!( r#"{{"status":{status},"request_id":"{id}","{name}":{value}}}"# )
	}
}
