//! Everything that talks to the host. The rest of the lambda never sees how.

use serde_json::{ Map , Value , json };

/// An error for the caller, in the form that the host takes.
pub struct Failure( pub Value );

impl Failure {
	pub fn new( status: u16 , code: &str , message: &str ) -> Self {
		Self( json!( { "status": status , "code": code , "message": message } ) )
	}
}

pub struct Host<'a>( pub &'a Value );

impl Host<'_> {
	/// Uses a verb of the host and gives its result.
	pub fn send( &self , verb: &str , input: &Value ) -> Result<Value , Failure> {
		let lost = || Failure::new( 500 , "host_unreachable" , "The host did not answer." );
		let mut body = Map::new();
		for name in [ "key" , "request_id" , "action_id" ] {
			body.insert( name.to_owned() , self.0[ name ].clone() );
		}
		body.insert( "verb".to_owned() , verb.into() );
		body.insert( "input".to_owned() , input.clone() );
		let answer = minreq::post( self.0[ "address" ].as_str().unwrap_or_default() )
			.with_header( "Content-Type" , "application/json" )
			.with_body( Value::from( body ).to_string() )
			.send()
			.map_err( |_| lost() )?;
		let mut envelope: Value =
			serde_json::from_slice( answer.as_bytes() ).map_err( |_| lost() )?;
		match envelope.get_mut( "error" ).map( Value::take ) {
			None => Ok( envelope[ "result" ].take() ) ,
			Some( mut error ) => {
				error[ "status" ] = envelope[ "status" ].take();
				Err( Failure( error ) )
			}
		}
	}

	/// Gives every doc of a collection that this call can open.
	pub fn list( &self , collection: &str ) -> Result<Vec<Value> , Failure> {
		let mut docs = Vec::new();
		let mut input = json!( { "collection": collection , "limit": 500 } );
		loop {
			let mut part = self.send( "docs.list" , &input )?;
			if let Value::Array( items ) = part[ "items" ].take() {
				docs.extend( items );
			}
			if part[ "next" ].as_str().unwrap_or_default().is_empty() {
				return Ok( docs );
			}
			input[ "cursor" ] = part[ "next" ].take();
		}
	}
}
