//! The host's log: one line for each event, on stderr. No line ever holds what
//! someone sent, a key, a link or a name. There are two exceptions: what a lambda
//! writes on stderr, which is there for this, and the site that a lambda was
//! refused, which is never logged for a keyed call.

use std::panic;

/// Writes one line, such as `log!("[start] port {port}")`.
#[ macro_export ]
macro_rules! log {
	( $( $part:tt )* ) => { $crate::log::line( &format!( $( $part )* ) ) };
}

pub fn line( text: &str ) {
	#[ cfg( test ) ]
	tests::LINES.lock().unwrap().push( text.to_owned() );
	let now = jiff::Timestamp::now().strftime( "%Y-%m-%dT%H:%M:%SZ" );
	eprintln!( "{now} {text}" );
}

/// Makes a panic write only where it was. Its message can hold any value, a
/// caller's text included.
pub fn hide_panics() {
	panic::set_hook( Box::new( |panic| {
		let place = panic.location().map_or_else( String::new , ToString::to_string );
		line( &format!( "[error] panic at {place}" ) );
	} ) );
}

#[ cfg( test ) ]
pub mod tests {
	use std::sync::Mutex;

	/// Every line of every test, so that a test can look for what must not be in
	/// any.
	pub static LINES: Mutex<Vec<String>> = Mutex::new( Vec::new() );
}
