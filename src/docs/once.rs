//! Changes that waited in a browser because the host was away. The browser cannot know whether the
//! host had one of them already when its answer got lost. So each has an ID of its own, which is
//! saved in the same transaction, and which nothing is saved with twice.
//!
//! The results of `retries` are no help for it: they are kept for a day, and a change can wait for
//! weeks.

use std::collections::HashSet;

use anyhow::{ Context as _ , Result };
use jiff::{ SignedDuration , Timestamp };

use super::Docs;
use crate::encryption::Uuid;
use crate::json::{ Json , Object };
use crate::keeping::trusted_now;
use crate::store::{ ONCE , ONCE_TIMES , Tx , WriteTx };
use crate::wire::{ Call , Caller , Failure , Input , as_failure };

/// How long an ID is known.
const KEPT_FOR: SignedDuration = SignedDuration::from_hours( 90 * 24 );

/// How many old ones go each time a new one is saved.
const GONE_AT_ONCE: usize = 10;

/// How many changes can come together.
const MOST_WAITED: usize = 50;

/// What a browser says of a change that may have been here before.
#[ derive( Clone , Copy , Debug ) ]
pub( super ) struct Once {
	id: Uuid ,
	/// How long ago it was sent first, if it was. It is no date, because the clock of a computer can
	/// be wrong by months.
	age: Option<SignedDuration> ,
}

impl Once {
	pub fn read( input: &Input ) -> Result<Option<Self> , Failure> {
		if input.value( "once" ).is_none() {
			return Ok( None );
		}
		let wrong = || {
			Failure::bad_input(
				"once" ,
				"once must have a UUID, and the seconds since it was sent in age." ,
			)
		};
		let sent = Input::from( input.object( "once" )?.clone() );
		let id = sent.text( "id" )?.parse().map_err( |_| wrong() )?;
		let age = sent
			.optional_number( "age" )?
			.map( |age| SignedDuration::from_secs( i64::try_from( age ).unwrap_or( i64::MAX ) ) );
		Ok( Some( Self { id , age } ) )
	}

	fn place( &self , account: Uuid ) -> Vec<u8> {
		[ account.as_bytes() , self.id.as_bytes() ].concat()
	}

	/// Fails if the change was saved before, or if nobody can tell any more.
	pub fn check( &self , tx: &Tx , account: Uuid ) -> Result<()> {
		if tx.get::<()>( ONCE , &self.place( account ) )?.is_some() {
			return Err( Failure::already_saved().into() );
		}
		if self.age.is_some_and( |age| age > KEPT_FOR ) {
			return Err( Failure::cannot_tell().into() );
		}
		Ok( () )
	}

	/// Notes that it is saved now.
	pub fn note( &self , tx: &WriteTx , account: Uuid ) -> Result<()> {
		let time = |at: Timestamp| at.as_millisecond().max( 0 ).to_be_bytes();
		let ( now , place ) = ( trusted_now() , self.place( account ) );
		tx.put( ONCE , &place , &() )?;
		tx.put( ONCE_TIMES , &[ &time( now )[ .. ] , &place ].concat() , &() )?;
		let oldest = time( now - KEPT_FOR );
		for ( old , () ) in tx.list::<()>( ONCE_TIMES , &[] , None , GONE_AT_ONCE )? {
			let ( at , place ) = old.split_at_checked( 8 ).context( "the time of a change" )?;
			if at >= &oldest[ .. ] {
				break;
			}
			tx.delete( ONCE , place )?;
			tx.delete( ONCE_TIMES , &old )?;
		}
		Ok( () )
	}
}

/// Has an account in another place know what was saved for one here, so that a change that waits in
/// a browser is not saved there once more.
pub( super ) fn carry( from: &Tx , to: &WriteTx , old: Uuid , new: Uuid ) -> Result<()> {
	for ( place , () ) in from.list::<()>( ONCE , old.as_bytes() , None , usize::MAX )? {
		to.put( ONCE , &[ new.as_bytes() , &place[ 16.. ] ].concat() , &() )?;
	}
	for ( place , () ) in from.all::<()>( ONCE_TIMES )? {
		if place.get( 8..24 ) == Some( old.as_bytes() ) {
			to.put( ONCE_TIMES , &[ &place[ ..8 ] , new.as_bytes() , &place[ 24.. ] ].concat() , &() )?;
		}
	}
	Ok( () )
}

/// The docs that a batch is about, as far as it says so.
fn docs_of( batch: &Object ) -> HashSet<( String , String )> {
	let Some( Json::List( changes ) ) = batch.get( "changes" ) else { return HashSet::new() };
	let doc_of = |change: &Json| {
		let Json::Object( change ) = change else { return None };
		let Some( Json::Object( input ) ) = change.get( "input" ) else { return None };
		let text = |name| match input.get( name ) {
			Some( Json::Text( text ) ) => Some( text.to_string() ) ,
			_ => None ,
		};
		Some( ( text( "collection" )? , text( "id" )? ) )
	};
	changes.iter().filter_map( doc_of ).collect()
}

impl Docs {
	/// Saves changes that waited, each as if it had come by itself. One that fails is in the way of
	/// no other one, apart from those of the same docs. They were made on top of it, and their
	/// revision could be right by chance, because of what somebody else saved.
	pub( super ) fn waited( &self , call: &Call , input: &Input ) -> Result<Json> {
		let Caller::Page( reach ) = &call.caller else {
			return Err( Failure::not_allowed( "Only a page can do that." ).into() );
		};
		let batches = input.list( "batches" )?;
		if batches.len() > MOST_WAITED {
			return Err( Failure::too_big( MOST_WAITED as u64 , batches.len() as u64 ).into() );
		}
		let clock = self.clock();
		let mut items = Vec::new();
		let mut failed = HashSet::new();
		for ( index , one ) in batches.iter().enumerate() {
			let Json::Object( fields ) = one else {
				return Err( Failure::bad_input( "batches" , "A batch must be an object." ).into() );
			};
			let mut fields = fields.clone();
			let part = Call::part_of( call , reach , &mut fields )?;
			let docs = docs_of( &fields );
			let done = if index > 0 && clock.is_over() {
				Err( Failure::timed_out().into() )
			} else if !failed.is_disjoint( &docs ) {
				Err( Failure::changed( None ).into() )
			} else {
				self.batch( &part , &Input::from( fields ) )
			};
			items.push( match done {
				Ok( done ) => done ,
				// Those before it are saved, and the browser finds out when it asks again.
				Err( error ) => {
					// Whatever it was, the browser has to hear of the others.
					let failure = as_failure( call.request_id , error );
					failed.extend( docs );
					let status = u64::from( failure.status );
					Json::object( [ ( "error" , failure.to_json() ) , ( "status" , status.into() ) ] )
				}
			});
		}
		Ok( Json::object( [ ( "items" , Json::List( items ) ) ] ) )
	}
}
