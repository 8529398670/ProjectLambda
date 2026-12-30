//! What is connected, as the host keeps it.

use std::collections::{ BTreeMap , BTreeSet };

use anyhow::Result;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use jiff::Timestamp;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use serde::{ Deserialize , Deserializer , Serialize , Serializer };

use crate::backup::standing::Marks;
use crate::config::Hidden;
use crate::encryption::Uuid;
use crate::store::{ CONNECTED , SERVICE_COUNTS , Tx , WriteTx };

/// One service of one account. No answer has a token or a key of it, except for a lambda that may.
#[ derive( Clone , Debug , Serialize , Deserialize ) ]
#[ serde( default ) ]
pub( super ) struct Connected {
	/// When it was connected the last time.
	pub at: Timestamp ,
	/// The apps that may use it.
	pub apps: BTreeSet<Uuid> ,
	/// What the service allowed.
	pub can: BTreeSet<String> ,
	/// What gets new tokens.
	#[ serde( with = "hidden" ) ]
	pub renews: Option<Hidden> ,
	pub token: Option<Token> ,
	/// Whether the service takes nothing of it any more.
	pub is_broken: bool ,
	/// For a service with a key, what somebody filled in.
	#[ serde( with = "hidden_map" ) ]
	pub keys: BTreeMap<String , Hidden> ,
	pub a_day: Option<u64> ,
}

impl Default for Connected {
	fn default() -> Self {
		Self {
			at: Timestamp::UNIX_EPOCH ,
			apps: BTreeSet::new() ,
			can: BTreeSet::new() ,
			renews: None ,
			token: None ,
			is_broken: false ,
			keys: BTreeMap::new() ,
			a_day: None ,
		}
	}
}

#[ derive( Clone , Debug , Serialize , Deserialize ) ]
pub( super ) struct Token {
	#[ serde( serialize_with = "write" , deserialize_with = "read" ) ]
	pub access: Hidden ,
	pub until: Option<Timestamp> ,
}

impl Token {
	/// Whether it still works for a while.
	pub fn lasts( &self , now: Timestamp ) -> bool {
		self.until.is_none_or( |until| until.duration_since( now ) > super::LEAST )
	}
}

fn write<S: Serializer>( value: &Hidden , to: S ) -> Result<S::Ok , S::Error> {
	to.serialize_str( value.reveal() )
}

fn read<'a , D: Deserializer<'a>>( from: D ) -> Result<Hidden , D::Error> {
	String::deserialize( from ).map( Hidden::new )
}

mod hidden {
	use super::*;

	#[ allow( clippy::ref_option , reason = "serde calls it like this" ) ]
	pub fn serialize<S: Serializer>( value: &Option<Hidden> , to: S ) -> Result<S::Ok , S::Error> {
		value.as_ref().map( Hidden::reveal ).serialize( to )
	}

	pub fn deserialize<'a , D: Deserializer<'a>>( from: D ) -> Result<Option<Hidden> , D::Error> {
		Ok( Option::<String>::deserialize( from )?.map( Hidden::new ) )
	}
}

mod hidden_map {
	use super::*;

	pub fn serialize<S: Serializer>(
		value: &BTreeMap<String , Hidden> ,
		to: S ,
	) -> Result<S::Ok , S::Error> {
		to.collect_map( value.iter().map( |( name , value )| ( name , value.reveal() ) ) )
	}

	pub fn deserialize<'a , D: Deserializer<'a>>(
		from: D ,
	) -> Result<BTreeMap<String , Hidden> , D::Error> {
		let all = BTreeMap::<String , String>::deserialize( from )?;
		Ok( all.into_iter().map( |( name , value )| ( name , Hidden::new( value ) ) ).collect() )
	}
}

pub( super ) fn place_of( account: Uuid , service: &str ) -> Vec<u8> {
	[ account.as_bytes() , service.as_bytes() ].concat()
}

pub( super ) fn find( tx: &Tx , account: Uuid , service: &str ) -> Result<Option<Connected>> {
	tx.get( CONNECTED , &place_of( account , service ) )
}

/// When each service was connected, and the apps that may use it, for what a restore has to know. Its key
/// and its limit change only when it is connected anew.
pub( crate ) fn standing( tx: &Tx ) -> Result<Marks> {
	let all = tx.all::<Connected>( CONNECTED )?.into_iter();
	Ok( all.map( |( place , one )| ( name_of( &place ) , mark_of( &one ) ) ).collect() )
}

/// Forgets the services that are not among these or were connected anew, and takes the others from the
/// apps that are not.
pub( crate ) fn end_others( tx: &WriteTx , standing: &Marks ) -> Result<usize> {
	let mut ended = 0;
	for ( place , mut one ) in tx.all::<Connected>( CONNECTED )? {
		let mark = standing.get( &name_of( &place ) ).map( |mark| mark.split( ' ' ).collect::<Vec<_>>() );
		let Some( apps ) = mark.filter( |mark| mark[ 0 ] == one.at.to_string() ) else {
			tx.delete( CONNECTED , &place )?;
			ended += 1;
			continue;
		};
		let before = one.apps.len();
		one.apps.retain( |app| apps[ 1.. ].contains( &&*app.to_string() ) );
		if one.apps.len() < before {
			tx.put( CONNECTED , &place , &one )?;
			ended += 1;
		}
	}
	Ok( ended )
}

fn name_of( place: &[ u8 ] ) -> String {
	URL_SAFE_NO_PAD.encode( place )
}

fn mark_of( one: &Connected ) -> String {
	let apps = one.apps.iter().map( ToString::to_string );
	std::iter::once( one.at.to_string() ).chain( apps ).collect::<Vec<_>>().join( " " )
}

/// How often a key was handed out on one day.
#[ derive( Clone , Copy , Debug , Serialize , Deserialize ) ]
struct Count {
	day: Date ,
	times: u64 ,
}

/// Counts one more time, and says whether that was still allowed. `whose` is the account or the
/// instance that the key is of, or nothing for the host.
pub( super ) fn count(
	tx: &WriteTx ,
	service: &str ,
	whose: Option<Uuid> ,
	most: u64 ,
	now: Timestamp ,
) -> Result<bool> {
	let place = [ whose.as_ref().map_or( &[ 0; 16 ][ .. ] , Uuid::as_bytes ) , service.as_bytes() ].concat();
	let day = now.to_zoned_datetime( TimeZone::UTC ).date();
	let times = tx.get::<Count>( SERVICE_COUNTS , &place )?;
	let times = times.filter( |count| count.day == day ).map_or( 0 , |count| count.times );
	if times >= most {
		return Ok( false );
	}
	tx.put( SERVICE_COUNTS , &place , &Count { day , times: times + 1 } )?;
	Ok( true )
}

/// Forgets everything of an account that is removed.
///
/// # Errors
///
/// Those of the disk.
pub( crate ) fn forget_account( tx: &WriteTx , account: Uuid ) -> Result<()> {
	tx.delete_all( CONNECTED , account.as_bytes() )?;
	tx.delete_all( SERVICE_COUNTS , account.as_bytes() )?;
	Ok( () )
}
