//! Planned maintenance. Every request asks here whether it may go on, and the time is looked at each
//! time, so it also ends by itself if nothing wakes the host.

use std::sync::PoisonError;
use std::time::Duration;

use anyhow::Result;
use jiff::{ SignedDuration , Timestamp };
use serde::{ Deserialize , Serialize };

use super::People;
use crate::encryption::Uuid;
use crate::json::Json;
use crate::store::{ Database , MAINTENANCE };
use crate::wire::{ Call , Caller , Failure , Input , Kind , Verb };

/// The place of the one that is planned. There is one at a time.
const PLANNED: &[ u8 ] = b"planned";
/// The longest that one can take, and how far ahead it can be planned.
const LONGEST: SignedDuration = SignedDuration::from_hours( 7 * 24 );
const FARTHEST: SignedDuration = SignedDuration::from_hours( 365 * 24 );
/// The longest that somebody is told to wait, because it can end early.
const LOOK_AGAIN: u64 = 60;

/// What a person can do in any case: sign in, see the notice and leave.
const ALWAYS: [ &str; 6 ] = [
	"notes.close" ,
	"notices.count" ,
	"owner.read" ,
	// A browser that just signed in says so in the person's own list.
	"owner.save" ,
	"session.me" ,
	"session.sign_out" ,
];

/// What counts as a change and is a part of opening and reading something.
const TO_READ: [ &str; 7 ] = [
	"accounts.last" ,
	"app_keys.save" ,
	"notices.open" ,
	"notices.read" ,
	"person.read_help" ,
	"session.new_app_link" ,
	"session.new_pass" ,
];

#[ derive( Clone , Copy , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
pub( crate ) enum Mode {
	ReadOnly ,
	Closed ,
}

impl Mode {
	pub( crate ) fn as_str( self ) -> &'static str {
		match self {
			Self::ReadOnly => "read_only" ,
			Self::Closed => "closed" ,
		}
	}
}

#[ derive( Clone , Copy , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
pub( crate ) struct Maintenance {
	pub id: Uuid ,
	pub starts: Timestamp ,
	pub ends: Timestamp ,
	pub mode: Mode ,
}

impl Maintenance {
	pub( super ) fn load( database: &Database ) -> Result<Option<Self>> {
		database.view( |tx| tx.get( MAINTENANCE , PLANNED ) )
	}

	pub( crate ) fn is_on( &self , now: Timestamp ) -> bool {
		self.starts <= now && now < self.ends
	}

	pub( crate ) fn to_json( self ) -> Json {
		Json::object( [
			( "id" , self.id.into() ) ,
			( "starts" , self.starts.into() ) ,
			( "ends" , self.ends.into() ) ,
			( "mode" , self.mode.as_str().into() ) ,
		])
	}

	fn refuse( self , now: Timestamp ) -> Failure {
		let left = u64::try_from( self.ends.duration_since( now ).as_secs() ).unwrap_or_default();
		let wait = Duration::from_secs( left.clamp( 1 , LOOK_AGAIN ) );
		let failure = match self.mode {
			Mode::ReadOnly => Failure::read_only_now( wait ) ,
			Mode::Closed => Failure::closed_now( wait ) ,
		};
		failure.with( "ends" , self.ends )
	}
}

pub( super ) fn read_time( input: &Input , name: &str ) -> Result<Option<Timestamp> , Failure> {
	let wrong = |_| Failure::bad_input( name , &format!( "{name} must be a time." ) );
	let given = input.optional_text( name )?.filter( |text| !text.is_empty() );
	given.map( str::parse ).transpose().map_err( wrong )
}

impl People {
	/// The maintenance that is planned or goes on, and nothing once it is over.
	pub( crate ) fn maintenance( &self ) -> Option<Maintenance> {
		let found = *self.maintenance.read().unwrap_or_else( PoisonError::into_inner );
		found.filter( |one| ( self.now )() < one.ends )
	}

	/// The one that goes on now.
	pub( crate ) fn maintenance_now( &self ) -> Option<Maintenance> {
		self.maintenance().filter( |one| one.is_on( ( self.now )() ) )
	}

	/// Refuses what comes from outside with nobody signed in, such as a call of a webhook.
	pub( crate ) fn check_from_outside( &self ) -> Result<() , Failure> {
		self.maintenance_now().map_or( Ok( () ) , |found| Err( found.refuse( ( self.now )() ) ) )
	}

	/// Refuses what has to wait until the maintenance is over.
	pub( super ) fn check_maintenance( &self , caller: &Caller , verb: &Verb ) -> Result<()> {
		let Some( found ) = self.maintenance_now() else { return Ok( () ) };
		let passes = match caller {
			// Signing in goes on, and what runs already is asked to stop in its own time.
			Caller::Anyone( _ ) | Caller::Lambda( _ ) => true ,
			Caller::Session( signed_in ) => {
				ALWAYS.contains( &verb.name ) || self.is_owner( signed_in.person )?
			}
			Caller::Page( reach ) => self.member_in( reach.account )?.is_owner() ,
			Caller::Visitor( _ ) | Caller::Key( _ ) => false ,
		};
		let only_reads = found.mode == Mode::ReadOnly
			&& ( !verb.changes || caller.kind() == Kind::Session && TO_READ.contains( &verb.name ) );
		if passes || only_reads { Ok( () ) } else { Err( found.refuse( ( self.now )() ).into() ) }
	}

	/// Plans one, or changes the one that is there. Without a start it begins at once.
	pub( super ) fn plan_maintenance( &self , call: &Call , input: &Input ) -> Result<Json> {
		self.check_owner( call )?;
		let now = ( self.now )();
		let mode = match input.text( "mode" )? {
			"read_only" => Mode::ReadOnly ,
			"closed" => Mode::Closed ,
			_ => {
				return Err(
					Failure::bad_input( "mode" , "mode must be read_only or closed." ).into()
				);
			}
		};
		let starts = read_time( input , "starts" )?.unwrap_or( now );
		let ends = read_time( input , "ends" )?
			.ok_or_else( || Failure::bad_input( "ends" , "Say when it ends." ) )?;
		if ends <= now || ends <= starts {
			return Err( Failure::bad_input( "ends" , "It has to end after it starts." ).into() );
		}
		if starts.duration_since( now ) > FARTHEST {
			return Err( Failure::bad_input( "starts" , "It can start within a year." ).into() );
		}
		if ends.duration_since( starts ) > LONGEST {
			return Err( Failure::bad_input( "ends" , "It can take 7 days at most." ).into() );
		}
		let id = self.maintenance().map_or_else( Uuid::random , |one| one.id );
		let planned = Maintenance { id , starts , ends , mode };
		self.set_maintenance( Some( planned ) )?;
		Ok( planned.to_json() )
	}

	/// Ends it now, or calls it off. It says whether there was one.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn end_maintenance( &self ) -> Result<bool> {
		let was_there = self.maintenance().is_some();
		self.set_maintenance( None )?;
		Ok( was_there )
	}

	/// Lets one end that goes on, as if its time had come.
	#[ cfg( test ) ]
	pub( crate ) fn run_out_maintenance( &self ) {
		let found = self.maintenance().unwrap();
		let ends = ( self.now )() - SignedDuration::from_secs( 1 );
		self.set_maintenance( Some( Maintenance { ends , ..found } ) ).unwrap();
	}

	fn set_maintenance( &self , to: Option<Maintenance> ) -> Result<()> {
		// Held over the write, so that memory and disk never say different things.
		let mut known = self.maintenance.write().unwrap_or_else( PoisonError::into_inner );
		self.database.update( |tx| match &to {
			Some( one ) => tx.replace( MAINTENANCE , PLANNED , one ) ,
			None => tx.delete( MAINTENANCE , PLANNED ) ,
		})?;
		*known = to;
		Ok( () )
	}
}
