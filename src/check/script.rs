//! Tells the code of a script from its texts and comments, so that a word in one of these is not
//! taken for something that runs.

/// After one of these words a / starts a regular expression. After any other it divides.
const BEFORE_REGEX: [ &str; 13 ] = [
	"return" , "typeof" , "case" , "in" , "of" , "do" , "else" , "void" , "delete" , "throw" , "new" ,
	"await" , "yield" ,
];

/// Both have every byte at the place that it has in the script.
pub struct Script {
	/// Without comments and without what is in texts.
	pub code: String ,
	/// Without comments.
	pub text: String ,
}

struct Reader<'a> {
	from: &'a [ u8 ] ,
	code: Vec<u8> ,
	text: Vec<u8> ,
	at: usize ,
}

impl Script {
	pub fn read( script: &str ) -> Self {
		let from = script.as_bytes();
		let mut reader = Reader { from , code: from.to_vec() , text: from.to_vec() , at: 0 };
		reader.all();
		// Only whole texts and comments are replaced, so no sign is ever cut in two.
		let whole = |bytes: Vec<u8>| String::from_utf8_lossy( &bytes ).into_owned();
		Self { code: whole( reader.code ) , text: whole( reader.text ) }
	}
}

fn is_word( byte: u8 ) -> bool {
	byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'$' || byte >= 0x80
}

impl Reader<'_> {
	fn all( &mut self ) {
		// How many { are open in each ${ } that this is in.
		let mut inner: Vec<usize> = Vec::new();
		let mut can_be_regex = true;
		while let Some( &byte ) = self.from.get( self.at ) {
			let start = self.at;
			match byte {
				b'/' if self.from.get( start + 1 ) == Some( &b'/' ) => {
					self.at = self.find( start , b"\n" );
					self.blank( start , true );
				}
				b'/' if self.from.get( start + 1 ) == Some( &b'*' ) => {
					self.at = ( self.find( start + 2 , b"*/" ) + 2 ).min( self.from.len() );
					self.blank( start , true );
				}
				b'"' | b'\'' => {
					self.quoted( byte );
					self.blank( start , false );
					can_be_regex = false;
				}
				b'`' => {
					self.at += 1;
					self.template( start , &mut inner );
					can_be_regex = inner.last() == Some( &0 );
				}
				b'}' if inner.last() == Some( &0 ) => {
					inner.pop();
					self.at += 1;
					self.template( start , &mut inner );
					can_be_regex = inner.last() == Some( &0 );
				}
				b'/' if can_be_regex => {
					self.regex();
					self.blank( start , false );
					can_be_regex = false;
				}
				_ if is_word( byte ) => {
					while self.from.get( self.at ).is_some_and( |byte| is_word( *byte ) ) {
						self.at += 1;
					}
					let word = &self.from[ start..self.at ];
					can_be_regex = BEFORE_REGEX.iter().any( |one| one.as_bytes() == word );
				}
				_ => {
					match ( byte , inner.last_mut() ) {
						( b'{' , Some( open ) ) => *open += 1 ,
						( b'}' , Some( open ) ) => *open -= 1 ,
						_ => {}
					}
					if !byte.is_ascii_whitespace() {
						can_be_regex = !matches!( byte , b')' | b']' | b'}' );
					}
					self.at += 1;
				}
			}
		}
	}

	fn find( &self , from: usize , what: &[ u8 ] ) -> usize {
		let rest = self.from.get( from.. ).unwrap_or_default();
		rest.windows( what.len() )
			.position( |part| part == what )
			.map_or( self.from.len() , |at| from + at )
	}

	/// Replaces everything since `start`, but not the ends of lines.
	fn blank( &mut self , start: usize , is_comment: bool ) {
		for at in start..self.at {
			if self.from[ at ] != b'\n' {
				self.code[ at ] = b' ';
				if is_comment {
					self.text[ at ] = b' ';
				}
			}
		}
	}

	/// Goes to the end of a text, which is in one line.
	fn quoted( &mut self , quote: u8 ) {
		self.at += 1;
		while let Some( &byte ) = self.from.get( self.at ) {
			match byte {
				b'\\' => self.at += 1 ,
				b'\n' => return ,
				_ => {}
			}
			self.at = ( self.at + 1 ).min( self.from.len() );
			if byte == quote {
				return;
			}
		}
	}

	/// Goes to the end of a text in `, or to code in it, which adds one to `inner`.
	fn template( &mut self , start: usize , inner: &mut Vec<usize> ) {
		while let Some( &byte ) = self.from.get( self.at ) {
			self.at = ( self.at + if byte == b'\\' { 2 } else { 1 } ).min( self.from.len() );
			if byte == b'`' {
				break;
			}
			if byte == b'$' && self.from.get( self.at ) == Some( &b'{' ) {
				self.at += 1;
				inner.push( 0 );
				break;
			}
		}
		self.blank( start , false );
	}

	fn regex( &mut self ) {
		let mut is_in_class = false;
		self.at += 1;
		while let Some( &byte ) = self.from.get( self.at ) {
			match byte {
				b'\n' => return ,
				b'\\' => self.at += 1 ,
				b'[' => is_in_class = true ,
				b']' => is_in_class = false ,
				_ => {}
			}
			self.at = ( self.at + 1 ).min( self.from.len() );
			if byte == b'/' && !is_in_class {
				return;
			}
		}
	}
}

#[ cfg( test ) ]
mod tests {
	use super::*;

	#[ test ]
	fn code_and_texts() {
		for ( script , code , text ) in [
			( "a // b\nc" , "a     \nc" , "a     \nc" ) ,
			( "a /* b\nc */ d" , "a     \n     d" , "a     \n     d" ) ,
			( "a( 'b\\'//' ) c" , "a(         ) c" , "a( 'b\\'//' ) c" ) ,
			( "a = /['\"]/g; b" , "a =       g; b" , "a = /['\"]/g; b" ) ,
			( "a / b / c 'd'" , "a / b / c    " , "a / b / c 'd'" ) ,
			( "return /'/ + 1" , "return     + 1" , "return /'/ + 1" ) ,
			( "`a ${ b( {} ) } c` d" , "      b( {} )      d" , "`a ${ b( {} ) } c` d" ) ,
			( "`${ `${ a }` }` b" , "        a       b" , "`${ `${ a }` }` b" ) ,
			( "'\u{e9}' \u{e9}" , "     \u{e9}" , "'\u{e9}' \u{e9}" ) ,
		] {
			let read = Script::read( script );
			assert_eq!( ( read.code.as_str() , read.text.as_str() ) , ( code , text ) , "{script}" );
		}
	}

	#[ test ]
	fn what_never_ends() {
		for script in [ "'a" , "`a" , "`a${" , "/* a" , "= /a" , "'\\" , "`\\" , "= /\\" , "}" , "/*" , "/" ]
		{
			assert_eq!( Script::read( script ).code.len() , script.len() , "{script}" );
		}
	}
}
