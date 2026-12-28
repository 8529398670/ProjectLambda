//! Finds what is due and starts it.

use std::collections::HashMap;
use std::sync::Arc;

use anyhow::Result;
use jiff::{ SignedDuration , Timestamp };
use tokio::sync::watch;

use super::record::{ self , Paused , Schedule , When };
use super::{ Alone , Schedules };
use crate::actions::{ self , About , Direction };
use crate::collections::Collection;
use crate::docs::Change;
use crate::encryption::Uuid;
use crate::jobs::{ From , Start };
use crate::json::{ Json , Object };
use crate::links;
use crate::log;
use crate::people::Instance;
use crate::wire::{ Access , Failure , Reach };

/// How many schedules start at once. The others follow a moment later.
const AT_ONCE: usize = 50;

/// How long before a run a sandbox is made ready.
const AHEAD: SignedDuration = SignedDuration::from_mins( 2 );

/// A trigger runs this long after the last change in its collection, and at the latest this long
/// after the first one.
const QUIET: SignedDuration = SignedDuration::from_secs( 3 );
const LONGEST_WAIT: SignedDuration = SignedDuration::from_secs( 30 );

/// How many docs a trigger takes at once. It goes on when their runs have ended.
const TAKEN: usize = 10;

/// How many can wait for one trigger.
const MOST_BEHIND: usize = 1000;

/// How many triggers in a row can set one another off.
const DEEPEST: u32 = 5;

/// What is known of an instance, so that the disk is only read when something changed.
pub( super ) struct Known {
	feed: watch::Receiver<()> ,
	is_new: bool ,
	/// When the next schedule is due.
	next: Option<Timestamp> ,
	/// The triggers for which something changed, by their ID.
	waiting: HashMap<Uuid , Waiting> ,
	/// The number of the last change of each collection that a trigger is for.
	seen: HashMap<Uuid , u64> ,
}

/// What has become of whoever a schedule is for.
#[ derive( PartialEq , Eq ) ]
enum Standing {
	Good ,
	/// Their time is over for now.
	Away ,
	/// They cannot open the app.
	Closed ,
	Gone ,
}

/// Since when a trigger waits for its collection to be quiet.
struct Waiting {
	first: Timestamp ,
	last: Timestamp ,
}

impl Waiting {
	fn is_ready( &self , now: Timestamp ) -> bool {
		// Also if somebody has set the clock back.
		let passed = |since: Timestamp , time| now.duration_since( since ).abs() >= time;
		passed( self.last , QUIET ) || passed( self.first , LONGEST_WAIT )
	}
}

impl Schedules {
	/// Starts everything that is due.
	pub( crate ) fn round( &self , now: Timestamp ) {
		let mut soon = HashMap::new();
		for instance in self.parts.people.instances() {
			if instance.is_test || instance.removed().is_some() || self.parts.jobs.is_stopping()
			{
				continue;
			}
			if let Err( error ) = self.look( &instance , now , &mut soon ) {
				log!( "[error] the schedules of {}: {error:#}" , instance.short_name() );
			}
		}
		self.parts.sandboxes.expect( &soon );
	}

	fn look(
		&self ,
		instance: &Arc<Instance> ,
		now: Timestamp ,
		soon: &mut HashMap<Uuid , usize> ,
	) -> Result<()> {
		let ( is_due , has_changed ) = {
			let mut all = self.lock();
			let known = all.entry( instance.id ).or_insert_with( || Known {
				feed: instance.database.feed() ,
				is_new: true ,
				next: None ,
				waiting: HashMap::new() ,
				seen: HashMap::new() ,
			});
			let is_new = std::mem::take( &mut known.is_new );
			let has_changed = known.feed.has_changed().unwrap_or( true ) || is_new;
			known.feed.mark_unchanged();
			( known.next.is_some_and( |next| next <= now + AHEAD ) , has_changed )
		};
		if is_due || has_changed {
			let ( due , next ) = instance.database.view( |tx| record::due( tx , now , AT_ONCE ) )?;
			for ( account , id ) in due {
				self.run_schedule( instance , ( account , id ) , now )?;
			}
			let ( coming , _ ) =
				instance.database.view( |tx| record::due( tx , now + AHEAD , AT_ONCE ) )?;
			for ( account , id ) in coming {
				let found = instance.database.view( |tx| record::find( tx , account , id ) )?;
				if let Some( found ) = found
					&& let Ok( lambda ) = self.parts.apps.pieces().find_in(
						None ,
						&found.lambda ,
						crate::pieces::PieceKind::Lambda ,
					) {
					*soon.entry( lambda.id ).or_default() += 1;
				}
			}
			if let Some( known ) = self.lock().get_mut( &instance.id ) {
				known.next = next;
			}
		}
		if has_changed {
			self.note_changes( instance , now )?;
		}
		let ready: Vec<_> = {
			let all = self.lock();
			let waiting = all.get( &instance.id ).map( |known| &known.waiting );
			let ready = waiting.into_iter().flatten().filter( |( _ , one )| one.is_ready( now ) );
			ready.map( |( id , _ )| *id ).collect()
		};
		if ready.is_empty() {
			return Ok( () );
		}
		for ( id , trigger ) in instance.database.view( record::triggers )? {
			if ready.contains( &id ) && self.run_trigger( instance , id , trigger , now )? {
				self.stop_waiting( instance.id , id );
			}
		}
		Ok( () )
	}

	fn stop_waiting( &self , instance: Uuid , id: Uuid ) {
		if let Some( known ) = self.lock().get_mut( &instance ) {
			known.waiting.remove( &id );
		}
	}

	/// Looks which triggers have to look at their collections.
	fn note_changes( &self , instance: &Instance , now: Timestamp ) -> Result<()> {
		let found = instance.database.view( |tx| {
			let mut found = Vec::new();
			for ( id , trigger ) in record::triggers( tx )? {
				let When::Changes( collection ) = trigger.when else { continue };
				let docs = Collection::state( tx , collection )?.newest_change;
				let entries = links::entries_in( tx , collection )?;
				found.push( ( id , docs.wrapping_add( entries ) ) );
			}
			Ok( found )
		})?;
		let mut all = self.lock();
		let Some( known ) = all.get_mut( &instance.id ) else { return Ok( () ) };
		known.waiting.retain( |id , _| found.iter().any( |( other , _ )| other == id ) );
		known.seen.retain( |id , _| found.iter().any( |( other , _ )| other == id ) );
		for ( id , newest ) in found {
			// One that is new here looks at once, because the host can have been down.
			if known.seen.insert( id , newest ) != Some( newest ) {
				let waiting = known.waiting.entry( id );
				waiting.or_insert( Waiting { first: now , last: now } ).last = now;
			}
		}
		Ok( () )
	}

	/// Refuses to run one whose person cannot open its app any more.
	pub( super ) fn check_open( &self , one: &Schedule ) -> Result<()> {
		if self.standing( one )? == Standing::Good {
			return Ok( () );
		}
		Err( Failure::not_possible( "Its app is closed to you, or it is gone." ).into() )
	}

	/// Whether an account is there and can open an app now.
	pub( crate ) fn is_open_for( &self , account: Uuid , app: Uuid ) -> Result<bool> {
		Ok( self.standing_of( account , app )? == Standing::Good )
	}

	fn standing( &self , one: &Schedule ) -> Result<Standing> {
		self.standing_of( one.account , one.app )
	}

	fn standing_of( &self , account: Uuid , app: Uuid ) -> Result<Standing> {
		let people = &self.parts.people;
		if people.database().view( |tx| people.is_there( tx , account ) ).is_err() {
			return Ok( Standing::Gone );
		}
		// An app can have been removed as a whole.
		if self.parts.apps.name_of( app ).is_none() {
			return Ok( Standing::Closed );
		}
		let member = people.member_in( account )?;
		Ok( if member.is_over {
			Standing::Away
		} else if people.may_open( &member , app )? {
			Standing::Good
		} else {
			Standing::Closed
		})
	}

	/// Pauses it, and tells its person.
	fn pause( &self , instance: &Instance , id: Uuid , one: &Schedule , why: Paused ) -> Result<()> {
		instance.database.update( |tx| {
			let Some( before ) = record::find( tx , one.account , id )? else { return Ok( () ) };
			let after = Schedule { paused: Some( why ) , ..before.clone() };
			record::put( tx , id , Some( &before ) , Some( &after ) )
		})?;
		let kind = match why {
			Paused::Flood => "told.schedule_flood" ,
			_ => "told.schedule_closed" ,
		};
		self.tell( one.account , kind , one.shown_name() , id )
	}

	/// Checks that one can run, and pauses or removes it if not. The time of somebody can be over,
	/// and all of theirs goes on when they get a later date. It is let go by until then.
	fn can_run(
		&self ,
		instance: &Instance ,
		id: Uuid ,
		one: &Schedule ,
		now: Timestamp ,
	) -> Result<bool> {
		match self.standing( one )? {
			Standing::Good => Ok( true ) ,
			Standing::Closed => {
				self.pause( instance , id , one , Paused::Closed )?;
				Ok( false )
			}
			Standing::Away => {
				let mut newest = one.clone();
				self.begin_now( instance , &mut newest )?;
				instance.database.update( |tx| {
					let Some( before ) = record::find( tx , one.account , id )? else {
						return Ok( () );
					};
					let next = before.next_after( now.max( before.next.unwrap_or( now ) ) );
					let Schedule { position , looked , entries , .. } = newest;
					let after = Schedule { next , position , looked , entries , ..before.clone() };
					let is_left = after.is_trigger() || after.next.is_some();
					record::put( tx , id , Some( &before ) , is_left.then_some( &after ) )
				})?;
				Ok( false )
			}
			Standing::Gone => {
				instance.database.update( |tx| {
					let before = record::find( tx , one.account , id )?;
					record::put( tx , id , before.as_ref() , None )
				})?;
				Ok( false )
			}
		}
	}

	/// Starts a schedule whose time has come.
	fn run_schedule(
		&self ,
		instance: &Arc<Instance> ,
		( account , id ): ( Uuid , Uuid ) ,
		now: Timestamp ,
	) -> Result<()> {
		let found = instance.database.view( |tx| record::find( tx , account , id ) )?;
		let Some( one ) = found else { return Ok( () ) };
		if !self.can_run( instance , id , &one , now )? {
			return Ok( () );
		}
		let is_going = self.parts.jobs.going( id ) > 0;
		// Without room it stays due.
		if !is_going && !self.parts.jobs.has_room( account )? {
			return Ok( () );
		}
		let prepared = if is_going {
			None
		} else {
			let start = start_of( instance , ( id , &one ) , one.input.clone() , 0 );
			match self.parts.jobs.prepare( start ) {
				Ok( prepared ) => Some( prepared ) ,
				Err( error ) => {
					log!( "[schedule] {} cannot run: {error:#}" , one.lambda );
					return self.pause( instance , id , &one , Paused::Closed );
				}
			}
		};
		let is_saved = instance.database.update( |tx| {
			let Some( before ) = record::find( tx , account , id )? else { return Ok( false ) };
			// Somebody can have changed it since.
			if before != one {
				return Ok( false );
			}
			let mut after = before.clone();
			// The clock can have been set back.
			after.next = before.next_after( now.max( before.next.unwrap_or( now ) ) );
			if let Some( prepared ) = &prepared {
				prepared.save( tx )?;
				( after.job , after.ran ) = ( Some( prepared.id() ) , Some( now ) );
			} else {
				after.skipped = Some( now );
			}
			// One for a single time is done.
			let after = Some( after ).filter( |after| after.next.is_some() );
			record::put( tx , id , Some( &before ) , after.as_ref() )?;
			Ok( true )
		})?;
		if let ( true , Some( prepared ) ) = ( is_saved , prepared ) {
			self.parts.jobs.enter( prepared );
		}
		Ok( () )
	}

	/// Starts one job for each doc that changed. It says whether that was all of them.
	fn run_trigger(
		&self ,
		instance: &Arc<Instance> ,
		id: Uuid ,
		one: Schedule ,
		now: Timestamp ,
	) -> Result<bool> {
		let When::Changes( collection ) = one.when else { return Ok( true ) };
		// The next ones wait where they are.
		if self.parts.jobs.going( id ) > 0 || !self.parts.jobs.has_room( one.account )? {
			return Ok( false );
		}
		if !self.can_run( instance , id , &one , now )? {
			return Ok( true );
		}
		let Some( collection ) = instance.collections.by_id( collection ) else {
			self.pause( instance , id , &one , Paused::Closed )?;
			return Ok( true );
		};
		let reach = Arc::new( reach_of( instance.id , &one , &collection.name ) );
		let docs = &self.parts.docs;
		// What was made a moment ago can have been saved after this looked last.
		let since = one.looked - QUIET;
		let found = docs.changes_for( &reach , &collection , &one.position , since , TAKEN )?;
		if found.is_anew {
			// The host was put back to an earlier time, and nobody knows what ran already.
			let position = docs.position_now( &reach , &collection )?;
			let after = Schedule { position , looked: now , ..one.clone() };
			return self.move_on( instance , id , &one , after , Vec::new() );
		}
		if found.more {
			let rest =
				docs.changes_for( &reach , &collection , &found.next , since , MOST_BEHIND + 1 )?;
			if rest.items.len() > MOST_BEHIND {
				self.pause( instance , id , &one , Paused::Flood )?;
				return Ok( true );
			}
		}
		let mut starts = Vec::new();
		for change in found.items {
			let made_by = instance.database.view( |tx| actions::find( tx , change.action ) )?;
			let ( maker , depth , undoes ) =
				made_by.map_or( ( None , 0 , None ) , |by| ( by.maker.key() , by.depth , by.undoes ) );
			// Its own changes are nothing new, and two that set each other off come to an end.
			if maker == Some( id ) || depth >= DEEPEST {
				continue;
			}
			let input = input_of( &one.input , of_change( &change , undoes.map( |( _ , way )| way ) ) )?;
			starts.push( ( input , depth + 1 ) );
		}
		let mut entries = one.entries;
		if !found.more {
			let new = instance.database.view( |tx| {
				links::entries_since( tx , instance , ( collection.id , one.account ) , entries )
			})?;
			if new.len() > MOST_BEHIND {
				self.pause( instance , id , &one , Paused::Flood )?;
				return Ok( true );
			}
			for ( at , drop , entry ) in new {
				entries = entries.max( at );
				let what = vec![
					( "what" , "entry".into() ) ,
					( "box" , drop.into() ) ,
					( "entry" , entry.into() ) ,
				];
				starts.push( ( input_of( &one.input , what )? , 1 ) );
			}
		}
		// The time of a part stays, so that what was made meanwhile still counts as new.
		let looked = if found.more { one.looked } else { now };
		let after = Schedule { position: found.next , looked , entries , ..one.clone() };
		let is_saved = self.move_on( instance , id , &one , after , starts )?;
		Ok( is_saved && !found.more )
	}

	/// Saves how far a trigger is, together with the jobs that this led to. If somebody changed it
	/// meanwhile, it does nothing, and says so.
	fn move_on(
		&self ,
		instance: &Arc<Instance> ,
		id: Uuid ,
		one: &Schedule ,
		mut after: Schedule ,
		starts: Vec<( String , u32 )> ,
	) -> Result<bool> {
		if after.position == one.position && starts.is_empty() {
			return Ok( true );
		}
		let prepared = starts.into_iter().map( |( input , depth )| {
			self.parts.jobs.prepare( start_of( instance , ( id , one ) , input , depth ) )
		});
		let prepared = match prepared.collect::<Result<Vec<_>>>() {
			Ok( prepared ) => prepared ,
			Err( error ) => {
				log!( "[schedule] {} cannot run: {error:#}" , one.lambda );
				self.pause( instance , id , one , Paused::Closed )?;
				return Ok( true );
			}
		};
		let is_saved = instance.database.update( |tx| {
			let Some( before ) = record::find( tx , one.account , id )? else { return Ok( false ) };
			if before != *one {
				return Ok( false );
			}
			for one in &prepared {
				one.save( tx )?;
			}
			if let Some( last ) = prepared.last() {
				( after.job , after.ran ) = ( Some( last.id() ) , Some( Timestamp::now() ) );
			}
			record::put( tx , id , Some( &before ) , Some( &after ) )?;
			Ok( true )
		})?;
		if is_saved {
			for one in prepared {
				self.parts.jobs.enter( one );
			}
		}
		Ok( is_saved )
	}
}

/// What a trigger reaches to look at its collection.
pub( super ) fn reach_of( instance: Uuid , one: &Schedule , collection: &str ) -> Reach {
	Reach {
		app: one.app ,
		collections: [ ( collection.to_owned() , Access::Read ) ].into() ,
		..Reach::of_host( instance , one.account )
	}
}

/// The job of one run. The changes of each are an action of their own, which nobody takes back by
/// accident.
pub( super ) fn start_of<'a>(
	instance: &'a Arc<Instance> ,
	( id , one ): ( Uuid , &'a Schedule ) ,
	input: String ,
	depth: u32 ,
) -> Start<'a> {
	let action = Uuid::random();
	let reached = one.collections.iter();
	let reached = reached.map( |( name , does )| ( name.clone() , Access::from( *does ) ) ).collect();
	Start {
		instance ,
		account: one.account ,
		app: one.app ,
		page: one.page ,
		lambda: &one.lambda ,
		from: From::of( id , ( one.shown_name() , &one.repo ) , &reached ) ,
		input ,
		depth: 0 ,
		key: Some( id ) ,
		alone: Some( Alone { id , depth , is_hook: false , right: one.right.map( |right| right.id ) } ) ,
		is_tight: true ,
		is_quiet: one.right.is_some() ,
		action ,
		within: About {
			part_of: Some( action ) ,
			browser: one.shown_name().to_owned() ,
			..About::default()
		}
		.cut() ,
	}
}

type Fields = Vec<( &'static str , Json )>;

fn of_change( change: &Change , undoes: Option<Direction> ) -> Fields {
	vec![
		( "what" , change.what.into() ) ,
		( "doc" , change.id.as_str().into() ) ,
		( "uuid" , change.uuid.into() ) ,
		( "revision" , change.revision.into() ) ,
		( "undo" , undoes.map( |way| if way == Direction::Undo { "undo" } else { "redo" } ).into() ) ,
	]
}

/// What was chosen for a trigger, with a word for what set it off, if there is one.
pub( super ) fn with_what( own: &str , what: Option<&str> ) -> Result<String> {
	match what {
		Some( what ) => input_of( own , vec![ ( "what" , what.into() ) ] ) ,
		None => Ok( own.to_owned() ) ,
	}
}

/// What was chosen for a trigger, and what set it off.
fn input_of( own: &str , fields: Fields ) -> Result<String> {
	let mut input = match Json::parse( own.as_bytes() ) {
		Ok( Json::Object( input ) ) => input ,
		_ => Object::new() ,
	};
	input.extend( fields.into_iter().map( |( name , value )| ( name.to_owned() , value ) ) );
	Ok( Json::Object( input ).to_string() )
}
