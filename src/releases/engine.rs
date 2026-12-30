//! Looks at the repos and brings what is new in them to life, on a thread of its own. Commands
//! leave their wishes in its inbox.

use std::collections::{ BTreeMap , BTreeSet , HashMap , HashSet };
use std::path::PathBuf;
use std::sync::mpsc::{ Receiver , RecvTimeoutError , SyncSender , sync_channel };
use std::sync::{ Arc , Condvar , Mutex , MutexGuard , PoisonError };
use std::thread::{ self , JoinHandle };
use std::time::{ Duration , Instant };

use anyhow::{ Result , anyhow };
use jiff::civil::Date;
use jiff::{ Timestamp , ZonedDateTime };
use serde::{ Deserialize , Serialize };

use super::build::{ Builder , Report , Settings };
use super::record::{ self , Release , State };
use crate::apps::Apps;
use crate::attached::Attached;
use crate::config::edit::New;
use crate::config::units::{ MB , size_text };
use crate::config::{ self , Hidden , Repo , Source };
use crate::disk::Stage;
use crate::docs::Docs;
use crate::encryption::Uuid;
use crate::json::Json;
use crate::lambdas::{ Lambdas , Tester };
use crate::log;
use crate::log::caught;
use crate::logs::{ Line , Logs };
use crate::names::is_plain;
use crate::people::People;
use crate::pieces::records::versions;
use crate::pieces::{ Piece , PieceKind , Pieces };
use crate::repos::Repos;
use crate::runner::{ Kept , Runner };
use crate::sandboxes::Sandboxes;
use crate::store::{ Database , REPOS };
use crate::web::Files;

/// The longest that the thread sleeps. It also looks for images that are old.
const LONGEST_SLEEP: Duration = Duration::from_secs( 60 );
/// How long it waits after an error of the host itself.
const AFTER_ERROR: Duration = Duration::from_secs( 30 );

/// How far back the log of a build is looked for, and how many lines of it are given.
const LOGS_LAST: Duration = Duration::from_secs( 60 * 24 * 60 * 60 );
const MOST_OF_LOG: usize = 2000;

/// How long the end of the host waits for it.
const LONGEST_END: Duration = Duration::from_secs( 5 );

/// The hours of the night in which images are built again.
const NIGHT: std::ops::Range<i8> = 2..5;
/// Those that are due are spread over this many nights.
const NIGHTS: usize = 7;

/// The parts of the host that a release changes or needs.
pub struct Host {
	pub people: Arc<People> ,
	pub apps: Arc<Apps> ,
	pub lambdas: Arc<Lambdas> ,
	pub docs: Arc<Docs> ,
	/// The files that are attached to docs.
	pub attached: Arc<Attached> ,
	pub sandboxes: Arc<Sandboxes> ,
	pub runner: Arc<dyn Runner> ,
	pub logs: Arc<Logs> ,
	pub files: Arc<Files> ,
	/// The host's own `config.yaml`.
	pub config_file: PathBuf ,
}

/// Makes releases.
pub struct Engine {
	pub( super ) host: Host ,
	pub( super ) settings: Settings ,
	pub( super ) builder: Builder ,
	pub( super ) tester: Tester ,
	inbox: Mutex<Inbox> ,
	bell: Condvar ,
	/// Held as long as something is done.
	work: Mutex<Work> ,
}

/// What others want, and what they can know without waiting.
#[ derive( Default ) ]
struct Inbox {
	is_stopped: bool ,
	orders: Vec<( Order , SyncSender<Json> )> ,
	/// The repos to look at now. None stands for all.
	hurry: Vec<Option<String>> ,
	repos: Option<Vec<Repo>> ,
	/// How often someone asked for a look at all repos, and up to which of these all is done.
	asked: u64 ,
	done: u64 ,
	/// Why each repo cannot be read, if so.
	problems: BTreeMap<String , Option<String>> ,
	/// What signs the webhooks of each.
	secrets: HashMap<String , Hidden> ,
}

/// What the owner can ask for. The names are those of lambdas and pages.
#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub enum Order {
	/// Build the image again, or try again what has failed.
	Build { name: String , is_fresh: bool } ,
	/// Go back to the version before, or to the one of a commit, and stay there.
	GoBack { name: String , commit: Option<String> } ,
	/// Take new commits again.
	Follow { name: String } ,
}

/// What only the one who works needs.
pub( super ) struct Work {
	pub repos: Repos ,
	/// Whether something may have to be released.
	pub is_due: bool ,
	/// The repos that have got something new since the round began.
	pub newer: BTreeSet<String> ,
	/// The newest release of each repo.
	pub releases: BTreeMap<String , Release> ,
	/// The lambda whose image the owner wants now, whether it is a fresh one, and what came out.
	pub wanted: Option<( Uuid , bool )> ,
	pub report: Option<Report> ,
	/// The images that were built again this night.
	night: ( Option<Date> , HashSet<Uuid> ) ,
	/// How much room there was on the disk the last time.
	stage: Stage ,
}

/// What `host.db` has of a repo.
#[ derive( Clone , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
pub( super ) struct Done {
	/// The last commit whose release is done.
	pub commit: String ,
	pub at: Timestamp ,
}

/// Ends the thread when it goes.
pub struct Running {
	engine: Arc<Engine> ,
	thread: Option<JoinHandle<()>> ,
}

impl Drop for Running {
	fn drop( &mut self ) {
		self.engine.stop();
		if let Some( thread ) = self.thread.take() {
			// One that gets a repo can take longer. It ends with the host.
			let ends = Instant::now() + LONGEST_END;
			while !thread.is_finished() && Instant::now() < ends {
				thread::sleep( Duration::from_millis( 20 ) );
			}
		}
	}
}

fn lock<T>( one: &Mutex<T> ) -> MutexGuard<'_ , T> {
	// Whatever a panic leaves half done is done again from what the database has.
	one.lock().unwrap_or_else( PoisonError::into_inner )
}

fn secrets_of( repos: &[ Repo ] ) -> HashMap<String , Hidden> {
	repos.iter()
		.filter_map( |repo| Some( ( repo.name.clone() , repo.webhook_secret.clone()? ) ) )
		.collect()
}

fn problem( text: impl Into<String> ) -> Json {
	Json::object( [ ( "problem" , text.into().into() ) ] )
}

impl Engine {
	/// Prepares everything, and undoes a check that a stop has cut short.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn new( host: Host , settings: Settings , repos: Vec<Repo> ) -> Result<Arc<Self>> {
		let ( instance , account ) = host.people.test_user()?;
		if instance.database.undo()? {
			host.docs.forget( &instance );
			host.attached.sweep( &instance )?;
		}
		let builder = Builder::new(
			settings.clone() ,
			Arc::clone( &host.runner ) ,
			Arc::clone( &host.sandboxes ) ,
		);
		let inbox = Inbox {
			secrets: secrets_of( &repos ) ,
			problems: repos.iter().map( |repo| ( repo.name.clone() , None ) ).collect() ,
			// So that a wait right after the start waits for the first look.
			asked: 1 ,
			..Inbox::default()
		};
		let work = Work {
			repos: Repos::new( &settings.data_dir , repos ) ,
			is_due: true ,
			newer: BTreeSet::new() ,
			releases: BTreeMap::new() ,
			wanted: None ,
			report: None ,
			night: Default::default() ,
			stage: Stage::Good ,
		};
		let engine = Self {
			host ,
			settings ,
			builder ,
			tester: Tester { instance , account } ,
			inbox: Mutex::new( inbox ) ,
			bell: Condvar::new() ,
			work: Mutex::new( work ) ,
		};
		Ok( Arc::new( engine ) )
	}

	/// Starts to look at the repos.
	///
	/// # Errors
	///
	/// If there can be no thread.
	pub fn start( self: &Arc<Self> ) -> Result<Running> {
		let engine = Arc::clone( self );
		let run = move || {
			while !engine.is_stopped() {
				let wait =
					caught( || engine.turn( &ZonedDateTime::now() ) ).unwrap_or_else( |error| {
						log!( "[error] a release: {error:#}" );
						AFTER_ERROR
					});
				engine.sleep( wait );
			}
		};
		let thread = thread::Builder::new().name( "releases".to_owned() ).spawn( run )?;
		Ok( Running { engine: Arc::clone( self ) , thread: Some( thread ) } )
	}

	/// Ends as soon as it can. What it is doing goes on at the next start.
	pub fn stop( &self ) {
		lock( &self.inbox ).is_stopped = true;
		self.bell.notify_all();
	}

	pub( super ) fn is_stopped( &self ) -> bool {
		lock( &self.inbox ).is_stopped
	}

	fn sleep( &self , wait: Duration ) {
		let inbox = lock( &self.inbox );
		let quiet = |inbox: &mut Inbox| !inbox.has_news();
		drop( self.bell.wait_timeout_while( inbox , wait , quiet ) );
	}

	/// Does everything that is to do now, and says when to come back.
	///
	/// # Errors
	///
	/// Those of the disk. What is wrong with a repo or something in it is none.
	pub fn turn( &self , now: &ZonedDateTime ) -> Result<Duration> {
		let mut work = lock( &self.work );
		let ( asked , orders ) = {
			let mut inbox = lock( &self.inbox );
			if let Some( repos ) = inbox.repos.take() {
				inbox.secrets = secrets_of( &repos );
				work.repos.set( repos );
				work.is_due = true;
			}
			for name in inbox.hurry.drain( .. ) {
				work.repos.hurry( name.as_deref() );
			}
			( inbox.asked , std::mem::take( &mut inbox.orders ) )
		};
		if self.host.people.pack().is_some() {
			// Its pages and lambdas are in no repo, and would end here.
			for ( _ , reply ) in orders {
				let _ = reply.try_send( problem( "this host has only the app that it came with" ) );
			}
			lock( &self.inbox ).done = asked;
			self.look_at_disk( &mut work )?;
			return Ok( LONGEST_SLEEP );
		}
		self.look( &mut work );
		for ( order , reply ) in orders {
			let answer = self.obey( &mut work , &order )?;
			// Whoever asked can have left.
			let _ = reply.try_send( answer );
		}
		if work.is_due {
			if !self.round( &mut work )? {
				return Ok( Duration::ZERO );
			}
			work.is_due = !work.newer.is_empty();
		}
		lock( &self.inbox ).done = asked;
		self.look_at_disk( &mut work )?;
		if work.is_due || lock( &self.inbox ).asked != asked {
			return Ok( Duration::ZERO );
		}
		// A new image takes room before the old one goes.
		if work.stage == Stage::Good
			&& let Some( piece ) = self.old_image( &mut work , now )?
		{
			log!( "[releases] the image of {} is old, so it is built again" , piece.name );
			self.rebuild( &mut work , &piece , true )?;
			return Ok( Duration::ZERO );
		}
		let next = work.repos.next().map( |next| next.saturating_duration_since( Instant::now() ) );
		Ok( next.unwrap_or( LONGEST_SLEEP ).min( LONGEST_SLEEP ) )
	}

	/// Gives back what nothing needs once there is little room left, and says so in the log.
	fn look_at_disk( &self , work: &mut Work ) -> Result<()> {
		let stage = self.settings.space.stage()?;
		let was = std::mem::replace( &mut work.stage , stage );
		if stage >= was {
			return Ok( () );
		}
		let left = size_text( self.settings.space.left()? / MB * MB );
		let what = match stage {
			Stage::Low => "old images are deleted, and images are not built again by themselves" ,
			Stage::OnlyDocs => "there are no new files and no builds" ,
			_ => "nothing new can be saved" ,
		};
		log!( "[disk] warning: only {left} are left, so {what}" );
		if let Err( error ) = self.host.runner.drop_old() {
			log!( "[error] old images are still there: {error:#}" );
		}
		Ok( () )
	}

	/// Looks at the repos whose time has come, and gives those with something new.
	fn look( &self , work: &mut Work ) -> BTreeSet<String> {
		let new = work.repos.look();
		work.is_due |= !new.is_empty();
		let problems = work.repos.problems();
		for ( name , problem ) in &problems {
			self.pieces().set_problem( name , problem.clone() );
		}
		lock( &self.inbox ).problems = problems;
		new
	}

	/// Whether everything that is done now has to stop, because the owner wants something else.
	pub( super ) fn is_cut_off( &self , work: &Work ) -> bool {
		// What the owner asked for goes to its end.
		self.is_stopped() || work.wanted.is_none() && lock( &self.inbox ).has_orders()
	}

	/// Whether what is done with something of these repos has to start again, because there is
	/// something newer. News of other repos wait, or one that always has some would hold up all.
	pub( super ) fn is_newer( &self , work: &mut Work , repos: &BTreeSet<String> ) -> bool {
		if work.wanted.is_some() || self.is_cut_off( work ) {
			return self.is_cut_off( work );
		}
		for name in std::mem::take( &mut lock( &self.inbox ).hurry ) {
			work.repos.hurry( name.as_deref() );
		}
		let new = self.look( work );
		work.newer.extend( new );
		!work.newer.is_disjoint( repos )
	}

	pub( super ) fn pieces( &self ) -> &Arc<Pieces> {
		self.host.apps.pieces()
	}

	pub( super ) fn database( &self ) -> &Database {
		self.host.people.database()
	}

	/// Has the thread do something, and waits for the answer.
	///
	/// # Errors
	///
	/// If the host stops before that.
	pub fn order( &self , order: Order ) -> Result<Json> {
		let answer = self.wish( order );
		answer.recv().map_err( |_| anyhow!( "a wish of the owner was dropped" ) )
	}

	/// The same, but it does not wait longer than this. There is no answer then, and the thread
	/// goes on.
	///
	/// # Errors
	///
	/// As `order`.
	pub fn order_within( &self , order: Order , longest: Duration ) -> Result<Option<Json>> {
		match self.wish( order ).recv_timeout( longest ) {
			Ok( answer ) => Ok( Some( answer ) ) ,
			Err( RecvTimeoutError::Timeout ) => Ok( None ) ,
			Err( RecvTimeoutError::Disconnected ) => {
				Err( anyhow!( "a wish of the owner was dropped" ) )
			}
		}
	}

	fn wish( &self , order: Order ) -> Receiver<Json> {
		let ( reply , answer ) = sync_channel( 1 );
		{
			let mut inbox = lock( &self.inbox );
			if inbox.is_stopped {
				let _ = reply.try_send( problem( "the host stops" ) );
				return answer;
			}
			inbox.orders.push( ( order , reply ) );
		}
		self.bell.notify_all();
		answer
	}

	/// Why each repo cannot be read, if so, by its name.
	#[ must_use ]
	pub fn problems( &self ) -> BTreeMap<String , Option<String>> {
		lock( &self.inbox ).problems.clone()
	}

	/// Whether the look that `ask` began is done.
	#[ must_use ]
	pub fn is_done( &self , asked: u64 ) -> bool {
		lock( &self.inbox ).done >= asked
	}

	/// The parts of the host that it works with.
	#[ must_use ]
	pub fn host( &self ) -> &Host {
		&self.host
	}

	pub( crate ) fn tester( &self ) -> &Tester {
		&self.tester
	}

	pub( crate ) fn settings( &self ) -> &Settings {
		&self.settings
	}

	/// What the build of a version said, and whether there was more.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn build_log( &self , lambda: Uuid , version: Uuid ) -> Result<( bool , Vec<Line> )> {
		let since = Timestamp::now() - LOGS_LAST;
		self.host.logs.of_request( ( &self.tester.instance , lambda ) , version , since , MOST_OF_LOG )
	}

	#[ cfg( test ) ]
	pub fn set_repos_for_test( &self , repos: Vec<Repo> ) {
		lock( &self.inbox ).repos = Some( repos );
	}

	/// Has every repo looked at now. What this gives tells `status` which look is meant.
	pub fn ask( &self ) -> u64 {
		let mut inbox = lock( &self.inbox );
		inbox.asked += 1;
		inbox.hurry.push( None );
		self.bell.notify_all();
		inbox.asked
	}

	/// Has one repo looked at now, if there is such.
	pub fn hurry( &self , repo: &str ) {
		let mut inbox = lock( &self.inbox );
		let wanted = Some( repo.to_owned() );
		if inbox.problems.contains_key( repo ) && !inbox.hurry.contains( &wanted ) {
			inbox.hurry.push( wanted );
			self.bell.notify_all();
		}
	}

	/// What signs the webhooks of a repo, if it takes any.
	#[ must_use ]
	pub fn hook_secret( &self , repo: &str ) -> Option<Hidden> {
		lock( &self.inbox ).secrets.get( repo ).cloned()
	}

	/// Says how far every page and lambda is, and whether that look at the repos is done.
	///
	/// # Errors
	///
	/// Those of the database.
	pub fn status( &self , asked: u64 ) -> Result<Json> {
		let ( is_done , problems ) = {
			let inbox = lock( &self.inbox );
			( inbox.done >= asked , inbox.problems.clone() )
		};
		let live = self.pieces().all();
		let folders: HashMap<_ , _> = self
			.pieces()
			.records( self.database() )?
			.into_iter()
			.map( |( id , one )| ( id , one.folder() ) )
			.collect();
		let mut repos = Vec::new();
		for ( name , problem ) in problems {
			let newest = self.database().view( |tx| Ok( record::all( tx , &name )?.pop() ) )?;
			let mut lines: BTreeMap<String , Json> = BTreeMap::new();
			for piece in live.iter().filter( |piece| piece.repo == name ) {
				let name = folders.get( &piece.id ).unwrap_or( &piece.name );
				lines.insert( name.clone() , record::line( name , State::Live , None ) );
			}
			for part in newest.iter().flat_map( |release| &release.parts ) {
				let line = record::line( &part.name , part.state , part.reason.as_deref() );
				lines.insert( part.name.clone() , line );
			}
			repos.push( Json::object( [
				( "name" , name.into() ) ,
				( "commit" , newest.map( |release| release.commit ).into() ) ,
				( "problem" , problem.into() ) ,
				( "parts" , Json::List( lines.into_values().collect() ) ) ,
			]));
		}
		Ok( Json::object( [ ( "done" , is_done.into() ) , ( "repos" , Json::List( repos ) ) ] ) )
	}

	/// Adds a repo to the settings of the host, if it can be got. What is wrong is in the inner
	/// error.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn add_repo(
		&self ,
		name: &str ,
		address: &str ,
		token: Option<Hidden> ,
	) -> Result<Result<() , String>> {
		if !is_plain( name ) {
			return Ok( Err(
				"a repo's name has only lowercase letters, digits, - and _".to_owned()
			));
		}
		if lock( &self.inbox ).problems.contains_key( name ) {
			return Ok( Err( format!( "there is a repo {name} already. Change it in config.yaml" ) ) );
		}
		if !config::is_repo_address( address ) {
			let help = "the address must start with https:// and have no name, password or spaces in it";
			return Ok( Err( help.to_owned() ) );
		}
		if token.as_ref().is_some_and( |token| !config::is_token( token.reveal() ) ) {
			return Ok( Err( "the token has a sign that no token has".to_owned() ) );
		}
		let mut own = vec![ ( "address".to_owned() , New::Text( address.to_owned() ) ) ];
		if let Some( token ) = &token {
			own.push( ( "token".to_owned() , New::Text( token.reveal().to_owned() ) ) );
		}
		let repo = Repo {
			name: name.to_owned() ,
			source: Source::Git { address: address.to_owned() , token } ,
			check_every: LONGEST_SLEEP ,
			webhook_secret: None ,
		};
		if let Err( error ) = Repos::try_out( &self.settings.data_dir , repo ) {
			return Ok( Err( format!( "{error:#}. Nothing was changed" ) ) );
		}
		self.change_repos( &[ ( &[ "repos" , name ] , Some( &New::Map( own ) ) ) ] )
	}

	/// Changes the settings of repos and takes them at once. What is wrong is in the inner
	/// error.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn change_repos( &self , changes: &[ ( &[ &str ] , Option<&New> ) ] ) -> Result<Result<() , String>> {
		let ( file , data ) = ( &self.host.config_file , &self.settings.data_dir );
		// Two changes at once would leave what the first one read.
		let mut inbox = lock( &self.inbox );
		if let Err( error ) = config::write::change_all( file , data , changes ) {
			return Ok( Err( format!( "{error:#}" ) ) );
		}
		let ( settings , _ ) = config::load_file( file )?;
		let mut before = std::mem::take( &mut inbox.problems );
		inbox.problems = settings
			.repos
			.iter()
			.map( |repo| ( repo.name.clone() , before.remove( &repo.name ).flatten() ) )
			.collect();
		inbox.repos = Some( settings.repos );
		self.bell.notify_all();
		Ok( Ok( () ) )
	}

	/// Makes the rest of the host use what is live now.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub( super ) fn publish( &self ) -> Result<()> {
		self.host.apps.read_missing()?;
		let live = self.pieces().all();
		self.host.sandboxes.change( &live )?;
		self.host.logs.set_keep( live.iter().map( |piece| ( piece.id , piece.keep_logs ) ).collect() );
		self.host.files.sweep( &live.iter().map( |piece| piece.version ).collect() );
		self.keep( &[] )
	}

	/// Tells the runner what it has to keep, with some that are not live yet.
	///
	/// # Errors
	///
	/// Those of the database.
	pub( super ) fn keep( &self , more: &[ Arc<Piece> ] ) -> Result<()> {
		let repos = lock( &self.inbox ).problems.keys().cloned().collect();
		self.host.runner.keep( kept( self.pieces() , self.database() , more , repos )? );
		Ok( () )
	}

	/// The live lambda whose image is the oldest one that is due, if it is night.
	fn old_image( &self , work: &mut Work , now: &ZonedDateTime ) -> Result<Option<Arc<Piece>>> {
		if work.night.0 != Some( now.date() ) {
			work.night = ( Some( now.date() ) , HashSet::new() );
		}
		if !NIGHT.contains( &now.hour() ) {
			return Ok( None );
		}
		let mut all = Vec::new();
		for piece in
			self.pieces().all().into_iter().filter( |one| one.rebuild && one.image.is_some() )
		{
			let version = self.pieces().version( self.database() , piece.id , piece.version )?;
			all.extend( version.and_then( |version| version.built ).map( |built| ( piece.id , built ) ) );
		}
		let every = self.settings.builds.every;
		let chosen = due( &all , now.timestamp() , every , &work.night.1 );
		work.night.1.extend( chosen );
		Ok( chosen.and_then( |id| self.pieces().by_id( id ) ) )
	}
}

impl Inbox {
	fn has_news( &self ) -> bool {
		self.has_orders() || !self.hurry.is_empty()
	}

	fn has_orders( &self ) -> bool {
		self.is_stopped || self.repos.is_some() || !self.orders.is_empty()
	}
}

/// Everything that a sandbox may need: what is live, the versions before it, and `more`.
///
/// # Errors
///
/// Those of the database.
pub fn kept(
	pieces: &Pieces ,
	database: &Database ,
	more: &[ Arc<Piece> ] ,
	repos: HashSet<String> ,
) -> Result<Kept> {
	let mut kept = Kept { repos , ..Kept::default() };
	for ( id , record ) in pieces.records( database )? {
		if record.kind != PieceKind::Lambda {
			continue;
		}
		let used = [ record.live , record.previous ];
		let all = database.view( |tx| versions( tx , id ) )?;
		for ( id , version ) in all.into_iter().filter( |( id , _ )| used.contains( &Some( *id ) ) ) {
			kept.versions.insert( id );
			kept.images.extend( version.image.into_iter().chain( version.previous_image ) );
		}
	}
	for piece in more {
		kept.versions.insert( piece.version );
		kept.images.extend( piece.image );
	}
	Ok( kept )
}

/// The oldest image that has to be built again, unless enough were this night.
fn due(
	all: &[ ( Uuid , Timestamp ) ] ,
	now: Timestamp ,
	every: Duration ,
	tonight: &HashSet<Uuid> ,
) -> Option<Uuid> {
	if tonight.len() >= all.len().div_ceil( NIGHTS ) {
		return None;
	}
	let age = |built: Timestamp| Duration::try_from( now.duration_since( built ) ).unwrap_or_default();
	let old = all.iter().filter( |( id , built )| age( *built ) >= every && !tonight.contains( id ) );
	old.min_by_key( |( _ , built )| *built ).map( |( id , _ )| *id )
}

/// Remembers the last commit that is done.
pub( super ) fn set_done( database: &Database , repo: &str , commit: &str ) -> Result<()> {
	let done = Done { commit: commit.to_owned() , at: Timestamp::now() };
	database.update( |tx| tx.replace( REPOS , repo.as_bytes() , &done ) )
}

#[ cfg( test ) ]
mod tests {
	use super::*;

	#[ test ]
	fn old_images_are_spread_over_the_nights() {
		let day = Duration::from_secs( 24 * 60 * 60 );
		let start: Timestamp = "2026-01-01T03:00:00Z".parse().unwrap();
		let mut all: Vec<_> = ( 0..20 ).map( |id| ( Uuid( [ id; 16 ] ) , start ) ).collect();
		let mut counts = Vec::new();
		for night in 0..60_u32 {
			let now = start + day * night;
			let mut tonight = HashSet::new();
			while let Some( id ) = due( &all , now , day * 30 , &tonight ) {
				tonight.insert( id );
				all.iter_mut().find( |one| one.0 == id ).unwrap().1 = now;
			}
			counts.push( tonight.len() );
		}
		assert!( counts[ ..30 ].iter().all( |count| *count == 0 ) );
		assert_eq!( counts[ 30..38 ] , [ 3 , 3 , 3 , 3 , 3 , 3 , 2 , 0 ] );
	}
}
