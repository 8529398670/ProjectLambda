//! Runs each lambda in a virtual machine of its own. The machines are in the runner's
//! container, and this is the host's side of the link to it.
//!
//! The runner has a disk for the code of each lambda without a `Dockerfile`, one for each image,
//! and one for each repo with the cache of its builds.

use std::collections::{ BTreeMap , HashSet };
use std::fs;
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::mpsc::{ RecvTimeoutError , SyncSender , sync_channel };
use std::sync::{ Arc , Mutex , MutexGuard , PoisonError };
use std::thread::{ self , sleep };
use std::time::{ Duration , Instant };

use anyhow::{ Context as _ , Result , bail , ensure };
use link::client::{ Client , Machine , Said };
use link::{ Ended , Finished , Pass };
use serde::Deserialize;
use zeroize::Zeroizing;

use super::talk::{ Event , Talk , feed };
use super::{ Build , Built , End , ImageFiles , Kept , Limits , Outcome , Runner , Sandbox , Start , Usage };
use crate::encryption::{ Uuid , code_hash };
use crate::log;
use crate::releases::Images;

/// How long to wait for a runner that is not there. One that was just started again is there
/// before that.
const CONNECT_WAIT: Duration = Duration::from_secs( 3 );

/// How long nobody tries again after that.
const AFTER_NO_RUNNER: Duration = Duration::from_secs( 2 );

/// How long an answer about the disk is good for.
const USAGE_LASTS: Duration = Duration::from_secs( 10 );

const MIB: u64 = 1024 * 1024;

/// How often a build is asked whether it goes on.
const LOOKS: Duration = Duration::from_millis( 500 );

/// The processors of a build.
const BUILD_CPU: u8 = 2;

/// With this exit code a build says that its cache is in the way.
const BAD_CACHE: i32 = 9;

/// The most that the result of a build can have, and the variables of an image, in bytes.
const MOST_RESULT: usize = 64 * 1024;

pub struct FirecrackerRunner {
	/// The folder with the sockets.
	folder: PathBuf ,
	commit: &'static str ,
	pass: Pass ,
	/// Whose disks are kept.
	kept: Mutex<Kept> ,
	images: Arc<Images> ,
	/// What images and caches may take, in bytes.
	most: u64 ,
	state: Mutex<State> ,
	usage: Mutex<Option<( Instant , Usage )>> ,
}

#[ derive( Default ) ]
struct State {
	is_stopped: bool ,
	link: Option<Arc<Link>> ,
	/// When there was no runner, the last time.
	failed: Option<Instant> ,
}

/// The connection to one runner. A new one knows nothing of the machines before it.
struct Link {
	client: Client ,
	/// The disks that are there.
	disks: Mutex<HashSet<String>> ,
}

fn lock<T>( mutex: &Mutex<T> ) -> MutexGuard<'_ , T> {
	// A panic cannot leave any of them half changed.
	mutex.lock().unwrap_or_else( PoisonError::into_inner )
}

fn disk_of( version: Uuid ) -> String {
	format!( "code-{version}" )
}

fn image_of( version: Uuid ) -> String {
	format!( "image-{version}" )
}

/// The name of a repo can have signs that the name of a disk cannot.
fn cache_of( repo: &str ) -> String {
	format!( "cache-{}" , code_hash( repo.as_bytes() ) )
}

impl Runner for FirecrackerRunner {
	fn start( &self , what: &Start ) -> Result<Box<dyn Sandbox>> {
		let link = self.link()?;
		let ( root , code , env ) = if what.has_dockerfile {
			let image = what.image.context( "its image is not built yet" )?;
			let env = self.images.find( image ).context( "its image is gone. Build it again" )?;
			( Some( image_of( image ) ) , None , env )
		} else {
			( None , Some( link.disk( what )? ) , BTreeMap::new() )
		};
		let start = link::Start {
			id: what.id.to_string() ,
			root ,
			code ,
			scratch: what.scratch ,
			memory: what.memory / MIB ,
			cpu: what.cpu ,
			longest: what.longest.as_secs() ,
			build: None ,
			wasm: what.is_wasm ,
		};
		let machine = link.client.start( &start , &env )?;
		let ( mut input , connection ) = ( machine.input()? , machine.link().try_clone()? );
		let ( talk , ends ) = Talk::new( what.is_warm );
		let events = ends.events.clone();
		let vm = Vm { link , id: start.id , connection , talk };
		feed( ends , what.is_warm , move |bytes| match bytes {
			Some( bytes ) => input.write( bytes ) ,
			None => input.end() ,
		})?;
		thread::Builder::new()
			.name( "output".to_owned() )
			.spawn( move || listen( machine , &events ) )?;
		Ok( Box::new( vm ) )
	}

	fn usage( &self ) -> Usage {
		let mut last = lock( &self.usage );
		if let Some( ( _ , usage ) ) = last.filter( |( at , _ )| at.elapsed() < USAGE_LASTS ) {
			return usage;
		}
		// Whoever saves a doc waits for this, so nobody connects here.
		let link = self.state.try_lock().ok().and_then( |state| state.link.clone() );
		let ask = || -> Result<Usage> {
			let link = link.context( "there is no connection" )?;
			let disks: u64 = link.client.disks()?.iter().map( |disk| disk.bytes ).sum();
			Ok( Usage { disk: disks + link.client.usage()?.scratch } )
		};
		// Without a runner nothing there changes.
		let usage = ask().unwrap_or_else( |_| last.map( |( _ , usage )| usage ).unwrap_or_default() );
		*last = Some( ( Instant::now() , usage ) );
		usage
	}

	fn build(
		&self ,
		what: &Build ,
		log: &mut dyn FnMut( &[ u8 ] ) ,
		goes_on: &mut dyn FnMut() -> bool ,
	) -> Result<Built> {
		let link = self.link()?;
		let context = format!( "context-{}" , what.id );
		{
			let tar = fs::read( what.package ).context( "the files of the lambda" )?;
			link.client.make_disk( &context , &mut &tar[ .. ] , tar.len() as u64 )?;
		}
		let built = link.build( what , &context , log , goes_on );
		let deleted = link.client.delete_disk( &context );
		let built = built?;
		if let Built::Done( env ) = &built
			&& let Err( error ) = self.images.add( what.image , env.clone() )
		{
			// Nobody knows of the disk, and it would be in the way of the next build.
			let _ = link.client.delete_disk( &image_of( what.image ) );
			return Err( error );
		}
		deleted?;
		self.make_room( &link , Some( what ) , self.most )?;
		Ok( built )
	}

	fn drop_old( &self ) -> Result<()> {
		let link = self.link()?;
		self.make_room( &link , None , 0 )
	}

	fn has_image( &self , image: Uuid ) -> bool {
		self.images.find( image ).is_some()
	}

	fn read_image( &self , image: Uuid ) -> Result<ImageFiles> {
		let env = self.images.find( image ).context( "it is gone. Build it again" )?;
		let ( size , disk ) = self.link()?.client.read_disk( &image_of( image ) )?;
		Ok( ImageFiles { env , disk: Box::new( disk ) , size } )
	}

	fn keep( &self , kept: Kept ) {
		let versions: HashSet<_> = kept.versions.iter().copied().map( disk_of ).collect();
		*lock( &self.kept ) = kept;
		// Without a connection the next one does it.
		let Some( link ) = lock( &self.state ).link.clone() else { return };
		let mut disks = lock( &link.disks );
		let is_old = |id: &String| id.starts_with( "code-" ) && !versions.contains( id );
		let old: Vec<_> = disks.iter().filter( |id| is_old( id ) ).cloned().collect();
		for id in old {
			match link.client.delete_disk( &id ) {
				Ok( () ) => drop( disks.remove( &id ) ) ,
				Err( error ) => log!( "[error] the old disk {id} is still there: {error}" ) ,
			}
		}
	}

	fn stop( &self ) {
		let mut state = lock( &self.state );
		state.is_stopped = true;
		if let Some( link ) = state.link.take() {
			link.client.close();
		}
	}
}

impl FirecrackerRunner {
	/// `folder` has the sockets. The runner has to be built from the same commit, and gets the
	/// pass that the socket for lambdas wants. The code of
	/// versions that are not in `kept` is deleted, and so are the caches of other repos. Images
	/// and caches may take `most` bytes.
	#[ must_use ]
	pub fn new(
		folder: PathBuf ,
		commit: &'static str ,
		pass: Pass ,
		kept: Kept ,
		images: Arc<Images> ,
		most: u64 ,
	) -> Self {
		let ( state , usage ) = ( Mutex::default() , Mutex::default() );
		Self { folder , commit , pass , kept: Mutex::new( kept ) , images , most , state , usage }
	}

	/// Deletes caches, and then images of old versions, until the others fit. Those of the
	/// versions in the repos stay, and what the last build needed goes last.
	fn make_room( &self , link: &Link , last: Option<&Build> , most: u64 ) -> Result<()> {
		let sizes: Vec<_> =
			link.client.disks()?.into_iter().map( |disk| ( disk.id , disk.bytes ) ).collect();
		let is_ours = |id: &str| id.starts_with( "image-" ) || id.starts_with( "cache-" );
		let mut used: u64 =
			sizes.iter().filter( |( id , _ )| is_ours( id ) ).map( |( _ , bytes )| bytes ).sum();
		let own = last.map( |last| cache_of( last.repo ) );
		let mut caches: Vec<_> = sizes
			.iter()
			.map( |( id , _ )| id.clone() )
			.filter( |id| id.starts_with( "cache-" ) )
			.collect();
		caches.sort_by_key( |id| Some( id ) == own.as_ref() );
		let old = self.images.oldest_first().into_iter();
		let kept = lock( &self.kept ).images.clone();
		let old = old.filter( |image| {
			!kept.contains( image ) && last.is_none_or( |last| *image != last.image )
		});
		let all = caches.into_iter().map( |id| ( id , None ) );
		for ( id , version ) in all.chain( old.map( |version| ( image_of( version ) , Some( version ) ) ) ) {
			if used <= most {
				return Ok( () );
			}
			let bytes =
				sizes.iter().find( |( other , _ )| *other == id ).map_or( 0 , |( _ , bytes )| *bytes );
			if let Some( version ) = version {
				self.images.remove( version )?;
			}
			link.client.delete_disk( &id )?;
			used = used.saturating_sub( bytes );
		}
		if last.is_some() && used > most {
			log!(
				"[build] warning: the images of the lambdas in the repos take more than the setting images"
			);
		}
		Ok( () )
	}

	/// The connection to the runner. If that was started again, it is a new one.
	fn link( &self ) -> Result<Arc<Link>> {
		let mut state = lock( &self.state );
		ensure!( !state.is_stopped , "the host stops" );
		if let Some( link ) = state.link.as_ref().filter( |link| link.client.is_there() ) {
			return Ok( Arc::clone( link ) );
		}
		if state.failed.is_some_and( |at| at.elapsed() < AFTER_NO_RUNNER ) {
			bail!( "there was no runner a moment ago" );
		}
		state.link = None;
		match self.connect() {
			Ok( link ) => {
				let link = Arc::new( link );
				state.link = Some( Arc::clone( &link ) );
				Ok( link )
			}
			Err( error ) => {
				state.failed = Some( Instant::now() );
				Err( error )
			}
		}
	}

	fn connect( &self ) -> Result<Link> {
		let started = Instant::now();
		let client = loop {
			match Client::connect( &self.folder , self.commit , &self.pass ) {
				Ok( client ) => break client ,
				Err( error ) if started.elapsed() > CONNECT_WAIT => {
					return Err( error ).context( "the runner" );
				}
				Err( _ ) => sleep( Duration::from_millis( 100 ) ) ,
			}
		};
		let mut kept: HashSet<_> = {
			let kept = lock( &self.kept );
			let caches = kept.repos.iter().map( |repo| cache_of( repo ) );
			kept.versions.iter().copied().map( disk_of ).chain( caches ).collect()
		};
		let images = self.images.oldest_first();
		kept.extend( images.iter().copied().map( image_of ) );
		let mut disks = HashSet::new();
		for disk in client.disks()? {
			if kept.contains( &disk.id ) {
				disks.insert( disk.id );
			} else if let Err( error ) = client.delete_disk( &disk.id ) {
				log!( "[error] the old disk {} is still there: {error}" , disk.id );
			}
		}
		// One without its disk has to be built again.
		for version in images.into_iter().filter( |version| !disks.contains( &image_of( *version ) ) ) {
			self.images.remove( version )?;
		}
		log!( "[runner] connected" );
		Ok( Link { client , disks: Mutex::new( disks ) } )
	}
}

impl Link {
	/// Makes the disk of a lambda, or compiles it, if it is not there yet, and gives its name.
	fn disk( &self , what: &Start ) -> Result<String> {
		let name = disk_of( what.version );
		// Whoever wants the same one waits here until it is made.
		let mut disks = lock( &self.disks );
		if !disks.contains( &name ) {
			let tar = fs::read( what.package ).context( "the files of the lambda" )?;
			let ( files , size ) = ( &mut &tar[ .. ] , tar.len() as u64 );
			if what.is_wasm {
				self.client.make_program( &name , files , size )?;
			} else {
				self.client.make_disk( &name , files , size )?;
			}
			disks.insert( name.clone() );
		}
		Ok( name )
	}

	/// Builds the image from the disk `context`.
	fn build(
		&self ,
		what: &Build ,
		context: &str ,
		log: &mut dyn FnMut( &[ u8 ] ) ,
		goes_on: &mut dyn FnMut() -> bool ,
	) -> Result<Built> {
		let ( id , cache ) = ( what.id.to_string() , cache_of( what.repo ) );
		if what.is_fresh {
			self.client.delete_disk( &cache )?;
		}
		let had_cache = self.client.disks()?.iter().any( |disk| disk.id == cache );
		let start = link::Start {
			id: id.clone() ,
			root: None ,
			code: Some( context.to_owned() ) ,
			scratch: 0 ,
			memory: what.memory / MIB ,
			cpu: BUILD_CPU ,
			longest: what.longest.as_secs() ,
			build: Some( link::Build { cache: Some( cache.clone() ) , disk: what.disk } ) ,
			wasm: false ,
		};
		let machine = self.client.start( &start , &BTreeMap::new() )?;
		let ended = watch_build( machine , log , goes_on );
		// What was cut short is not used again.
		let stop = |built| self.client.stop( &id ).map( |()| built );
		let ( ended , said ) = match ended {
			Ok( Some( ended ) ) => ended ,
			Ok( None ) => return Ok( stop( Built::Stopped )? ) ,
			Err( error ) => {
				let _ = self.client.stop( &id );
				return Err( error );
			}
		};
		let problem = match ended {
			End::Exited( Some( 0 ) ) => match read_result( &said ) {
				Ok( ( size , env ) ) => {
					let image = Finished { id: image_of( what.image ) , size };
					match self.client.finish( &id , Some( cache ) , Some( image ) ) {
						Ok( () ) => return Ok( Built::Done( env ) ) ,
						Err( error ) => {
							return Ok( Built::Failed( format!( "its files: {error}" ) ) );
						}
					}
				}
				Err( error ) => format!( "its result cannot be read: {error:#}" ) ,
			} ,
			End::Exited( Some( BAD_CACHE ) ) | End::NotStarted( _ ) if had_cache => {
				return Ok( stop( Built::BadCache )? );
			}
			End::NotStarted( reason ) => return Ok( stop( Built::Failed( reason ) )? ) ,
			End::OutOfMemory => {
				format!(
					"it needed more than the {} MB of memory of a build" ,
					what.memory / 1_000_000
				)
			}
			End::Exited( Some( _ ) ) => "a step failed. The end of its log says why".to_owned() ,
			_ => return Ok( stop( Built::Failed( "its virtual machine ended".to_owned() ) )? ) ,
		};
		self.client.finish( &id , Some( cache ) , None )?;
		Ok( Built::Failed( problem ) )
	}
}

/// Waits for the end of a build, and gives it with what came on stdout. There is none if it
/// does not go on.
fn watch_build(
	machine: Machine ,
	log: &mut dyn FnMut( &[ u8 ] ) ,
	goes_on: &mut dyn FnMut() -> bool ,
) -> Result<Option<( End , Vec<u8> )>> {
	machine.input()?.end()?;
	let connection = machine.link().try_clone()?;
	let ( sender , events ) = sync_channel( 16 );
	thread::Builder::new().name( "build".to_owned() ).spawn( move || listen( machine , &sender ) )?;
	let ( mut said , mut looked ) = ( Vec::new() , Instant::now() );
	loop {
		match events.recv_timeout( LOOKS ) {
			Ok( Event::Stderr( bytes ) ) => log( &bytes ) ,
			Ok( Event::Stdout( bytes ) ) => {
				let room = MOST_RESULT.saturating_sub( said.len() );
				said.extend_from_slice( &bytes[ ..bytes.len().min( room ) ] );
			}
			Ok( Event::Ended( end , _ ) ) => return Ok( Some( ( end , said ) ) ) ,
			Ok( Event::Taken( _ ) | Event::Ready ) | Err( RecvTimeoutError::Timeout ) => {}
			Err( RecvTimeoutError::Disconnected ) => return Ok( Some( ( End::Gone , said ) ) ) ,
		}
		if looked.elapsed() >= LOOKS {
			looked = Instant::now();
			if !goes_on() {
				let _ = connection.shutdown( Shutdown::Both );
				return Ok( None );
			}
		}
	}
}

/// Reads what a build says of its image: the size of its files, and its variables. Any program
/// in the build could have written it.
fn read_result( said: &[ u8 ] ) -> Result<( u64 , BTreeMap<String , String> )> {
	#[ derive( Deserialize ) ]
	struct Made {
		size: u64 ,
		env: Vec<String> ,
	}
	ensure!( said.len() < MOST_RESULT , "it is too long" );
	let Made { size , env } = serde_json::from_slice( said )?;
	let mut variables = BTreeMap::new();
	for one in env {
		let ( name , value ) = one.split_once( '=' ).context( "a variable without a value" )?;
		ensure!( !name.is_empty() && !one.contains( '\0' ) , "a variable that cannot be one" );
		variables.insert( name.to_owned() , value.to_owned() );
	}
	Ok( ( size , variables ) )
}

/// Passes on what a machine says until it ends, or until nobody listens.
pub( super ) fn listen( mut machine: Machine , events: &SyncSender<Event> ) {
	loop {
		let event = match machine.hear() {
			Ok( Said::Ready ) => Event::Ready ,
			Ok( Said::Stdout( bytes ) ) => Event::Stdout( bytes.to_vec() ) ,
			Ok( Said::Stderr( bytes ) ) => Event::Stderr( bytes.to_vec() ) ,
			Ok( Said::Ended( ended ) ) => {
				let memory = ended.memory;
				Event::Ended( end_of( ended ) , Some( memory ) )
			}
			Ok( Said::Gone ) | Err( _ ) => Event::Ended( End::Gone , None ) ,
		};
		let is_last = matches!( event , Event::Ended( .. ) );
		if events.send( event ).is_err() || is_last {
			return;
		}
	}
}

fn end_of( ended: Ended ) -> End {
	match ended.not_started {
		Some( reason ) => End::NotStarted( reason ) ,
		None if ended.out_of_memory => End::OutOfMemory ,
		None => End::Exited( ended.code ) ,
	}
}

/// One virtual machine.
struct Vm {
	link: Arc<Link> ,
	id: String ,
	/// Its connection, to end it.
	connection: UnixStream ,
	talk: Talk ,
}

impl Sandbox for Vm {
	fn is_waiting( &mut self ) -> bool {
		self.talk.is_waiting()
	}

	fn check( &mut self , longest: Duration ) -> Option<End> {
		self.talk.check( longest )
	}

	fn call(
		&mut self ,
		input: Zeroizing<Vec<u8>> ,
		limits: &Limits<'_> ,
		stderr: &mut dyn FnMut( &[ u8 ] ) ,
	) -> Outcome {
		self.talk.call( input , limits , stderr )
	}

	fn end( self: Box<Self> ) {
		// Without a runner there is no machine either.
		let _ = self.link.client.stop( &self.id );
	}
}

impl Drop for Vm {
	fn drop( &mut self ) {
		// Its two threads end with the connection, and so does the machine.
		let _ = self.connection.shutdown( Shutdown::Both );
	}
}
