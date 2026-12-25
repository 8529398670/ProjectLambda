use std::collections::HashSet;

use jiff::civil::{ date , time };
use jiff::tz::TimeZone;
use jiff::{ Timestamp , ToSpan as _ };

use super::compare;
use super::keep::{ kept , last_day_of , last_due };
use super::keys::Saved;
use crate::config::KeepBackups;
use crate::encryption::{ Key , Uuid };

const KEEP: KeepBackups = KeepBackups { daily: 7 , weekly: 4 , monthly: 12 };

fn zone() -> TimeZone {
	TimeZone::get( "America/Los_Angeles" ).unwrap_or( TimeZone::UTC )
}

/// One each night at two o'clock from this day on.
fn nights( first: jiff::civil::Date , count: i32 ) -> Vec<( Uuid , Timestamp )> {
	let on = |day: i32| {
		let day = first.checked_add( day.days() ).unwrap().to_datetime( time( 2 , 0 , 5 , 0 ) );
		( Uuid::random() , day.to_zoned_datetime( zone() ).unwrap().timestamp() )
	};
	( 0..count ).map( on ).collect()
}

fn days( all: &[ ( Uuid , Timestamp ) ] , kept: &HashSet<Uuid> ) -> Vec<String> {
	let own = all.iter().filter( |( id , _ )| kept.contains( id ) );
	own.map( |( _ , at )| at.to_zoned_datetime( zone() ).date().to_string() ).collect()
}

#[ test ]
fn which_backups_stay() {
	let all = nights( date( 2026 , 1 , 1 ) , 365 );
	let found = days( &all , &kept( &all , KEEP , &zone() ) );
	let mut wanted: Vec<_> = [
		"01-31" , "02-28" , "03-31" , "04-30" , "05-31" , "06-30" , "07-31" , "08-31" , "09-30" , "10-31" ,
		"11-30" ,
		// The Sundays of the weeks before this one, and the last seven days. The first of these is
		// in the week before too, and its Sunday counts for both.
		"12-13" , "12-20" , "12-25" , "12-26" , "12-27" , "12-28" , "12-29" , "12-30" , "12-31" ,
	]
	.map( |day| format!( "2026-{day}" ) )
	.to_vec();
	wanted.sort();
	assert_eq!( found , wanted );

	// A host that was off for long loses nothing for that, and two on one day are one.
	let mut few = nights( date( 2024 , 5 , 1 ) , 3 );
	few.extend( nights( date( 2026 , 5 , 1 ) , 1 ) );
	assert_eq!( kept( &few , KEEP , &zone() ).len() , 4 );
	let twice = ( Uuid::random() , few[ 3 ].1 + jiff::SignedDuration::from_hours( 3 ) );
	few.push( twice );
	let found = kept( &few , KEEP , &zone() );
	assert!( found.contains( &twice.0 ) && !found.contains( &few[ 3 ].0 ) && found.len() == 4 );
	// The last week of a year can begin in the year before.
	let turn = nights( date( 2026 , 12 , 28 ) , 7 );
	let one = KeepBackups { daily: 1 , weekly: 9 , monthly: 0 };
	assert_eq!( days( &turn , &kept( &turn , one , &zone() ) ) , [ "2027-01-03" ] );
}

#[ test ]
fn how_long_older_keys_are_needed() {
	let all = nights( date( 2026 , 1 , 1 ) , 59 );
	let left = kept( &all , KEEP , &zone() );
	let all: Vec<_> = all.into_iter().filter( |( id , _ )| left.contains( id ) ).collect();
	let until = last_day_of( &left , &all , KEEP , &zone() ).unwrap();
	// That of February is the last of twelve months until the first night of the next February.
	let day = until.to_zoned_datetime( zone() ).date();
	assert!( day >= date( 2027 , 1 , 31 ) && day <= date( 2027 , 2 , 2 ) , "{day}" );
	assert_eq!( last_day_of( &left , &[] , KEEP , &zone() ) , None );
}

#[ test ]
fn when_one_is_due() {
	let at = |text: &str| {
		text.parse::<jiff::civil::DateTime>()
			.unwrap()
			.to_zoned_datetime( zone() )
			.unwrap()
			.timestamp()
	};
	let two = time( 2 , 0 , 0 , 0 );
	for ( now , due ) in [
		( "2026-06-05T01:59:59" , "2026-06-04T02:00:00" ) ,
		( "2026-06-05T02:00:00" , "2026-06-05T02:00:00" ) ,
		( "2026-06-05T23:00:00" , "2026-06-05T02:00:00" ) ,
	] {
		assert_eq!( last_due( at( now ) , two , &zone() ) , at( due ) , "{now}" );
	}
	// In the night when the clock goes from two to three there is still one.
	let due = last_due( at( "2026-03-08T12:00:00" ) , two , &zone() );
	assert!( due > at( "2026-03-08T00:00:00" ) && due < at( "2026-03-08T04:00:00" ) );
}

#[ test ]
fn saved_keys_are_read_again() {
	let saved = Saved::new( Key::random() );
	let text = saved.to_text( "https://lambda.example.com" , "2026-12-24" );
	assert!( text.ends_with( &format!( "code: {}\n" , saved.code() ) ) );
	let read = Saved::read( &text ).unwrap();
	assert_eq!( read.public() , saved.public() );
	assert!( read.secret == saved.secret && read.code().len() == 8 );
	// As a password manager may give it back.
	let other = text.replace( '\n' , "\r\n  " ).replace( &saved.code() , &saved.code().to_lowercase() );
	assert_eq!( Saved::read( &other ).unwrap().public() , saved.public() );
	// A change in any key is noticed.
	for line in text.lines().filter( |line| !line.starts_with( '#' ) && !line.starts_with( "code" ) ) {
		let changed = match line.as_bytes()[ line.len() - 1 ] {
			b'0' => "1" ,
			_ => "0" ,
		};
		let wrong = text.replace( line , &format!( "{}{changed}" , &line[ ..line.len() - 1 ] ) );
		assert!( Saved::read( &wrong ).is_err() , "a change was not noticed" );
		assert!( Saved::read( &text.replace( line , "" ) ).is_err() );
	}
}

#[ test ]
fn what_rclone_says() {
	let said = |text: &str| compare( &serde_json::from_str( text ).unwrap() , 3 , "abc" );
	assert_eq!( said( r#"{ "Size": 3 , "Hashes": { "md5": "abc" } }"# ) , Ok( () ) );
	// Some places know no checksums.
	assert_eq!( said( r#"{ "Size": 3 , "Hashes": null }"# ) , Ok( () ) );
	assert_eq!( said( r#"{ "Size": 3 , "Hashes": { "md5": "" } }"# ) , Ok( () ) );
	assert!( said( r#"{ "Size": 3 , "Hashes": { "md5": "abd" } }"# ).is_err() );
	assert!( said( r#"{ "Size": 2 , "Hashes": { "md5": "abc" } }"# ).is_err() );
	assert!( said( r#"{ "Size": -1 }"# ).is_err() );
	assert!( said( "{}" ).is_err() );
}
