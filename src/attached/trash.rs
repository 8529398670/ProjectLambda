//! Files that were deleted by themselves, until they are deleted for good. Those of a deleted doc
//! are not here, because they come and go with it.

use std::sync::Arc;
use std::time::{ Duration , Instant };

use anyhow::{ Context as _ , Result };
use jiff::Timestamp;

use super::record::{ Record , find , mark , remove , unlink };
use super::undo::note_change;
use super::{ Attached , From , LONGEST_WAIT , STEP , check_free , read_id };
use crate::actions::FileChange;
use crate::backup::early;
use crate::collections::Collection;
use crate::docs::{ Due , Holder , collection , read_cursor , show_gone , write_cursor };
use crate::encryption::Uuid;
use crate::json::Json;
use crate::keeping::after;
use crate::people::Instance;
use crate::room::Asker;
use crate::store::{ TO_DELETE , Tx , WriteTx };
use crate::wire::{ Access , Call , Failure , Input };

/// How many files go in one step. Others can save in between.
const AT_ONCE: usize = 100;

/// How long one step of the host takes at most, as others wait for it. It does one file at least.
pub( super ) const LONGEST_STEP: Duration = Duration::from_millis( 250 );

/// How long one call deletes for good, as others wait for it.
const LONGEST_PURGE: Duration = Duration::from_millis( 500 );

/// Leaves out what this caller cannot open.
fn if_open<T>( found: Result<T> ) -> Result<Option<T>> {
	match found {
		Ok( found ) => Ok( Some( found ) ) ,
		Err( error ) if error.is::<Failure>() => Ok( None ) ,
		Err( error ) => Err( error ) ,
	}
}

fn find_gone( tx: &Tx , from: &From<'_> , id: Uuid , want: Access ) -> Result<( Holder , Record )> {
	let record = find( tx , id )?.filter( |one| one.gone.is_some() && one.copy_of.is_none() );
	let record = record.ok_or_else( Failure::no_file )?;
	let place = ( record.collection , record.doc );
	let holder = Holder::of( tx , &from.instance , from.reach , place , want )?;
	Ok( ( holder.ok_or_else( Failure::no_file )? , record ) )
}

/// Remembers a file that is deleted for good while it could still come back. Its small copies go
/// with it.
fn note_early( tx: &WriteTx , collection: &Collection , id: Uuid , record: &Record ) -> Result<()> {
	match record.gone {
		Some( gone ) if !collection.keep.is_throwaway => {
			let until = after( gone.at , collection.keep.in_trash() );
			early::note( tx , early::Kind::File , collection.id , id , until )
		}
		_ => Ok( () ) ,
	}
}

impl Attached {
	/// Gives the deleted files of a collection, the last deleted first.
	pub( super ) fn trash( self: &Arc<Self> , call: &mut Call , input: &Input ) -> Result<Json> {
		let from = self.from( call )?;
		let collection = collection( from.reach , &from.instance , input , Access::Read )?;
		let prefix = Due::File.prefix( collection.id );
		let mut before = read_cursor( input , &prefix )?;
		from.instance.database.view( |tx| {
			let mut items = Vec::new();
			loop {
				let found = tx.places_back( TO_DELETE , &prefix , before.as_deref() , STEP )?;
				let is_end = found.len() < STEP;
				for place in found {
					let id = Uuid::from_slice( &place[ prefix.len() + 8.. ] )?;
					before = Some( place );
					let look = || {
						let ( holder , record ) = find_gone( tx , &from , id , Access::Read )?;
						let files = Self::keys_to_show( tx , &from , &holder )?;
						let shown =
							self.show( tx , &from , &holder , files.as_ref() , ( id , &record ) )?;
						let gone = record.gone.context( "it is in the trash" )?;
						Ok( ( shown , gone , holder.may_erase( tx , from.reach.account )? ) )
					};
					if let Some( ( Json::Object( mut shown ) , gone , may_erase ) ) = if_open( look() )?
					{
						let until = after( gone.at , collection.keep.in_trash() );
						let mut deleted = show_gone( gone.at , Some( gone.by ) , until );
						if let Json::Object( deleted ) = &mut deleted
							&& !may_erase
						{
							deleted.insert( "can_purge".to_owned() , false.into() );
						}
						shown.insert( "deleted".to_owned() , deleted );
						let shown = Json::Object( shown );
						call.hold( &shown , shown.texts() as u64 )?;
						items.push( shown );
					}
				}
				if is_end || items.len() >= STEP {
					let next = before.filter( |_| !is_end );
					let next =
						next.map( |place| write_cursor( &place , &prefix ) ).unwrap_or_default();
					return Ok( Json::object( [
						( "items" , Json::List( items ) ) ,
						( "next" , next.into() ) ,
					]));
				}
			}
		})
	}

	/// Brings a file back, with its small copies.
	pub( super ) fn restore( self: &Arc<Self> , call: &mut Call , input: &Input ) -> Result<Json> {
		let ( from , id ) = ( self.from( call )? , read_id( input , "file" )? );
		let work = |tx: &WriteTx| {
			let ( holder , record ) = find_gone( tx , &from , id , Access::Write )?;
			check_free( tx , call , input , holder.doc )?;
			mark( tx , id , &record , None )?;
			note_change( tx , call , &from , id , FileChange::Restored )
		};
		let answer = |(): &()| Json::object( [ ( "id" , id.into() ) ] );
		self.change( call , &from , work , answer ).map( |( () , json )| json )
	}

	/// Deletes files of the trash for good, one or all of a collection.
	pub( super ) fn purge( self: &Arc<Self> , call: &mut Call , input: &Input ) -> Result<Json> {
		let from = self.from( call )?;
		let is_all = input.flag( "all" )?;
		if is_all && input.value( "file" ).is_some() {
			return Err( Failure::bad_input( "file" , "Send either file or all." ).into() );
		}
		// There can be many of others in it. Nobody waits while this looks for its own.
		let mut own = Vec::new();
		if is_all {
			let collection = collection( from.reach , &from.instance , input , Access::Write )?;
			from.instance.database.view( |tx| {
				for id in Due::File.until( tx , collection.id , Timestamp::MAX , usize::MAX )? {
					if let Some( ( holder , _ ) ) =
						if_open( find_gone( tx , &from , id , Access::Write ) )?
						&& holder.may_erase( tx , from.reach.account )?
					{
						own.push( id );
					}
				}
				Ok( () )
			})?;
		}
		let work = |tx: &WriteTx| {
			if !is_all {
				let id = read_id( input , "file" )?;
				let ( holder , record ) = find_gone( tx , &from , id , Access::Write )?;
				holder.check_erase( tx , from.reach.account )?;
				note_early( tx , &holder.collection , id , &record )?;
				return Ok( ( remove( tx , id , &record )? , 1_u64 , false ) );
			}
			let collection = collection( from.reach , &from.instance , input , Access::Write )?;
			let ( mut gone , mut count , start ) = ( Vec::new() , 0 , Instant::now() );
			for id in own {
				if let Some( ( holder , record ) ) =
					if_open( find_gone( tx , &from , id , Access::Write ) )?
					&& holder.may_erase( tx , from.reach.account )?
				{
					// The rest goes with the next call.
					if count > 0 && start.elapsed() > LONGEST_PURGE {
						return Ok( ( gone , count , true ) );
					}
					note_early( tx , &collection , id , &record )?;
					gone.extend( remove( tx , id , &record )? );
					count += 1;
				}
			}
			Ok( ( gone , count , false ) )
		};
		let answer = |( _ , count , more ): &( Vec<Uuid> , u64 , bool )| {
			let more = more.then( || ( "more" , true.into() ) );
			Json::object( [ ( "purged" , ( *count ).into() ) ].into_iter().chain( more ) )
		};
		let ( ( gone , .. ) , answer ) = self.change( call , &from , work , answer )?;
		unlink( &self.settings.data_dir , from.instance.id , &gone );
		Ok( answer )
	}

	/// Deletes for good what was deleted until `end`, whoever's it is.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub( crate ) fn empty_trash(
		&self ,
		instance: &Instance ,
		collection: &Collection ,
		end: Timestamp ,
	) -> Result<()> {
		self.empty_until( instance , collection , || Some( end ) )
	}

	/// The same until `end`, which is asked for again at each step. It stops where there is none.
	pub( crate ) fn empty_until(
		&self ,
		instance: &Instance ,
		collection: &Collection ,
		end: impl Fn() -> Option<Timestamp> ,
	) -> Result<()> {
		loop {
			let turn = instance.database.turn( Asker::HOST , LONGEST_WAIT );
			let _turn = turn.ok_or_else( Failure::no_room )?;
			let ( gone , is_end ) = instance.database.update( |tx| {
				let Some( end ) = end() else { return Ok( ( Vec::new() , true ) ) };
				let files = Due::File.until( tx , collection.id , end , AT_ONCE )?;
				let ( mut gone , start ) = ( Vec::new() , Instant::now() );
				for ( count , id ) in files.iter().enumerate() {
					if count > 0 && start.elapsed() > LONGEST_STEP {
						return Ok( ( gone , false ) );
					}
					let record =
						find( tx , *id )?.context( "the trash has a file that is not there" )?;
					note_early( tx , collection , *id , &record )?;
					gone.extend( remove( tx , *id , &record )? );
				}
				Ok( ( gone , files.len() < AT_ONCE ) )
			})?;
			unlink( &self.settings.data_dir , instance.id , &gone );
			if is_end {
				return Ok( () );
			}
		}
	}
}
