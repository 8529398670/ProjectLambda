//! The day, week, month or year that a date belongs to.

use std::sync::LazyLock;

use jiff::Timestamp;
use jiff::civil::{ Date , DateTime };
use jiff::tz::TimeZone;
use regex::Regex;

/// A span of time that docs can be grouped by.
#[ derive( Clone , Copy , Debug ) ]
pub( super ) enum Span {
	Day ,
	Week ,
	Month ,
	Year ,
}

/// A plain day, or a moment as in RFC 3339, which can leave out the seconds.
static SHAPE: LazyLock<Regex> = LazyLock::new( || {
	let time = r"T([01][0-9]|2[0-3]):([0-5][0-9])(?::([0-5][0-9])(?:\.[0-9]+)?)?";
	let offset = r"(?:Z|([+-])([01][0-9]|2[0-3]):([0-5][0-9]))";
	let pattern = format!( r"^([0-9]{{4}}-[0-9]{{2}}-[0-9]{{2}})(?:{time}{offset})?$" );
	Regex::new( &pattern ).expect( "the pattern is good" )
} );

impl Span {
	pub fn read( name: &str ) -> Option<Self> {
		Some( match name {
			"day" => Self::Day ,
			"week" => Self::Week ,
			"month" => Self::Month ,
			"year" => Self::Year ,
			_ => return None ,
		} )
	}

	/// Names the span that a date is in. There is none if the text is not a date in the
	/// years 1 to 9998, which leaves room for every time zone.
	pub fn of( self , text: &str , zone: &TimeZone ) -> Option<String> {
		let parts = SHAPE.captures( text )?;
		let day: Date = parts[ 1 ].parse().ok()?;
		let is_near = |day: &Date| ( 1..=9998 ).contains( &day.year() );
		let day = Some( day ).filter( is_near )?;
		let part = |at: usize| {
			parts.get( at )
				.map_or( 0 , |found| found.as_str().parse::<i64>().expect( "it is two digits" ) )
		};
		let day = if parts.get( 2 ).is_some() {
			let offset = ( part( 6 ) * 60 + part( 7 ) ) * 60;
			let offset = if parts.get( 5 ).is_some_and( |sign| sign.as_str() == "-" ) {
				-offset
			} else {
				offset
			};
			let start = TimeZone::UTC.to_timestamp( DateTime::from( day ) ).ok()?.as_second();
			let second = start + ( part( 2 ) * 60 + part( 3 ) ) * 60 + part( 4 ) - offset;
			let moment = Timestamp::from_second( second ).ok()?;
			Some( zone.to_datetime( moment ).date() ).filter( is_near )?
		} else {
			day
		};
		Some( match self {
			Self::Day => day.to_string() ,
			// The very first day of the calendar is a Monday, so there always is one.
			Self::Week => {
				let since = i64::from( day.weekday().to_monday_zero_offset() );
				day.checked_sub( jiff::Span::new().days( since ) ).ok()?.to_string()
			}
			Self::Month => format!( "{:04}-{:02}" , day.year() , day.month() ) ,
			Self::Year => format!( "{:04}" , day.year() ) ,
		} )
	}
}
