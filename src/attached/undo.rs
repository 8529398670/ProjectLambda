//! How the changes of a file are taken back. The host does that by itself, also for the files of
//! docs that it cannot open, because what it needs is sealed as it was.

use anyhow::Result;
use jiff::Timestamp;

use super::From;
use super::record::{ Gone , Record , find , mark , save };
use crate::actions::{ FileChange , Kept , Origin , Part , Recorder , Subject };
use crate::encryption::Uuid;
use crate::people::Instance;
use crate::store::WriteTx;
use crate::wire::Call;

/// Adds a change of a file to the action of a call.
pub( super ) fn note_change(
	tx: &WriteTx ,
	call: &Call ,
	from: &From<'_> ,
	id: Uuid ,
	change: FileChange ,
) -> Result<()> {
	record_change( tx , Origin::of( call , from.reach ) , &from.instance , id , change )
}

pub( super ) fn record_change(
	tx: &WriteTx ,
	origin: Origin ,
	instance: &Instance ,
	id: Uuid ,
	change: FileChange ,
) -> Result<()> {
	let Some( record ) = find( tx , id )? else { return Ok( () ) };
	let collection =
		instance.collections.all().into_iter().find( |one| one.id == record.collection );
	// A small copy can be made again, and is no step of anybody.
	if record.copy_of.is_some() || collection.is_none_or( |one| one.keep.is_throwaway ) {
		return Ok( () );
	}
	let now = Timestamp::from_second( Timestamp::now().as_second() )?;
	let mut recorder = Recorder::new( origin , now );
	recorder.add( tx , part_of( id , &record , now ) , &Kept::File( change ) )?;
	recorder.finish( tx )
}

fn part_of( id: Uuid , record: &Record , at: Timestamp ) -> Part {
	Part {
		collection: record.collection ,
		subject: Subject::File( id ) ,
		revision: 0 ,
		action: id ,
		at ,
		delete_at: ( None , None ) ,
		is_same: false ,
		is_back: false ,
		size: 0 ,
	}
}

/// Takes back changes of one file, of which the first is the last one that was made. It gives
/// the doc of the file, and whether something was left because it was changed since.
pub( crate ) fn take_back(
	tx: &WriteTx ,
	recorder: &mut Recorder ,
	( account , now ): ( Uuid , Timestamp ) ,
	id: Uuid ,
	changes: &[ FileChange ] ,
) -> Result<Option<( Uuid , bool )>> {
	let Some( mut record ) = find( tx , id )? else { return Ok( None ) };
	let was_there = record.gone.is_none();
	let ( mut is_there , mut info , mut is_clash ) = ( was_there , record.info.clone() , false );
	for change in changes {
		match change {
			FileChange::Added | FileChange::Restored => is_there = false ,
			FileChange::Deleted => is_there = true ,
			FileChange::Renamed { before , .. } if info == *before => {}
			FileChange::Renamed { before , after } if info == *after => info.clone_from( before ) ,
			FileChange::Renamed { .. } => is_clash = true ,
		}
	}
	let mut done = Vec::new();
	if is_there != was_there {
		let gone = ( !is_there ).then_some( Gone { at: now , by: account } );
		mark( tx , id , &record , gone )?;
		record.gone = gone;
		done.push( if is_there { FileChange::Restored } else { FileChange::Deleted } );
	}
	if is_there && info != record.info {
		let before = std::mem::replace( &mut record.info , info.clone() );
		save( tx , id , &record )?;
		done.push( FileChange::Renamed { before , after: info } );
	}
	for change in done {
		recorder.add( tx , part_of( id , &record , now ) , &Kept::File( change ) )?;
	}
	Ok( Some( ( record.doc , is_clash && is_there ) ) )
}
