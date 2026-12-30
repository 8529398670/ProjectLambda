//! The `schedules.*` verbs of pages, lambdas and API keys.

use std::collections::BTreeMap;
use std::sync::Arc;

use anyhow::Result;
use jiff::Timestamp;
use jiff::civil::DateTime;
use jiff::tz::TimeZone;

use super::due::{ reach_of , start_of , with_what };
use super::record::{ self , Does , Maker , Paused , Schedule , When , id_of };
use super::undo::change;
use super::{ Cron , Schedules };
use crate::actions::Origin;
use crate::collections::Collection;
use crate::docs::right_for;
use crate::encryption::Uuid;
use crate::json::{ Json , Object };
use crate::lambdas::Found;
use crate::links;
use crate::people::Instance;
use crate::pieces::{ PieceKind , full_name };
use crate::store::WriteTx;
use crate::wire::{ Access , Call , Failure , Input , Kind , Reach , Registry , Verb };

/// How many each account can have.
const MOST: usize = 1000;
/// In characters.
const LONGEST_NAME: usize = 200;
/// In bytes, as JSON.
const LARGEST_INPUT: usize = 100_000;

const USUAL_PART: u64 = 100;
const LARGEST_PART: u64 = 1000;

/// Who makes a schedule, and what they can choose from.
pub( super ) struct Asked<'a> {
	pub instance: &'a Arc<Instance> ,
	pub account: Uuid ,
	pub app: Uuid ,
	pub maker: Maker ,
	/// The API key that it all began with.
	pub key: Option<Uuid> ,
	pub page: Uuid ,
	pub repo: String ,
	pub lambda: Found ,
	/// What it can reach at most.
	pub most: BTreeMap<String , Access> ,
}

pub( super ) fn no_schedule() -> Failure {
	Failure::not_found( "There is no such schedule." )
}

pub( super ) fn read_id( input: &Input ) -> Result<Uuid , Failure> {
	input.text( "id" )?.parse().map_err( |_| no_schedule() )
}

/// Reads a time. One without `Z` or an offset is on the clock in this zone. If a change of the clock
/// skips it, it is as much later, and of two that are the same it is the first.
fn read_time( text: &str , zone: &TimeZone ) -> Option<Timestamp> {
	text.parse().ok().or_else( || {
		let on_clock: DateTime = text.parse().ok()?;
		zone.to_timestamp( on_clock ).ok()
	})
}

fn read_when( asked: &Asked<'_> , input: &Input , zone: &TimeZone ) -> Result<When , Failure> {
	let given = [ "cron" , "at" , "changes" ].map( |name| input.optional_text( name ) );
	let [ cron , at , changes ] = given;
	match ( cron? , at? , changes? ) {
		( Some( cron ) , None , None ) => {
			Cron::read( cron ).map_err( |wrong| Failure::bad_input( "cron" , &wrong ) )?;
			Ok( When::Repeats( cron.split_whitespace().collect::<Vec<_>>().join( " " ) ) )
		}
		( None , Some( at ) , None ) => {
			read_time( at , zone ).map( When::Once ).ok_or_else( || {
				let wrong = "at must be a time such as 2027-01-31T09:00:00Z, or 2027-01-31T09:00 on the clock in zone.";
				Failure::bad_input( "at" , wrong )
			})
		}
		( None , None , Some( name ) ) => {
			let found = asked.instance.collections.find( name );
			let reads = |access: &Access| *access >= Access::Read;
			let found = found.filter( |_| asked.most.get( name ).is_some_and( reads ) );
			Ok( When::Changes( found.ok_or_else( || Failure::not_listed( name ) )?.id ) )
		}
		_ => {
			let message = "It needs exactly one of cron, at and changes.";
			Err( Failure::bad_input( "cron" , message ) )
		}
	}
}

pub( super ) fn read_collections(
	most: &BTreeMap<String , Access> ,
	lambda: &Found ,
	input: &Input ,
) -> Result<BTreeMap<String , Does> , Failure> {
	if input.value( "collections" ).is_none() {
		// Those that the lambda lists, as far as they are in reach.
		let own = lambda.lambda.collections.iter();
		let own = own.filter_map( |( name , access )| {
			let most = most.get( name )?;
			Some( ( name.clone() , Does::from( *access.min( most ) ) ) )
		});
		return Ok( own.collect() );
	}
	let mut found = BTreeMap::new();
	for ( name , does ) in input.object( "collections" )? {
		let does = match does {
			Json::Text( does ) => Does::read( does ) ,
			_ => None ,
		};
		let does = does.ok_or_else( || {
			Failure::bad_input(
				"collections" ,
				"collections must say add, read or change for each name." ,
			)
		})?;
		let most = most.get( name ).ok_or_else( || Failure::not_listed( name ) )?;
		if !does.is_within( *most ) {
			return Err( Failure::not_listed( name ) );
		}
		found.insert( name.clone() , does );
	}
	Ok( found )
}

impl Schedules {
	pub( super ) fn register_for_apps( self: &Arc<Self> , registry: &mut Registry ) {
		const BOTH: &[ Kind ] = &[ Kind::Page , Kind::Lambda ];
		type Run = fn( &Schedules , &Call , &Input ) -> Result<Json>;
		let verbs: [ ( _ , _ , _ , Run ); 6 ] = [
			( "schedules.delete" , BOTH , true , |all , call , input| all.delete( call , input ) ) ,
			( "schedules.list" , BOTH , false , |all , call , input| all.list( call , input ) ) ,
			( "schedules.pause" , BOTH , true , |all , call , input| all.pause_by( call , input ) ) ,
			( "schedules.resume" , BOTH , true , |all , call , input| all.resume( call , input ) ) ,
			( "schedules.run" , &[ Kind::Page ] , true , |all , call , input| all.run( call , input ) ) ,
			( "schedules.save" , BOTH , true , |all , call , input| all.save( call , input ) ) ,
		];
		for ( name , callers , changes , run ) in verbs {
			let all = Arc::clone( self );
			let verb = Verb { name , callers , changes , before_setup: false };
			registry.add( verb , move |call , input| run( &all , call , input ) );
		}
	}

	pub( super ) fn instance( &self , reach: &Reach ) -> Result<Arc<Instance> , Failure> {
		self.parts.people.instance( reach.instance ).ok_or_else( Failure::key_expired )
	}

	/// Reads what somebody wants of a schedule. `next` and all that belongs to its runs is as at
	/// the start.
	pub( super ) fn read( &self , asked: &Asked<'_> , input: &Input , name: &str ) -> Result<Schedule> {
		if name.is_empty() || name.chars().count() > LONGEST_NAME {
			let message = format!( "name must have 1 to {LONGEST_NAME} characters." );
			return Err( Failure::bad_input( "name" , &message ).into() );
		}
		let label = input.optional_text( "label" )?.map( str::trim ).filter( |one| !one.is_empty() );
		if label.is_some_and( |label| label.chars().count() > LONGEST_NAME ) {
			let message = format!( "label can have {LONGEST_NAME} characters." );
			return Err( Failure::bad_input( "label" , &message ).into() );
		}
		let own = Json::Object( Object::new() );
		let own = match input.value( "input" ) {
			None => own ,
			Some( Json::Object( _ ) ) => input.value( "input" ).cloned().unwrap_or( own ) ,
			Some( _ ) => {
				return Err( Failure::bad_input( "input" , "input must be an object." ).into() );
			}
		};
		let own = own.to_string();
		if own.len() > LARGEST_INPUT {
			return Err( Failure::too_big( LARGEST_INPUT as u64 , own.len() as u64 ).into() );
		}
		let zone = match input.optional_text( "zone" )? {
			Some( zone ) => {
				let wrong = "zone must be the name of a time zone, such as America/New_York.";
				TimeZone::get( zone ).map_err( |_| Failure::bad_input( "zone" , wrong ) )?;
				zone.to_owned()
			}
			None => self.parts.people.member_in( asked.account )?.time_zone ,
		};
		let zone = if zone.is_empty() { "UTC".to_owned() } else { zone };
		let when = read_when( asked , input , &TimeZone::get( &zone ).unwrap_or( TimeZone::UTC ) )?;
		let now = Timestamp::now();
		let mut one = Schedule {
			account: asked.account ,
			app: asked.app ,
			name: name.to_owned() ,
			label: label.map( str::to_owned ) ,
			maker: asked.maker ,
			page: asked.page ,
			repo: asked.repo.clone() ,
			lambda: asked.lambda.called.clone() ,
			input: own ,
			when ,
			zone ,
			collections: read_collections( &asked.most , &asked.lambda , input )? ,
			made: now ,
			paused: None ,
			failed: 0 ,
			next: None ,
			position: String::new() ,
			looked: now ,
			entries: now ,
			job: None ,
			ran: None ,
			skipped: None ,
			right: None ,
			key: asked.key ,
		};
		one.next = one.next_after( now );
		if !one.is_trigger() && one.next.is_none() {
			let field = if matches!( one.when , When::Once( _ ) ) { "at" } else { "cron" };
			return Err( Failure::bad_input( field , "That time does not come any more." ).into() );
		}
		self.begin_now( asked.instance , &mut one )?;
		Ok( one )
	}

	/// Has a trigger know everything as it is now.
	pub( super ) fn begin_now( &self , instance: &Instance , one: &mut Schedule ) -> Result<()> {
		let When::Changes( collection ) = one.when else { return Ok( () ) };
		let gone = || Failure::not_found( "The collection is not there any more." );
		let collection = instance.collections.by_id( collection ).ok_or_else( gone )?;
		let reach = reach_of( instance.id , one , &collection.name );
		one.position = self.parts.docs.position_now( &reach , &collection )?;
		one.looked = Timestamp::now();
		// The clock can have been ahead when the newest entries came.
		let newest = instance.database.view( |tx| links::newest_entry( tx , collection.id ) )?;
		one.entries = one.looked.max( one.entries ).max( newest.unwrap_or( one.looked ) );
		Ok( () )
	}

	/// Saves one under its name, in the place of one that is there. One that is the same goes on
	/// where it is.
	pub( super ) fn put(
		&self ,
		asked: &Asked<'_> ,
		mut one: Schedule ,
		call: &Call ,
		is_undone: bool ,
	) -> Result<( Uuid , Schedule )> {
		let id = id_of( one.account , one.app , one.maker , &one.name );
		let ending = call.reach().ok().map( |reach| reach.ending.clone() );
		asked.instance.database.update( |tx| {
			let _going = ending
				.as_ref()
				.map( |ending| ending.hold().ok_or_else( Failure::key_expired ) )
				.transpose()?;
			let before = record::find( tx , one.account , id )?;
			// What a page or a lambda makes cannot ask for it.
			if one.maker == Maker::Person {
				let what = ( &*asked.lambda.lambda , &one.collections );
				let had = before.as_ref().and_then( |before| before.right );
				one.right = right_for( tx , asked.instance , one.account , what , had )?;
			}
			if let Some( before ) = &before {
				let is_theirs = matches!( one.maker , Maker::Lambda( _ ) )
					&& before.maker != one.maker
					|| call
						.reach()
						.is_ok_and( |reach| !is_within( reach , asked.instance , before ) );
				if is_theirs {
					let message = "Something else made a schedule with this name.";
					return Err( Failure::not_possible( message ).into() );
				}
				// One that did not need a key goes on without.
				let is_kept = before.key.is_none() || before.key == one.key;
				if before.is_as( &one ) && before.right == one.right && is_kept {
					return Ok( ( id , before.clone() ) );
				}
				one.made = before.made;
				( one.job , one.ran , one.skipped ) = ( before.job , before.ran , before.skipped );
				// Whoever paused it says when it goes on.
				one.paused = before.paused.filter( |why| *why == Paused::ByHand );
				if before.when == one.when {
					( one.position , one.looked ) = ( before.position.clone() , before.looked );
					one.entries = before.entries;
				}
			} else if record::count( tx , one.account )? >= MOST {
				let message = format!( "An account can have {MOST} schedules." );
				return Err( Failure::not_possible( &message ).into() );
			}
			let had = before.as_ref().map_or( 0 , |before| before.input.len() );
			let more = one.input.len().saturating_sub( had ) as u64;
			self.parts.people.take_storage( tx , one.account , more )?;
			change( tx , origin_of( call , is_undone ) , id , before.as_ref() , Some( &one ) )?;
			Ok( ( id , one.clone() ) )
		})
	}

	fn save( &self , call: &Call , input: &Input ) -> Result<Json> {
		let reach = call.reach()?;
		// Only what somebody began who is there can go on without them.
		if reach.alone.is_some() {
			let message = "What runs by itself cannot make a schedule.";
			return Err( Failure::not_allowed( message ).into() );
		}
		if reach.visit.is_some() {
			return Err( Failure::needs_account().into() );
		}
		// The host would write down what it came from.
		if reach.is_keyed {
			return Err( Failure::end_to_end().into() );
		}
		let is_lambda = call.caller.kind() == Kind::Lambda;
		let written = input.text( "lambda" )?;
		let full = full_name( written , PieceKind::Lambda , Some( &reach.repo ) );
		let lambda = if is_lambda && full.as_deref() == Some( &*reach.name ) {
			self.parts.jobs.find_live( &reach.name )?
		} else {
			self.parts.jobs.find_lambda( reach , input )?
		};
		let mut most = reach.collections.clone();
		if !is_lambda && !reach.is_tight {
			for ( name , access ) in &lambda.lambda.collections {
				let had = most.entry( name.clone() ).or_insert( *access );
				*had = ( *had ).max( *access );
			}
		}
		let instance = self.instance( reach )?;
		let asked = Asked {
			instance: &instance ,
			account: reach.account ,
			app: reach.app ,
			maker: if is_lambda { Maker::Lambda( reach.piece ) } else { Maker::Page } ,
			key: reach.key ,
			page: reach.run.as_ref().map_or( reach.piece , |run| run.page ) ,
			repo: reach.repo.clone() ,
			lambda ,
			most ,
		};
		let one = self.read( &asked , input , input.text( "name" )? )?;
		// A check of a new version does nothing real.
		if reach.trial.is_some() {
			let id = id_of( one.account , one.app , one.maker , &one.name );
			return Ok( show( &instance , id , &one , true ) );
		}
		let ( id , one ) = self.put( &asked , one , call , is_step( input )? )?;
		Ok( show( &instance , id , &one , true ) )
	}

	/// Finds one that a page or a lambda may use: a page those of its app, and a lambda those that
	/// it made.
	fn find( &self , reach: &Reach , input: &Input ) -> Result<( Arc<Instance> , Uuid , Schedule )> {
		let ( instance , id ) = ( self.instance( reach )? , read_id( input )? );
		let found = instance.database.view( |tx| record::find( tx , reach.account , id ) )?;
		let found = found.filter( |one| is_for( reach , &instance , one ) ).ok_or_else( no_schedule )?;
		Ok( ( instance , id , found ) )
	}

	fn list( &self , call: &Call , input: &Input ) -> Result<Json> {
		let reach = call.reach()?;
		let instance = self.instance( reach )?;
		let limit = input.optional_number( "limit" )?.unwrap_or( USUAL_PART );
		if !( 1..=LARGEST_PART ).contains( &limit ) {
			let message = format!( "limit can be 1 to {LARGEST_PART}." );
			return Err( Failure::bad_input( "limit" , &message ).into() );
		}
		let prefix = input.optional_text( "prefix" )?.unwrap_or_default();
		let after = input.optional_text( "after" )?;
		let mut all = instance.database.view( |tx| record::all( tx , Some( reach.account ) ) )?;
		all.retain( |( _ , one )| {
			is_for( reach , &instance , one )
				&& one.name.starts_with( prefix )
				&& after.is_none_or( |after| one.name.as_str() > after )
		});
		all.sort_by( |( _ , one ) , ( _ , other )| one.name.cmp( &other.name ) );
		let limit = usize::try_from( limit )?;
		let next = ( all.len() > limit ).then( || all[ limit - 1 ].1.name.clone() );
		all.truncate( limit );
		let mut items = Vec::new();
		for ( id , one ) in &all {
			let shown = show( &instance , *id , one , true );
			call.hold( &shown , one.input.len() as u64 )?;
			items.push( shown );
		}
		Ok( Json::object( [ ( "items" , Json::List( items ) ) , ( "next" , next.into() ) ] ) )
	}

	fn delete( &self , call: &Call , input: &Input ) -> Result<Json> {
		let ( instance , id , one ) = self.find( call.reach()? , input )?;
		self.change( &instance , ( id , &one ) , call , is_step( input )? , |_| Ok( None ) )?;
		Ok( Json::Null )
	}

	fn pause_by( &self , call: &Call , input: &Input ) -> Result<Json> {
		let ( instance , id , one ) = self.find( call.reach()? , input )?;
		self.set_paused( &instance , ( id , &one ) , call , true )
	}

	fn resume( &self , call: &Call , input: &Input ) -> Result<Json> {
		let ( instance , id , one ) = self.find( call.reach()? , input )?;
		self.go_on( &instance , ( id , &one ) , call , true )
	}

	fn run( &self , call: &Call , input: &Input ) -> Result<Json> {
		let ( instance , id , one ) = self.find( call.reach()? , input )?;
		self.run_now( &instance , id , &one )
	}

	/// Changes one that is as it was just now.
	pub( super ) fn change(
		&self ,
		instance: &Instance ,
		( id , one ): ( Uuid , &Schedule ) ,
		call: &Call ,
		is_undone: bool ,
		work: impl Fn( &Schedule ) -> Result<Option<Schedule>> ,
	) -> Result<Option<Schedule>> {
		if call.reach().is_ok_and( |reach| reach.trial.is_some() ) {
			return work( one );
		}
		instance.database.update( |tx: &WriteTx| {
			let ending = call.reach().map( |reach| reach.ending.clone() ).unwrap_or_default();
			let _going = ending.hold().ok_or_else( Failure::key_expired )?;
			let before = record::find( tx , one.account , id )?.ok_or_else( no_schedule )?;
			let after = work( &before )?;
			if after.as_ref() != Some( &before ) {
				change( tx , origin_of( call , is_undone ) , id , Some( &before ) , after.as_ref() )?;
			}
			Ok( after )
		})
	}

	pub( super ) fn set_paused(
		&self ,
		instance: &Instance ,
		one: ( Uuid , &Schedule ) ,
		call: &Call ,
		is_undone: bool ,
	) -> Result<Json> {
		let after = self.change( instance , one , call , is_undone , |before| {
			Ok( Some( Schedule { paused: Some( Paused::ByHand ) , ..before.clone() } ) )
		})?;
		Ok( show( instance , one.0 , after.as_ref().unwrap_or( one.1 ) , true ) )
	}

	/// Lets one go on from now. What came meanwhile is let go by.
	pub( super ) fn go_on(
		&self ,
		instance: &Instance ,
		( id , one ): ( Uuid , &Schedule ) ,
		call: &Call ,
		is_undone: bool ,
	) -> Result<Json> {
		self.check_open( one )?;
		let mut now = one.clone();
		self.begin_now( instance , &mut now )?;
		let after = self.change( instance , ( id , one ) , call , is_undone , |before| {
			if before.paused.is_none() {
				return Ok( Some( before.clone() ) );
			}
			let mut after = Schedule { paused: None , failed: 0 , ..before.clone() };
			( after.position , after.looked ) = ( now.position.clone() , now.looked );
			after.entries = now.entries;
			after.next = after.next_after( Timestamp::now() );
			if after.next.is_none() && !after.is_trigger() {
				let message = "Its time is over. Choose another one.";
				return Err( Failure::not_possible( message ).into() );
			}
			Ok( Some( after ) )
		})?;
		Ok( show( instance , id , after.as_ref().unwrap_or( one ) , true ) )
	}

	/// Runs one now, whatever its time is.
	pub( super ) fn run_now(
		&self ,
		instance: &Arc<Instance> ,
		id: Uuid ,
		one: &Schedule ,
	) -> Result<Json> {
		self.check_open( one )?;
		self.parts.jobs.check_room( one.account )?;
		let what = if one.is_trigger() { Some( "by_hand" ) } else { None };
		let start = start_of( instance , ( id , one ) , with_what( &one.input , what )? , 0 );
		let prepared = self.parts.jobs.prepare( start )?;
		let job = prepared.id();
		instance.database.update( |tx| {
			let before = record::find( tx , one.account , id )?.ok_or_else( no_schedule )?;
			prepared.save( tx )?;
			let ran = Some( Timestamp::now() );
			let after = Schedule { job: Some( job ) , ran , ..before.clone() };
			record::put( tx , id , Some( &before ) , Some( &after ) )
		})?;
		self.parts.jobs.enter( prepared );
		Ok( Json::object( [ ( "job" , job.into() ) ] ) )
	}
}

/// Whether an undo takes a change back. It does not if whoever sends it keeps the schedule in line
/// with a doc, and does that again once the doc is as before.
fn is_step( input: &Input ) -> Result<bool , Failure> {
	match input.value( "undo" ) {
		None => Ok( true ) ,
		Some( _ ) => input.flag( "undo" ) ,
	}
}

/// Whose step a change is. One on the host's own screen is nobody's.
fn origin_of( call: &Call , is_undone: bool ) -> Option<Origin> {
	is_undone.then( || call.reach().ok().map( |reach| Origin::of( call , reach ) ) ).flatten()
}

/// Whether whoever came with a key could have made this one, as far as it was limited to some
/// collections and lambdas. Without a key there is no such limit.
fn is_within( reach: &Reach , instance: &Instance , one: &Schedule ) -> bool {
	if reach.key.is_none() || reach.alone.is_some() {
		return true;
	}
	let is_own = reach.run.is_some() && one.maker == Maker::Lambda( reach.piece );
	let runs = is_own || reach.lambdas.contains( &one.lambda );
	let reaches = |( name , does ): ( &String , &Does )| {
		reach.collections.get( name ).is_some_and( |most| does.is_within( *most ) )
	};
	let follows = match one.when {
		When::Changes( collection ) => instance.collections.by_id( collection ).is_none_or( |found| {
			reach.collections.get( &found.name ).is_some_and( |most| *most >= Access::Read )
		}) ,
		_ => true ,
	};
	runs && ( !reach.is_tight || follows && one.collections.iter().all( reaches ) )
}

fn is_for( reach: &Reach , instance: &Instance , one: &Schedule ) -> bool {
	one.app == reach.app
		&& is_within( reach , instance , one )
		&& match one.maker {
			Maker::Person => false ,
			_ if reach.run.is_none() => true ,
			Maker::Page => false ,
			Maker::Lambda( piece ) => piece == reach.piece ,
		}
}

/// How callers see one. Its input is only for its own person.
pub( super ) fn show( instance: &Instance , id: Uuid , one: &Schedule , is_own: bool ) -> Json {
	let when = match &one.when {
		When::Repeats( cron ) => ( "cron" , cron.as_str().into() ) ,
		When::Once( at ) => ( "at" , ( *at ).into() ) ,
		When::Changes( collection ) => {
			let found: Option<Arc<Collection>> = instance.collections.by_id( *collection );
			( "changes" , found.map( |one| one.name.clone() ).unwrap_or_default().into() )
		}
	};
	let does = one.collections.iter().map( |( name , does )| ( name.clone() , does.name().into() ) );
	let input = Json::parse( one.input.as_bytes() ).unwrap_or( Json::Null );
	let parts = [
		( "id" , id.into() ) ,
		( "name" , one.name.as_str().into() ) ,
		( "label" , one.label.clone().into() ) ,
		( "lambda" , one.lambda.as_str().into() ) ,
		when ,
		( "zone" , one.zone.as_str().into() ) ,
		( "collections" , Json::Object( does.collect() ) ) ,
		( "made_at" , one.made.into() ) ,
		( "paused" , one.paused.map( Paused::name ).into() ) ,
		( "next_at" , one.next.filter( |_| one.paused.is_none() ).into() ) ,
		( "job" , one.job.into() ) ,
		( "ran_at" , one.ran.into() ) ,
		( "skipped_at" , one.skipped.into() ) ,
	];
	Json::object( parts.into_iter().chain( is_own.then_some( ( "input" , input ) ) ) )
}
