//! Announcements: lines of text that the owner has for everybody or for some instances, and an
//! instance admin for their own. Planned maintenance is announced the same way.

use std::collections::BTreeSet;

use anyhow::Result;
use jiff::{ SignedDuration , Timestamp };
use serde::{ Deserialize , Serialize };

use super::maintenance::{ Maintenance , read_time };
use super::roles::Role;
use super::{ People , read_person };
use crate::encryption::{ Uuid , hash_text };
use crate::json::Json;
use crate::owner::read_id;
use crate::store::{ NOTES , NOTES_CLOSED , Tx };
use crate::wire::{ Call , Failure , Input };

/// How long a text can be, in characters.
const LONGEST: usize = 500;
/// How many there can be that the owner made, and how many of one instance.
const MOST_OF_HOST: usize = 50;
const MOST_OF_INSTANCE: usize = 20;
/// How long before maintenance everybody is told once more.
const SOON: SignedDuration = SignedDuration::from_mins( 15 );
/// How long one stays on the list after its end.
const KEPT: SignedDuration = SignedDuration::from_hours( 30 * 24 );

#[ derive( Clone , Debug , Serialize , Deserialize ) ]
pub( crate ) struct Note {
	pub text: String ,
	pub starts: Timestamp ,
	#[ serde( default , skip_serializing_if = "Option::is_none" ) ]
	pub ends: Option<Timestamp> ,
	/// The instance whose admins made it. Without one it is the owner's.
	#[ serde( default , skip_serializing_if = "Option::is_none" ) ]
	pub of: Option<Uuid> ,
	/// The instances that see one of the owner. Without any it is for everybody.
	#[ serde( default , skip_serializing_if = "Option::is_none" ) ]
	pub only: Option<BTreeSet<Uuid>> ,
	/// Whether it also goes out as a notification, and whether it has.
	#[ serde( default ) ]
	pub tells: bool ,
	#[ serde( default ) ]
	pub was_told: bool ,
}

impl Note {
	fn is_shown( &self , now: Timestamp ) -> bool {
		self.starts <= now && self.ends.is_none_or( |ends| now < ends )
	}

	pub( crate ) fn is_for( &self , instance: Uuid ) -> bool {
		match ( &self.of , &self.only ) {
			( Some( of ) , _ ) => *of == instance ,
			( None , Some( only ) ) => only.contains( &instance ) ,
			( None , None ) => true ,
		}
	}

	/// Another text is another announcement for whoever closed it.
	fn mark( &self ) -> String {
		hash_text( &self.text )
	}
}

impl Maintenance {
	/// How far it is, as everybody is told.
	fn stage( &self , now: Timestamp ) -> &'static str {
		if self.is_on( now ) {
			"on"
		} else if self.starts.duration_since( now ) <= SOON {
			"soon"
		} else {
			"planned"
		}
	}

	fn mark( &self , now: Timestamp ) -> String {
		let Self { starts , ends , mode , .. } = self;
		hash_text( &format!( "{starts} {ends} {} {}" , mode.as_str() , self.stage( now ) ) )
	}
}

fn place_of( person: Uuid , note: Uuid ) -> Vec<u8> {
	[ person.0 , note.0 ].concat()
}

fn all_notes( tx: &Tx ) -> Result<Vec<( Uuid , Note )>> {
	let all = tx.all::<Note>( NOTES )?.into_iter();
	let mut all = all
		.map( |( place , note )| Ok( ( Uuid::from_slice( &place )? , note ) ) )
		.collect::<Result<Vec<_>>>()?;
	all.sort_by_key( |( id , note )| ( note.starts , *id ) );
	Ok( all )
}

impl People {
	/// What the shell shows at the top for somebody: the announcements and the maintenance, without
	/// those that they closed.
	pub( crate ) fn notes_for( &self , person: Uuid ) -> Result<[ ( &'static str , Json ); 2 ]> {
		let now = ( self.now )();
		let accounts = self.accounts_of( person )?;
		self.database.view( |tx| {
			let has_closed = |id: Uuid , mark: &str| {
				let closed: Option<String> = tx.get( NOTES_CLOSED , &place_of( person , id ) )?;
				anyhow::Ok( closed.as_deref() == Some( mark ) )
			};
			let mut shown = Vec::new();
			for ( id , note ) in all_notes( tx )? {
				let is_theirs = note.of.is_none() && note.only.is_none()
					|| accounts.iter().any( |account| note.is_for( account.instance ) );
				let mark = note.mark();
				if !is_theirs || !note.is_shown( now ) || has_closed( id , &mark )? {
					continue;
				}
				let of = note.of.and_then( |of| self.instance( of ) ).map( |of| of.name() );
				shown.push( Json::object( [
					( "id" , id.into() ) ,
					( "text" , note.text.into() ) ,
					( "instance" , of.into() ) ,
					( "mark" , mark.into() ) ,
				]));
			}
			let maintenance = match self.maintenance() {
				None => Json::Null ,
				Some( found ) => {
					let mark = found.mark( now );
					let is_closed = has_closed( found.id , &mark )?;
					let Json::Object( mut fields ) = found.to_json() else {
						return Ok( [ ( "notes" , Json::Null ) , ( "maintenance" , Json::Null ) ] );
					};
					fields.insert( "stage".to_owned() , found.stage( now ).into() );
					fields.insert( "mark".to_owned() , mark.into() );
					fields.insert( "is_closed".to_owned() , is_closed.into() );
					// Whether nothing is different for them meanwhile.
					let passes = read_person( tx , person )?.owner;
					fields.insert( "passes".to_owned() , passes.into() );
					Json::Object( fields )
				}
			};
			Ok( [ ( "notes" , Json::List( shown ) ) , ( "maintenance" , maintenance ) ] )
		})
	}

	/// What everybody is shown now, to see when that is something else.
	pub( crate ) fn shown_notes( &self ) -> Result<BTreeSet<String>> {
		let now = ( self.now )();
		let all = self.database.view( all_notes )?.into_iter();
		let all = all.filter( |( _ , note )| note.is_shown( now ) );
		let all = all.map( |( id , note )| format!( "{id} {} {:?}" , note.mark() , note.only ) );
		Ok( all.chain( self.maintenance().map( |found| found.mark( now ) ) ).collect() )
	}

	/// Those that have to go out as notifications now. Each is given once.
	pub( crate ) fn notes_to_tell( &self ) -> Result<Vec<( Uuid , Note )>> {
		let now = ( self.now )();
		let is_due = |note: &Note| note.tells && !note.was_told && note.is_shown( now );
		if !self.database.view( all_notes )?.iter().any( |( _ , note )| is_due( note ) ) {
			return Ok( Vec::new() );
		}
		self.database.update( |tx| {
			let mut all = all_notes( tx )?;
			all.retain( |( _ , note )| is_due( note ) );
			for ( id , note ) in &mut all {
				note.was_told = true;
				tx.put( NOTES , &id.0 , note )?;
			}
			Ok( all )
		})
	}

	/// Forgets those that ended long ago, and who closed those that are gone.
	pub( crate ) fn clean_notes( &self ) -> Result<()> {
		let now = ( self.now )();
		let planned = self.maintenance().map( |found| found.id );
		self.database.update( |tx| {
			let mut there: BTreeSet<_> = planned.into_iter().collect();
			for ( id , note ) in all_notes( tx )? {
				let is_old = note.ends.is_some_and( |ends| now.duration_since( ends ) > KEPT );
				let is_gone = note.of.is_some_and( |of| self.instance( of ).is_none() );
				if is_old || is_gone {
					tx.delete( NOTES , &id.0 )?;
				} else {
					there.insert( id );
				}
			}
			for place in tx.places( NOTES_CLOSED , &[] , None , usize::MAX )? {
				let id = Uuid::from_slice( place.get( 16.. ).unwrap_or_default() )?;
				if !there.contains( &id ) {
					tx.delete( NOTES_CLOSED , &place )?;
				}
			}
			Ok( () )
		})
	}

	/// The instance whose announcements it is about, or none for those of the owner.
	fn notes_of( &self , call: &Call , input: &Input ) -> Result<Option<Uuid>> {
		if input.value( "instance" ).is_none_or( |value| *value == Json::Null ) {
			self.check_owner( call )?;
			return Ok( None );
		}
		let wrong = |_| Failure::bad_input( "instance" , "instance must be a UUID in lowercase." );
		let id = input.text( "instance" )?.parse().map_err( wrong )?;
		self.check_rank( call , id , Role::InstanceAdmin )?;
		Ok( Some( id ) )
	}

	pub( super ) fn list_notes( &self , call: &Call , input: &Input ) -> Result<Json> {
		let ( of , now ) = ( self.notes_of( call , input )? , ( self.now )() );
		let mut all = self.database.view( all_notes )?;
		all.retain( |( _ , note )| note.of == of );
		let items = all.into_iter().map( |( id , note )| {
			let only = note.only.clone();
			let only = only.map( |only| Json::List( only.into_iter().map( Json::from ).collect() ) );
			Json::object( [
				( "id" , id.into() ) ,
				( "is_shown" , note.is_shown( now ).into() ) ,
				( "text" , note.text.into() ) ,
				( "starts" , note.starts.into() ) ,
				( "ends" , note.ends.into() ) ,
				( "only" , only.into() ) ,
				( "tells" , note.tells.into() ) ,
			])
		});
		let mut fields = vec![ ( "items" , Json::List( items.collect() ) ) ];
		if of.is_none() {
			fields.push( ( "maintenance" , self.maintenance().map( Maintenance::to_json ).into() ) );
		}
		Ok( Json::object( fields ) )
	}

	/// Makes one, or changes the one with this ID.
	pub( super ) fn save_note( &self , call: &Call , input: &Input ) -> Result<Json> {
		let ( of , now ) = ( self.notes_of( call , input )? , ( self.now )() );
		let id = read_id( input )?;
		let text = input.text( "text" )?.split_whitespace().collect::<Vec<_>>().join( " " );
		if text.is_empty() || text.chars().count() > LONGEST || text.chars().any( char::is_control )
		{
			let message = format!( "Write a text of at most {LONGEST} characters." );
			return Err( Failure::bad_input( "text" , &message ).into() );
		}
		let starts = read_time( input , "starts" )?;
		let ends = read_time( input , "ends" )?;
		if ends.is_some_and( |ends| ends <= starts.unwrap_or( now ) || ends <= now ) {
			return Err( Failure::bad_input( "ends" , "It has to end after it starts." ).into() );
		}
		let only = self.read_only( input , of )?;
		let tells = input.flag( "tells" )?;
		self.database.update( |tx| {
			let all = all_notes( tx )?;
			let old = all.iter().find( |( other , _ )| *other == id ).map( |( _ , note )| note );
			if old.is_some_and( |old| old.of != of ) {
				return Err( Failure::not_found( "There is no such announcement." ).into() );
			}
			let most = if of.is_some() { MOST_OF_INSTANCE } else { MOST_OF_HOST };
			if old.is_none() && all.iter().filter( |( _ , note )| note.of == of ).count() >= most {
				let message = format!( "There can be {most} announcements. Remove one first." );
				return Err( Failure::not_possible( &message ).into() );
			}
			let starts = starts.or_else( || old.map( |old| old.starts ) ).unwrap_or( now );
			// Another text is news again.
			let was_told = old.is_some_and( |old| old.was_told && old.text == text );
			tx.replace( NOTES , &id.0 , &Note { text , starts , ends , of , only , tells , was_told } )
		})?;
		Ok( Json::Null )
	}

	fn read_only( &self , input: &Input , of: Option<Uuid> ) -> Result<Option<BTreeSet<Uuid>>> {
		let wrong = || Failure::bad_input( "only" , "only must be a list of instances." );
		let list = match input.value( "only" ) {
			None | Some( Json::Null ) => return Ok( None ) ,
			Some( Json::List( list ) ) if of.is_none() && !list.is_empty() => list ,
			Some( _ ) => return Err( wrong().into() ) ,
		};
		let mut only = BTreeSet::new();
		for one in list {
			let Json::Text( id ) = one else { return Err( wrong().into() ) };
			let id: Uuid = id.parse().map_err( |_| wrong() )?;
			self.instance( id ).ok_or_else( wrong )?;
			only.insert( id );
		}
		Ok( Some( only ) )
	}

	pub( super ) fn remove_note( &self , call: &Call , input: &Input ) -> Result<Json> {
		let ( of , id ) = ( self.notes_of( call , input )? , read_id( input )? );
		self.database.update( |tx| {
			if tx.get::<Note>( NOTES , &id.0 )?.is_some_and( |note| note.of == of ) {
				tx.delete( NOTES , &id.0 )?;
			}
			Ok( () )
		})?;
		Ok( Json::Null )
	}

	/// Closes one for a person, on all their devices.
	pub( super ) fn close_note( &self , call: &Call , input: &Input ) -> Result<Json> {
		let ( person , id ) = ( call.signed_in()?.person , read_id( input )? );
		let now = ( self.now )();
		let mark = input.text( "mark" )?;
		self.database.update( |tx| {
			let known = match tx.get::<Note>( NOTES , &id.0 )? {
				Some( note ) => Some( note.mark() ) ,
				None => self.maintenance().filter( |one| one.id == id ).map( |one| one.mark( now ) ) ,
			};
			// One that is another by now is shown again, and nothing that is not there is saved.
			if known.as_deref() == Some( mark ) {
				tx.replace( NOTES_CLOSED , &place_of( person , id ) , &mark )?;
			}
			Ok( () )
		})?;
		Ok( Json::Null )
	}
}
