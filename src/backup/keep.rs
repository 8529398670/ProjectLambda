//! When a backup is due, and which of them stay.

use std::collections::{ BTreeSet , HashSet };

use jiff::civil::{ Date , Time };
use jiff::tz::TimeZone;
use jiff::{ SignedDuration , Timestamp , ToSpan as _ };

use crate::config::KeepBackups;
use crate::encryption::Uuid;

/// Gives something that is the same for all days of a week, for example.
type PeriodOf<'a> = &'a dyn Fn( Date ) -> ( i32 , i32 );

/// The longest that the owner is told in advance, in days.
const LONGEST_LOOK: i64 = 20 * 366;

/// The last time that one had to be made: today at that time of the day, or yesterday.
#[ must_use ]
pub fn last_due( now: Timestamp , at: Time , zone: &TimeZone ) -> Timestamp {
	let today = now.to_zoned_datetime( zone.clone() ).date();
	let on = |day: Date| {
		day.to_datetime( at ).to_zoned_datetime( zone.clone() ).ok().map( |time| time.timestamp() )
	};
	let yesterday = today.checked_sub( 1.day() ).ok();
	[ Some( today ) , yesterday ]
		.into_iter()
		.flatten()
		.filter_map( on )
		.find( |time| *time <= now )
		.unwrap_or( now )
}

/// Which backups stay: the last one of each of the newest days, weeks and months that have one.
/// So a host that was off for a year does not lose any for that.
#[ must_use ]
pub fn kept( all: &[ ( Uuid , Timestamp ) ] , keep: KeepBackups , zone: &TimeZone ) -> HashSet<Uuid> {
	let mut all: Vec<_> = all
		.iter()
		.map( |( id , at )| ( at.to_zoned_datetime( zone.clone() ).date() , *at , *id ) )
		.collect();
	all.sort_unstable();
	let mut kept = HashSet::new();
	let week = |day: Date| {
		let week = day.iso_week_date();
		( i32::from( week.year() ) , i32::from( week.week() ) )
	};
	let periods: [ ( u64 , PeriodOf<'_> ); 3 ] = [
		( keep.daily , &|day| ( i32::from( day.year() ) , i32::from( day.day_of_year() ) ) ) ,
		( keep.weekly , &week ) ,
		( keep.monthly , &|day| ( i32::from( day.year() ) , i32::from( day.month() ) ) ) ,
	];
	for ( most , period_of ) in periods {
		let mut seen = BTreeSet::new();
		for ( day , _ , id ) in all.iter().rev() {
			if seen.len() as u64 >= most {
				break;
			}
			if seen.insert( period_of( *day ) ) {
				kept.insert( *id );
			}
		}
	}
	kept
}

/// When the last of `old` goes, if there is a new backup each night from now on.
#[ must_use ]
pub fn last_day_of(
	old: &HashSet<Uuid> ,
	all: &[ ( Uuid , Timestamp ) ] ,
	keep: KeepBackups ,
	zone: &TimeZone ,
) -> Option<Timestamp> {
	let ( mut all , mut at ) = ( all.to_vec() , all.iter().map( |( _ , at )| *at ).max()? );
	for _ in 0..LONGEST_LOOK {
		if !all.iter().any( |( id , _ )| old.contains( id ) ) {
			return Some( at );
		}
		at += SignedDuration::from_hours( 24 );
		all.push( ( Uuid::random() , at ) );
		let kept = kept( &all , keep , zone );
		all.retain( |( id , _ )| kept.contains( id ) );
	}
	None
}
