//! What each person wants to hear, where and when.

use std::collections::BTreeMap;

use jiff::Timestamp;
use jiff::civil::Time;
use jiff::tz::TimeZone;
use serde::{ Deserialize , Serialize };

use crate::encryption::Uuid;
use crate::wire::Failure;

/// How much something cannot wait.
#[ derive( Clone , Copy , Debug , Default , PartialEq , Eq , PartialOrd , Ord , Serialize , Deserialize ) ]
#[ serde( rename_all = "lowercase" ) ]
pub enum Urgency {
	Low ,
	#[ default ]
	Normal ,
	High ,
}

impl Urgency {
	#[ must_use ]
	pub fn as_str( self ) -> &'static str {
		match self {
			Self::Low => "low" ,
			Self::Normal => "normal" ,
			Self::High => "high" ,
		}
	}

	pub( super ) fn read( name: &str ) -> Option<Self> {
		[ Self::Low , Self::Normal , Self::High ].into_iter().find( |one| one.as_str() == name )
	}
}

/// The lowest urgency that somebody wants from a sender.
#[ derive( Clone , Copy , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
#[ serde( rename_all = "lowercase" ) ]
pub( super ) enum Lowest {
	Low ,
	Normal ,
	High ,
	/// Nothing at all.
	None ,
}

impl Lowest {
	pub fn as_str( self ) -> &'static str {
		match self {
			Self::Low => "low" ,
			Self::Normal => "normal" ,
			Self::High => "high" ,
			Self::None => "none" ,
		}
	}

	pub fn read( name: &str ) -> Result<Self , Failure> {
		let all = [ Self::Low , Self::Normal , Self::High , Self::None ];
		let wrong = || Failure::bad_input( "lowest" , "It can be low, normal, high or none." );
		all.into_iter().find( |one| one.as_str() == name ).ok_or_else( wrong )
	}

	fn takes( self , urgency: Urgency ) -> bool {
		match self {
			Self::Low => true ,
			Self::Normal => urgency >= Urgency::Normal ,
			Self::High => urgency == Urgency::High ,
			Self::None => false ,
		}
	}
}

/// The hours in which only what is urgent gets through.
#[ derive( Clone , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
pub( super ) struct Quiet {
	pub from: Time ,
	pub to: Time ,
	/// By its IANA name.
	pub zone: String ,
}

impl Quiet {
	fn is_now( &self , now: Timestamp ) -> bool {
		let zone = TimeZone::get( &self.zone ).unwrap_or( TimeZone::UTC );
		let time = now.to_zoned_datetime( zone ).time();
		if self.from <= self.to {
			( self.from..self.to ).contains( &time )
		} else {
			// They go over midnight.
			time >= self.from || time < self.to
		}
	}
}

/// What is under this instead of an app is for the host itself.
pub( super ) const OF_HOST: &str = "host";

#[ derive( Clone , Debug , Default , Serialize , Deserialize ) ]
#[ serde( default ) ]
pub( super ) struct Choices {
	/// By the app, and then by the sender. What is not here gets everything.
	pub lowest: BTreeMap<String , BTreeMap<String , Lowest>> ,
	pub quiet: Option<Quiet> ,
	/// Whether they also want it on a device while they have the app in front of them.
	pub also_looking: bool ,
	/// Their own keys for the services. No screen shows them again.
	pub pushover: String ,
	pub ipb: String ,
	/// Whether what they send about an end-to-end doc may say what it is.
	pub tells_names: bool ,
	/// Whether they were asked once if they want any on a device.
	pub was_asked: bool ,
}

impl Choices {
	pub fn lowest_of( &self , app: Option<Uuid> , sender: &str ) -> Lowest {
		let of = app.map_or_else( || OF_HOST.to_owned() , |app| app.to_string() );
		self.lowest.get( &of ).and_then( |all| all.get( sender ) ).copied().unwrap_or( Lowest::Low )
	}

	/// Whether something goes to a sender now.
	pub fn wants(
		&self ,
		app: Option<Uuid> ,
		sender: &str ,
		urgency: Urgency ,
		now: Timestamp ,
	) -> bool {
		let is_quiet = self.quiet.as_ref().is_some_and( |quiet| quiet.is_now( now ) );
		self.lowest_of( app , sender ).takes( urgency ) && ( !is_quiet || urgency == Urgency::High )
	}

	pub fn key_of( &self , service: &str ) -> &str {
		match service {
			super::PUSHOVER => &self.pushover ,
			super::IPB => &self.ipb ,
			_ => "" ,
		}
	}
}

#[ cfg( test ) ]
mod tests {
	use super::*;

	#[ test ]
	fn quiet_hours_are_where_the_person_is() {
		let at = |text: &str| text.parse::<Timestamp>().unwrap();
		let quiet = |from: &str , to: &str , zone: &str| Quiet {
			from: from.parse().unwrap() ,
			to: to.parse().unwrap() ,
			zone: zone.to_owned() ,
		};
		let night = quiet( "22:00:00" , "07:00:00" , "America/New_York" );
		// It is 21:59, 22:00, 06:59 and 07:00 there.
		for ( now , want ) in [
			( "2026-12-28T02:59:00Z" , false ) ,
			( "2026-12-28T03:00:00Z" , true ) ,
			( "2026-12-28T11:59:00Z" , true ) ,
			( "2026-12-28T12:00:00Z" , false ) ,
			// In summer the clocks are an hour ahead.
			( "2026-07-01T02:00:00Z" , true ) ,
			( "2026-07-01T11:00:00Z" , false ) ,
		] {
			assert_eq!( night.is_now( at( now ) ) , want , "{now}" );
		}
		let noon = quiet( "12:00:00" , "13:00:00" , "UTC" );
		assert!( noon.is_now( at( "2026-12-28T12:30:00Z" ) ) );
		assert!( !noon.is_now( at( "2026-12-28T13:00:00Z" ) ) );
	}

	#[ test ]
	fn who_wants_what() {
		let ( app , other ) = ( Uuid::random() , Uuid::random() );
		let now = "2026-12-28T12:30:00Z".parse().unwrap();
		let mut choices = Choices::default();
		assert!( choices.wants( Some( app ) , PHONE , Urgency::Low , now ) );
		choices
			.lowest
			.insert( app.to_string() , BTreeMap::from( [ ( PHONE.to_owned() , Lowest::Normal ) ] ) );
		choices
			.lowest
			.insert( OF_HOST.to_owned() , BTreeMap::from( [ ( PHONE.to_owned() , Lowest::None ) ] ) );
		assert!( !choices.wants( Some( app ) , PHONE , Urgency::Low , now ) );
		assert!( choices.wants( Some( app ) , PHONE , Urgency::Normal , now ) );
		assert!( choices.wants( Some( app ) , "pushover" , Urgency::Low , now ) );
		assert!( choices.wants( Some( other ) , PHONE , Urgency::Low , now ) );
		assert!( !choices.wants( None , PHONE , Urgency::High , now ) );
		let all_day = Quiet { from: Time::MIN , to: Time::MAX , zone: "UTC".to_owned() };
		choices.quiet = Some( all_day );
		assert!( !choices.wants( Some( app ) , PHONE , Urgency::Normal , now ) );
		assert!( choices.wants( Some( app ) , PHONE , Urgency::High , now ) );
	}

	const PHONE: &str = "phone";
}
