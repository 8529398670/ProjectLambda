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
use crate::releases::Engine;
use crate::store::{ EXPORTS , IMPORTS , private_folder };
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
		} );
		moving.forget_unfinished()?;
		moving.sweep( Timestamp::now() )?;
		moving.go_on()?;
		let weak = Arc::downgrade( &moving );
		thread::Builder::new().name( "exports".to_owned() ).spawn( move || {
			loop {
				thread::sleep( SWEEP_EVERY );
				let Some( moving ) = weak.upgrade() else { return };
				if let Err( error ) = moving.sweep( Timestamp::now() ) {
					log!( "[error] old exports: {error:#}" );
				}
			}
		} )?;
		Ok( moving )
	}

	fn exports( &self ) -> PathBuf {
		self.data_dir.join( "exports" )
	}

	fn forget_unfinished( &self ) -> Result<()> {
		let database = self.engine.host().people.database();
		for ( place , made ) in database.view( |tx| tx.all::<Made>( EXPORTS ) )? {
			if !made.is_done && made.problem.is_none() {
				let problem = Some( "The host stopped before it was finished.".to_owned() );
				database.update( |tx| tx.put( EXPORTS , &place , &Made { problem , ..made } ) )?;
			}
		}
		Ok( () )
	}

	/// Removes what is past its time, and folders that no record has.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn sweep( &self , now: Timestamp ) -> Result<()> {
		let database = self.engine.host().people.database();
		let made = database.view( |tx| tx.all::<Made>( EXPORTS ) )?;
		let mut stays = HashSet::new();
		for ( place , made ) in made {
			let id = Uuid::from_slice( &place )?;
			if made.at + self.keep > now || self.is_busy( id ) {
				stays.insert( id );
			} else {
				database.update( |tx| tx.delete( EXPORTS , &place ) )?;
			}
		}
		for ( id , import ) in self.all_imports()? {
			if import.at + self.keep > now || self.is_busy( id ) || import.is_being_taken() {
				stays.insert( id );
			} else {
				self.drop_import( id )?;
			}
		}
		for folder in [ self.exports() , self.data_dir.join( "imports" ) ] {
			let Ok( found ) = fs::read_dir( &folder ) else { continue };
			for one in found {
				let one = one?;
				let name = one.file_name().to_string_lossy().into_owned();
				let id = name.split( '.' ).next().and_then( |id| id.parse().ok() );
				if id.is_some_and( |id| stays.contains( &id ) || self.is_busy( id ) ) {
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

	pub( super ) fn is_busy( &self , id: Uuid ) -> bool {
		lock( &self.busy ).contains( &id )
	}

	/// Does something on a thread of its own, after what is going on already.
	pub( super ) fn work(
		self: &Arc<Self> ,
		id: Uuid ,
		what: impl FnOnce( &Self ) + Send + 'static ,
	) -> Result<()> {
		if !lock( &self.busy ).insert( id ) {
			return Err( Failure::not_possible( "The host is still working on this." ).into() );
		}
		let moving = Arc::clone( self );
		let begun = thread::Builder::new().name( "moving".to_owned() ).spawn( move || {
			let ready = Busy { moving: &moving , id };
			let turn = lock( &moving.turn );
			what( &moving );
			drop( ( turn , ready ) );
		} );
		if begun.is_err() {
			lock( &self.busy ).remove( &id );
		}
		Ok( begun.map( drop )? )
	}

	/// Begins to make an export for a passphrase.
	///
	/// # Errors
	///
	/// Those of the disk, and if the passphrase is too short.
	pub fn make( self: &Arc<Self> , name: &str , wanted: Wanted , phrase: &str ) -> Result<Uuid> {
		check_phrase( phrase )?;
		let ( id , phrase ) = ( Uuid::random() , zeroize::Zeroizing::new( phrase.to_owned() ) );
		let made = Made {
			name: name.to_owned() ,
			at: Timestamp::now() ,
			size: 0 ,
			secret: URL_SAFE_NO_PAD.encode( random::<32>() ) ,
			is_done: false ,
			problem: None ,
		};
		self.save( id , &made )?;
		self.work( id , move |moving| {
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
		} )?;
		Ok( id )
	}

	fn save( &self , id: Uuid , made: &Made ) -> Result<()> {
		self.engine.host().people.database().update( |tx| tx.put( EXPORTS , id.as_bytes() , made ) )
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
		&self ,
		wanted: &Wanted ,
		phrase: &str ,
		out: &mut dyn Write ,
		size: impl FnOnce( u64 , &mut dyn Write ) -> Result<()> ,
	) -> Result<()> {
		check_phrase( phrase )?;
		let id = Uuid::random();
		lock( &self.busy ).insert( id );
		let _busy = Busy { moving: self , id };
		let _turn = lock( &self.turn );
		let export = self.gather( id , wanted )?;
		size( export.size() , out )?;
		let sealer = FileSealer::with_passphrase( phrase , export.about.id , SealedKind::Export );
		export.write( sealer , out )
	}

	/// The exports there are, the newest first.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn show_exports( &self ) -> Result<Json> {
		let database = self.engine.host().people.database();
		let mut all = database.view( |tx| tx.all::<Made>( EXPORTS ) )?;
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
			] ) );
		}
		Ok( Json::List( items ) )
	}

	/// Removes an export before its time.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn remove_export( &self , id: Uuid ) -> Result<()> {
		if self.is_busy( id ) {
			return Err( Failure::not_possible( "The host is still working on this." ).into() );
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

/// Marks something as being worked on for as long as it is there.
struct Busy<'a> {
	moving: &'a Moving ,
	id: Uuid ,
}

impl Drop for Busy<'_> {
	fn drop( &mut self ) {
		lock( &self.moving.busy ).remove( &self.id );
	}
}

/// The record of an import is in its own module.
pub( super ) const RECORDS: crate::store::Bucket = IMPORTS;
