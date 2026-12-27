//! Docs as they were right after an action. The state of now goes back through every change that
//! came since, so nothing else has to be kept for it.

use std::collections::HashMap;

use anyhow::{ Context as _ , Result , ensure };

use super::fields::pick;
use super::paths::Path;
use super::permits::Permits;
use super::query::each_doc;
use super::read::{ describe , size_of };
use super::reader::Reader;
use super::sealed::show_note;
use super::trash::last_state;
use super::{ Docs , Meta , collection , doc_place , find , knows , rights };
use crate::actions::{ self , Change , Kept , Moment , Note , Numbered , take_back };
use crate::collections::Collection;
use crate::encryption::{ NotUuid , Uuid };
use crate::json::{ Json , Object , write_object };
use crate::lists::Sight;
use crate::people::Instance;
use crate::room::Held;
use crate::store::Tx;
use crate::wire::{ Access , Call , Failure , Input , Kind , Reach };

/// The moment that a page asks for with `at`. Everyone else sees only what is there now.
pub( crate ) fn moment_of( tx: &Tx , call: &Call , input: &Input ) -> Result<Option<Moment>> {
	if call.caller.kind() != Kind::Page || input.value( "at" ).is_none() {
		return Ok( None );
	}
	find_moment( tx , call.reach()? , input , "at" ).map( Some )
}

pub( super ) fn find_moment( tx: &Tx , reach: &Reach , input: &Input , name: &str ) -> Result<Moment> {
	let wrong = |_: NotUuid| Failure::bad_input( name , "That is not the ID of an action." );
	let id: Uuid = input.text( name )?.parse().map_err( wrong )?;
	let action = actions::find( tx , id )?;
	// Any of the app will do, whoever did it. What somebody may see of that moment is up to each doc.
	let is_here = action.is_some_and( |one| one.app == reach.app );
	let moment = if is_here { Moment::after( tx , id )? } else { None };
	Ok( moment.ok_or_else( Failure::not_kept )? )
}

/// Fails if the host has not kept everything that changed in a collection since.
pub( super ) fn check_known( tx: &Tx , collection: &Collection , moment: &Moment ) -> Result<()> {
	if collection.keep.is_throwaway || moment.is_known( tx , collection.id )? {
		Ok( () )
	} else {
		Err( Failure::not_kept().into() )
	}
}

/// The changes that a note says, the last one first, as far as they came after a moment. One that
/// brought a doc back whose time was over is none if the doc was still there then.
pub( super ) fn changes_since(
	one: &Numbered ,
	note: &str ,
	moment: Option<&Moment> ,
) -> Result<Vec<Change>> {
	let mut changes = Note::read( note.as_bytes() )?.changes;
	let ended_at = one.part.before.and_then( |before| before.ended_at );
	if moment.is_some_and( |moment| ended_at.is_some_and( |at| at > moment.at ) ) {
		changes.retain( |change| *change != Change::Restored );
	}
	changes.reverse();
	Ok( changes )
}

/// Whether the state of a doc is known that it had before all that changed since, and the account
/// could see that one. While only its owner had it, nobody else could.
fn is_seen(
	sight: &Sight ,
	meta: &Meta ,
	since: &[ ( Uuid , Numbered ) ] ,
	moment: &Moment ,
) -> Result<bool> {
	let Some( ( _ , oldest ) ) = since.last() else {
		return Ok( meta.changed_at <= moment.at );
	};
	let Some( before ) = oldest.part.before else { return Ok( true ) };
	Ok( before.changed_at <= moment.at
		&& match before.list {
			None => before.by == Some( sight.account ) || meta.owner == sight.account ,
			Some( list ) => sight.of( meta.owner , Some( list ) , meta.sealed.is_some() )?.is_some() ,
		} )
}

/// Whether an account can open a sealed note. Without a list it is for whoever made the change.
pub( super ) fn opens( sight: &Sight , by: Uuid , note: &actions::SealedNote ) -> Result<bool> {
	Ok( match &note.list {
		None => by == sight.account ,
		Some( ( under , _ ) ) => sight.of( by , Some( under.list ) , true )?.is_some() ,
	} )
}

/// Reads the docs of one collection as they were.
pub( super ) struct Past<'a> {
	reader: Reader<'a> ,
	instance: &'a Instance ,
	collection: &'a Collection ,
	sight: Sight<'a> ,
	moment: Moment ,
}

type State = ( Meta , Object , Held );

impl<'a> Past<'a> {
	/// There is none if the call does not ask for a moment.
	pub fn read(
		tx: &'a Tx ,
		instance: &'a Instance ,
		collection: &'a Collection ,
		call: &'a Call ,
		input: &Input ,
	) -> Result<Option<Self>> {
		let Some( moment ) = moment_of( tx , call , input )? else { return Ok( None ) };
		Self::new( tx , instance , collection , call , moment ).map( Some )
	}

	pub fn new(
		tx: &'a Tx ,
		instance: &'a Instance ,
		collection: &'a Collection ,
		call: &'a Call ,
		moment: Moment ,
	) -> Result<Self> {
		check_known( tx , collection , &moment )?;
		let reader = Reader::new( tx , instance , collection , call );
		let sight = Sight::new( tx , call.reach()?.account );
		Ok( Self { reader , instance , collection , sight , moment } )
	}

	/// What a doc was, if it was there and is one of this account.
	pub fn state( &self , doc: Uuid , meta: &Meta ) -> Result<Option<State>> {
		if meta.is_gone_for_good() || !knows( &self.sight , meta )? {
			return Ok( None );
		}
		let ( tx , id ) = ( self.reader.tx , self.collection.id );
		if self.collection.keep.is_throwaway {
			if meta.gone.is_some() || meta.is_over( &self.collection.keep ) {
				return Ok( None );
			}
			let body = tx.body( &doc_place( id , doc ) )?.context( "a doc has no body" )?;
			return self.open( doc , meta.clone() , &body ).map( Some );
		}
		let since = self.moment.since( tx , id , doc )?;
		// It was made later.
		if since.last().is_some_and( |( _ , one )| one.part.revision == 1 )
			|| !is_seen( &self.sight , meta , &since , &self.moment )?
		{
			return Ok( None );
		}
		let ( was , body ) = last_state( tx , id , doc , meta )?;
		let was_there =
			meta.gone.is_none_or( |gone| gone.by.is_none() && gone.at > self.moment.at );
		if since.is_empty() && !was_there {
			return Ok( None );
		}
		let ( mut was , mut data , held ) = self.open( doc , was , &body )?;
		was.gone = None;
		if let Some( ( _ , oldest ) ) = since.last() {
			let mut changes = Vec::new();
			for ( action , one ) in &since {
				let Kept::Open( note ) = actions::note( tx , *action , one.number )? else {
					return Err( Failure::end_to_end().into() );
				};
				changes.extend( changes_since( one , &note , Some( &self.moment ) )? );
			}
			let outcome = take_back( &changes , was_there , &data );
			ensure!(
				outcome.clashes.is_empty() ,
				"the notes of a doc are not about what is in it"
			);
			if !outcome.is_there {
				return Ok( None );
			}
			data = outcome.data;
			let before = oldest.part.before.context( "a change has nothing before it" )?;
			was.revision = oldest.part.revision - 1;
			( was.changed_at , was.delete_at ) = ( before.changed_at , oldest.part.delete_at.0 );
			was.by = before.by.unwrap_or( was.by );
		}
		let is_over = was.ends_at( &self.collection.keep ).is_some_and( |end| end <= self.moment.at );
		Ok( ( !is_over ).then_some( ( was , data , held ) ) )
	}

	fn open( &self , doc: Uuid , meta: Meta , body: &[ u8 ] ) -> Result<State> {
		// The shell works that out.
		if meta.sealed.is_some() {
			return Err( Failure::end_to_end().into() );
		}
		let ( data , held ) = self.reader.data_of( doc , &meta , body )?.context( "a doc is closed" )?;
		Ok( ( meta , data , held ) )
	}

	pub fn show( &self , doc: Uuid , meta: &Meta , chosen: Option<&[ Path ]> ) -> Result<Option<Json>> {
		let state = self.state( doc , meta )?;
		// Under a list, what they can do with it now.
		let own = if meta.list.is_some() { rights( &self.sight , meta )? } else { None };
		Ok( state.map( |( meta , data , _held )| {
			let data = chosen.map_or_else( || data.clone() , |chosen| pick( &data , chosen ) );
			let mut shown = describe( &meta , doc , false );
			shown.extend( own.map( |own| ( "can".to_owned() , own.can.as_str().into() ) ) );
			shown.insert( "data".to_owned() , Json::Object( data ) );
			Json::Object( shown )
		} ) )
	}

	/// The docs that had these IDs. Another one can have the ID now.
	pub fn find( &self , ids: &[ &str ] ) -> Result<HashMap<String , ( Uuid , Meta )>> {
		let tx = self.reader.tx;
		let mut found = HashMap::new();
		for id in ids {
			if let Some( ( doc , meta ) ) = find( tx , self.instance , self.collection.id , id )?
				&& self.state( doc , &meta )?.is_some()
			{
				found.insert( ( *id ).to_owned() , ( doc , meta ) );
			}
		}
		if found.len() < ids.len() {
			each_doc( tx , self.collection.id , |doc , meta| {
				if ids.contains( &meta.id.as_str() )
					&& !found.contains_key( &meta.id )
					&& self.state( doc , &meta )?.is_some()
				{
					found.insert( meta.id.clone() , ( doc , meta ) );
				}
				Ok( () )
			} )?;
		}
		Ok( found )
	}
}

/// Whether an account had a doc at a moment, also if only the shell can say what was in it.
pub( super ) fn was_there(
	sight: &Sight ,
	collection: &Collection ,
	doc: Uuid ,
	meta: &Meta ,
	moment: &Moment ,
) -> Result<bool> {
	if meta.is_gone_for_good() {
		return Ok( false );
	}
	if collection.keep.is_throwaway {
		return Ok( meta.gone.is_none() && !meta.is_over( &collection.keep ) );
	}
	let since = moment.since( sight.tx , collection.id , doc )?;
	if !is_seen( sight , meta , &since , moment )? {
		return Ok( false );
	}
	let Some( ( _ , oldest ) ) = since.last() else {
		return Ok( meta.gone.is_none_or( |gone| gone.by.is_none() && gone.at > moment.at ) );
	};
	let was_there = |before: actions::Before| {
		!before.is_deleted && before.ended_at.is_none_or( |at| at > moment.at )
	};
	Ok( oldest.part.revision > 1 && oldest.part.before.is_some_and( was_there ) )
}

impl Docs {
	/// What a shell needs to work out how the docs of a collection were: everything that changed
	/// since. Of what the host can open it gives the state itself.
	pub( super ) fn since( &self , call: &Call , input: &Input ) -> Result<Json> {
		let reach = call.reach()?;
		let instance = self.instance( reach )?;
		let collection = collection( reach , &instance , input , Access::Read )?;
		let cursor = input.optional_text( "cursor" )?.filter( |cursor| !cursor.is_empty() );
		let wrong = |_: NotUuid| Failure::bad_input( "cursor" , "That cursor is not good." );
		let after = cursor.map( str::parse::<Uuid> ).transpose().map_err( wrong )?;
		instance.database.view( |tx| {
			let moment = find_moment( tx , reach , input , "at" )?;
			let past = Past::new( tx , &instance , &collection , call , moment )?;
			let ( mut docs , mut size , mut permits ) = ( Vec::new() , 0 , Permits::default() );
			let ( mut last , mut more , clock ) = ( None , false , self.clock() );
			each_doc( tx , collection.id , |doc , meta| {
				if more
					|| after.is_some_and( |after| doc <= after )
					|| meta.is_gone_for_good()
					|| !knows( &past.sight , &meta )?
				{
					return Ok( () );
				}
				let since = moment.since( tx , collection.id , doc )?;
				let ended_at = meta.gone.filter( |gone| gone.by.is_none() ).map( |gone| gone.at );
				if since.is_empty() && ended_at.is_none() || collection.keep.is_throwaway {
					return Ok( () );
				}
				let mut one = Object::from( [ ( "uuid".to_owned() , doc.into() ) ] );
				let mut held = 0;
				if meta.sealed.is_none() {
					let state = past.state( doc , &meta )?;
					let state = state.map( |( meta , data , _held )| {
						let mut shown = describe( &meta , doc , false );
						// As text, so that no JSON reader on the way loses digits.
						shown.insert( "data".to_owned() , write_object( &data ).into() );
						Json::Object( shown )
					} );
					one.insert( "state".to_owned() , state.into() );
				} else {
					let ( mut notes , mut is_cut ) =
						( Vec::new() , !is_seen( &past.sight , &meta , &since , &moment )? );
					for ( action , part ) in &since {
						let Kept::Sealed( note ) = actions::note( tx , *action , part.number )?
						else {
							continue;
						};
						let by =
							actions::find( tx , *action )?.context( "a note has no action" )?;
						if !opens( &past.sight , by.account , &note )? {
							is_cut = true;
							continue;
						}
						if let Some( permit ) = note.permit {
							held += permits.add_id( tx , permit )?;
						}
						let is_own = by.account == reach.account && by.app == reach.app;
						let mut shown = show_note( part , &note );
						if let Json::Object( shown ) = &mut shown {
							shown.insert( "is_own".to_owned() , is_own.into() );
						}
						notes.push( shown );
					}
					one.insert( "notes".to_owned() , Json::List( notes ) );
					one.insert( "is_cut".to_owned() , is_cut.into() );
					one.insert( "ended_at".to_owned() , ended_at.into() );
					if meta.gone.is_some() && !since.is_empty() {
						let ( was , body ) = last_state( tx , collection.id , doc , &meta )?;
						let mut shown = describe( &was , doc , false );
						let sealed = was
							.sealed
							.as_ref()
							.map( |sealed| sealed.show( &was , &body , false ) );
						shown.extend( sealed.map( |sealed| ( "sealed".to_owned() , sealed ) ) );
						one.insert( "was".to_owned() , Json::Object( shown ) );
						held += permits.add( tx , &was )?;
					}
				}
				let one = Json::Object( one );
				let own = size_of( &one );
				size += own + held;
				if !docs.is_empty() && ( size > self.settings.limits.call || clock.is_over() ) {
					more = true;
					return Ok( () );
				}
				call.hold( &one , own )?;
				docs.push( one );
				last = Some( doc );
				Ok( () )
			} )?;
			let next = last.filter( |_| more ).map( |doc| doc.to_string() ).unwrap_or_default();
			let parts =
				[ ( "docs" , Json::List( docs ) ) , ( "time" , moment.at.into() ) , ( "next" , next.into() ) ];
			Ok( Json::object( parts.into_iter().chain( permits.field( tx )? ) ) )
		} )
	}
}
