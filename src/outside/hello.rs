//! Reads for which site a TLS connection is. Its first message says that before anything is
//! encrypted.

/// What the first bytes of a connection say.
#[ derive( Debug , PartialEq , Eq ) ]
pub enum Hello {
	/// The message is not complete yet.
	More ,
	/// The name of the site, in lowercase.
	For( String ) ,
	/// It names no site, or it is something else.
	Wrong ,
}

/// The first byte of a TLS connection.
pub const FIRST_BYTE: u8 = 22;

/// The longest record that TLS allows here.
const LONGEST_RECORD: usize = 16 * 1024;

pub fn read( bytes: &[ u8 ] ) -> Hello {
	// The message can be split into several records.
	let ( mut message , mut rest ) = ( Vec::new() , bytes );
	loop {
		if let Some( whole ) = complete( &message ) {
			return name_in( whole ).map_or( Hello::Wrong , Hello::For );
		}
		let Some( ( header , after ) ) = rest.split_first_chunk::<5>() else {
			let good = rest.first().is_none_or( |first| *first == FIRST_BYTE );
			return if good { Hello::More } else { Hello::Wrong };
		};
		let size = usize::from( u16::from_be_bytes( [ header[ 3 ] , header[ 4 ] ] ) );
		if header[ 0 ] != FIRST_BYTE || header[ 1 ] != 3 || !( 1..=LONGEST_RECORD ).contains( &size ) {
			return Hello::Wrong;
		}
		let Some( ( record , after ) ) = after.split_at_checked( size ) else { return Hello::More };
		message.extend_from_slice( record );
		rest = after;
	}
}

/// The body of the message, without its kind and size, once all of it is there.
fn complete( message: &[ u8 ] ) -> Option<&[ u8 ]> {
	let ( header , body ) = message.split_first_chunk::<4>()?;
	let size = u32::from_be_bytes( [ 0 , header[ 1 ] , header[ 2 ] , header[ 3 ] ] );
	// Of another kind, there is nothing to wait for.
	if header[ 0 ] != 1 { Some( &[] ) } else { body.get( ..usize::try_from( size ).ok()? ) }
}

/// Finds the one name of a site in a `ClientHello`.
fn name_in( body: &[ u8 ] ) -> Option<String> {
	// The version and the random bytes, the session, the ciphers and the compression.
	let mut rest = Parts( body );
	rest.take( 34 )?;
	rest.part::<1>()?;
	rest.part::<2>()?;
	rest.part::<1>()?;
	let mut extensions = Parts( rest.part::<2>()? );
	let mut found = None;
	while !extensions.0.is_empty() {
		let kind = extensions.take( 2 )?;
		let body = extensions.part::<2>()?;
		if kind != [ 0 , 0 ] {
			continue;
		}
		let mut names = Parts( Parts( body ).part::<2>()? );
		let is_name = names.take( 1 )? == [ 0 ];
		let name = str::from_utf8( names.part::<2>()? ).ok()?;
		if found.is_some() || !is_name || !names.0.is_empty() {
			return None;
		}
		found = Some( name.to_ascii_lowercase() );
	}
	found
}

/// Bytes that are read from the front.
struct Parts<'a>( &'a [ u8 ] );

impl<'a> Parts<'a> {
	fn take( &mut self , size: usize ) -> Option<&'a [ u8 ]> {
		let ( part , rest ) = self.0.split_at_checked( size )?;
		self.0 = rest;
		Some( part )
	}

	/// Takes a part whose size is in the `SIZE` bytes in front of it.
	fn part<const SIZE: usize>( &mut self ) -> Option<&'a [ u8 ]> {
		let size = self.take( SIZE )?.iter().fold( 0 , |size , byte| size << 8 | usize::from( *byte ) );
		self.take( size )
	}
}

#[ cfg( test ) ]
pub mod tests {
	use super::*;

	fn sized( size: usize , body: &[ u8 ] ) -> Vec<u8> {
		[ &body.len().to_be_bytes()[ 8 - size.. ] , body ].concat()
	}

	/// Makes the first message for these sites.
	pub fn hello( names: &[ &str ] ) -> Vec<u8> {
		let mut extensions = [ &[ 0 , 43 ][ .. ] , &sized( 2 , &[ 2 , 3 , 4 ] ) ].concat();
		for name in names {
			let list = [ &[ 0 ][ .. ] , &sized( 2 , name.as_bytes() ) ].concat();
			extensions.extend( [ &[ 0 , 0 ][ .. ] , &sized( 2 , &sized( 2 , &list ) ) ].concat() );
		}
		let start = [ &[ 3 , 3 ][ .. ] , &[ 7; 32 ] ].concat();
		let body = [
			start ,
			sized( 1 , &[ 8; 32 ] ) ,
			sized( 2 , &[ 19 , 1 ] ) ,
			sized( 1 , &[ 0 ] ) ,
			sized( 2 , &extensions ) ,
		];
		[ &[ 1 ][ .. ] , &sized( 3 , &body.concat() ) ].concat()
	}

	/// Puts a message in records of at most this size.
	pub fn records( message: &[ u8 ] , size: usize ) -> Vec<u8> {
		message
			.chunks( size )
			.flat_map( |part| [ &[ 22 , 3 , 1 ][ .. ] , &sized( 2 , part ) ].concat() )
			.collect()
	}

	#[ test ]
	fn the_name_of_a_site() {
		let message = hello( &[ "API.example.com" ] );
		for size in [ 1 , 7 , 100 , 16_000 ] {
			let bytes = records( &message , size );
			assert_eq!( read( &bytes ) , Hello::For( "api.example.com".to_owned() ) , "{size}" );
			for end in 0..bytes.len() {
				assert_eq!( read( &bytes[ ..end ] ) , Hello::More , "{size} {end}" );
			}
		}
	}

	#[ test ]
	fn what_names_no_site() {
		let good = hello( &[ "example.com" ] );
		let mut other_kind = good.clone();
		other_kind[ 0 ] = 2;
		for bad in [
			b"GET / HTTP/1.1\r\n".to_vec() ,
			records( &hello( &[] ) , 1000 ) ,
			records( &hello( &[ "example.com" , "example.org" ] ) , 1000 ) ,
			records( &other_kind , 1000 ) ,
			// A size that is larger than what is around it.
			records( &[ &[ 1 , 0 , 0 , 40 ][ .. ] , &[ 255; 40 ] ].concat() , 1000 ) ,
			vec![ 22 , 3 , 1 , 255 , 255 ] ,
			vec![ 22 , 3 , 1 , 0 , 0 ] ,
			vec![ 22 , 9 , 1 , 0 , 1 ] ,
		] {
			assert_eq!( read( &bad ) , Hello::Wrong , "{bad:?}" );
		}
	}
}
