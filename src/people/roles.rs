//! What each role may do. One of these is asked wherever a right depends on it.

use std::fmt;

use super::leaving::rank_of;
use super::{ Account , People };
use crate::encryption::Uuid;
use crate::store::ACCOUNTS;
use crate::wire::{ Failure , Reach };

/// What someone is in an instance. Each can do everything that the ones before it can.
#[ derive( Clone , Copy , Debug , PartialEq , Eq , PartialOrd , Ord ) ]
pub( crate ) enum Role {
	Viewer ,
	User ,
	Admin ,
	InstanceAdmin ,
	Owner ,
}

/// What a viewer can use of the verbs that change something. A lambda can work without changing
/// a doc, and what it asks for is asked here again.
const VIEWERS_CAN: [ &str; 19 ] = [
	// What the host can open is for the owner to pick, whatever somebody's role is.
	"escrow.save" ,
	"rights.save" ,
	"lambdas.call" ,
	"lambdas.cancel" ,
	"lambdas.start" ,
	// They can take themselves off a list.
	"lists.save" ,
	"locks.release" ,
	"locks.renew" ,
	"locks.take" ,
	"logs.write" ,
	"run.outside" ,
	"run.progress" ,
	"run.save" ,
	"run.send" ,
	// What they start in this way can do no more than they can.
	"schedules.delete" ,
	"schedules.pause" ,
	"schedules.resume" ,
	"schedules.run" ,
	"schedules.save" ,
];

impl Role {
	#[ cfg( test ) ]
	pub const ALL: [ Self; 5 ] =
		[ Self::Viewer , Self::User , Self::Admin , Self::InstanceAdmin , Self::Owner ];

	/// Reads the word of a saved account. One that is not known has the least rights.
	pub fn read( word: &str ) -> Self {
		match word {
			"user" => Self::User ,
			"admin" => Self::Admin ,
			"instance-admin" => Self::InstanceAdmin ,
			"owner" => Self::Owner ,
			_ => Self::Viewer ,
		}
	}

	pub const fn as_str( self ) -> &'static str {
		match self {
			Self::Viewer => "viewer" ,
			Self::User => "user" ,
			Self::Admin => "admin" ,
			Self::InstanceAdmin => "instance-admin" ,
			Self::Owner => "owner" ,
		}
	}

	/// Whether it may use a verb of pages and lambdas.
	pub fn may_use( self , verb: &str , changes: bool ) -> bool {
		self > Self::Viewer || !changes || VIEWERS_CAN.contains( &verb )
	}

	/// Whether it may invite, change, help and remove people with another role.
	pub fn may_manage( self , other: Self ) -> bool {
		self == Self::Owner || ( self >= Self::Admin && other < self )
	}

	/// Whether it may give someone a role. Nobody can be made owner.
	pub fn may_give( self , role: Self ) -> bool {
		self >= Self::Admin && role <= self && role != Self::Owner
	}
}

impl fmt::Display for Role {
	fn fmt( &self , out: &mut fmt::Formatter<'_> ) -> fmt::Result {
		out.write_str( self.as_str() )
	}
}

impl People {
	/// What an account counts as. Every account of the owner is the owner's.
	pub( crate ) fn role_of( &self , account: Uuid ) -> anyhow::Result<Role> {
		self.database.view( |tx| {
			let found: Option<Account> = tx.get( ACCOUNTS , account.as_bytes() )?;
			rank_of( tx , &found.ok_or_else( Failure::key_expired )? )
		})
	}

	/// Whether an account can change anything.
	pub( crate ) fn may_change( &self , account: Uuid ) -> anyhow::Result<bool> {
		Ok( self.role_of( account )? > Role::Viewer )
	}

	/// Whether the account that a key acts for may use a verb. It is looked up each time, so a
	/// role that somebody lost ends at once.
	pub( super ) fn check_role(
		&self ,
		reach: &Reach ,
		verb: &str ,
		changes: bool ,
	) -> anyhow::Result<()> {
		if let Some( visit ) = &reach.visit {
			return Ok( visit.check( verb , changes , reach.run.is_some() )? );
		}
		if !changes {
			return Ok( () );
		}
		let account: Option<Account> =
			self.database.view( |tx| tx.get( ACCOUNTS , reach.account.as_bytes() ) )?;
		let role = Role::read( &account.ok_or_else( Failure::key_expired )?.role );
		if role.may_use( verb , changes ) { Ok( () ) } else { Err( Failure::read_only().into() ) }
	}

	/// Gives an account another role.
	#[ cfg( test ) ]
	pub( crate ) fn set_test_role( &self , account: crate::encryption::Uuid , role: Role ) {
		let save = |tx: &crate::store::WriteTx| {
			let mut found: Account = tx.get( ACCOUNTS , account.as_bytes() )?.unwrap();
			role.as_str().clone_into( &mut found.role );
			tx.put( ACCOUNTS , account.as_bytes() , &found )
		};
		self.database.update( save ).unwrap();
	}
}

#[ cfg( test ) ]
mod tests {
	use super::Role::{ self , Admin , InstanceAdmin , Owner , User , Viewer };

	#[ test ]
	fn who_manages_whom() {
		// Whoever is in a line may manage those after it.
		let manages: [ ( Role , &[ Role ] ); 5 ] = [
			( Viewer , &[] ) ,
			( User , &[] ) ,
			( Admin , &[ Viewer , User ] ) ,
			( InstanceAdmin , &[ Viewer , User , Admin ] ) ,
			( Owner , &Role::ALL ) ,
		];
		let gives: [ ( Role , &[ Role ] ); 5 ] = [
			( Viewer , &[] ) ,
			( User , &[] ) ,
			( Admin , &[ Viewer , User , Admin ] ) ,
			( InstanceAdmin , &[ Viewer , User , Admin , InstanceAdmin ] ) ,
			( Owner , &[ Viewer , User , Admin , InstanceAdmin ] ) ,
		];
		for other in Role::ALL {
			for ( role , whom ) in manages {
				assert_eq!( role.may_manage( other ) , whom.contains( &other ) , "{role} {other}" );
			}
			for ( role , which ) in gives {
				assert_eq!( role.may_give( other ) , which.contains( &other ) , "{role} {other}" );
			}
			assert_eq!( Role::read( other.as_str() ) , other );
		}
		assert_eq!( Role::read( "something new" ) , Viewer );
	}
}
