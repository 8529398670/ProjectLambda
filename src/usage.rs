//! How much each app is used, and which calls failed. Both are counted in memory and written from
//! time to time, so that a call never waits for it. Of a use only the day is kept, and of a failed
//! call nothing that a page or lambda wrote.

use std::collections::{ BTreeMap , BTreeSet , HashMap , HashSet };
use std::mem::take;
use std::sync::mpsc::{ RecvTimeoutError , SyncSender , sync_channel };
use std::sync::{ Arc , Mutex , MutexGuard , PoisonError , Weak };
use std::thread;
use std::time::{ Duration , Instant };

use anyhow::{ Context as _ , Result };
use jiff::civil::Date;
use jiff::tz::TimeZone;
use jiff::{ SignedDuration , Timestamp };
use serde::{ Deserialize , Serialize };

use crate::api_keys::is_connector;
use crate::apps::Apps;
use crate::encryption::Uuid;
use crate::json::Json;
use crate::log;
use crate::log::caught;
use crate::owner::read_id_of;
use crate::people::{ Member , People , Rank };
use crate::store::{ FAILED_CALLS , LAST_USED , Tx , USAGE , WriteTx };
use crate::wire::{ Call , Caller , Failure , Input , Kind , Reach , Registry , Verb };

/// How often failed calls are written, and how often the counts are.
const EVERY: Duration = Duration::from_secs( 10 );
const COUNTS_EVERY: Duration = Duration::from_secs( 60 * 60 );
/// How many failed calls of an instance there are at most, and how long.
const MOST_FAILED: usize = 2000;
const FAILED_KEPT: SignedDuration = SignedDuration::from_hours( 30 * 24 );
/// How many of them wait to be written. More in such a short time say nothing new.
const MOST_WAITING: usize = 1000;
/// How many of them one answer has.
const SHOWN: u64 = 100;
/// After how many days without a use something counts as unused.
const UNUSED: i32 = 90;
/// Where the day is that the counting began.
const BEGAN: &[ u8 ] = b"began";

/// Pages and lambdas expect these and do the right thing by themselves.
const EXPECTED: [ &str; 8 ] = [
	"closed_now" ,
	"conflict" ,
	"key_expired" ,
	"locked" ,
	"read_only_now" ,
	"too_busy" ,
	"too_many_requests" ,
	"updating" ,
];

/// What a use came through, if it was nobody with a page open.
#[ derive( Clone , Copy , Debug , PartialEq , Eq , Hash ) ]
enum Way {
	Page ,
	Key( Uuid ) ,
	Link ,
	Schedule ,
	Hook ,
}

/// An app in an instance on a day.
type Place = ( Uuid , Uuid , i32 );

#[ derive( Default ) ]
struct Waiting {
	opened: BTreeMap<Place , BTreeSet<Uuid>> ,
	calls: HashMap<( Place , Way ) , Uses> ,
	/// Pages and lambdas that were used, and the names of collections in an instance.
	pieces: HashMap<Uuid , i32> ,
	collections: HashMap<( Uuid , String ) , i32> ,
	/// The ones that were marked today already.
	marked: HashSet<( Uuid , Uuid )> ,
	marked_on: i32 ,
	failed: Vec<( Uuid , Failed )> ,
	/// The instance of each of them.
	failed_in: Vec<Uuid> ,
}

/// What waits to be written.
#[ derive( Default ) ]
pub( crate ) struct Counts( Mutex<Waiting> );

#[ derive( Clone , Copy , Debug , Default , PartialEq , Eq , Serialize , Deserialize ) ]
#[ serde( default ) ]
struct Uses {
	calls: u64 ,
	errors: u64 ,
}

impl Uses {
	fn add( &mut self , other: Self ) {
		self.calls += other.calls;
		self.errors += other.errors;
	}

	fn to_json( self ) -> Json {
		Json::object( [ ( "calls" , self.calls.into() ) , ( "errors" , self.errors.into() ) ] )
	}
}

/// One day of an app in an instance.
#[ derive( Clone , Debug , Default , Serialize , Deserialize ) ]
#[ serde( default ) ]
struct Day {
	/// The accounts that opened it.
	opened: BTreeSet<Uuid> ,
	/// What pages asked for.
	pages: Uses ,
	/// The other ways in, by their names.
	others: BTreeMap<String , Uses> ,
}

/// A call that failed, without anything that somebody wrote.
#[ derive( Clone , Debug , Serialize , Deserialize ) ]
struct Failed {
	at: Timestamp ,
	app: Uuid ,
	piece: Uuid ,
	code: String ,
	account: Uuid ,
	#[ serde( default ) ]
	is_link: bool ,
	#[ serde( default ) ]
	is_key: bool ,
}

fn day_of( at: Timestamp , zone: &TimeZone ) -> i32 {
	let days = at.to_zoned_datetime( zone.clone() ).date().since( Date::constant( 1970 , 1 , 1 ) );
	days.map_or( 0 , |span| span.get_days() )
}

fn date_of( day: i32 ) -> Json {
	let date = Date::constant( 1970 , 1 , 1 ).checked_add( jiff::Span::new().days( day ) );
	date.map_or( Json::Null , |date| date.to_string().into() )
}

fn place_of( ( instance , app , day ): Place ) -> Vec<u8> {
	[ instance.as_bytes() , app.as_bytes() , &day.to_be_bytes()[ .. ] ].concat()
}

fn read_place( place: &[ u8 ] ) -> Result<Place> {
	let wrong = "the place of a day";
	let ( instance , rest ) = place.split_at_checked( 16 ).context( wrong )?;
	let ( app , day ) = rest.split_at_checked( 16 ).context( wrong )?;
	let day = i32::from_be_bytes( day.try_into().context( wrong )? );
	Ok( ( Uuid::from_slice( instance )? , Uuid::from_slice( app )? , day ) )
}

impl Counts {
	fn lock( &self ) -> MutexGuard<'_ , Waiting> {
		// Counts are right after each step.
		self.0.lock().unwrap_or_else( PoisonError::into_inner )
	}

	/// Somebody opened an app. The day is theirs.
	pub( crate ) fn opened( &self , member: &Member , app: Uuid , now: Timestamp ) {
		let zone = TimeZone::get( &member.time_zone ).unwrap_or( TimeZone::UTC );
		let place = ( member.instance , app , day_of( now , &zone ) );
		self.lock().opened.entry( place ).or_default().insert( member.id );
	}

	/// A page, a key, a link or a lambda used a verb.
	pub( crate ) fn ended( &self , id: Uuid , caller: &Caller , failure: Option<&Failure> ) {
		let way = match caller {
			Caller::Page( _ ) => Some( Way::Page ) ,
			Caller::Key( reach ) => reach.key.map( Way::Key ) ,
			Caller::Visitor( _ ) => Some( Way::Link ) ,
			// Its own call was counted.
			Caller::Lambda( _ ) => None ,
			Caller::Anyone( _ ) | Caller::Session( _ ) => return ,
		};
		if let Ok( reach ) = caller.reach()
			&& reach.trial.is_none()
		{
			self.count( id , reach , reach.piece , way , failure );
		}
	}

	/// A lambda ran once.
	pub( crate ) fn ran( &self , id: Uuid , reach: &Reach , lambda: Uuid , failure: Option<&Failure> ) {
		let way = reach.alone.filter( |_| reach.run.is_none() );
		let way = way.map( |alone| if alone.is_hook { Way::Hook } else { Way::Schedule } );
		self.count( id , reach , lambda , way , failure );
	}

	fn count(
		&self ,
		id: Uuid ,
		reach: &Reach ,
		piece: Uuid ,
		way: Option<Way> ,
		failure: Option<&Failure> ,
	) {
		let now = Timestamp::now();
		let day = day_of( now , &TimeZone::UTC );
		let code = failure.map( Failure::logged_code ).filter( |code| !EXPECTED.contains( code ) );
		let mut waiting = self.lock();
		if let Some( way ) = way {
			let uses = waiting.calls.entry( ( ( reach.instance , reach.app , day ) , way ) ).or_default();
			uses.add( Uses { calls: 1 , errors: u64::from( code.is_some() ) } );
		}
		if waiting.marked_on != day {
			waiting.marked.clear();
			waiting.marked_on = day;
		}
		if waiting.marked.insert( ( reach.instance , piece ) ) {
			waiting.pieces.insert( piece , day );
			for name in reach.collections.keys() {
				waiting.collections.insert( ( reach.instance , name.clone() ) , day );
			}
		}
		let Some( code ) = code else { return };
		// A lambda that failed is there already, and says more than the call of the page does.
		if waiting.failed.len() < MOST_WAITING
			&& !waiting.failed.iter().any( |( one , _ )| *one == id )
		{
			let failed = Failed {
				at: now ,
				app: reach.app ,
				piece ,
				code: code.to_owned() ,
				account: reach.account ,
				is_link: reach.visit.is_some() ,
				is_key: reach.key.is_some() ,
			};
			waiting.failed.push( ( id , failed ) );
			waiting.failed_in.push( reach.instance );
		}
	}
}

/// Forgets an account.
pub( crate ) fn forget_account( tx: &WriteTx , account: Uuid ) -> Result<()> {
	for ( place , mut day ) in tx.all::<Day>( USAGE )? {
		if day.opened.remove( &account ) {
			tx.put( USAGE , &place , &day )?;
		}
	}
	for ( place , failed ) in tx.all::<Failed>( FAILED_CALLS )? {
		if failed.account == account {
			tx.delete( FAILED_CALLS , &place )?;
		}
	}
	Ok( () )
}

/// Forgets an instance.
pub( crate ) fn purge( tx: &WriteTx , instance: Uuid ) -> Result<()> {
	tx.delete_all( USAGE , instance.as_bytes() )?;
	tx.delete_all( FAILED_CALLS , instance.as_bytes() )
}

pub struct Usage {
	people: Arc<People> ,
	apps: Arc<Apps> ,
	/// How long the counts of a day are kept, in days.
	keep: i32 ,
}

impl Usage {
	#[ must_use ]
	pub fn new( people: Arc<People> , apps: Arc<Apps> , keep: Duration ) -> Arc<Self> {
		let keep = i32::try_from( keep.as_secs() / ( 24 * 60 * 60 ) ).unwrap_or( i32::MAX );
		Arc::new( Self { people , apps , keep } )
	}

	/// Adds the verbs of this module.
	pub fn register( self: &Arc<Self> , registry: &mut Registry ) {
		type Run = fn( &Usage , &Call , &Input ) -> Result<Json>;
		let verbs: [ ( _ , Run ); 3 ] = [
			( "app_usage.list" , Self::list ) ,
			( "app_usage.unused" , Self::unused ) ,
			( "errors.list" , Self::errors ) ,
		];
		for ( name , run ) in verbs {
			let usage = Arc::clone( self );
			let verb =
				Verb { name , callers: &[ Kind::Session ] , changes: false , before_setup: false };
			registry.add( verb , move |call , input| run( &usage , call , input ) );
		}
	}

	/// Writes from now on, until what this gives is dropped, and then once more.
	///
	/// # Errors
	///
	/// If there can be no thread.
	pub fn start( self: &Arc<Self> ) -> Result<Writing> {
		let ( going , gone ) = sync_channel( 0 );
		let weak: Weak<Self> = Arc::downgrade( self );
		let thread = thread::Builder::new().name( "usage".to_owned() ).spawn( move || {
			let mut written = Instant::now();
			loop {
				let is_last = gone.recv_timeout( EVERY ) != Err( RecvTimeoutError::Timeout );
				let Some( usage ) = weak.upgrade() else { return };
				let is_time = is_last || written.elapsed() > COUNTS_EVERY;
				if let Err( error ) = caught( || usage.write( is_time ) ) {
					log!( "[error] counting what is used: {error:#}" );
				}
				if is_time {
					written = Instant::now();
				}
				if is_last {
					return;
				}
			}
		})?;
		Ok( Writing { going: Some( going ) , thread: Some( thread ) } )
	}

	/// Writes the failed calls, and the counts too if it is time for them.
	pub( crate ) fn write( &self , with_counts: bool ) -> Result<()> {
		let ( waiting , failed , failed_in ) = {
			let mut all = self.people.counts().lock();
			let ( failed , failed_in ) = ( take( &mut all.failed ) , take( &mut all.failed_in ) );
			let marked = ( take( &mut all.marked ) , all.marked_on );
			let waiting = if with_counts { take( &mut *all ) } else { Waiting::default() };
			( all.marked , all.marked_on ) = marked;
			( waiting , failed , failed_in )
		};
		let counts =
			|instance: Uuid| self.people.instance( instance ).is_some_and( |one| !one.is_test );
		if !failed.is_empty() {
			self.people.database().update( |tx| {
				for ( ( id , one ) , instance ) in failed.iter().zip( &failed_in ) {
					if counts( *instance ) {
						let at = one.at.as_millisecond().to_be_bytes();
						let place = [ instance.as_bytes() , &at[ .. ] , id.as_bytes() ].concat();
						tx.replace( FAILED_CALLS , &place , one )?;
					}
				}
				Ok( () )
			})?;
		}
		if !with_counts {
			return Ok( () );
		}
		let today = day_of( Timestamp::now() , &TimeZone::UTC );
		self.people.database().update( |tx| {
			if tx.get::<i32>( LAST_USED , BEGAN )?.is_none() {
				tx.put( LAST_USED , BEGAN , &today )?;
			}
			let change = |place: Place , work: &dyn Fn( &mut Day )| {
				if !counts( place.0 ) {
					return Ok( () );
				}
				let place = place_of( place );
				let mut day: Day = tx.get( USAGE , &place )?.unwrap_or_default();
				work( &mut day );
				tx.put( USAGE , &place , &day )
			};
			for ( place , accounts ) in &waiting.opened {
				change( *place , &|day| day.opened.extend( accounts ) )?;
			}
			for ( ( place , way ) , uses ) in &waiting.calls {
				let name = match way {
					Way::Page => None ,
					Way::Key( id ) if is_connector( tx , *id )? => Some( "connectors" ) ,
					Way::Key( _ ) => Some( "keys" ) ,
					Way::Link => Some( "links" ) ,
					Way::Schedule => Some( "schedules" ) ,
					Way::Hook => Some( "webhooks" ) ,
				};
				change( *place , &|day| match name {
					None => day.pages.add( *uses ) ,
					Some( name ) => day.others.entry( name.to_owned() ).or_default().add( *uses ) ,
				})?;
			}
			for ( id , day ) in &waiting.pieces {
				tx.replace( LAST_USED , id.as_bytes() , day )?;
			}
			for ( ( instance , name ) , day ) in &waiting.collections {
				let found = self.people.instance( *instance ).filter( |one| !one.is_test );
				if let Some( found ) = found.and_then( |one| one.collections.find( name ) ) {
					tx.replace( LAST_USED , found.id.as_bytes() , day )?;
				}
			}
			self.drop_old( tx , today )
		})
	}

	fn drop_old( &self , tx: &WriteTx , today: i32 ) -> Result<()> {
		for ( place , _ ) in tx.all::<Day>( USAGE )? {
			if read_place( &place )?.2 < today.saturating_sub( self.keep ) {
				tx.delete( USAGE , &place )?;
			}
		}
		let oldest = Timestamp::now() - FAILED_KEPT;
		let mut seen = HashMap::<Vec<u8> , usize>::new();
		for ( place , failed ) in tx.all::<Failed>( FAILED_CALLS )?.into_iter().rev() {
			let count = seen.entry( place[ ..16 ].to_vec() ).or_default();
			*count += 1;
			if *count > MOST_FAILED || failed.at < oldest {
				tx.delete( FAILED_CALLS , &place )?;
			}
		}
		Ok( () )
	}

	/// The instance that an input names, for its instance admins.
	fn managed( &self , call: &Call , input: &Input ) -> Result<Uuid> {
		let instance = read_id_of( input , "instance" )?;
		self.people.check_rank( call , instance , Rank::InstanceAdmin )?;
		Ok( instance )
	}

	/// How much each app of an instance is used.
	fn list( &self , call: &Call , input: &Input ) -> Result<Json> {
		let instance = self.managed( call , input )?;
		self.write( true )?;
		let today = day_of( Timestamp::now() , &TimeZone::UTC );
		let days = self
			.people
			.database()
			.view( |tx| tx.list::<Day>( USAGE , instance.as_bytes() , None , usize::MAX ) )?;
		let mut apps = BTreeMap::<Uuid , Vec<( i32 , Day )>>::new();
		for ( place , day ) in days {
			let ( _ , app , number ) = read_place( &place )?;
			apps.entry( app ).or_default().push( ( number , day ) );
		}
		let names: HashMap<_ , _> =
			self.people.accounts_of_instance( instance )?.into_iter().collect();
		let mut items = Vec::new();
		for ( app , name , _ ) in self.apps.in_instance( instance ) {
			let days = apps.remove( &app ).unwrap_or_default();
			let within = |most: i32| {
				let found = days.iter().filter( move |( number , _ )| *number > today - most );
				found.flat_map( |( _ , day )| &day.opened ).collect::<BTreeSet<_>>().len()
			};
			let ( mut pages , mut others ) = ( Uses::default() , BTreeMap::<&str , Uses>::new() );
			let mut who = BTreeMap::<Uuid , i32>::new();
			for ( number , day ) in &days {
				// The days are in order, so the last one stays.
				who.extend( day.opened.iter().map( |id| ( *id , *number ) ) );
				if *number > today - UNUSED {
					pages.add( day.pages );
					for ( way , uses ) in &day.others {
						others.entry( way ).or_default().add( *uses );
					}
				}
			}
			let last = who.values().max().map_or( Json::Null , |day| date_of( *day ) );
			let mut who: Vec<_> = who.into_iter().collect();
			who.sort_by_key( |( _ , day )| std::cmp::Reverse( *day ) );
			let who = who.into_iter().filter_map( |( id , day )| {
				let name = names.get( &id )?.clone();
				Some( Json::object( [
					( "id" , id.into() ) ,
					( "name" , name.into() ) ,
					( "day" , date_of( day ) ) ,
				]))
			});
			items.push( Json::object( [
				( "app" , app.into() ) ,
				( "name" , name.into() ) ,
				( "people_7" , ( within( 7 ) as u64 ).into() ) ,
				( "people_30" , ( within( 30 ) as u64 ).into() ) ,
				( "people_90" , ( within( 90 ) as u64 ).into() ) ,
				( "last" , last ) ,
				( "pages" , pages.to_json() ) ,
				(
					"others" ,
					Json::object( others.into_iter().map( |( way , uses )| ( way , uses.to_json() ) ) ) ,
				) ,
				( "who" , Json::List( who.collect() ) ) ,
			]));
		}
		let began = self.people.database().view( |tx| tx.get::<i32>( LAST_USED , BEGAN ) )?;
		Ok( Json::object( [
			( "items" , Json::List( items ) ) ,
			( "began" , began.map_or( Json::Null , date_of ) ) ,
		]))
	}

	/// Pages, lambdas and collections that are in no app and had no use for long.
	fn unused( &self , call: &Call , _: &Input ) -> Result<Json> {
		self.people.check_owner( call )?;
		self.write( true )?;
		let today = day_of( Timestamp::now() , &TimeZone::UTC );
		let used = self
			.people
			.database()
			.view( |tx| Ok( tx.all::<i32>( LAST_USED )?.into_iter().collect::<HashMap<_ , _>>() ) )?;
		let began = used.get( BEGAN ).copied().unwrap_or( today );
		let is_old = |last: Option<&i32>| *last.unwrap_or( &began ) <= today - UNUSED;
		let mut items = Vec::new();
		for ( id , name , kind , instance ) in self.apps.in_no_app() {
			let last = used.get( id.as_bytes() );
			if is_old( last ) {
				let instance = instance.and_then( |id| self.people.instance( id ) );
				items.push( Json::object( [
					( "id" , id.into() ) ,
					( "name" , name.into() ) ,
					( "kind" , kind.into() ) ,
					( "instance" , instance.map( |one| one.to_json() ).into() ) ,
					( "last" , last.map_or( Json::Null , |day| date_of( *day ) ) ) ,
				]));
			}
		}
		Ok( Json::object( [ ( "items" , Json::List( items ) ) , ( "began" , date_of( began ) ) ] ) )
	}

	/// The calls of an instance that failed, the newest first.
	fn errors( &self , call: &Call , input: &Input ) -> Result<Json> {
		let instance = self.managed( call , input )?;
		self.write( false )?;
		let request = input.optional_text( "request" )?.map( str::parse::<Uuid> ).transpose();
		let request =
			request.map_err( |_| Failure::bad_input( "request" , "request must be a UUID." ) )?;
		let cursor = input.optional_text( "cursor" )?.filter( |text| !text.is_empty() );
		let cursor = cursor.map( str::parse::<Mark> ).transpose();
		let cursor =
			cursor.map_err( |_| Failure::bad_input( "cursor" , "That cursor is not good." ) )?;
		let before = cursor.map( |mark| [ instance.as_bytes() , &mark.0[ .. ] ].concat() );
		let found = self.people.database().view( |tx: &Tx| {
			let most = if request.is_some() { usize::MAX } else { usize::try_from( SHOWN )? + 1 };
			tx.list_back::<Failed>( FAILED_CALLS , instance.as_bytes() , before.as_deref() , most )
		})?;
		let names: HashMap<_ , _> =
			self.people.accounts_of_instance( instance )?.into_iter().collect();
		let pieces = self.apps.pieces().records( self.people.database() )?;
		let ( mut items , mut next ) = ( Vec::new() , None );
		for ( place , failed ) in found {
			let id = Uuid::from_slice( &place[ 24.. ] )?;
			if request.is_some_and( |wanted| wanted != id ) {
				continue;
			}
			if items.len() as u64 == SHOWN {
				break;
			}
			next = Some( Mark( place[ 16.. ].try_into()? ) );
			let piece = pieces.iter().find( |( id , _ )| *id == failed.piece );
			items.push( Json::object( [
				( "request" , id.into() ) ,
				( "at" , failed.at.into() ) ,
				( "app" , self.apps.name_of( failed.app ).into() ) ,
				( "piece" , piece.map( |( _ , one )| one.folder() ).into() ) ,
				( "code" , failed.code.into() ) ,
				( "account" , failed.account.into() ) ,
				( "name" , names.get( &failed.account ).cloned().into() ) ,
				( "is_link" , failed.is_link.into() ) ,
				( "is_key" , failed.is_key.into() ) ,
			]));
		}
		let next = next.filter( |_| items.len() as u64 == SHOWN );
		let next = next.map( |mark| mark.to_string() ).unwrap_or_default();
		Ok( Json::object( [ ( "items" , Json::List( items ) ) , ( "next" , next.into() ) ] ) )
	}
}

/// The place of a failed call in its instance.
struct Mark( [ u8; 24 ] );

impl std::fmt::Display for Mark {
	fn fmt( &self , out: &mut std::fmt::Formatter<'_> ) -> std::fmt::Result {
		self.0.iter().try_for_each( |byte| write!( out , "{byte:02x}" ) )
	}
}

impl std::str::FromStr for Mark {
	type Err = anyhow::Error;

	fn from_str( text: &str ) -> Result<Self> {
		anyhow::ensure!( text.len() == 48 && text.is_ascii() , "it has another length" );
		let mut all = [ 0; 24 ];
		for ( at , byte ) in all.iter_mut().enumerate() {
			*byte = u8::from_str_radix( &text[ 2 * at..2 * at + 2 ] , 16 )?;
		}
		Ok( Self( all ) )
	}
}

/// What was counted is written once more when this is dropped.
pub struct Writing {
	going: Option<SyncSender<()>> ,
	thread: Option<thread::JoinHandle<()>> ,
}

impl Drop for Writing {
	fn drop( &mut self ) {
		drop( self.going.take() );
		if let Some( thread ) = self.thread.take() {
			drop( thread.join() );
		}
	}
}
