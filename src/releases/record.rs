//! What `host.db` has of each release: how far every page and lambda in it got, and why it is not
//! live.

use anyhow::Result;
use jiff::Timestamp;
use serde::{ Deserialize , Serialize };

use crate::encryption::Uuid;
use crate::json::Json;
use crate::store::{ RELEASES , Tx , WriteTx };

/// How many releases of one repo are kept.
const MOST: usize = 30;

#[ derive( Clone , Copy , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
#[ serde( rename_all = "lowercase" ) ]
pub enum State {
	Found ,
	Building ,
	Checking ,
	Live ,
	Failed ,
	/// It is fine, but another one that goes live with it is not.
	Waiting ,
	/// It stays on another version, because the owner wants that.
	Held ,
	/// Its folder is not there any more.
	Gone ,
}

impl State {
	#[ must_use ]
	pub fn as_str( self ) -> &'static str {
		match self {
			Self::Found => "found" ,
			Self::Building => "building" ,
			Self::Checking => "checking" ,
			Self::Live => "live" ,
			Self::Failed => "failed" ,
			Self::Waiting => "waiting" ,
			Self::Held => "held" ,
			Self::Gone => "gone" ,
		}
	}
}

/// One page or lambda in a release.
#[ derive( Clone , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
pub struct Part {
	/// The repo and the folder.
	pub name: String ,
	pub id: Option<Uuid> ,
	pub version: Option<Uuid> ,
	pub state: State ,
	/// Why it is not live, or what else the owner should know.
	#[ serde( default ) ]
	pub reason: Option<String> ,
	/// Those with the same number go live together.
	#[ serde( default ) ]
	pub set: Option<Uuid> ,
}

/// What became of one commit.
#[ derive( Clone , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
pub struct Release {
	pub commit: String ,
	pub began: Timestamp ,
	/// There is none as long as something is still to do.
	#[ serde( default ) ]
	pub ended: Option<Timestamp> ,
	pub parts: Vec<Part> ,
}

impl Release {
	#[ must_use ]
	pub fn new( commit: String ) -> Self {
		Self { commit , began: Timestamp::now() , ended: None , parts: Vec::new() }
	}

	#[ must_use ]
	pub fn part( &self , name: &str ) -> Option<&Part> {
		self.parts.iter().find( |part| part.name == name )
	}

	/// Puts in one, in the place of what was known of it.
	pub fn set( &mut self , part: Part ) {
		match self.parts.iter_mut().find( |one| one.name == part.name ) {
			Some( one ) => *one = part ,
			None => self.parts.push( part ) ,
		}
	}
}

/// The state of a page or a lambda, for a command.
pub( super ) fn line( name: &str , state: State , reason: Option<&str> ) -> Json {
	Json::object( [
		( "name" , name.into() ) ,
		( "state" , state.as_str().into() ) ,
		( "reason" , reason.map( str::to_owned ).into() ) ,
	])
}

fn before( repo: &str ) -> Vec<u8> {
	[ repo.as_bytes() , &[ 0 ] ].concat()
}

/// The releases of a repo, the oldest first.
///
/// # Errors
///
/// Those of the database.
pub fn all( tx: &Tx , repo: &str ) -> Result<Vec<Release>> {
	let found = tx.list( RELEASES , &before( repo ) , None , usize::MAX )?;
	Ok( found.into_iter().map( |( _ , release )| release ).collect() )
}

/// Writes one, and forgets the oldest ones. Only the engine does that, and it holds the newest of each.
///
/// # Errors
///
/// Those of the disk.
pub fn put( tx: &WriteTx , repo: &str , release: &Release ) -> Result<()> {
	let time = release.began.as_microsecond().unsigned_abs().to_be_bytes();
	tx.replace( RELEASES , &[ &before( repo )[ .. ] , &time ].concat() , release )?;
	let found = tx.list::<Release>( RELEASES , &before( repo ) , None , usize::MAX )?;
	for ( place , _ ) in &found[ ..found.len().saturating_sub( MOST ) ] {
		tx.delete( RELEASES , place )?;
	}
	Ok( () )
}
