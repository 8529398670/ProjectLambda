//! How a change of a schedule is taken back: it is put back as it was. Runs that already happened
//! stay.

use anyhow::Result;
use jiff::Timestamp;
use serde::{ Deserialize , Serialize };

use super::record::{ self , Schedule };
use crate::actions::{ Kept , Origin , Part , Recorder };
use crate::encryption::Uuid;
use crate::store::WriteTx;

/// Whether changes are steps that can be taken back. The version before this one cannot read them, so
/// that they are written from the next one on, or going back a version would end the history.
const ARE_STEPS: bool = cfg!( test );

/// What a schedule was before a change and after it, if it was there.
#[ derive( Clone , Debug , Serialize , Deserialize ) ]
pub struct Changed {
	before: Option<Schedule> ,
	after: Option<Schedule> ,
}

impl Changed {
	pub fn name( &self ) -> &str {
		let one = self.after.as_ref().or( self.before.as_ref() );
		one.map_or( "" , Schedule::shown_name )
	}
}

fn add(
	tx: &WriteTx ,
	recorder: &mut Recorder ,
	( id , now ): ( Uuid , Timestamp ) ,
	before: Option<&Schedule> ,
	after: Option<&Schedule> ,
) -> Result<()> {
	let change = Changed { before: before.cloned() , after: after.cloned() };
	recorder.add( tx , Part::of_schedule( id , id , now ) , &Kept::Schedule( Box::new( change ) ) )
}

/// Saves a change that somebody made in a page. Without an origin nobody can take it back.
pub( super ) fn change(
	tx: &WriteTx ,
	origin: Option<Origin> ,
	id: Uuid ,
	before: Option<&Schedule> ,
	after: Option<&Schedule> ,
) -> Result<()> {
	record::put( tx , id , before , after )?;
	let Some( origin ) = origin.filter( |_| ARE_STEPS ) else { return Ok( () ) };
	let now = Timestamp::from_second( Timestamp::now().as_second() )?;
	let mut recorder = Recorder::new( origin , now );
	add( tx , &mut recorder , ( id , now ) , before , after )?;
	recorder.finish( tx )
}

/// Takes back changes of one schedule, of which the first is the last one that was made. If somebody
/// changed it since, it stays as it is, and this gives its name.
pub( crate ) fn take_back(
	tx: &WriteTx ,
	recorder: &mut Recorder ,
	( account , now ): ( Uuid , Timestamp ) ,
	id: Uuid ,
	changes: &[ &Changed ] ,
) -> Result<Option<String>> {
	let ( Some( newest ) , Some( oldest ) ) = ( changes.first() , changes.last() ) else {
		return Ok( None );
	};
	let there = record::find( tx , account , id )?;
	let is_same = match ( &there , &newest.after ) {
		( None , None ) => true ,
		( Some( there ) , Some( after ) ) => there.is_as( after ) && there.paused == after.paused ,
		// One for a single time is gone after its run.
		( None , Some( _ ) ) => oldest.before.is_none() ,
		( Some( _ ) , None ) => false ,
	};
	if !is_same {
		return Ok( Some( newest.name().to_owned() ) );
	}
	let mut back = oldest.before.clone();
	if let Some( back ) = &mut back {
		if let Some( there ) = &there {
			( back.job , back.ran , back.skipped ) = ( there.job , there.ran , there.skipped );
			if back.when == there.when {
				( back.position , back.looked ) = ( there.position.clone() , there.looked );
				back.entries = there.entries;
			}
		}
		back.next = back.next_after( now );
	}
	// A time that is over by now does not come again.
	let back = back.filter( |back| back.is_trigger() || back.next.is_some() );
	record::put( tx , id , there.as_ref() , back.as_ref() )?;
	add( tx , recorder , ( id , now ) , there.as_ref() , back.as_ref() )?;
	Ok( None )
}
