//! Stdin of a lambda. Each call is one line, and the lambda gets it without what only this process
//! needs: the address of the host and the key of the call.

use std::collections::{ BTreeMap , VecDeque };
use std::sync::{ Arc , Condvar , Mutex , MutexGuard , PoisonError };

use serde_json::Value;
use serde_json::value::RawValue;

use crate::answers::Ended;

/// What every request of a call needs.
#[ derive( Clone , Debug , Default , PartialEq , Eq ) ]
pub struct Call {
	/// Where the host is, for a process that has no door to it.
	pub address: String ,
	pub key: String ,
	pub request_id: String ,
	pub action_id: String ,
}

#[ derive( Default ) ]
pub struct Input {
	state: Mutex<State> ,
	changed: Condvar ,
}

#[ derive( Default ) ]
struct State {
	/// A line that is not complete yet.
	part: Vec<u8> ,
	lines: VecDeque<u8> ,
	is_over: bool ,
	is_stopped: bool ,
	call: Arc<Call> ,
}

impl Input {
	fn lock( &self ) -> MutexGuard<'_ , State> {
		// A panic cannot leave it half changed.
		self.state.lock().unwrap_or_else( PoisonError::into_inner )
	}

	/// Takes the next bytes from the host.
	pub fn add( &self , bytes: &[ u8 ] ) {
		let mut state = self.lock();
		for piece in bytes.split_inclusive( |byte| *byte == b'\n' ) {
			state.part.extend_from_slice( piece );
			if piece.ends_with( b"\n" ) {
				state.take_line();
			}
		}
		self.changed.notify_all();
	}

	/// There will be no more.
	pub fn end( &self ) {
		let mut state = self.lock();
		state.take_line();
		state.is_over = true;
		self.changed.notify_all();
	}

	/// Nobody waits for the lambda any more.
	pub fn stop( &self ) {
		self.lock().is_stopped = true;
		self.changed.notify_all();
	}

	/// Waits for bytes and gives up to `most` of them, or none at the end.
	pub fn read( &self , most: usize ) -> Result<Vec<u8> , Ended> {
		let waits =
			|state: &mut State| state.lines.is_empty() && !state.is_over && !state.is_stopped;
		let waited = self.changed.wait_while( self.lock() , waits );
		let mut state = waited.unwrap_or_else( PoisonError::into_inner );
		if state.is_stopped {
			return Err( Ended::Stopped );
		}
		let count = state.lines.len().min( most );
		Ok( state.lines.drain( ..count ).collect() )
	}

	/// The last call that came.
	pub fn call( &self ) -> Arc<Call> {
		Arc::clone( &self.lock().call )
	}
}

impl State {
	fn take_line( &mut self ) {
		let line = std::mem::take( &mut self.part );
		match split( &line ) {
			Some( ( call , line ) ) => {
				self.call = Arc::new( call );
				self.lines.extend( line );
			}
			// The host writes nothing else, but a test can.
			None => self.lines.extend( line ) ,
		}
	}
}

/// Takes what this process needs out of a line. There is none if it is no call.
fn split( line: &[ u8 ] ) -> Option<( Call , Vec<u8> )> {
	let mut whole: BTreeMap<String , &RawValue> = serde_json::from_slice( line ).ok()?;
	let mut context: serde_json::Map<String , Value> =
		serde_json::from_str( whole.get( "context" )?.get() ).ok()?;
	let text = |value: Option<Value>| match value {
		Some( Value::String( text ) ) => text ,
		_ => String::new() ,
	};
	let call = Call {
		address: text( context.remove( "address" ) ) ,
		key: text( context.remove( "key" ) ) ,
		request_id: text( context.get( "request_id" ).cloned() ) ,
		action_id: text( context.get( "action_id" ).cloned() ) ,
	};
	let context = serde_json::value::to_raw_value( &context ).ok()?;
	whole.insert( "context".to_owned() , &context );
	let mut line = serde_json::to_vec( &whole ).ok()?;
	line.push( b'\n' );
	Some( ( call , line ) )
}
