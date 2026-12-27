//! What a visitor with a link may do, and how much of it.

use std::collections::HashMap;
use std::sync::{ Mutex , PoisonError };
use std::time::{ Duration , Instant };

use crate::keeping::trusted_now;
use anyhow::Result;

use super::store;
use super::text::Kind;
use crate::encryption::Uuid;
use crate::log;
use crate::people::{ Instance , People };
use crate::wire::{ Failure , Reach };

const DAY: Duration = Duration::from_secs( 24 * 60 * 60 );

/// What the page of a view link can use.
const LOOKING: [ &str; 11 ] = [
	"docs.changes" ,
	"docs.get" ,
	"docs.list" ,
	"docs.query" ,
	"files.details" ,
	"files.list" ,
	"files.read" ,
	"host.describe" ,
	"live.join" ,
	"live.leave" ,
	"live.open" ,
];

/// What a lambda that such a page called can use besides that.
const FOR_LAMBDAS: [ &str; 7 ] = [
	"lambdas.call" ,
	"locks.release" ,
	"locks.renew" ,
	"locks.take" ,
	"logs.write" ,
	"run.outside" ,
	"secrets.get" ,
];

/// That a page is open through a link, or that a lambda runs for such a page.
#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub struct Visit {
	pub link: Uuid ,
	pub kind: Kind ,
	/// Whether the maker lets the page call lambdas.
	pub lambdas: bool ,
	/// The box that a send link is for.
	pub drop: Option<Uuid> ,
	/// The connection that it was opened through. The key is worth nothing in another one.
	pub handshake: Option<[ u8; 32 ]> ,
}

impl Visit {
	/// Fails for everything that a link is not for.
	///
	/// # Errors
	///
	/// `read_only` or `not_allowed`.
	pub fn check( &self , verb: &str , changes: bool , is_lambda: bool ) -> Result<() , Failure> {
		let may = match self.kind {
			Kind::Send => !is_lambda && [ "entries.add" , "host.describe" ].contains( &verb ) ,
			Kind::View => {
				LOOKING.contains( &verb )
					|| is_lambda && FOR_LAMBDAS.contains( &verb )
					|| self.lambdas && verb == "lambdas.call"
			}
		};
		match ( may , changes ) {
			( true , _ ) => Ok( () ) ,
			( _ , true ) => Err( Failure::read_only() ) ,
			_ => Err( Failure::not_allowed( "A link cannot be used for that." ) ) ,
		}
	}
}

/// How often lambdas were called through each link today.
#[ derive( Debug , Default ) ]
pub struct Counts( Mutex<HashMap<Uuid , ( Instant , u64 )>> );

impl Counts {
	/// Counts one more, or says how long to wait.
	pub fn take( &self , link: Uuid , most: u64 , now: Instant ) -> Option<Duration> {
		let mut all = self.0.lock().unwrap_or_else( PoisonError::into_inner );
		all.retain( |_ , ( since , _ )| now.duration_since( *since ) < DAY );
		let ( since , count ) = all.entry( link ).or_insert( ( now , 0 ) );
		if *count >= most {
			return Some( DAY.saturating_sub( now.duration_since( *since ) ) );
		}
		*count += 1;
		None
	}
}

impl People {
	/// Fails if a link does not work any more that a page or a lambda goes by.
	pub( crate ) fn check_visit( &self , reach: &Reach , link: Uuid ) -> Result<() , Failure> {
		let instance = self.instance( reach.instance ).ok_or_else( Failure::key_expired )?;
		match self.live_link( &instance , link ) {
			Ok( Some( _ ) ) => Ok( () ) ,
			Ok( None ) => Err( Failure::key_expired() ) ,
			Err( error ) => {
				log!( "[error] the link of a page: {error:#}" );
				Err( Failure::host_failed() )
			}
		}
	}

	/// Finds a link that works now: it has not ended, and whoever made it could make it again.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub( crate ) fn live_link( &self , instance: &Instance , id: Uuid ) -> Result<Option<store::Found>> {
		let now = trusted_now();
		let Some( found ) = instance.database.view( |tx| store::find( tx , instance , id , now ) )? else {
			return Ok( None );
		};
		// A link is an account of its own. It must never be somebody's.
		let is_good = !self.is_account( id )?
			&& self.is_account( found.by )?
			&& self.check_place( found.by ).is_ok()
			&& self.may_change( found.by )?
			&& self.may_open( &self.member_in( found.by )? , found.text.app )?;
		Ok( is_good.then_some( found ) )
	}
}

#[ cfg( test ) ]
mod tests {
	use super::*;

	#[ test ]
	fn calls_are_counted_for_a_day() {
		let ( counts , now ) = ( Counts::default() , Instant::now() );
		let ( one , other ) = ( Uuid::random() , Uuid::random() );
		assert_eq!( ( counts.take( one , 2 , now ) , counts.take( one , 2 , now ) ) , ( None , None ) );
		let later = now + Duration::from_secs( 60 );
		assert_eq!( counts.take( one , 2 , later ) , Some( DAY - Duration::from_secs( 60 ) ) );
		assert_eq!( counts.take( other , 2 , later ) , None );
		assert_eq!( counts.take( one , 2 , now + DAY ) , None );
	}

	#[ test ]
	fn a_link_does_only_what_it_is_for() {
		let visit = |kind , lambdas| Visit {
			link: Uuid::random() ,
			kind ,
			lambdas ,
			drop: None ,
			handshake: None ,
		};
		let ( view , send ) = ( visit( Kind::View , false ) , visit( Kind::Send , false ) );
		assert!( view.check( "docs.get" , false , false ).is_ok() );
		assert_eq!( view.check( "docs.set" , true , true ).unwrap_err().code , "read_only" );
		assert_eq!( view.check( "people.find" , false , true ).unwrap_err().code , "not_allowed" );
		assert!( view.check( "lambdas.call" , true , false ).is_err() );
		assert!( visit( Kind::View , true ).check( "lambdas.call" , true , false ).is_ok() );
		assert!( view.check( "secrets.get" , false , false ).is_err() );
		assert!( view.check( "secrets.get" , false , true ).is_ok() );
		assert!( send.check( "entries.add" , true , false ).is_ok() );
		assert!( send.check( "docs.get" , false , false ).is_err() );
	}
}
