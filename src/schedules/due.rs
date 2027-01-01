//! Finds what is due and starts it.

use std::collections::HashMap;
use std::collections::hash_map::Entry::{ Occupied , Vacant };
use std::sync::Arc;

use anyhow::Result;
use jiff::{ SignedDuration , Timestamp };
use tokio::sync::watch;

use super::record::{ self , Paused , Schedule , When };
use super::{ Alone , Schedules };
use crate::actions::{ self , About , Direction };
use crate::api_keys;
use crate::collections::Collection;
use crate::docs::Change;
use crate::encryption::Uuid;
use crate::jobs::{ From , Start };
use crate::json::{ Json , Object };
use crate::links;
use crate::log;
use crate::log::caught;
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

/// How many docs a trigger takes at once, and how many entries of a box. It goes on when their runs have ended.
const TAKEN: usize = 10;

/// How many can wait for one trigger.
const MOST_BEHIND: usize = 1000;

/// If the clock was further ahead than this, the next times that came from it are wrong.
const AHEAD_AT_MOST: SignedDuration = SignedDuration::from_hours( 2 );

/// How many triggers in a row can set one another off.
const DEEPEST: u32 = 5;

/// How long after a look that failed there is another one. Nothing else may lead to it.
const AFTER_FAILURE: SignedDuration = SignedDuration::from_secs( 10 );

/// The number of the last change in a collection, and one that grows with each entry of its boxes.
/// They stay apart, so that nothing in one hides something in the other. It is nothing for a
/// collection that is gone.
type State = Option<( u64 , u64 )>;

/// What is known of an instance, so that the disk is only read when something changed.
pub( super ) struct Known {
	feed: watch::Receiver<()> ,
	is_new: bool ,
	/// When it looks again as if it were new, after a look that failed.
	again: Option<Timestamp> ,
	/// What time it was at the last look.
	looked: Timestamp ,
	/// When the next schedule is due.
	next: Option<Timestamp> ,
	/// The triggers for which something changed, by their ID.
	waiting: HashMap<Uuid , Waiting> ,
	/// How the collection of each trigger was at the last look.
	seen: HashMap<Uuid , State> ,
}

/// What has become of whoever a schedule is for.
#[ derive( PartialEq , Eq ) ]
enum Standing {
	Good ,
	/// Their time is over for now.
	Away ,
	/// They cannot open the app.
	Closed ,
	/// The key that made it is not good any more.
	NoKey ,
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
		// What is due stays so, and runs once when that is over.
		if self.parts.people.maintenance_now().is_some() {
			return;
		}
		let mut soon = HashMap::new();
		for instance in self.parts.people.instances() {
			if instance.is_test || instance.removed().is_some() || self.parts.jobs.is_stopping()
			{
				continue;
			}
			if let Err( error ) = caught( || self.look( &instance , now , &mut soon ) ) {
				log!( "[error] the schedules of {}: {error:#}" , instance.short_name() );
				// Nothing else would lead to another look, if nobody saves anything.
				if let Some( known ) = self.lock().get_mut( &instance.id ) {
					known.again = Some( now + AFTER_FAILURE );
				}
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
		let ( is_due , has_changed , was_ahead ) = {
			let mut all = self.lock();
			let known = all.entry( instance.id ).or_insert_with( || Known {
				feed: instance.database.feed() ,
				is_new: true ,
				again: None ,
				looked: now ,
				next: None ,
				waiting: HashMap::new() ,
				seen: HashMap::new() ,
			});
			// A clock that was ahead must not keep it waiting.
			let is_again =
				known.again.is_some_and( |again| again <= now || again > now + AFTER_FAILURE );
			let is_new = std::mem::take( &mut known.is_new ) || is_again;
			if is_again {
				known.again = None;
			}
			let has_changed = known.feed.has_changed().unwrap_or( true ) || is_new;
			known.feed.mark_unchanged();
			let was_ahead = is_new || now + AHEAD_AT_MOST < known.looked;
			known.looked = now;
			( known.next.is_some_and( |next| next <= now + AHEAD ) , has_changed , was_ahead )
		};
		#[ cfg( test ) ]
		anyhow::ensure!( !self.is_disk_full.load( std::sync::atomic::Ordering::Relaxed ) , "no room" );
		if was_ahead {
			instance.database.update( |tx| record::mend( tx , now , AHEAD_AT_MOST ) )?;
		}
		if is_due || has_changed || was_ahead {
			// Those that cannot run stay due, and must not keep the others of the instance waiting.
			let ( due , next ) = instance.database.view( |tx| record::due( tx , now , usize::MAX ) )?;
			let ( mut started , mut failed ) = ( 0 , None );
			for ( account , id ) in due {
				if started == AT_ONCE {
					break;
				}
				match self.run_schedule( instance , ( account , id ) , now ) {
					Ok( is_started ) => started += usize::from( is_started ) ,
					Err( error ) => failed = Some( ( id , error ) ) ,
				}
			}
			if let Some( ( id , error ) ) = failed {
				log!( "[error] the schedule {id}: {error:#}" );
			}
			let ( coming , _ ) =
				instance.database.view( |tx| record::due( tx , now + AHEAD , AT_ONCE ) )?;
			// One that could not run is due still, although nothing changes until then.
			let next = if coming.is_empty() { next } else { Some( now ) };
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
		let mut boxes = HashMap::new();
		for ( id , trigger ) in instance.database.view( record::triggers )? {
			if !ready.contains( &id ) {
				continue;
			}
			match self.run_trigger( instance , id , trigger , now , &mut boxes ) {
				Ok( true ) => self.stop_waiting( instance.id , id ) ,
				Ok( false ) => {}
				// It waits on, and is in nobody's way.
				Err( error ) => log!( "[error] the trigger {id}: {error:#}" ) ,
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
			let mut all = Vec::new();
			for ( id , trigger ) in record::triggers( tx )? {
				let When::Changes( collection ) = trigger.when else { continue };
				all.push( ( id , collection ) );
			}
			let mut newest = links::entries_in( tx , &all.iter().map( |one| one.1 ).collect() )?;
			// Many triggers can wait for the same collection.
			let mut states = HashMap::new();
			for ( _ , collection ) in &all {
				if !states.contains_key( collection ) {
					let entries = newest.remove( collection ).unwrap_or_default();
					// One that is gone for good has nothing more, and its triggers are paused.
					let docs = Collection::find_state( tx , *collection )?;
					let state = docs.map( |docs| ( docs.newest_change , entries ) );
					states.insert( *collection , state );
				}
			}
			Ok( all.into_iter().map( |( id , of )| ( id , states[ &of ] ) ).collect::<Vec<_>>() )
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
		let message = match self.standing( one )? {
			Standing::Good => return Ok( () ) ,
			Standing::NoKey => {
				"The API key that made it was stopped or has ended. Make it again with another one."
			}
			_ => "Its app is closed to you, or it is gone." ,
		};
		Err( Failure::not_possible( message ).into() )
	}

	/// Whether an account is there and can open an app now.
	pub( crate ) fn is_open_for( &self , account: Uuid , app: Uuid ) -> Result<bool> {
		Ok( self.standing_of( account , app )? == Standing::Good )
	}

	fn standing( &self , one: &Schedule ) -> Result<Standing> {
		let found = self.standing_of( one.account , one.app )?;
		let Some( key ) = one.key.filter( |_| found == Standing::Good ) else { return Ok( found ) };
		let people = &self.parts.people;
		let is_good = people
			.database()
			.view( |tx| api_keys::is_good_for( tx , key , one.account , people.time() ) )?
			&& self
				.still_calls
				.get()
				.map_or( Ok( true ) , |ask| ask( key , one.account , one.app , &one.lambda ) )?;
		Ok( if is_good { found } else { Standing::NoKey } )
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

	/// Pauses it, and tells its person. One that somebody changed meanwhile goes on, because the
	/// reason can be gone with that.
	fn pause( &self , instance: &Instance , id: Uuid , one: &Schedule , why: Paused ) -> Result<()> {
		let is_paused = instance.database.update( |tx| {
			let before = record::find( tx , one.account , id )?;
			if before.as_ref() != Some( one ) {
				return Ok( false );
			}
			let after = Schedule { paused: Some( why ) , ..one.clone() };
			record::put( tx , id , before.as_ref() , Some( &after ) )?;
			Ok( true )
		})?;
		if !is_paused {
			return Ok( () );
		}
		let kind = match why {
			Paused::Flood => "told.schedule_flood" ,
			Paused::Key => "told.schedule_key" ,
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
			Standing::NoKey => {
				self.pause( instance , id , one , Paused::Key )?;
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

	/// Pauses one whose lambda is gone, and says whether that is done. Whatever else went wrong, such
	/// as a disk without room, goes by, and it stays due until then.
	fn not_prepared(
		&self ,
		instance: &Instance ,
		( id , one ): ( Uuid , &Schedule ) ,
		error: anyhow::Error ,
	) -> Result<bool> {
		match error.downcast_ref::<Failure>() {
			Some( failure ) if failure.status == 404 => {
				log!( "[schedule] {} cannot run: {error:#}" , one.lambda );
				self.pause( instance , id , one , Paused::Closed )?;
				Ok( true )
			}
			Some( _ ) => Ok( false ) ,
			None => Err( error ) ,
		}
	}

	/// Starts a schedule whose time has come, and says whether it did.
	fn run_schedule(
		&self ,
		instance: &Arc<Instance> ,
		( account , id ): ( Uuid , Uuid ) ,
		now: Timestamp ,
	) -> Result<bool> {
		let found = instance.database.view( |tx| record::find( tx , account , id ) )?;
		let Some( one ) = found else { return Ok( false ) };
		// The clock was behind meanwhile, and this time had its run before that.
		if one.next.zip( one.ran ).is_some_and( |( next , ran )| next <= ran && ran <= now )
			// What was missed since that run is made up for as always.
			&& let Some( next ) = one.ran.and_then( |ran| one.next_after( ran ) )
		{
			return instance.database.update( |tx| {
				let before = record::find( tx , account , id )?;
				if before.as_ref() == Some( &one ) {
					let after = Schedule { next: Some( next ) , ..one.clone() };
					record::put( tx , id , Some( &one ) , Some( &after ) )?;
				}
				Ok( false )
			});
		}
		if !self.can_run( instance , id , &one , now )? {
			return Ok( false );
		}
		let is_going = self.parts.jobs.going( id ) > 0;
		// Without room it stays due.
		if !is_going && !self.parts.jobs.has_room( account )? {
			return Ok( false );
		}
		let next = one.next_after( now.max( one.next.unwrap_or( now ) ) );
		// One for a single time has no other, so it waits for the one before it.
		if is_going && next.is_none() {
			return Ok( false );
		}
		let prepared = if is_going {
			None
		} else {
			let start = start_of( instance , ( id , &one ) , one.input.clone() , 0 );
			match self.parts.jobs.prepare( start ) {
				Ok( prepared ) => Some( prepared ) ,
				Err( error ) => {
					return self.not_prepared( instance , ( id , &one ) , error ).map( |_| false );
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
			after.next = next;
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
		let Some( prepared ) = prepared.filter( |_| is_saved ) else { return Ok( false ) };
		self.parts.jobs.enter( prepared );
		Ok( true )
	}

	/// Starts one job for each doc that changed. It says whether that was all of them.
	fn run_trigger(
		&self ,
		instance: &Arc<Instance> ,
		id: Uuid ,
		one: Schedule ,
		now: Timestamp ,
		boxes: &mut HashMap<Uuid , links::Looked> ,
	) -> Result<bool> {
		let When::Changes( collection ) = one.when else { return Ok( true ) };
		// The next ones wait where they are.
		if self.parts.jobs.going( id ) > 0 || !self.parts.jobs.has_room( one.account )? {
			return Ok( false );
		}
		let Some( collection ) = instance.collections.by_id( collection ) else {
			self.pause( instance , id , &one , Paused::Closed )?;
			return Ok( true );
		};
		if !self.can_run( instance , id , &one , now )? {
			return Ok( true );
		}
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
		let ( mut entries , mut more ) = ( one.entries , found.more );
		if !found.more {
			let looked = match boxes.entry( collection.id ) {
				Occupied( there ) => there.into_mut() ,
				Vacant( empty ) => {
					empty.insert( links::Looked::at( &instance.database , collection.id )? )
				}
			};
			let new = instance.database.view( |tx| {
				let whose = ( collection.id , one.account );
				links::entries_since( tx , instance , whose , looked , entries )
			})?;
			if new.len() > MOST_BEHIND {
				self.pause( instance , id , &one , Paused::Flood )?;
				return Ok( true );
			}
			for ( index , ( at , drop , entry ) ) in new.into_iter().enumerate() {
				// Those of the same time stay together, as the next look begins after it.
				if index >= TAKEN && at > entries {
					more = true;
					break;
				}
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
		Ok( is_saved && !more )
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
			Err( error ) => return self.not_prepared( instance , ( id , one ) , error ) ,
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
		alone: Some( Alone {
			id ,
			depth ,
			is_hook: false ,
			right: one.right.map( |right| right.id ) ,
			by: one.key ,
		}) ,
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
