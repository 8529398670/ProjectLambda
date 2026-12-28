//! What was done in an app, and how all of it goes back to a point. That is one more action, so it
//! can be taken back like any other. Everybody sees what others did with the docs that they can
//! read now.

use std::collections::hash_map::Entry;
use std::collections::{ BTreeSet , HashMap };

use anyhow::Result;
use jiff::Timestamp;

use super::past::{ check_known , find_moment , opens };
use super::permits::Permits;
use super::sealed::show_note;
use super::undo::{ Done , Group , collection_of , show_clash , show_direction };
use super::{ Docs , Meta , doc_place , find , rights , shares };
use crate::actions::{
	self , Action , Everyones , Kept , LambdaCall , Moment , Note , Numbered , Origin , Subject , take_back ,
};
use crate::attached;
use crate::encryption::Uuid;
use crate::json::Json;
use crate::lists::Sight;
use crate::lists::text::Can;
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
		});
		let wrong = || Failure::bad_input( "cursor" , "That cursor is not good." );
		numbers.map( Some ).ok_or_else( wrong )
	}

	fn show( self ) -> Json {
		format!( "{}.{}" , self.last , self.before ).into()
	}
}

/// Everything that an account did in an app after a moment, or that everybody did, by what it
/// changed. What was changed last comes first, so an ID is free again before the doc comes back
/// that had it. A doc that the account cannot change now is left out.
fn later(
	tx: &Tx ,
	reach: &Reach ,
	moment: &Moment ,
	is_everyones: bool ,
	step: Option<Step> ,
) -> Result<( Vec<Later> , bool )> {
	let mut found = Vec::new();
	let mut is_outside = false;
	let only = ( !is_everyones ).then_some( reach.account );
	let mut all = Everyones::new( tx , reach.app , only , None )?;
	while let Some( ( id , action ) ) = all.next( tx )? {
		if action.last < moment.at {
			continue;
		}
		let is_own = action.account == reach.account;
		let parts = actions::parts( tx , id , Some( moment.number ) , usize::MAX )?;
		is_outside |= is_own && action.is_outside && !parts.is_empty();
		// An address of somebody else can say more than which page it is.
		let view = action.about.view.as_str();
		let view = if is_own { view } else { view.split( [ '?' , '#' ] ).next().unwrap_or( "" ) };
		let parts =
			parts.into_iter().filter( |one| step.is_none_or( |step| one.number <= step.last ) );
		found.extend( parts.map( |one| ( id , one , view.to_owned() , action.account ) ) );
	}
	let mut seen = Seen::new( tx , reach.account );
	found.sort_unstable_by_key( |( _ , one , .. )| std::cmp::Reverse( one.number ) );
	let mut all: Vec<Later> = Vec::new();
	let mut places = HashMap::new();
	for ( action , one , view , by ) in found {
		let ( collection , subject ) = ( one.part.collection , one.part.subject );
		if matches!( subject , Subject::Call( _ ) ) {
			// Who has a doc stays as it is.
			let kept = actions::note( tx , action , one.number )?;
			is_outside |= by == reach.account
				&& !matches!( kept , Kept::Call( LambdaCall { share: Some( _ ) , .. } ) );
			continue;
		}
		if seen.can( collection , subject )? != Some( Can::Change ) || !seen.has( by , &one )? {
			continue;
		}
		let at = *places.entry( subject ).or_insert_with( || {
			all.push( Later { collection , subject , parts: Vec::new() , view } );
			all.len() - 1
		});
		all[ at ].parts.push( ( action , one ) );
	}
	if let Some( step ) = step {
		all.retain( |one| one.number() < step.before );
	}
	Ok( ( all , is_outside ) )
}

/// What an account may do now with the docs that actions are about.
struct Seen<'a> {
	sight: Sight<'a> ,
	docs: HashMap<( Uuid , Uuid ) , Option<( Can , Meta )>> ,
}

impl<'a> Seen<'a> {
	fn new( tx: &'a Tx , account: Uuid ) -> Self {
		Self { sight: Sight::new( tx , account ) , docs: HashMap::new() }
	}

	/// A doc that it can still know of, or the one that a file is attached to.
	fn doc( &mut self , collection: Uuid , subject: Subject ) -> Result<Option<&( Can , Meta )>> {
		let doc = match subject {
			Subject::Doc( doc ) => Some( doc ) ,
			Subject::File( file ) => attached::doc_of( self.sight.tx , file )? ,
			Subject::Call( _ ) | Subject::Schedule( _ ) => None ,
		};
		let Some( doc ) = doc else { return Ok( None ) };
		if let Entry::Vacant( place ) = self.docs.entry( ( collection , doc ) ) {
			let meta: Option<Meta> = self.sight.tx.get( DOC_META , &doc_place( collection , doc ) )?;
			let found = match meta.filter( |meta| !meta.is_gone_for_good() ) {
				Some( meta ) => rights( &self.sight , &meta )?.map( |own| ( own.can , meta ) ) ,
				None => None ,
			};
			place.insert( found );
		}
		Ok( self.docs.get( &( collection , doc ) ).and_then( Option::as_ref ) )
	}

	fn can( &mut self , collection: Uuid , subject: Subject ) -> Result<Option<Can>> {
		Ok( self.doc( collection , subject )?.map( |( can , _ )| *can ) )
	}

	/// Whether it may hear of one part of an action. What somebody else did with a doc before it was
	/// shared stays with them.
	fn has( &mut self , by: Uuid , one: &Numbered ) -> Result<bool> {
		let Numbered { part , .. } = one;
		if self.doc( part.collection , part.subject )?.is_none() {
			return Ok( false );
		}
		if by == self.sight.account || matches!( part.subject , Subject::File( _ ) ) {
			return Ok( true );
		}
		let Some( list ) = part.list else { return Ok( false ) };
		Ok( self.sight.of( by , Some( list ) , false )?.is_some() )
	}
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
	/// Gives what was done in an app, the last action first: all that the account can see, or what
	/// one person did, or what changed one doc.
	pub( super ) fn list_actions( &self , call: &Call , input: &Input ) -> Result<Json> {
		let reach = call.reach()?;
		let instance = self.instance( reach )?;
		let limit = input.optional_number( "limit" )?.unwrap_or( USUAL );
		if !( 1..=MOST ).contains( &limit ) {
			let message = format!( "limit can be 1 to {MOST}." );
			return Err( Failure::bad_input( "limit" , &message ).into() );
		}
		let ( from , to ) = ( read_time( input , "from" )? , read_time( input , "to" )? );
		let before = input.optional_number( "before" )?;
		let wrong = |_| Failure::bad_input( "account" , "account must be a UUID in lowercase." );
		let account: Option<Uuid> =
			input.optional_text( "account" )?.map( str::parse ).transpose().map_err( wrong )?;
		let is_wanted = |action: &Action| {
			account.is_none_or( |account| action.account == account )
				&& action.app == reach.app
				&& ( action.steps > 0 || action.is_outside )
				&& from.is_none_or( |from| action.last >= from )
				&& to.is_none_or( |to| action.first <= to )
		};
		let clock = self.clock();
		instance.database.view( |tx| {
			let ( mut items , mut permits ) = ( Vec::new() , Permits::default() );
			let mut seen = Seen::new( tx , reach.account );
			let mut show = |id: Uuid , action: &Action| {
				let shown =
					show_action( tx , call , &instance , ( id , action ) , &mut seen , &mut permits )?;
				items.extend( shown );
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
				});
				all.sort_unstable_by_key( |( _ , one )| std::cmp::Reverse( one.number ) );
				for ( id , action ) in all {
					if show( id , &action )? {
						next = Some( action.number );
						break;
					}
				}
			} else {
				let mut all = Everyones::new( tx , reach.app , account , before )?;
				while let Some( ( id , action ) ) = all.next( tx )? {
					if is_wanted( &action ) && show( id , &action )? || clock.is_over() {
						next = Some( action.number );
						break;
					}
				}
			}
			let parts = [ ( "items" , Json::List( items ) ) , ( "next" , next.into() ) ];
			Ok( Json::object( parts.into_iter().chain( permits.field( tx )? ) ) )
		})
	}

	/// Says what going back to a point would do, without doing it.
	pub( super ) fn look_back( &self , call: &Call , input: &Input ) -> Result<Json> {
		let reach = call.reach()?;
		let instance = self.instance( reach )?;
		let done_before = read_done( input )?;
		instance.database.view( |tx| {
			let moment = find_moment( tx , reach , input , "action" )?;
			let is_everyones = input.flag( "everyone" )?;
			let ( all , is_outside ) = later( tx , reach , &moment , is_everyones , None )?;
			let count_of = |all: &[ Later ]| -> usize {
				let is_left =
					|one: &&Later| is_reached( reach , &instance , &done_before , one ).is_some();
				all.iter().filter( is_left ).map( |one| one.parts.len() ).sum()
			};
			// Whether somebody else changed something since that this account can take back too.
			let has_others = !is_everyones
				&& count_of( &later( tx , reach , &moment , true , None )?.0 ) > count_of( &all );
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
				let reader = super::reader::Reader::new( tx , &instance , &collection , call )?;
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
				( "has_others" , has_others.into() ) ,
				( "sealed" , list( sealed ) ) ,
				( "elsewhere" , list( elsewhere ) ) ,
			]))
		})
	}

	/// Takes back everything that somebody did in an app after an action, or that everybody did, as
	/// far as the host can open it. What someone else changed since stays as it is.
	pub( super ) fn go_back_to( &self , call: &Call , input: &Input ) -> Result<Json> {
		let reach = call.reach()?;
		let instance = self.instance( reach )?;
		let ( step , done_before ) = ( Step::read( input )? , read_done( input )? );
		let moment = instance.database.view( |tx| find_moment( tx , reach , input , "action" ) )?;
		let origin = Origin { back_to: Some( moment.at ) , ..Origin::of( call , reach ) };
		self.save_as( origin , call , reach , &instance , &[] , |writer| {
			let is_everyones = input.flag( "everyone" )?;
			let ( all , _ ) = later( writer.tx , reach , &moment , is_everyones , step )?;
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
			]))
		})
	}
}

/// What a list says about an action, or nothing if the account may know of none of it. The names in
/// sealed docs are in their notes.
fn show_action(
	tx: &Tx ,
	call: &Call ,
	instance: &Instance ,
	( id , action ): ( Uuid , &Action ) ,
	seen: &mut Seen ,
	permits: &mut Permits ,
) -> Result<Option<Json>> {
	let reach = call.reach()?;
	let all = instance.collections.all();
	let mut shown = Vec::new();
	let ( mut docs , mut files ) = ( BTreeSet::new() , BTreeSet::new() );
	let is_own = action.account == reach.account;
	let ( mut shares , mut is_all ) = ( Vec::new() , action.parts <= COUNTED as u64 );
	for one in actions::parts( tx , id , None , COUNTED )? {
		if let Subject::Call( _ ) = one.part.subject {
			match actions::note( tx , id , one.number )? {
				Kept::Call( LambdaCall { share: Some( share ) , .. } )
					if shares::may_know( &seen.sight , tx , &share )? =>
				{
					shares.push( shares::show( tx , &share , shares::names_in( reach , &all ) )? );
				}
				_ => is_all = is_all && is_own ,
			}
			continue;
		}
		if let Subject::Schedule( _ ) = one.part.subject {
			is_all = is_all && is_own;
			continue;
		}
		if !seen.has( action.account , &one )? {
			is_all = false;
			continue;
		}
		let doc = match one.part.subject {
			Subject::Doc( doc ) => doc ,
			Subject::File( file ) => {
				files.insert( file );
				continue;
			}
			Subject::Call( _ ) | Subject::Schedule( _ ) => continue ,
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
				if !opens( &seen.sight , action.account , &note )? {
					continue;
				}
				permits.add_note( tx , &note )?;
				vec![ ( "note" , show_note( &one , &note ) ) ]
			}
			Kept::File( _ ) | Kept::Call( _ ) | Kept::Schedule( _ ) => continue ,
		};
		let about = [
			( "collection" , collection.name.as_str().into() ) ,
			( "id" , meta.id.into() ) ,
			( "uuid" , doc.into() ) ,
		];
		shown.push( Json::object( about.into_iter().chain( said ) ) );
	}
	let is_any = !docs.is_empty() || !files.is_empty() || !shares.is_empty();
	if !is_any && !( is_own && ( is_all || action.is_outside ) ) {
		return Ok( None );
	}
	// Where somebody else was, and with what, is for nobody but them.
	let own = |text: &str| if is_own { text.to_owned() } else { String::new() };
	let undoes = action.undoes.map( |( of , direction )| {
		Json::object( [ ( "action" , of.into() ) , ( "direction" , show_direction( direction ) ) ] )
	});
	Ok( Some( Json::object( [
		( "action" , id.into() ) ,
		( "account" , action.account.into() ) ,
		( "is_own" , is_own.into() ) ,
		( "at" , action.last.into() ) ,
		( "view" , own( &action.about.view ).into() ) ,
		( "label" , action.about.label.clone().filter( |_| is_all ).into() ) ,
		( "is_here" , ( is_own && action.about.browser == call.about.browser ).into() ) ,
		( "browser" , own( &action.about.browser ).into() ) ,
		( "docs" , Json::List( shown ) ) ,
		( "shares" , Json::List( shares ) ) ,
		( "doc_count" , ( docs.len() as u64 ).into() ) ,
		( "file_count" , ( files.len() as u64 ).into() ) ,
		( "undoes" , undoes.into() ) ,
		( "back_to" , action.back_to.into() ) ,
		( "is_undone" , action.is_undone.into() ) ,
		( "is_outside" , action.is_outside.into() ) ,
		( "can_visit" , ( action.parts > 0 ).into() ) ,
	])))
}

/// The moment that the changes of a batch go back to, if a shell says so.
pub( super ) fn read_back_to( tx: &Tx , reach: &Reach , input: &Input ) -> Result<Option<Timestamp>> {
	if input.value( "back_to" ).is_none() {
		return Ok( None );
	}
	find_moment( tx , reach , input , "back_to" ).map( |moment| Some( moment.at ) )
}
