//! What somebody did in an app, and how all of it goes back to a point. That is one more
//! action, so it can be taken back like any other.

use std::collections::{ BTreeSet , HashMap };

use anyhow::Result;
use jiff::Timestamp;

use super::past::{ check_known , find_moment };
use super::permits::Permits;
use super::sealed::show_note;
use super::undo::{ Done , Group , collection_of , show_clash , show_direction };
use super::{ Docs , Meta , doc_place , find };
use crate::actions::{ self , Action , Kept , Moment , Note , Numbered , Origin , Subject , take_back };
use crate::attached;
use crate::encryption::Uuid;
use crate::json::Json;
use crate::lists::Sight;
use crate::people::Instance;
use crate::store::{ DOC_META , Tx };
use crate::wire::{ Access , Call , Failure , Input , Reach };

/// How many docs of an action are named.
const NAMES: usize = 3;
/// How many parts of an action are looked at to count what it changed.
const COUNTED: usize = 1000;
const USUAL: u64 = 50;
const MOST: u64 = 100;
/// How many docs a question names that someone else changed.
const CLASHES: usize = 100;

/// What changed one doc or file after a moment, the last change first.
struct Later {
	collection: Uuid ,
	subject: Subject ,
	parts: Vec<( Uuid , Numbered )> ,
	/// Where the last of it was done.
	view: String ,
}

impl Later {
	fn number( &self ) -> u64 {
		self.parts[ 0 ].1.number
	}

	fn open( &self , tx: &Tx ) -> Result<Group> {
		let open = |( action , one ): &( Uuid , Numbered )| {
			Ok( ( one.clone() , actions::note( tx , *action , one.number )? ) )
		};
		let changes = self.parts.iter().map( open ).collect::<Result<_>>()?;
		Ok( Group { collection: self.collection , subject: self.subject , changes } )
	}
}

/// Where going back is, as it takes several steps for many docs. What is saved meanwhile is
/// newer than all of it.
#[ derive( Clone , Copy ) ]
struct Step {
	/// The last change that goes back.
	last: u64 ,
	/// Everything from this number on is done.
	before: u64 ,
}

impl Step {
	fn read( input: &Input ) -> Result<Option<Self> , Failure> {
		let Some( text ) = input.optional_text( "cursor" )? else { return Ok( None ) };
		let numbers = text.split_once( '.' ).and_then( |( last , before )| {
			Some( Self { last: last.parse().ok()? , before: before.parse().ok()? } )
		} );
		let wrong = || Failure::bad_input( "cursor" , "That cursor is not good." );
		numbers.map( Some ).ok_or_else( wrong )
	}

	fn show( self ) -> Json {
		format!( "{}.{}" , self.last , self.before ).into()
	}
}

/// Everything that an account did in an app after a moment, by what it changed. What was
/// changed last comes first, so an ID is free again before the doc comes back that had it.
fn later(
	tx: &Tx ,
	reach: &Reach ,
	moment: &Moment ,
	step: Option<Step> ,
) -> Result<( Vec<Later> , bool )> {
	let mut found = Vec::new();
	let ( mut before , mut is_outside ) = ( None , false );
	loop {
		let some = actions::before( tx , reach.account , reach.app , before , 100 )?;
		let Some( ( _ , oldest ) ) = some.last() else { break };
		before = Some( oldest.number );
		for ( id , action ) in some {
			if action.last < moment.at {
				continue;
			}
			let parts = actions::parts( tx , id , Some( moment.number ) , usize::MAX )?;
			is_outside |= action.is_outside && !parts.is_empty();
			let parts =
				parts.into_iter().filter( |one| step.is_none_or( |step| one.number <= step.last ) );
			found.extend( parts.map( |one| ( id , one , action.about.view.clone() ) ) );
		}
	}
	found.sort_unstable_by_key( |( _ , one , _ )| std::cmp::Reverse( one.number ) );
	let mut all: Vec<Later> = Vec::new();
	let mut places = HashMap::new();
	for ( action , one , view ) in found {
		let ( collection , subject ) = ( one.part.collection , one.part.subject );
		if matches!( subject , Subject::Call( _ ) ) {
			is_outside = true;
			continue;
		}
		let at = *places.entry( subject ).or_insert_with( || {
			all.push( Later { collection , subject , parts: Vec::new() , view } );
			all.len() - 1
		} );
		all[ at ].parts.push( ( action , one ) );
	}
	if let Some( step ) = step {
		all.retain( |one| one.number() < step.before );
	}
	Ok( ( all , is_outside ) )
}

/// Whether the page can take back what is in a collection. What the page cannot reach is for
/// another page of the app. What is not there any more, or what another page did already, is for
/// nobody.
fn is_reached( reach: &Reach , instance: &Instance , done: &[ &str ] , one: &Later ) -> Option<bool> {
	let mut all = instance.collections.all().into_iter();
	let collection = all.find( |collection| collection.id == one.collection )?;
	if done.contains( &collection.name.as_str() ) {
		return None;
	}
	Some( reach.collections.get( &collection.name ) == Some( &Access::Write ) )
}

/// The collections that another page of the app has done.
fn read_done( input: &Input ) -> Result<Vec<&str> , Failure> {
	let mut names = Vec::new();
	for one in input.optional_list( "done" )?.unwrap_or_default() {
		let Json::Text( name ) = one else {
			return Err( Failure::bad_input( "done" , "done must be a list of names." ) );
		};
		names.push( name.as_str() );
	}
	Ok( names )
}

fn read_time( input: &Input , name: &str ) -> Result<Option<Timestamp> , Failure> {
	let wrong = |_| Failure::bad_input( name , &format!( "{name} must be a time in RFC 3339." ) );
	input.optional_text( name )?.map( str::parse ).transpose().map_err( wrong )
}

impl Docs {
	/// Gives what somebody did in an app, the last action first: all of it, or what changed one
	/// doc.
	pub( super ) fn list_actions( &self , call: &Call , input: &Input ) -> Result<Json> {
		let reach = call.reach()?;
		let instance = self.instance( reach )?;
		let limit = input.optional_number( "limit" )?.unwrap_or( USUAL );
		if !( 1..=MOST ).contains( &limit ) {
			let message = format!( "limit can be 1 to {MOST}." );
			return Err( Failure::bad_input( "limit" , &message ).into() );
		}
		let ( from , to ) = ( read_time( input , "from" )? , read_time( input , "to" )? );
		let mut before = input.optional_number( "before" )?;
		let is_wanted = |action: &Action| {
			action.account == reach.account
				&& action.app == reach.app
				&& ( action.steps > 0 || action.is_outside )
				&& from.is_none_or( |from| action.last >= from )
				&& to.is_none_or( |to| action.first <= to )
		};
		let clock = self.clock();
		instance.database.view( |tx| {
			let ( mut items , mut permits ) = ( Vec::new() , Permits::default() );
			let mut show = |id: Uuid , action: &Action| {
				items.push( show_action( tx , call , &instance , ( id , action ) , &mut permits )? );
				Ok::<_ , anyhow::Error>( items.len() as u64 == limit )
			};
			let mut next = None;
			if input.value( "id" ).is_some() {
				let collection = super::collection( reach , &instance , input , Access::Read )?;
				let id = super::check_id( "id" , input.text( "id" )? )?;
				let doc = find( tx , &instance , collection.id , id )?;
				let mut all = Vec::new();
				if let Some( ( doc , meta ) ) = doc
					&& super::knows( &Sight::new( tx , reach.account ) , &meta )?
				{
					for id in actions::of_doc( tx , collection.id , doc )? {
						all.extend( actions::find( tx , id )?.map( |action| ( id , action ) ) );
					}
				}
				all.retain( |( _ , one )| {
					is_wanted( one ) && before.is_none_or( |before| one.number < before )
				} );
				all.sort_unstable_by_key( |( _ , one )| std::cmp::Reverse( one.number ) );
				for ( id , action ) in all {
					if show( id , &action )? {
						next = Some( action.number );
						break;
					}
				}
			} else {
				'all: loop {
					let some = actions::before( tx , reach.account , reach.app , before , 100 )?;
					let Some( ( _ , oldest ) ) = some.last() else { break };
					before = Some( oldest.number );
					for ( id , action ) in &some {
						if is_wanted( action ) && show( *id , action )? {
							next = Some( action.number );
							break 'all;
						}
					}
					if clock.is_over() {
						next = before;
						break;
					}
				}
			}
			let parts = [ ( "items" , Json::List( items ) ) , ( "next" , next.into() ) ];
			Ok( Json::object( parts.into_iter().chain( permits.field( tx )? ) ) )
		} )
	}

	/// Says what going back to a point would do, without doing it.
	pub( super ) fn look_back( &self , call: &Call , input: &Input ) -> Result<Json> {
		let reach = call.reach()?;
		let instance = self.instance( reach )?;
		let done_before = read_done( input )?;
		instance.database.view( |tx| {
			let moment = find_moment( tx , reach , input , "action" )?;
			let ( all , is_outside ) = later( tx , reach , &moment , None )?;
			let ( mut count , mut clashes , clock ) = ( 0_u64 , Vec::new() , self.clock() );
			let ( mut sealed , mut elsewhere ) = ( BTreeSet::new() , BTreeSet::new() );
			let mut is_all = true;
			for one in &all {
				match is_reached( reach , &instance , &done_before , one ) {
					Some( true ) => {}
					Some( false ) => {
						elsewhere.insert( one.view.clone() );
						continue;
					}
					None => continue ,
				}
				let collection = collection_of( reach , &instance , one.collection )?;
				check_known( tx , &collection , &moment )?;
				if clock.is_over() {
					( count , is_all ) = ( count + 1 , false );
					continue;
				}
				let group = one.open( tx )?;
				let Subject::Doc( doc ) = one.subject else {
					count +=
						u64::from( attached::is_other( tx , one.subject.id() , &group.files() )? );
					continue;
				};
				if group.is_sealed() {
					sealed.insert( collection.name.clone() );
					continue;
				}
				let meta: Option<Meta> = tx.get( DOC_META , &doc_place( collection.id , doc ) )?;
				let Some( meta ) = meta else { continue };
				let was_there = meta.gone.is_none();
				let ( was , body ) = super::trash::last_state( tx , collection.id , doc , &meta )?;
				let reader = super::reader::Reader::new( tx , &instance , &collection , call );
				let Some( ( data , _held ) ) = reader.data_of( doc , &was , &body )? else { continue };
				let outcome = take_back( &group.open_changes()? , was_there , &data );
				let is_other =
					outcome.is_there != was_there || outcome.is_there && outcome.data != data;
				count += u64::from( is_other );
				let name = actions::name_of( &data , collection.keep.name_field.as_ref() );
				let left = CLASHES.saturating_sub( clashes.len() );
				let more = outcome.clashes.into_iter().take( left );
				clashes.extend(
					more.map( |clash| show_clash( &collection , &meta.id , name.clone() , clash ) ) ,
				);
			}
			let list = |texts: BTreeSet<String>| {
				Json::List( texts.into_iter().map( Json::from ).collect() )
			};
			Ok( Json::object( [
				( "count" , count.into() ) ,
				( "is_all" , is_all.into() ) ,
				( "clashes" , Json::List( clashes ) ) ,
				( "is_outside" , is_outside.into() ) ,
				( "sealed" , list( sealed ) ) ,
				( "elsewhere" , list( elsewhere ) ) ,
			] ) )
		} )
	}

	/// Takes back everything that somebody did in an app after an action, as far as the host can
	/// open it. What someone else changed since stays as it is.
	pub( super ) fn go_back_to( &self , call: &Call , input: &Input ) -> Result<Json> {
		let reach = call.reach()?;
		let instance = self.instance( reach )?;
		let ( step , done_before ) = ( Step::read( input )? , read_done( input )? );
		let moment = instance.database.view( |tx| find_moment( tx , reach , input , "action" ) )?;
		let origin = Origin { back_to: Some( moment.at ) , ..Origin::of( call , reach ) };
		self.save_as( origin , call , reach , &instance , &[] , |writer| {
			let ( all , _ ) = later( writer.tx , reach , &moment , step )?;
			let last =
				step.map_or_else( || all.first().map_or( 0 , Later::number ) , |step| step.last );
			let ( mut done , mut next ) = ( Done::default() , None );
			let ( mut saved , clock ) = ( 0 , self.clock() );
			for one in &all {
				if is_reached( reach , &instance , &done_before , one ) != Some( true ) {
					continue;
				}
				if saved == self.settings.limits.batch || saved > 0 && clock.is_over() {
					next = Some( Step { last , before: one.number() + 1 } );
					break;
				}
				saved += 1;
				let collection = collection_of( reach , &instance , one.collection )?;
				check_known( writer.tx , &collection , &moment )?;
				let group = one.open( writer.tx )?;
				if matches!( one.subject , Subject::File( _ ) ) || !group.is_sealed() {
					writer.take_all( &collection , &group , &mut done )?;
				}
			}
			Ok( Json::object( [
				( "changed" , Json::List( done.changed ) ) ,
				( "clashes" , Json::List( done.clashes ) ) ,
				( "next" , next.map( Step::show ).into() ) ,
			] ) )
		} )
	}
}

/// What a list says about an action. The names in sealed docs are in their notes.
fn show_action(
	tx: &Tx ,
	call: &Call ,
	instance: &Instance ,
	( id , action ): ( Uuid , &Action ) ,
	permits: &mut Permits ,
) -> Result<Json> {
	let reach = call.reach()?;
	let all = instance.collections.all();
	let mut shown = Vec::new();
	let ( mut docs , mut files ) = ( BTreeSet::new() , BTreeSet::new() );
	for one in actions::parts( tx , id , None , COUNTED )? {
		let doc = match one.part.subject {
			Subject::Doc( doc ) => doc ,
			Subject::File( file ) => {
				files.insert( file );
				continue;
			}
			Subject::Call( _ ) => continue ,
		};
		if one.part.is_same || !docs.insert( doc ) || shown.len() == NAMES {
			continue;
		}
		// The page lists it, or hears only that there is something.
		let collection = all.iter().find( |all| all.id == one.part.collection );
		let Some( collection ) = collection.filter( |one| reach.collections.contains_key( &one.name ) )
		else {
			continue;
		};
		let place = doc_place( collection.id , doc );
		let Some( meta ) = tx.get::<Meta>( DOC_META , &place )? else { continue };
		let said = match actions::note( tx , id , one.number )? {
			Kept::Open( note ) => {
				let note = Note::read( note.as_bytes() )?;
				vec![ ( "kind" , note.kind().into() ) , ( "name" , note.name.into() ) ]
			}
			Kept::Sealed( note ) => {
				if let Some( permit ) = note.permit {
					permits.add_id( tx , permit )?;
				}
				vec![ ( "note" , show_note( &one , &note ) ) ]
			}
			Kept::File( _ ) | Kept::Call( _ ) => continue ,
		};
		let about = [
			( "collection" , collection.name.as_str().into() ) ,
			( "id" , meta.id.into() ) ,
			( "uuid" , doc.into() ) ,
		];
		shown.push( Json::object( about.into_iter().chain( said ) ) );
	}
	let undoes = action.undoes.map( |( of , direction )| {
		Json::object( [ ( "action" , of.into() ) , ( "direction" , show_direction( direction ) ) ] )
	} );
	Ok( Json::object( [
		( "action" , id.into() ) ,
		( "at" , action.last.into() ) ,
		( "view" , action.about.view.as_str().into() ) ,
		( "label" , action.about.label.clone().into() ) ,
		( "is_here" , ( action.about.browser == call.about.browser ).into() ) ,
		( "browser" , action.about.browser.as_str().into() ) ,
		( "docs" , Json::List( shown ) ) ,
		( "doc_count" , ( docs.len() as u64 ).into() ) ,
		( "file_count" , ( files.len() as u64 ).into() ) ,
		( "undoes" , undoes.into() ) ,
		( "back_to" , action.back_to.into() ) ,
		( "is_undone" , action.is_undone.into() ) ,
		( "is_outside" , action.is_outside.into() ) ,
		( "can_visit" , ( action.parts > 0 ).into() ) ,
	] ) )
}

/// The moment that the changes of a batch go back to, if a shell says so.
pub( super ) fn read_back_to( tx: &Tx , reach: &Reach , input: &Input ) -> Result<Option<Timestamp>> {
	if input.value( "back_to" ).is_none() {
		return Ok( None );
	}
	find_moment( tx , reach , input , "back_to" ).map( |moment| Some( moment.at ) )
}
