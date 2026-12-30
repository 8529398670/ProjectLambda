//! The host's log: one line for each event, on stderr. No line ever holds what
//! someone sent, a key, a link or a name. There are two exceptions: what a lambda
//! writes on stderr, which is there for this, and the site that a lambda was
//! refused, which is never logged for a keyed call.

use std::io::{ Write as _ , stderr };
use std::panic::{ self , AssertUnwindSafe , catch_unwind };

use anyhow::{ Result , anyhow };

/// Writes one line, such as `log!("[start] port {port}")`.
#[ macro_export ]
macro_rules! log {
	( $( $part:tt )* ) => { $crate::log::line( &format!( $( $part )* ) ) };
}

pub fn line( text: &str ) {
	#[ cfg( test ) ]
	tests::LINES.lock().unwrap().push( text.to_owned() );
	let text = plain( text );
	let now = jiff::Timestamp::now().strftime( "%Y-%m-%dT%H:%M:%SZ" );
	// Unlike `eprintln!`, this goes on if nobody reads it or its disk is full.
	let _ = writeln!( stderr() , "{now} {text}" );
}

/// The longest line, in letters.
const LONGEST: usize = 4000;

/// Keeps a line one line, whatever names of folders and such are in it: without what controls a
/// terminal, ends a line or turns the text around.
fn plain( text: &str ) -> String {
	let is_bad = |sign: char| {
		sign.is_control()
			|| matches!( sign , '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}' )
	};
	let mut line = String::new();
	for sign in text.chars().take( LONGEST ) {
		if is_bad( sign ) {
			line.extend( sign.escape_default() );
		} else {
			line.push( sign );
		}
	}
	line
}

/// Does one round of something that goes on for as long as the host runs. After a panic it is an
/// error like others, so that the next round comes all the same.
///
/// # Errors
///
/// Those of the work, and one for a panic.
pub fn caught<T>( work: impl FnOnce() -> Result<T> ) -> Result<T> {
	catch_unwind( AssertUnwindSafe( work ) ).unwrap_or_else( |_| Err( anyhow!( "it panicked" ) ) )
}

/// Makes a panic write only where it was. Its message can hold any value, a
/// caller's text included.
pub fn hide_panics() {
	panic::set_hook( Box::new( |panic| {
		let place = panic.location().map_or_else( String::new , ToString::to_string );
		line( &format!( "[error] panic at {place}" ) );
	}));
}

#[ cfg( test ) ]
pub mod tests {
	use std::sync::Mutex;

	/// Every line of every test, so that a test can look for what must not be in
	/// any.
	pub static LINES: Mutex<Vec<String>> = Mutex::new( Vec::new() );

	#[ test ]
	fn a_panic_is_an_error() {
		let done = super::caught( || -> anyhow::Result<()> { panic!( "with a secret" ) } );
		assert_eq!( format!( "{:#}" , done.unwrap_err() ) , "it panicked" );
	}

	#[ test ]
	fn a_line_stays_one_line() {
		let line = super::plain( "a\n[releases] b \u{1b}[2J \u{202e}c \u{e9}" );
		assert_eq!( line , "a\\n[releases] b \\u{1b}[2J \\u{202e}c \u{e9}" );
		assert_eq!( super::plain( &"a".repeat( 9000 ) ).len() , super::LONGEST );
	}
}
