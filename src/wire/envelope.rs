use super::Failure;
use crate::attached::{ FileReader , FileWriter };
use crate::encryption::Uuid;
use crate::jobs::Follower;
use crate::json::Json;
use crate::live::Listener;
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
	/// What goes on after the answer, for a shell.
	Follow( Box<Follows> ) ,
}

/// Gives events for as long as somebody listens.
#[ derive( Debug ) ]
pub enum Follows {
	/// What happens in a job.
	Job( Follower ) ,
	/// What a page is told.
	Tab( Listener ) ,
}

impl Follows {
	/// Gives the events that are new, and whether these are the last.
	pub async fn take( &mut self ) -> ( Vec<String> , bool ) {
		match self {
			Self::Job( job ) => job.take() ,
			Self::Tab( tab ) => ( tab.take().await , false ) ,
		}
	}

	/// Whether nobody may listen any more, or the host stops.
	#[ must_use ]
	pub fn is_cut( &self ) -> bool {
		match self {
			Self::Job( job ) => job.is_cut() ,
			Self::Tab( tab ) => tab.is_cut() ,
		}
	}

	/// Waits for something new, but not long.
	pub async fn wait( &mut self ) {
		match self {
			Self::Job( job ) => job.wait().await ,
			Self::Tab( tab ) => tab.wait().await ,
		}
	}
}

/// What the browser is to keep as its cookie.
#[ derive( Clone , Debug , Default , PartialEq , Eq ) ]
pub struct Cookie {
	/// Without one, the browser drops the cookie that it has.
	pub value: String ,
	/// Whether it stays when the browser is closed.
	pub stays: bool ,
}

/// Every answer: a status, the request's ID, and either a result or an error.
#[ derive( Debug ) ]
pub struct Envelope {
	pub request_id: Uuid ,
	pub outcome: Result<Json , Failure> ,
	/// The browser's new sign-in cookie, or an empty text to remove the one it
	/// has. It is not part of what is written.
	pub set_cookie: Option<Cookie> ,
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
