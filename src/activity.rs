//! Who did what: sign-ins, changes to the settings of the host, updates, and commands on its
//! machine. It is kept for a year, and says what was changed and never to what.

use anyhow::{ Context as _ , Result };
use jiff::{ SignedDuration , Timestamp };
use serde::{ Deserialize , Serialize };

use crate::encryption::{ Uuid , random };
use crate::json::Json;
use crate::store::{ ACTIVITY , Tx , WriteTx };

const KEPT_FOR: SignedDuration = SignedDuration::from_hours( 365 * 24 );
/// How many old ones go with each new one. More than one, so that they get fewer.
const AT_ONCE: usize = 20;
/// The time and some random bytes, because two can come at once.
const PLACE: usize = 12;

/// Who did it.
#[ derive( Clone , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
pub enum By {
	/// The host by itself, such as an update.
	Host ,
	/// A command on its machine.
	Machine ,
	Person {
		id: Uuid ,
		device: String ,
	} ,
}

#[ derive( Clone , Debug , Serialize , Deserialize ) ]
struct Line {
	by: By ,
	/// The name of a verb or of a command.
	what: String ,
	/// The name of what it was done to, or nothing.
	about: String ,
}

/// Writes one line.
///
/// # Errors
///
/// Those of the disk.
pub fn note( tx: &WriteTx , at: Timestamp , by: By , what: &str , about: &str ) -> Result<()> {
	let end = place_of( at - KEPT_FOR );
	for old in tx.places( ACTIVITY , &[] , None , AT_ONCE )? {
		if old[ .. ] >= end[ .. ] {
			break;
		}
		tx.delete( ACTIVITY , &old )?;
	}
	let noise: [ u8; 4 ] = random();
	let line = Line { by , what: what.to_owned() , about: about.to_owned() };
	tx.put( ACTIVITY , &[ &place_of( at )[ .. ] , &noise ].concat() , &line )
}

fn place_of( at: Timestamp ) -> [ u8; 8 ] {
	at.as_microsecond().unsigned_abs().to_be_bytes()
}

/// Gives the lines before a mark, the newest first, and the mark of the next ones.
///
/// # Errors
///
/// Those of the disk.
pub fn read(
	tx: &Tx ,
	before: Option<&[ u8; PLACE ]> ,
	most: usize ,
	name_of: impl Fn( Uuid ) -> Option<String> ,
) -> Result<( Vec<Json> , Option<[ u8; PLACE ]> )> {
	let mut found: Vec<( Vec<u8> , Line )> =
		tx.list_back( ACTIVITY , &[] , before.map( |mark| &mark[ .. ] ) , most + 1 )?;
	let is_more = found.len() > most;
	found.truncate( most );
	let next = match found.last() {
		Some( ( place , _ ) ) if is_more => Some( place.as_slice().try_into()? ) ,
		_ => None ,
	};
	let mut lines = Vec::new();
	for ( place , line ) in found {
		let at = place.first_chunk().context( "the time of an activity" )?;
		let at = Timestamp::from_microsecond( i64::try_from( u64::from_be_bytes( *at ) )? )?;
		let ( by , name , device ) = match line.by {
			By::Host => ( "host" , None , None ) ,
			By::Machine => ( "machine" , None , None ) ,
			By::Person { id , device } => ( "person" , name_of( id ) , Some( device ) ) ,
		};
		lines.push( Json::object( [
			( "at" , at.into() ) ,
			( "by" , by.into() ) ,
			( "name" , name.into() ) ,
			( "device" , device.into() ) ,
			( "what" , line.what.into() ) ,
			( "about" , line.about.into() ) ,
		] ) );
	}
	Ok( ( lines , next ) )
}

/// Reads a mark that came back.
#[ must_use ]
pub fn read_mark( text: &str ) -> Option<[ u8; PLACE ]> {
	let bytes =
		( 0..text.len() / 2 ).map( |at| u8::from_str_radix( text.get( 2 * at..2 * at + 2 )? , 16 ).ok() );
	bytes.collect::<Option<Vec<_>>>()?.try_into().ok().filter( |_| text.len() == 2 * PLACE )
}

/// Writes a mark for whoever asks for more.
#[ must_use ]
pub fn write_mark( mark: [ u8; PLACE ] ) -> String {
	mark.iter().map( |byte| format!( "{byte:02x}" ) ).collect()
}
