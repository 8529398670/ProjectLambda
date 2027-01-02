//! Which lambdas failed several times in a row. A refusal of the lambda's own is no failure, and
//! neither is a call that somebody stopped.

use std::collections::HashMap;
use std::sync::{ Mutex , PoisonError };

use anyhow::Result;

use crate::encryption::Uuid;
use crate::people::People;
use crate::pieces::Piece;
use crate::store::{ FAILING , Tx };
use crate::wire::Failure;

/// After how many it is told.
const MANY: u32 = 3;

/// Counts them, by the lambda. Only one that has reached `MANY` goes to the disk, with the
/// version that failed.
#[ derive( Debug , Default ) ]
pub( super ) struct Failing( Mutex<HashMap<Uuid , u32>> );

impl Failing {
	/// Notes how a call ended.
	pub fn note( &self , people: &People , lambda: &Piece , failure: Option<&Failure> ) -> Result<()> {
		let is_failure = match failure {
			None => false ,
			// These say nothing about the lambda.
			Some( failure ) if failure.is_refusal() || failure.code == "cancelled" => {
				return Ok( () );
			}
			Some( _ ) => true ,
		};
		let ( was_known , is_many ) = {
			let mut counts = self.0.lock().unwrap_or_else( PoisonError::into_inner );
			let before = counts.get( &lambda.id ).copied();
			let count = if is_failure { before.unwrap_or( 0 ).saturating_add( 1 ) } else { 0 };
			counts.insert( lambda.id , count );
			// After a start nobody knows what is on the disk.
			( before == Some( 0 ) , count == MANY )
		};
		let database = people.database();
		// Another call can have ended between the count and this.
		let is_failing = || {
			let counts = self.0.lock().unwrap_or_else( PoisonError::into_inner );
			counts.get( &lambda.id ).is_some_and( |count| *count >= MANY )
		};
		if is_many {
			return database.update( |tx| {
				if !is_failing() {
					return Ok( () );
				}
				tx.replace( FAILING , lambda.id.as_bytes() , &lambda.version )
			});
		}
		if !is_failure && !was_known {
			let is_there =
				|tx: &Tx| Ok( tx.get::<Uuid>( FAILING , lambda.id.as_bytes() )?.is_some() );
			if database.view( is_there )? {
				database.update( |tx| {
					if is_failing() {
						Ok( () )
					} else {
						tx.delete( FAILING , lambda.id.as_bytes() )
					}
				})?;
			}
		}
		Ok( () )
	}
}

/// Says that an always-on lambda fails again and again, or that it works.
pub( super ) fn set( people: &People , lambda: &Piece , is_failing: bool ) -> Result<()> {
	let place = lambda.id.as_bytes();
	let database = people.database();
	if is_failing {
		return database.update( |tx| tx.replace( FAILING , place , &lambda.version ) );
	}
	let is_there = database.view( |tx| Ok( tx.get::<Uuid>( FAILING , place )?.is_some() ) )?;
	if is_there { database.update( |tx| tx.delete( FAILING , place ) ) } else { Ok( () ) }
}

/// The lambdas that failed so often and have not worked since, with the version that did.
///
/// # Errors
///
/// Those of the disk.
pub fn failing( tx: &Tx ) -> Result<Vec<( Uuid , Uuid )>> {
	let found = tx.all::<Uuid>( FAILING )?;
	found.into_iter().map( |( place , version )| Ok( ( Uuid::from_slice( &place )? , version ) ) ).collect()
}
