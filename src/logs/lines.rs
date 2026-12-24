//! Makes lines of what a lambda writes on stderr.

use jiff::Timestamp;

use super::{ LONGEST , Line , Logs , Source };
use crate::encryption::Uuid;
use crate::jobs::Live;
use crate::people::Instance;

/// The lines of one call. The last one is there when this goes.
pub struct Lines<'a> {
	pub( super ) logs: &'a Logs ,
	pub( super ) instance: &'a Instance ,
	pub( super ) source: Source ,
	pub( super ) request: Uuid ,
	pub( super ) job: Option<&'a Live> ,
	pub( super ) is_kept: bool ,
	/// The start of a line that is not over. It has twice of what is kept, so that a secret at
	/// the end of that is seen whole.
	pub( super ) open: Vec<u8> ,
}

impl Lines<'_> {
	pub fn add( &mut self , bytes: &[ u8 ] ) {
		let mut parts = bytes.split( |byte| *byte == b'\n' );
		// There is always one, and only the others begin a line.
		self.grow( parts.next().unwrap_or_default() );
		for part in parts {
			self.end();
			self.grow( part );
		}
	}

	fn grow( &mut self , part: &[ u8 ] ) {
		let fits = part.len().min( 2 * LONGEST - self.open.len() );
		self.open.extend_from_slice( &part[ ..fits ] );
	}

	fn end( &mut self ) {
		let text = String::from_utf8_lossy( &self.open );
		let mut text = self.instance.secrets.hide( text.trim_end() );
		self.open.clear();
		if text.len() > LONGEST {
			text.truncate( text.floor_char_boundary( LONGEST ) );
			text.push( '…' );
		}
		if text.is_empty() {
			return;
		}
		if let Some( job ) = self.job {
			job.line( "output" , text.clone() , None );
		}
		if self.is_kept {
			self.logs.add(
				self.source ,
				Line {
					at: Timestamp::now().as_millisecond() ,
					request: self.request ,
					level: "output".to_owned() ,
					text ,
					fields: None ,
				} ,
			);
		}
	}
}

impl Drop for Lines<'_> {
	fn drop( &mut self ) {
		self.end();
	}
}
