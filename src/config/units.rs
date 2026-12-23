//! Sizes and times as the file writes them.

use std::time::Duration;

pub const KB: u64 = 1000;
pub const MB: u64 = 1000 * KB;
pub const GB: u64 = 1000 * MB;

pub const SECOND: Duration = Duration::from_secs( 1 );
pub const MINUTE: Duration = Duration::from_secs( 60 );
pub const HOUR: Duration = Duration::from_secs( 60 * 60 );
pub const DAY: Duration = Duration::from_secs( 24 * 60 * 60 );

/// An ending a value can have, and what it multiplies by. Longer ones come first,
/// so "MB" is not read as "B".
type Units = [ ( &'static str , u64 ); 4 ];

const SIZES: Units = [ ( "KB" , KB ) , ( "MB" , MB ) , ( "GB" , GB ) , ( "B" , 1 ) ];
const TIMES: Units = [
     ( "s" , SECOND.as_secs() ) ,
     ( "m" , MINUTE.as_secs() ) ,
     ( "h" , HOUR.as_secs() ) ,
     ( "d" , DAY.as_secs() ) ,
];

/// Reads a size such as 1MB into bytes.
pub fn parse_size( text: &str ) -> Option<u64> {
     parse( text , &SIZES )
}

/// Reads a time such as 30m.
pub fn parse_time( text: &str ) -> Option<Duration> {
     parse( text , &TIMES ).map( Duration::from_secs )
}

pub fn size_text( bytes: u64 ) -> String {
     write( bytes , &SIZES )
}

pub fn time_text( time: Duration ) -> String {
     write( time.as_secs() , &TIMES )
}

/// Reads a whole number without a sign, followed by one of the units.
fn parse( text: &str , units: &Units ) -> Option<u64> {
     let ( digits , times ) = units
          .iter()
          .find_map( |( name , times )| text.strip_suffix( name ).map( |digits| ( digits , *times ) ) )?;
     if !digits.bytes().all( |byte| byte.is_ascii_digit() ) {
          return None;
     }
     digits.parse::<u64>().ok()?.checked_mul( times )
}

/// Writes it with the largest unit that fits evenly.
fn write( value: u64 , units: &Units ) -> String {
     let fits = units.iter().filter( |( _ , times )| value.is_multiple_of( *times ) );
     let ( name , times ) = fits.max_by_key( |( _ , times )| *times ).unwrap_or( &( "" , 1 ) );
     format!( "{}{name}" , value / times )
}
