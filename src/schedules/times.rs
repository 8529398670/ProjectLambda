//! When a schedule runs: a time that repeats, in the five fields of cron, or one set time.
//!
//! A repeating time is one on the wall of its time zone, so 9:00 stays 9:00 when the clocks change.
//! A time that the change skips runs at the moment of the change. One that comes twice runs the
//! first time only, unless it is one of every hour, which has to go on through both.

use jiff::civil::{ Date , DateTime , Time };
use jiff::tz::TimeZone;
use jiff::{ SignedDuration , Timestamp , ToSpan as _ };

/// How many days ahead it looks. The 29th of February can be eight years away.
const FARTHEST: usize = 9 * 366;

const MONTHS: [ &str; 12 ] =
	[ "jan" , "feb" , "mar" , "apr" , "may" , "jun" , "jul" , "aug" , "sep" , "oct" , "nov" , "dec" ];
const DAYS: [ &str; 7 ] = [ "sun" , "mon" , "tue" , "wed" , "thu" , "fri" , "sat" ];

/// The five fields of cron. Each is a set of numbers, one bit for each.
#[ derive( Clone , Copy , Debug , PartialEq , Eq ) ]
pub struct Cron {
	minutes: u64 ,
	hours: u64 ,
	days: u64 ,
	months: u64 ,
	/// Sunday is 0.
	weekdays: u64 ,
	/// Whether both kinds of day have to fit. If both are given, either one is enough.
	needs_both: bool ,
}

/// One of the five.
struct Field {
	name: &'static str ,
	least: u32 ,
	most: u32 ,
	names: &'static [ &'static str ] ,
}

const FIELDS: [ Field; 5 ] = [
	Field { name: "minute" , least: 0 , most: 59 , names: &[] } ,
	Field { name: "hour" , least: 0 , most: 23 , names: &[] } ,
	Field { name: "day of the month" , least: 1 , most: 31 , names: &[] } ,
	Field { name: "month" , least: 1 , most: 12 , names: &MONTHS } ,
	// Sunday is 0 and also 7.
	Field { name: "day of the week" , least: 0 , most: 7 , names: &DAYS } ,
];

impl Field {
	fn number( &self , text: &str ) -> Option<u32> {
		let named = self.names.iter().position( |name| text.eq_ignore_ascii_case( name ) );
		let named = named.and_then( |at| u32::try_from( at ).ok() );
		// The first month is 1, and the first day 0.
		let number = named.map( |at| at + self.least ).or_else( || {
			let is_plain = text.len() <= 2 && text.bytes().all( |byte| byte.is_ascii_digit() );
			is_plain.then( || text.parse().ok() ).flatten()
		})?;
		( self.least..=self.most ).contains( &number ).then_some( number )
	}

	/// Reads a list of numbers, ranges and steps.
	fn read( &self , text: &str ) -> Result<u64 , String> {
		let wrong = || format!( "{text:?} is no {} that cron knows." , self.name );
		let mut found = 0;
		for part in text.split( ',' ) {
			let ( range , step ) = match part.split_once( '/' ) {
				None => ( part , None ) ,
				Some( ( range , step ) ) => {
					let is_plain =
						step.len() <= 2 && step.bytes().all( |byte| byte.is_ascii_digit() );
					let step = is_plain.then( || step.parse::<usize>().ok() ).flatten();
					( range , Some( step.filter( |step| *step > 0 ).ok_or_else( wrong )? ) )
				}
			};
			let ( from , to ) = if range == "*" {
				( self.least , self.most )
			} else if let Some( ( from , to ) ) = range.split_once( '-' ) {
				( self.number( from ).ok_or_else( wrong )? , self.number( to ).ok_or_else( wrong )? )
			} else {
				let one = self.number( range ).ok_or_else( wrong )?;
				// Not every cron reads that in the same way.
				if step.is_some() {
					return Err( format!( "In {text:?} a step needs a range or * before it." ) );
				}
				( one , one )
			};
			if from > to {
				return Err( wrong() );
			}
			for number in ( from..=to ).step_by( step.unwrap_or( 1 ) ) {
				found |= 1 << number;
			}
		}
		Ok( found )
	}
}

impl Cron {
	/// Reads the five fields.
	///
	/// # Errors
	///
	/// With what is wrong, for a person.
	pub fn read( text: &str ) -> Result<Self , String> {
		let parts: Vec<_> = text.split_ascii_whitespace().collect();
		let [ minutes , hours , days , months , weekdays ] = parts[ .. ] else {
			return Err( "A repeating time has five fields, such as 0 9 * * 1-5.".to_owned() );
		};
		let [ of_minutes , of_hours , of_days , of_months , of_weekdays ] = &FIELDS;
		let sundays = |found: u64| ( found | found >> 7 ) & 0x7f;
		Ok( Self {
			minutes: of_minutes.read( minutes )? ,
			hours: of_hours.read( hours )? ,
			days: of_days.read( days )? ,
			months: of_months.read( months )? ,
			weekdays: sundays( of_weekdays.read( weekdays )? ) ,
			needs_both: days.starts_with( '*' ) || weekdays.starts_with( '*' ) ,
		})
	}

	fn is_on( &self , date: Date ) -> bool {
		let has = |set: u64 , number: i8| set >> number & 1 == 1;
		let day = has( self.days , date.day() );
		let weekday = has( self.weekdays , date.weekday().to_sunday_zero_offset() );
		has( self.months , date.month() )
			&& if self.needs_both { day && weekday } else { day || weekday }
	}

	fn is_every_hour( &self ) -> bool {
		self.hours == ( 1 << 24 ) - 1
	}

	/// The first time on the wall from `from` on that fits and is before `until`.
	fn first( &self , from: DateTime , until: Option<DateTime> ) -> Option<DateTime> {
		let mut date = from.date();
		let mut time = from.time();
		for _ in 0..FARTHEST {
			if until.is_some_and( |until| date > until.date() ) {
				return None;
			}
			if self.is_on( date )
				&& let Some( time ) = self.first_on( time )
			{
				let found = date.to_datetime( time );
				return until.is_none_or( |until| found < until ).then_some( found );
			}
			( date , time ) = ( date.tomorrow().ok()? , Time::midnight() );
		}
		None
	}

	/// The first time of a day from `from` on.
	fn first_on( &self , from: Time ) -> Option<Time> {
		let next = |set: u64 , from: i8| {
			let left = set >> from << from;
			( left != 0 ).then( || i8::try_from( left.trailing_zeros() ).ok() ).flatten()
		};
		// A minute that has begun is over.
		let begun = from.second() > 0 || from.subsec_nanosecond() > 0;
		let minute = from.minute() + i8::from( begun );
		if self.hours >> from.hour() & 1 == 1
			&& let Some( minute ) = next( self.minutes , minute )
		{
			return Time::new( from.hour() , minute , 0 , 0 ).ok();
		}
		let hour = next( self.hours , from.hour() + 1 )?;
		Time::new( hour , next( self.minutes , 0 )? , 0 , 0 ).ok()
	}

	/// The next time after a moment, or none if there never is one.
	#[ must_use ]
	pub fn next( &self , after: Timestamp , zone: &TimeZone ) -> Option<Timestamp> {
		// The first whole second after it.
		let mut from = Timestamp::from_second( after.as_second() ).ok()?;
		while from <= after {
			from = from.checked_add( 1.second() ).ok()?;
		}
		let after_it = from.checked_add( 1.second() ).ok()?;
		// Between two changes the clock on the wall goes on evenly.
		let mut change = zone.preceding( after_it ).next().map( |change| change.timestamp() );
		loop {
			let offset = zone.to_offset( from );
			let mut start = offset.to_datetime( from );
			if let Some( change ) = change {
				let before = zone.to_offset( change.checked_sub( 1.second() ).ok()? );
				// What the wall would show if there had been no change.
				let ( old , new ) = ( before.to_datetime( change ) , offset.to_datetime( change ) );
				if change > after && new > old && self.first( old , Some( new ) ).is_some() {
					return Some( change );
				}
				if old > new && !self.is_every_hour() {
					start = start.max( old );
				}
			}
			let next = zone.following( from ).next().map( |change| change.timestamp() );
			// With the offset of this part, which has no gap and no time twice.
			let until = next.map( |next| offset.to_datetime( next ) );
			if let Some( found ) = self.first( start , until ) {
				return offset.to_timestamp( found ).ok();
			}
			let next = next?;
			if next.duration_since( after ) > SignedDuration::from_hours( 24 * 366 * 9 ) {
				return None;
			}
			( from , change ) = ( next , Some( next ) );
		}
	}
}

#[ cfg( test ) ]
mod tests {
	use super::*;
	use crate::json::Json;

	/// Times that another program worked out by going through every minute. See
	/// `tests/alike/times.py`.
	#[ test ]
	fn as_another_program_says() {
		let text = include_bytes!( "../../tests/alike/times.json" );
		let Json::Object( zones ) = Json::parse( text ).unwrap() else { panic!() };
		let mut count = 0;
		for ( zone , cases ) in &zones {
			let ( name , zone ) = ( zone , TimeZone::get( zone ).unwrap() );
			let Json::List( cases ) = cases else { panic!() };
			for case in cases {
				let Json::List( case ) = case else { panic!() };
				let [ Json::Text( cron ) , Json::Text( after ) , next ] = &case[ .. ] else { panic!() };
				let next = match next {
					Json::Text( next ) => Some( next.parse::<Timestamp>().unwrap() ) ,
					_ => None ,
				};
				let found = Cron::read( cron ).unwrap().next( after.parse().unwrap() , &zone );
				assert_eq!( found , next , "{name}: {cron} after {after}" );
				count += 1;
			}
		}
		assert!( count >= 5000 , "{count}" );
	}

	#[ test ]
	fn what_is_no_time() {
		for wrong in [
			"" ,
			"* * * *" ,
			"* * * * * *" ,
			"60 * * * *" ,
			"* 24 * * *" ,
			"* * 0 * *" ,
			"* * 32 * *" ,
			"* * * 13 *" ,
			"* * * * 8" ,
			"5-1 * * * *" ,
			"*/0 * * * *" ,
			"5/10 * * * *" ,
			"1, * * * *" ,
			"-1 * * * *" ,
			"+1 * * * *" ,
			"* * * mon *" ,
			"* * * * jan" ,
			"@daily" ,
			"٣ * * * *" ,
		] {
			assert!( Cron::read( wrong ).is_err() , "{wrong}" );
		}
	}

	#[ test ]
	fn what_never_comes() {
		let never = Cron::read( "0 0 31 2 *" ).unwrap();
		assert_eq!( never.next( Timestamp::UNIX_EPOCH , &TimeZone::UTC ) , None );
		let leap = Cron::read( "0 0 29 2 *" ).unwrap();
		let after = "2096-03-01T00:00:00Z".parse().unwrap();
		let next = "2104-02-29T00:00:00Z".parse().unwrap();
		assert_eq!( leap.next( after , &TimeZone::UTC ) , Some( next ) );
	}
}
