//! Frames: one byte for the kind, four for the length, then that many bytes.

use std::io::{ self , Read , Write };

/// The most bytes in one frame.
pub const LIMIT: usize = 1024 * 1024;

#[ derive( Clone , Copy , Debug , PartialEq , Eq ) ]
#[ repr( u8 ) ]
pub enum Kind {
	/// To the machine: `Settings`, always first.
	Settings = 1 ,
	/// To the machine: bytes for stdin.
	Input = 2 ,
	/// To the machine: the end of stdin.
	InputEnd = 3 ,
	/// From the machine: `main` has been started.
	Ready = 16 ,
	Stdout = 17 ,
	Stderr = 18 ,
	/// From the machine: `Ended`, always last.
	Ended = 19 ,
}

impl Kind {
	fn of( byte: u8 ) -> Option<Self> {
		Some( match byte {
			1 => Self::Settings ,
			2 => Self::Input ,
			3 => Self::InputEnd ,
			16 => Self::Ready ,
			17 => Self::Stdout ,
			18 => Self::Stderr ,
			19 => Self::Ended ,
			_ => return None ,
		} )
	}
}

/// Sends the bytes, in as many frames as they need, and at least one.
///
/// # Errors
///
/// Those of the connection.
pub fn write( to: &mut impl Write , kind: Kind , bytes: &[ u8 ] ) -> io::Result<()> {
	let mut rest = bytes;
	loop {
		let ( part , after ) = rest.split_at( rest.len().min( LIMIT ) );
		// In one piece, because each write wakes up the other side.
		let mut frame = Vec::with_capacity( 5 + part.len() );
		frame.push( kind as u8 );
		frame.extend_from_slice( &u32::try_from( part.len() ).unwrap_or_default().to_be_bytes() );
		frame.extend_from_slice( part );
		to.write_all( &frame )?;
		rest = after;
		if rest.is_empty() {
			return Ok( () );
		}
	}
}

/// Reads one frame and puts its bytes in `bytes`. There is none when the connection
/// ended between two frames.
///
/// # Errors
///
/// Those of the connection, and bytes that are no frame.
pub fn read( from: &mut impl Read , bytes: &mut Vec<u8> ) -> io::Result<Option<Kind>> {
	let mut kind = [ 0 ];
	loop {
		match from.read( &mut kind ) {
			Ok( 0 ) => return Ok( None ) ,
			Ok( _ ) => break ,
			Err( error ) if error.kind() == io::ErrorKind::Interrupted => {}
			Err( error ) => return Err( error ) ,
		}
	}
	let mut length = [ 0; 4 ];
	from.read_exact( &mut length )?;
	let length = u32::from_be_bytes( length ) as usize;
	let bad = |what: &str| io::Error::new( io::ErrorKind::InvalidData , what );
	let kind = Kind::of( kind[ 0 ] ).ok_or_else( || bad( "a frame of an unknown kind" ) )?;
	if length > LIMIT {
		return Err( bad( "a frame that is too long" ) );
	}
	bytes.resize( length , 0 );
	from.read_exact( bytes )?;
	Ok( Some( kind ) )
}

#[ cfg( test ) ]
mod tests {
	use super::*;

	#[ test ]
	fn frames_come_back_as_they_went() {
		let long = [ 7 ].repeat( LIMIT + 1 );
		let mut sent = Vec::new();
		write( &mut sent , Kind::InputEnd , b"" ).unwrap();
		write( &mut sent , Kind::Stdout , &long ).unwrap();
		assert_eq!( sent[ ..5 ] , [ 3 , 0 , 0 , 0 , 0 ] );
		let ( mut from , mut bytes , mut got ) = ( &sent[ .. ] , Vec::new() , Vec::new() );
		assert_eq!( read( &mut from , &mut bytes ).unwrap() , Some( Kind::InputEnd ) );
		while let Some( kind ) = read( &mut from , &mut bytes ).unwrap() {
			assert_eq!( kind , Kind::Stdout );
			got.extend_from_slice( &bytes );
		}
		assert_eq!( got , long );
	}

	#[ test ]
	fn bad_frames_are_refused() {
		let bad: [ &[ u8 ]; 5 ] = [
			&[ 9 , 0 , 0 , 0 , 0 ] ,
			&[ 2 , 0 , 16 , 0 , 1 ] ,
			&[ 2 , 255 , 255 , 255 , 255 ] ,
			&[ 2 , 0 ] ,
			&[ 2 , 0 , 0 , 0 , 2 , 1 ] ,
		];
		for bytes in bad {
			assert!( read( &mut &*bytes , &mut Vec::new() ).is_err() , "took {bytes:?}" );
		}
	}
}
