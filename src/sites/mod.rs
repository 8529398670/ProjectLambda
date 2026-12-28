//! Public sites: frozen files that lambdas publish and that everybody can open. The host puts them
//! together, and a program of its own hands them out, so no visit ever gets here.
//!
//! An update collects what is new, different and gone. Once it is finished, all of it is live at
//! once, now or at a time.

mod kept;
mod live;
mod names;
mod record;
mod screen;
mod update;

use std::collections::{ BTreeMap , BTreeSet };
use std::path::{ Path , PathBuf };
use std::sync::atomic::{ AtomicBool , AtomicUsize , Ordering };
use std::sync::{ Arc , Condvar , Mutex , MutexGuard , PoisonError , Weak };
use std::thread;
use std::time::{ Duration , Instant };

use anyhow::Result;
use jiff::{ SignedDuration , Timestamp };

pub( crate ) use self::kept::folder_of as kept_folder;
use self::live::Live;
use self::record::{ Manifest , Site , Version };
pub( crate ) use self::record::{ OfApp , Public , all_kept , forget_app , problems };
use crate::apps::Apps;
use crate::attached::Attached;
use crate::disk::Space;
use crate::encryption::Uuid;
use crate::json::Json;
use crate::log;
use crate::people::People;
use crate::store::{ Database , SITES , Tx , WriteTx };
use crate::wire::{ Call , Input , Kind , Registry , Verb };

/// How many calls can wait for their turn at once. Each has a thread.
pub const MOST_WAITING: usize = 20;

/// An update that nothing is put into for so long is over.
const LEFT_ALONE: SignedDuration = SignedDuration::from_mins( 15 );

/// How often it looks for an update whose time has come, and for sites that changed.
const LOOK: Duration = Duration::from_secs( 2 );
/// How often it looks for what nobody needs any more.
const CLEAN: Duration = Duration::from_secs( 60 );

/// Opens every file that is kept, and says for each if it is as it should be.
pub( crate ) fn check_all( tx: &Tx , data_dir: &Path ) -> Result<Vec<( Uuid , bool )>> {
	let check = |file: record::Kept| {
		let id = file.key()?.id();
		Ok( ( id , kept::read( data_dir , &file , &mut std::io::sink() ).is_ok() ) )
	};
	record::all_files( tx )?.into_iter().map( check ).collect()
}

/// What this module needs to know from the settings.
#[ derive( Clone , Copy , Debug , PartialEq , Eq ) ]
pub struct Settings {
	/// The most that is kept for one site, in bytes.
	pub size: u64 ,
	/// How many versions of a site are kept, with the one that is live.
	pub versions: u64 ,
	/// How long one is kept that is not live.
	pub keep: Duration ,
}

/// What this needs of the others.
pub struct Parts {
	pub people: Arc<People> ,
	pub apps: Arc<Apps> ,
	pub attached: Arc<Attached> ,
	pub space: Space ,
	pub data_dir: PathBuf ,
	pub settings: Settings ,
}

pub struct Sites {
	parts: Parts ,
	/// Whoever changes something has this, so that no file is taken away that somebody just needs.
	changing: Mutex<()> ,
	changed: Condvar ,
	waiting: AtomicUsize ,
	live: Mutex<Live> ,
	/// What the owner looks for at an address, by the place of the site.
	probes: Mutex<BTreeMap<Vec<u8> , String>> ,
	/// Whether something is wrong, so that the log has it only once.
	is_failing: AtomicBool ,
}

fn lock<T>( mutex: &Mutex<T> ) -> MutexGuard<'_ , T> {
	mutex.lock().unwrap_or_else( PoisonError::into_inner )
}

/// What it puts in the activity log.
#[ cfg( test ) ]
pub( crate ) const NOTED: [ &str; 2 ] = [ "sites.allow" , "sites.go_back" ];

impl Sites {
	/// Puts every site there, and looks from now on what else there is to do.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn open( parts: Parts ) -> Result<Arc<Self>> {
		let live = Mutex::new( Live::open( &parts.data_dir )? );
		let sites = Arc::new( Self {
			parts ,
			changing: Mutex::default() ,
			changed: Condvar::new() ,
			waiting: AtomicUsize::new( 0 ) ,
			live ,
			probes: Mutex::default() ,
			is_failing: AtomicBool::new( false ) ,
		});
		if let Err( error ) = sites.clean( true ) {
			log!( "[error] old files of public sites: {error:#}" );
		}
		let weak = Arc::downgrade( &sites );
		thread::Builder::new().name( "sites".to_owned() ).spawn( move || look_often( &weak ) )?;
		Ok( sites )
	}

	/// Adds the verbs of this module.
	pub fn register( self: &Arc<Self> , registry: &mut Registry ) {
		const LAMBDA: &[ Kind ] = &[ Kind::Lambda ];
		const SHELL: &[ Kind ] = &[ Kind::Session ];
		type Run = fn( &Sites , &Call , &Input ) -> Result<Json>;
		let verbs: [ ( &'static str , &'static [ Kind ] , bool , Run ); 13 ] = [
			( "sites.allow" , SHELL , true , Self::allow ) ,
			( "sites.begin" , LAMBDA , true , Self::begin ) ,
			( "sites.cancel" , LAMBDA , true , Self::cancel ) ,
			( "sites.finish" , LAMBDA , true , Self::finish ) ,
			( "sites.forget" , LAMBDA , true , Self::forget ) ,
			( "sites.go_back" , SHELL , true , Self::go_back ) ,
			( "sites.list" , LAMBDA , false , Self::list ) ,
			( "sites.put" , LAMBDA , true , Self::put ) ,
			( "sites.redirect" , LAMBDA , true , Self::redirect ) ,
			( "sites.remove" , LAMBDA , true , Self::remove ) ,
			( "sites.settings" , SHELL , false , Self::settings ) ,
			( "sites.test" , SHELL , false , Self::test ) ,
			( "sites.versions" , SHELL , false , Self::versions ) ,
		];
		for ( name , callers , changes , run ) in verbs {
			let sites = Arc::clone( self );
			let verb = Verb { name , callers , changes , before_setup: false };
			registry.add( verb , move |call , input| run( &sites , call , input ) );
		}
	}

	fn database( &self ) -> &Database {
		self.parts.people.database()
	}

	/// Makes a manifest the live version. Older ones than are kept go.
	fn go_live(
		&self ,
		tx: &WriteTx ,
		place: &[ u8 ] ,
		site: &mut Site ,
		( mut version , manifest ): ( Version , &Manifest ) ,
	) -> Result<u64> {
		site.newest += 1;
		version.files = manifest.files.len() as u64;
		record::put_version( tx , site.id , site.newest , ( &version , manifest ) )?;
		( site.live , site.problem ) = ( Some( site.newest ) , None );
		tx.put( SITES , place , site )?;
		self.forget_old( tx , site )?;
		Ok( site.newest )
	}

	/// Whether it forgot any.
	fn forget_old( &self , tx: &WriteTx , site: &Site ) -> Result<bool> {
		let all = record::versions( tx , site.id )?;
		let oldest = Timestamp::now() - self.parts.settings.keep;
		let most = usize::try_from( self.parts.settings.versions )?;
		let mut has_forgotten = false;
		for ( at , ( number , version ) ) in all.iter().rev().enumerate() {
			// One counts as old from when another one took its place.
			let ended = if at == 0 { version.made } else { all[ all.len() - at ].1.made };
			if site.live != Some( *number ) && ( at >= most || ended < oldest ) {
				record::drop_version( tx , site.id , *number )?;
				has_forgotten = true;
			}
		}
		Ok( has_forgotten )
	}

	/// The sites that count now, each once.
	fn in_force( &self ) -> Result<Vec<( OfApp , Public )>> {
		let mut hosts = BTreeSet::new();
		let mut found = Vec::new();
		for one in self.parts.apps.public_sites()? {
			let Some( allowed ) = one.allowed.clone() else { continue };
			if self.parts.people.instance( allowed.instance ).is_some()
				&& hosts.insert( allowed.host().to_owned() )
			{
				found.push( ( one , allowed ) );
			}
		}
		Ok( found )
	}

	/// Has the site server see everything as it is now. Whoever changed something waits for it.
	fn put_live( &self , only: Option<&[ u8 ]> ) -> Result<()> {
		let mut live = lock( &self.live );
		for ( one , allowed ) in self.in_force()? {
			let place = one.place();
			if only.is_some_and( |only| only != place ) {
				continue;
			}
			let probe = lock( &self.probes ).get( &place ).cloned();
			let put = self.database().view( |tx| {
				let site = record::site_at( tx , &place )?;
				let manifest = match &site {
					Some( site ) => record::live( tx , site )? ,
					// The address already works, and has nothing yet.
					None => Manifest::default() ,
				};
				let id = site.map_or( one.app , |site| site.id );
				live.publish( &allowed , &manifest , probe.as_deref() , &|hash| {
					record::kept( tx , id , hash )
				})
			});
			if let Err( error ) = put {
				log!( "[error] the site at {} stays as it is: {error:#}" , allowed.address );
			}
		}
		Ok( () )
	}

	/// Brings updates live whose time has come, and ends those that were left alone.
	fn look( &self ) -> Result<bool> {
		let now = Timestamp::now();
		let all = self.database().view( record::updates )?;
		let is_due = |update: &record::Update| match update.at {
			Some( at ) => at <= now ,
			None => update.touched + LEFT_ALONE < now ,
		};
		let mut due: Vec<_> = all.into_iter().filter( |( _ , update )| is_due( update ) ).collect();
		if due.is_empty() {
			return Ok( false );
		}
		due.sort_by_key( |( _ , update )| update.at );
		let changing = lock( &self.changing );
		for ( id , _ ) in due {
			self.database().update( |tx| {
				// It can be another one by now.
				let Some( update ) = record::update_at( tx , id )?.filter( is_due ) else {
					return Ok( () );
				};
				if update.at.is_none() {
					return record::drop_update( tx , id );
				}
				self.apply_waiting( tx , id , &update )
			})?;
		}
		self.changed.notify_all();
		drop( changing );
		Ok( true )
	}

	/// Forgets what nobody needs any more.
	fn clean( &self , is_start: bool ) -> Result<()> {
		let changing = lock( &self.changing );
		let known = self.database().update( |tx| {
			for ( _ , site ) in tx.all::<Site>( SITES )? {
				self.forget_old( tx , &site )?;
				record::forget_unused( tx , site.id )?;
			}
			all_kept( tx )
		})?;
		kept::sweep( &self.parts.data_dir , &known , is_start )?;
		drop( changing );
		let hosts = self.in_force()?;
		let hosts = hosts.iter().map( |( _ , allowed )| allowed.host().to_owned() ).collect();
		lock( &self.live ).sweep( &hosts )
	}

	/// How many bytes a site keeps, and what more it can.
	fn room( &self , tx: &Tx , site: Uuid ) -> Result<u64> {
		Ok( self.parts.settings.size.saturating_sub( record::used( tx , site )? ) )
	}
}

/// What was put there last: all sites that count, with their live versions.
type Seen = Vec<( Vec<u8> , String , Option<u64> )>;

/// Runs until the module is gone.
fn look_often( sites: &Weak<Sites> ) {
	let ( mut cleaned , mut seen ) = ( None::<Instant> , None::<Seen> );
	loop {
		let Some( sites ) = sites.upgrade() else { return };
		let mut work = || {
			sites.look()?;
			let mut now = Seen::new();
			for ( one , allowed ) in sites.in_force()? {
				let site = sites.database().view( |tx| record::site_at( tx , &one.place() ) )?;
				let is_there = lock( &sites.live ).has( &allowed );
				let live = site.and_then( |site| site.live ).filter( |_| is_there );
				now.push( ( one.place() , allowed.sum() , live ) );
			}
			// One can also come and go between two looks.
			let is_left = lock( &sites.live ).count() > now.len();
			if is_left || seen.as_ref() != Some( &now ) {
				sites.put_live( None )?;
				seen = Some( now );
				cleaned = None;
			}
			if cleaned.is_none_or( |at| at.elapsed() >= CLEAN ) {
				sites.clean( false )?;
				cleaned = Some( Instant::now() );
			}
			Ok::<() , anyhow::Error>( () )
		};
		let done = work();
		let was_failing = sites.is_failing.swap( done.is_err() , Ordering::Relaxed );
		if let Err( error ) = done
			&& !was_failing
		{
			log!( "[error] public sites: {error:#}" );
		}
		drop( sites );
		thread::sleep( LOOK );
	}
}
