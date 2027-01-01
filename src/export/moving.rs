//! Everything that the owner has exported lately or is importing now. The work goes on by itself,
//! and after a restart from where it was.

use std::collections::{ BTreeMap , HashSet };
use std::fs::{ self , File , OpenOptions };
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::PathBuf;
use std::sync::{ Arc , Mutex , MutexGuard , PoisonError };
use std::thread;
use std::time::Duration;

use anyhow::{ Context as _ , Result , ensure };
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use jiff::Timestamp;
use serde::{ Deserialize , Serialize };

use super::{ Export , Stage , Wanted , remove_folder };
use crate::disk::{ Space , Stage as Left };
use crate::encryption::{ FileSealer , SealedKind , Uuid , random };
use crate::json::Json;
use crate::log;
use crate::log::caught;
use crate::releases::Engine;
use crate::store::{ EXPORTS , IMPORTS , Tx , private_folder };
use crate::wire::Failure;

/// The shortest passphrase that the host takes, in characters.
const SHORTEST_PHRASE: usize = 12;
const SWEEP_EVERY: Duration = Duration::from_secs( 60 * 60 );

/// One that the host has made, or makes now.
#[ derive( Clone , Debug , Serialize , Deserialize ) ]
pub struct Made {
	/// What is in it, such as the name of an app.
	pub name: String ,
	pub at: Timestamp ,
	pub size: u64 ,
	/// A part of its address, so that only who was given that gets it.
	secret: String ,
	pub is_done: bool ,
	pub problem: Option<String> ,
	/// Who asked for their own docs. Those of the owner for the host have nobody here.
	#[ serde( default ) ]
	by: Option<Uuid> ,
}

/// Makes exports and takes them in.
pub struct Moving {
	pub( super ) engine: Arc<Engine> ,
	pub( super ) data_dir: PathBuf ,
	pub( super ) space: Space ,
	/// How long an export and an unused import stay.
	pub( super ) keep: Duration ,
	/// What is being worked on.
	pub( super ) busy: Mutex<HashSet<Uuid>> ,
	/// Only one piece of work goes on at a time, because each takes much memory and disk.
	turn: Mutex<()> ,
	/// The opened imports. Nothing else can have their databases open.
	pub( super ) stages: Mutex<BTreeMap<Uuid , Arc<Stage>>> ,
}

pub( super ) fn lock<T>( mutex: &Mutex<T> ) -> MutexGuard<'_ , T> {
	mutex.lock().unwrap_or_else( PoisonError::into_inner )
}

/// Checks a passphrase that something is about to be sealed with.
///
/// # Errors
///
/// If it is too short.
pub fn check_phrase( phrase: &str ) -> Result<() , Failure> {
	if phrase.chars().count() >= SHORTEST_PHRASE {
		return Ok( () );
	}
	let message = format!( "The passphrase needs {SHORTEST_PHRASE} characters or more." );
	Err( Failure::bad_input( "passphrase" , &message ) )
}

impl Moving {
	/// Removes what a stop has left half done, and goes on with the imports that were being taken.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn open(
		engine: Arc<Engine> ,
		data_dir: PathBuf ,
		space: Space ,
		keep: Duration ,
	) -> Result<Arc<Self>> {
		let moving = Arc::new( Self {
			engine ,
			data_dir ,
			space ,
			keep ,
			busy: Mutex::default() ,
			turn: Mutex::default() ,
			stages: Mutex::default() ,
		});
		moving.forget_unfinished()?;
		moving.sweep( Timestamp::now() )?;
		moving.go_on()?;
		let weak = Arc::downgrade( &moving );
		thread::Builder::new().name( "exports".to_owned() ).spawn( move || {
			loop {
				thread::sleep( SWEEP_EVERY );
				let Some( moving ) = weak.upgrade() else { return };
				if let Err( error ) = caught( || moving.sweep( Timestamp::now() ) ) {
					log!( "[error] old exports: {error:#}" );
				}
			}
		})?;
		Ok( moving )
	}

	fn exports( &self ) -> PathBuf {
		self.data_dir.join( "exports" )
	}

	fn forget_unfinished( &self ) -> Result<()> {
		let database = self.engine.host().people.database();
		for ( place , made ) in database.view( |tx| tx.all::<Made>( EXPORTS ) )? {
			if !made.is_done && made.problem.is_none() {
				let end = |made: &mut Made| {
					made.problem = Some( "The host stopped before it was finished.".to_owned() );
				};
				database.update( |tx| tx.change( EXPORTS , &place , end ) )?;
			}
		}
		Ok( () )
	}

	/// Removes what is past its time, and folders that no record has.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn sweep( self: &Arc<Self> , now: Timestamp ) -> Result<()> {
		let database = self.engine.host().people.database();
		let is_over = |at: Timestamp| at + self.keep <= now;
		// Each is read again once nobody else works on it.
		for ( place , made ) in database.view( |tx| tx.all::<Made>( EXPORTS ) )? {
			if !is_over( made.at ) {
				continue;
			}
			let Some( _busy ) = self.claim( Uuid::from_slice( &place )? ) else { continue };
			let made: Option<Made> = database.view( |tx| tx.get( EXPORTS , &place ) )?;
			if made.is_some_and( |made| is_over( made.at ) ) {
				database.update( |tx| tx.delete( EXPORTS , &place ) )?;
			}
		}
		for ( id , import ) in self.all_imports()? {
			if !is_over( import.at ) {
				continue;
			}
			let Some( _busy ) = self.claim( id ) else { continue };
			let import = self.find_import( id )?;
			if import.is_some_and( |import| is_over( import.at ) && !import.is_being_taken() ) {
				self.drop_import( id )?;
			}
		}
		for folder in [ self.exports() , self.data_dir.join( "imports" ) ] {
			let Ok( found ) = fs::read_dir( &folder ) else { continue };
			for one in found {
				let one = one?;
				let name = one.file_name().to_string_lossy().into_owned();
				let id: Option<Uuid> = name.split( '.' ).next().and_then( |id| id.parse().ok() );
				// The record is always there before the folder.
				if id.is_some_and( |id| self.is_busy( id ) )
					|| id.map_or( Ok( false ) , |id| self.has( id ) )?
				{
					continue;
				}
				if one.file_type()?.is_dir() {
					remove_folder( &one.path() )?;
				} else {
					fs::remove_file( one.path() )?;
				}
			}
		}
		Ok( () )
	}

	/// Whether there is an export or an import with this UUID.
	fn has( &self , id: Uuid ) -> Result<bool> {
		let database = self.engine.host().people.database();
		let is_made = |tx: &Tx| Ok( tx.get::<Made>( EXPORTS , id.as_bytes() )?.is_some() );
		Ok( database.view( is_made )? || self.find_import( id )?.is_some() )
	}

	pub( super ) fn is_busy( &self , id: Uuid ) -> bool {
		lock( &self.busy ).contains( &id )
	}

	/// Whether something is going on that does not end right now. What was done is saved a moment
	/// before the work on it ends, so who asks again at once would otherwise be refused.
	pub( super ) fn stays_busy( &self , id: Uuid ) -> bool {
		for _ in 0..20 {
			if !self.is_busy( id ) {
				return false;
			}
			thread::sleep( Duration::from_millis( 10 ) );
		}
		self.is_busy( id )
	}

	/// Marks something as being worked on, unless it is already. Only whoever has this changes the
	/// record, so what they read of it stays the newest until they are done.
	pub( crate ) fn claim( self: &Arc<Self> , id: Uuid ) -> Option<Busy> {
		lock( &self.busy ).insert( id ).then( || Busy { moving: Arc::clone( self ) , id } )
	}

	/// Does something on a thread of its own, after what is going on already. `begin` comes right
	/// away, and gives what the rest needs.
	pub( super ) fn work<T: Send + 'static>(
		self: &Arc<Self> ,
		id: Uuid ,
		begin: impl FnOnce() -> Result<T> ,
		what: impl FnOnce( &Self , T ) + Send + 'static ,
	) -> Result<()> {
		let busy = ( !self.stays_busy( id ) ).then( || self.claim( id ) ).flatten();
		let busy = busy.ok_or_else( still_working )?;
		let begun = begin()?;
		thread::Builder::new().name( "moving".to_owned() ).spawn( move || {
			let moving = Arc::clone( &busy.moving );
			let turn = lock( &moving.turn );
			what( &moving , begun );
			drop( turn );
			drop( busy );
		})?;
		Ok( () )
	}

	/// Begins to make an export for a passphrase.
	///
	/// # Errors
	///
	/// Those of the disk, and if the passphrase is too short.
	pub fn make( self: &Arc<Self> , name: &str , wanted: Wanted , phrase: &str ) -> Result<Uuid> {
		self.make_for( None , name , wanted , phrase )
	}

	/// The same for somebody who then finds it on their own screen. Each has one of these at a time.
	///
	/// # Errors
	///
	/// Those of `make`, and if the one before is still being made.
	pub fn make_for(
		self: &Arc<Self> ,
		by: Option<Uuid> ,
		name: &str ,
		wanted: Wanted ,
		phrase: &str ,
	) -> Result<Uuid> {
		check_phrase( phrase )?;
		if by.is_some() {
			let database = self.engine.host().people.database();
			for ( place , made ) in database.view( |tx| tx.all::<Made>( EXPORTS ) )? {
				if made.by == by {
					self.remove_export( Uuid::from_slice( &place )? )?;
				}
			}
		}
		let ( id , phrase ) = ( Uuid::random() , zeroize::Zeroizing::new( phrase.to_owned() ) );
		let made = Made {
			name: name.to_owned() ,
			at: Timestamp::now() ,
			size: 0 ,
			secret: URL_SAFE_NO_PAD.encode( random::<32>() ) ,
			is_done: false ,
			problem: None ,
			by ,
		};
		let begin = || self.save( id , &made ).map( |()| made );
		self.work( id , begin , move |moving , made| {
			let done = moving.make_now( id , &wanted , &phrase );
			let made = match done {
				Ok( size ) => Made { size , is_done: true , at: Timestamp::now() , ..made } ,
				Err( error ) => {
					log!( "[error] an export: {error:#}" );
					Made { problem: Some( format!( "{error:#}" ) ) , ..made }
				}
			};
			if let Err( error ) = moving.save( id , &made ) {
				log!( "[error] an export: {error:#}" );
			}
		})?;
		Ok( id )
	}

	fn save( &self , id: Uuid , made: &Made ) -> Result<()> {
		self.engine.host().people.database().update( |tx| tx.replace( EXPORTS , id.as_bytes() , made ) )
	}

	fn make_now( &self , id: Uuid , wanted: &Wanted , phrase: &str ) -> Result<u64> {
		let folder = self.exports();
		private_folder( &folder )?;
		let export = self.gather( id , wanted )?;
		let path = folder.join( format!( "{id}.part" ) );
		let mut file = OpenOptions::new()
			.write( true )
			.create( true )
			.truncate( true )
			.mode( 0o600 )
			.open( &path )?;
		export.write(
			FileSealer::with_passphrase( phrase , export.about.id , SealedKind::Export ) ,
			&mut file ,
		)?;
		file.sync_all()?;
		fs::rename( &path , folder.join( id.to_string() ) )?;
		Ok( export.size() )
	}

	fn gather( &self , id: Uuid , wanted: &Wanted ) -> Result<Export> {
		let host = self.engine.host();
		let folder = self.exports().join( format!( "{id}.making" ) );
		let export = Export::gather( &host.people , &host.apps , &self.data_dir , wanted , &folder )?;
		ensure!(
			export.size() <= self.space.left_in( Left::Low )? ,
			"there is not enough room for it on the disk"
		);
		Ok( export )
	}

	/// Writes an export straight to a command, and leaves nothing on the disk. `size` is told how
	/// large it will be before that.
	///
	/// # Errors
	///
	/// Those of `make`, and those of `out`.
	pub fn send(
		self: &Arc<Self> ,
		wanted: &Wanted ,
		phrase: &str ,
		out: &mut dyn Write ,
		size: impl FnOnce( u64 , &mut dyn Write ) -> Result<()> ,
	) -> Result<()> {
		check_phrase( phrase )?;
		let id = Uuid::random();
		let _busy = self.claim( id );
		let _turn = lock( &self.turn );
		let export = self.gather( id , wanted )?;
		size( export.size() , out )?;
		let sealer = FileSealer::with_passphrase( phrase , export.about.id , SealedKind::Export );
		export.write( sealer , out )
	}

	/// The exports there are, or only those that somebody asked for, the newest first.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn show_exports( &self , by: Option<Uuid> ) -> Result<Json> {
		let database = self.engine.host().people.database();
		let mut all = database.view( |tx| tx.all::<Made>( EXPORTS ) )?;
		all.retain( |( _ , made )| by.is_none() || made.by == by );
		all.sort_by_key( |( _ , made )| std::cmp::Reverse( made.at ) );
		let mut items = Vec::new();
		for ( place , made ) in all {
			let id = Uuid::from_slice( &place )?;
			let path = made
				.is_done
				.then( || format!( "{PATH}{id}/{}/{}" , made.secret , file_name( &made ) ) );
			items.push( Json::object( [
				( "id" , id.into() ) ,
				( "name" , made.name.into() ) ,
				( "at" , made.at.into() ) ,
				( "until" , ( made.at + self.keep ).into() ) ,
				( "size" , made.size.into() ) ,
				( "path" , path.into() ) ,
				( "problem" , made.problem.into() ) ,
			]));
		}
		Ok( Json::List( items ) )
	}

	/// Removes an export before its time.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn remove_export( self: &Arc<Self> , id: Uuid ) -> Result<()> {
		if self.stays_busy( id ) {
			return Err( still_working().into() );
		}
		self.engine.host().people.database().update( |tx| tx.delete( EXPORTS , id.as_bytes() ) )?;
		self.sweep( Timestamp::now() )
	}

	/// Opens the export that an address leads to, with its size and the name for the file.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn find_export( &self , path: &str ) -> Result<Option<( File , u64 , String )>> {
		let parts: Vec<_> = path.strip_prefix( PATH ).unwrap_or_default().split( '/' ).collect();
		let [ id , secret , _ ] = parts[ .. ] else { return Ok( None ) };
		let Ok( id ) = id.parse::<Uuid>() else { return Ok( None ) };
		let made: Option<Made> =
			self.engine.host().people.database().view( |tx| tx.get( EXPORTS , id.as_bytes() ) )?;
		let is_it = |made: &Made| {
			made.is_done
				&& made.at + self.keep > Timestamp::now()
				&& crate::encryption::is_equal( made.secret.as_bytes() , secret.as_bytes() )
		};
		let Some( made ) = made.filter( is_it ) else { return Ok( None ) };
		let file = File::open( self.exports().join( id.to_string() ) ).context( "an export" )?;
		let size = file.metadata()?.len();
		Ok( Some( ( file , size , file_name( &made ) ) ) )
	}
}

/// Where exports are downloaded. After it come the ID, the secret and a name.
pub const PATH: &str = "/_host/exports/";

/// The name that a browser saves it with.
fn file_name( made: &Made ) -> String {
	let name = crate::names::short( &made.name ).unwrap_or_else( || "export".to_owned() );
	let day = made.at.to_zoned_datetime( jiff::tz::TimeZone::system() ).date();
	format!( "{name}-{day}.export" )
}

pub( super ) fn still_working() -> Failure {
	Failure::not_possible( "The host is still working on this." )
}

/// Marks something as being worked on for as long as it is there.
pub( crate ) struct Busy {
	moving: Arc<Moving> ,
	id: Uuid ,
}

impl Drop for Busy {
	fn drop( &mut self ) {
		lock( &self.moving.busy ).remove( &self.id );
	}
}

/// The record of an import is in its own module.
pub( super ) const RECORDS: crate::store::Bucket = IMPORTS;
