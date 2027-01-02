//! The files that are attached to docs. Each has a key of its own and is sealed in pieces. For a
//! page the shell seals and opens them, for a lambda the host does.

mod copied;
mod info;
mod record;
mod stream;
mod trash;
mod undo;
mod writers;

use std::cell::RefCell;
use std::collections::{ BTreeMap , BTreeSet , HashSet };
use std::ffi::OsString;
use std::fs::{ self , File , OpenOptions };
use std::io;
use std::os::unix::fs::{ FileExt as _ , OpenOptionsExt as _ };
use std::path::PathBuf;
use std::sync::mpsc::{ Receiver , RecvTimeoutError , SyncSender , sync_channel };
use std::sync::{ Arc , Condvar , Mutex , PoisonError , Weak };
use std::thread;
use std::time::{ Duration , Instant };

use anyhow::{ Context as _ , Result };
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use jiff::Timestamp;

pub( crate ) use self::copied::{
	Brought , Shown , add_mirrored , bring_bytes , drop_mirrored , is_same_info , mark_of ,
	shown_to_mirror ,
};
use self::info::{ COPIES , Info };
use self::record::{ Gone , Record , add , mark , of_doc , save };
pub( crate ) use self::record::{
	all_of , copy_some , find , folder_of , piece_of , place_of_whole , remove , remove_of_collection ,
	remove_of_doc , shown_of , sizes , sizes_of , take_in , unlink ,
};
pub( crate ) use self::record::{ find as find_record , give_to , pass_on };
use self::stream::read_sealed;
pub use self::stream::{ FileReader , FileWriter };
use self::undo::note_change;
pub( crate ) use self::undo::{ doc_of , is_other , take_back };
use self::writers::{ Open , Writers };
use crate::actions::{ FileChange , Origin };
use crate::backup::{ self , What , early };
use crate::collections::Collection;
use crate::disk::{ Space , Stage };
use crate::docs::mirrored;
use crate::docs::{ FilesKeys , Holder , moment_of , read_bytes };
use crate::encryption::{
	BODY_GROWS , FileKey , Uuid , WRAPPED_KEY_SIZE , hash_piece , open_file_info , seal_file_info ,
	unwrap_file_key , wrap_file_key ,
};
use crate::json::Json;
use crate::lists;
use crate::log;
use crate::log::caught;
use crate::people::{ Instance , People };
use crate::room::{ Asker , Held , HeldBytes , Share };
use crate::store::{ FILES , Tx , WriteTx , private_folder };
use crate::wire::{ Access , Beside , Call , Failure , Input , Kind , Reach , Registry , Verb };

/// How often old uploads are looked for.
const LOOK_FOR_OLD: Duration = Duration::from_secs( 60 * 60 );

/// How long a change can wait for its turn.
const LONGEST_WAIT: Duration = Duration::from_secs( 10 );

/// The longest that what is known of a file can be, sealed.
const LONGEST_INFO: usize = 4096;

/// The most of a file that a lambda sends which is in one piece. The host has a whole piece of
/// each such file in memory, so smaller ones let more lambdas write at once.
const LAMBDA_PIECE: u64 = 2_000_000;

/// How many files one answer has.
const STEP: usize = 200;

/// What this module needs to know from the settings.
#[ derive( Clone ) ]
pub struct Settings {
	pub data_dir: PathBuf ,
	pub space: Space ,
	/// How much of a file is in one piece, in bytes.
	pub piece: u64 ,
	/// How long an upload is kept to which nothing more comes.
	pub uploads: Duration ,
}

/// The `files.*` verbs.
pub struct Attached {
	settings: Settings ,
	people: Arc<People> ,
	/// The pieces that are written right now. The same one can come twice at once, each time
	/// sealed anew, and the two must not get mixed up.
	writing: Mutex<HashSet<( Uuid , u64 )>> ,
	written: Condvar ,
	/// The files that scripts send in pieces.
	writers: Writers ,
	/// What files take that are not whole yet, as their pieces come.
	open: Open ,
	/// Its thread ends when this goes.
	_going: SyncSender<()> ,
}

/// What a request says about the caller.
struct From<'a> {
	reach: &'a Reach ,
	instance: Arc<Instance> ,
	/// Whether it gets files as they are, and sends them so.
	is_lambda: bool ,
	/// If it is a lambda that knows nothing of the doc that its files go to.
	only: Option<Only> ,
}

/// The one doc that a lambda brings files into without seeing it.
#[ derive( Clone , Copy ) ]
struct Only {
	/// The UUIDs of the collection and the doc.
	doc: ( Uuid , Uuid ) ,
	/// Its action and the lambda itself, which its files are marked with.
	by: ( Uuid , Uuid ) ,
}

impl Attached {
	/// # Errors
	///
	/// If there can be no thread.
	pub fn new( settings: Settings , people: Arc<People> ) -> Result<Arc<Self>> {
		let ( going , gone ) = sync_channel( 0 );
		let attached = Arc::new( Self {
			settings ,
			people ,
			writing: Mutex::default() ,
			written: Condvar::new() ,
			writers: Writers::default() ,
			open: Open::default() ,
			_going: going ,
		});
		let weak = Arc::downgrade( &attached );
		thread::Builder::new()
			.name( "files".to_owned() )
			.spawn( move || sweep_often( &weak , &gone ) )?;
		Ok( attached )
	}

	/// Adds the verbs of this module.
	pub fn register( self: Arc<Self> , registry: &mut Registry ) {
		const BOTH: &[ Kind ] = &[ Kind::Page , Kind::Lambda ];
		// Lambdas send the whole contents at once.
		const PAGE: &[ Kind ] = &[ Kind::Page ];
		const ALL: &[ Kind ] = &[ Kind::Page , Kind::Lambda , Kind::Visitor ];
		type Run = fn( &Arc<Attached> , &mut Call , &Input ) -> Result<Json>;
		let verbs: [ ( _ , _ , _ , Run ); 14 ] = [
			( "files.start" , BOTH , true , Self::start ) ,
			( "files.send" , PAGE , true , Self::send ) ,
			( "files.arrived" , PAGE , false , Self::arrived ) ,
			( "files.trim" , PAGE , true , Self::trim ) ,
			( "files.finish" , PAGE , true , Self::finish ) ,
			( "files.cancel" , PAGE , true , Self::cancel ) ,
			( "files.read" , ALL , false , Self::read ) ,
			( "files.details" , ALL , false , Self::details ) ,
			( "files.list" , ALL , false , Self::list ) ,
			( "files.rename" , BOTH , true , Self::rename ) ,
			( "files.delete" , BOTH , true , Self::delete ) ,
			( "files.trash" , BOTH , false , Self::trash ) ,
			( "files.restore" , BOTH , true , Self::restore ) ,
			( "files.purge" , BOTH , true , Self::purge ) ,
		];
		for ( name , callers , changes , run ) in verbs {
			let attached = Arc::clone( &self );
			let verb = Verb { name , callers , changes , before_setup: false };
			registry.add( verb , move |call , input| run( &attached , call , input ) );
		}
	}

	fn from<'a>( &self , call: &'a Call ) -> Result<From<'a>> {
		let reach = call.reach()?;
		let instance =
			self.people.instance( reach.instance ).context( "a key without an instance" )?;
		// A key gets the same as a lambda, over a connection that the host has opened itself.
		let is_lambda = matches!( call.caller.kind() , Kind::Lambda | Kind::Key );
		let Some( fetcher ) = &reach.fetcher else {
			return Ok( From { reach , instance , is_lambda , only: None } );
		};
		let into = fetcher.into.as_ref().ok_or_else( || {
			Failure::not_allowed( "Whoever called this lambda named no doc for its files." )
		})?;
		let action = reach.run.as_ref().map_or( call.action_id , |run| run.action_id );
		let only = Only { doc: into.doc , by: ( action , reach.piece ) };
		Ok( From { reach: &into.reach , instance , is_lambda , only: Some( only ) } )
	}

	/// Saves something, unless the caller's key has ended.
	fn change<T>(
		&self ,
		call: &Call ,
		from: &From<'_> ,
		work: impl FnOnce( &WriteTx ) -> Result<T> ,
		answer: impl FnOnce( &T ) -> Json ,
	) -> Result<( T , Json )> {
		let database = &from.instance.database;
		let _turn =
			database.turn( from.reach.asker() , LONGEST_WAIT ).ok_or_else( Failure::no_room )?;
		let mut going = None;
		let saved = database.update( |tx| {
			going = Some( from.reach.ending.hold().ok_or_else( Failure::key_expired )? );
			let done = work( tx )?;
			let answer = answer( &done );
			if let Some( retry ) = &call.retry {
				retry.save_with( tx , &answer )?;
			}
			Ok( ( done , answer ) )
		});
		drop( going );
		saved
	}

	/// Checks that this much more can go to the disk.
	fn check_room( &self , more: u64 ) -> Result<()> {
		let left = self.settings.space.left_in( Stage::Low )?;
		if more > left { Err( Failure::out_of_space().into() ) } else { Ok( () ) }
	}

	/// How much an account can still store, without counting one file. The owner can store all
	/// that fits. What only lambdas write counts for its collection.
	fn room_of(
		&self ,
		tx: &Tx ,
		reach: &Reach ,
		place: &Collection ,
		but: Uuid ,
	) -> Result<Option<u64>> {
		if place.is_written() {
			let own = find( tx , but )?.map_or( 0 , |one| one.size );
			return self.people.storage_left_in( tx , place , own ).map( Some );
		}
		let own = lists::with_behind( tx , reach.account )?;
		let own = find( tx , but )?.filter( |one| own.contains( &one.account ) );
		self.people.storage_left( tx , reach.account , own.map_or( 0 , |one| one.size ) )
	}

	/// The answer if there is not enough.
	fn no_room( &self , account: Uuid , place: Option<&Collection> ) -> Result<Failure> {
		if let Some( place ) = place.filter( |one| one.is_written() ) {
			return Ok( Failure::collection_full( self.people.storage_of( place ) ) );
		}
		let limits = self.people.limits_of( account )?;
		Ok( Failure::storage_full( limits.map_or( 0 , |limits| limits.storage ) ) )
	}

	/// Begins a file. A page sends its pieces after that, and can go on with one that it began
	/// before. For a lambda the answer has what takes the contents.
	fn start( self: &Arc<Self> , call: &mut Call , input: &Input ) -> Result<Json> {
		let from = self.from( call )?;
		if from.is_lambda {
			return self.start_for_lambda( call , input );
		}
		let id = read_id( input , "id" )?;
		let size = input.optional_number( "size" )?.ok_or_else( || missing( "size" ) )?;
		let info = read_info( input )?;
		let copy_of = read_copy( input )?;
		let account_keys = self.people.account_keys( from.reach.account )?;
		let work = |tx: &WriteTx| {
			let mut holder =
				Holder::named( tx , &from.instance , from.reach , input , Access::Write )?;
			check_free( tx , call , input , holder.doc )?;
			if let Some( record ) = find( tx , id )? {
				let is_same = ( record.collection , record.doc )
					== ( holder.collection.id , holder.doc )
					&& record.size == size
					&& !record.is_done && record.copy_of == copy_of;
				return if is_same { Ok( record ) } else { Err( Failure::id_taken().into() ) };
			}
			let key = if holder.is_sealed() {
				holder.is_newest( tx , input , account_keys.as_ref() )?;
				let key = read_bytes( input , "key" )?;
				if key.len() != WRAPPED_KEY_SIZE {
					return Err(
						Failure::bad_input( "key" , "This is not the key of a file." ).into()
					);
				}
				key
			} else {
				let wrong = || Failure::bad_input( "file_key" , "This is not the key of a file." );
				let key = FileKey::read( read_bytes( input , "file_key" )? ).ok_or_else( wrong )?;
				if key.id() != id {
					return Err( wrong().into() );
				}
				check_info( &key , id , &info , Some( size ) )?;
				let files = holder.files_keys( tx , &from.instance , from.reach )?;
				wrap_file_key( &files.own , holder.doc , id , &key )
			};
			let place = &holder.collection;
			if self.room_of( tx , from.reach , place , id )?.is_some_and( |room| size > room ) {
				return Err( self.no_room( from.reach.account , Some( place ) )?.into() );
			}
			self.check_room( size )?;
			let mut record = self.new_record( &holder , from.reach , &key , &info );
			record.older_keys = holder.attach( tx )?;
			( record.size , record.copy_of ) = ( size , copy_of );
			check_original( tx , &record )?;
			self.make( &from.instance , id )?;
			add( tx , id , &record )?;
			Ok( record )
		};
		self.change( call , &from , work , |record| progress( id , record ) ).map( |( _ , json )| json )
	}

	fn start_for_lambda( self: &Arc<Self> , call: &mut Call , input: &Input ) -> Result<Json> {
		if call.came_beside.is_none() {
			let message = "The contents of a file go to /_host/file.";
			return Err( Failure::not_supported( message ).into() );
		}
		let in_pieces = call.caller.kind() == Kind::Key && input.flag( "in_pieces" )?;
		// Without its contents nothing is done yet. So a file that comes in one request is noted for a
		// repeat once it is whole, and until then the same request is refused.
		let retry = if in_pieces { None } else { call.retry.take() };
		let from = self.from( call )?;
		let key = FileKey::random();
		let id = key.id();
		let copy_of = read_copy( input )?;
		let mut info = Info::new( input.text( "name" )? , input.optional_text( "type" )? , 0 )?;
		if let Some( ( original , copy ) ) = &copy_of {
			info = info.copy_of( &original.to_string() , copy );
		}
		let work = |tx: &WriteTx| {
			let mut holder = match from.only {
				None => Holder::named( tx , &from.instance , from.reach , input , Access::Write )? ,
				Some( Only { doc , .. } ) => {
					Holder::of( tx , &from.instance , from.reach , doc , Access::Write )?
						.ok_or_else( || {
							Failure::not_allowed( "The doc for its files is gone." )
						})?
				}
			};
			mirrored::check_open( tx , holder.doc )?;
			let files = holder.files_keys( tx , &from.instance , from.reach )?;
			let wrapped = wrap_file_key( &files.own , holder.doc , id , &key );
			let sealed = seal_file_info( &key , id , info.write().as_bytes() );
			let mut record = self.new_record( &holder , from.reach , &wrapped , &sealed );
			( record.copy_of , record.is_from_lambda ) = ( copy_of , true );
			record.older_keys = holder.attach( tx )?;
			record.piece = record.piece.min( LAMBDA_PIECE );
			record.by = from.only.map( |only| only.by );
			check_original( tx , &record )?;
			if let Some( ( original , _ ) ) = &record.copy_of {
				Self::find( tx , &from , *original , Access::Write , true )?;
			}
			self.check_room( 0 )?;
			let file = self.make( &from.instance , id )?;
			add( tx , id , &record )?;
			Ok( ( record , file , self.room_of( tx , from.reach , &holder.collection , id )? ) )
		};
		let ( ( record , file , room ) , answer ) = self.change( call , &from , work , |( record , .. )| {
			let mut answer = vec![ ( "id" , id.into() ) ];
			// A script asks for it, and so does its repeat.
			answer.extend( in_pieces.then( || ( "piece" , record.piece.into() ) ) );
			Json::object( answer )
		})?;
		let writer = FileWriter {
			attached: Arc::clone( self ) ,
			instance: Arc::clone( &from.instance ) ,
			reach: from.reach.clone() ,
			only: from.only ,
			origin: Origin::of( call , from.reach ) ,
			file ,
			key ,
			id ,
			info ,
			record ,
			room ,
			counted: 0 ,
			buffer: Vec::new() ,
			is_done: false ,
			retry ,
		};
		if in_pieces {
			self.writers.add( id , writer )?;
			return Ok( answer );
		}
		call.gives_beside = Some( Beside::Writer( Box::new( writer ) ) );
		Ok( answer )
	}

	fn new_record( &self , holder: &Holder , reach: &Reach , key: &[ u8 ] , info: &[ u8 ] ) -> Record {
		let now = Timestamp::now();
		Record {
			collection: holder.collection.id ,
			doc: holder.doc ,
			account: holder.collection.standing( reach ) ,
			key: URL_SAFE_NO_PAD.encode( key ) ,
			older_keys: 0 ,
			info: URL_SAFE_NO_PAD.encode( info ) ,
			size: 0 ,
			piece: self.settings.piece ,
			arrived: BTreeSet::new() ,
			is_done: false ,
			is_from_lambda: false ,
			by: None ,
			created_at: now ,
			touched_at: now ,
			copy_of: None ,
			copies: BTreeMap::new() ,
			gone: None ,
		}
	}

	fn make( &self , instance: &Instance , id: Uuid ) -> Result<File> {
		let folder = folder_of( &self.settings.data_dir , instance.id );
		private_folder( &folder )?;
		let mut options = OpenOptions::new();
		// One can be left of a start that was not saved.
		options.read( true ).write( true ).create( true ).truncate( true ).mode( 0o600 );
		let file = options.open( folder.join( id.to_string() ) )?;
		// Its name has to be there after a power cut, if the database has it.
		File::open( folder )?.sync_all()?;
		Ok( file )
	}

	fn open( &self , instance: &Instance , id: Uuid ) -> Result<File> {
		let path = folder_of( &self.settings.data_dir , instance.id ).join( id.to_string() );
		match OpenOptions::new().read( true ).write( true ).open( path ) {
			// It was deleted a moment ago.
			Err( error ) if error.kind() == io::ErrorKind::NotFound => {
				Err( Failure::no_file().into() )
			}
			opened => Ok( opened? ) ,
		}
	}

	/// Finds a file that the caller can see, with its doc.
	/// The same for reading, also as it was after an action that a page names.
	fn find_at(
		tx: &Tx ,
		call: &Call ,
		from: &From<'_> ,
		id: Uuid ,
		input: &Input ,
	) -> Result<( Holder , Record )> {
		let moment = if from.only.is_some() { None } else { moment_of( tx , call , input )? };
		let Some( moment ) = moment else {
			return Self::find( tx , from , id , Access::Read , true );
		};
		let record = find( tx , id )?.filter( |record| record.is_done );
		let record = record.ok_or_else( Failure::no_file )?;
		// A small copy is there as long as what it is a copy of.
		let shown = match &record.copy_of {
			Some( ( original , _ ) ) => {
				let original = ( *original , find( tx , *original )?.ok_or_else( Failure::no_file )? );
				undo::at( tx , &moment , original.0 , original.1 )?.map( |_| record.clone() )
			}
			None => undo::at( tx , &moment , id , record.clone() )? ,
		};
		let shown = shown.ok_or_else( Failure::no_file )?;
		let place = ( record.collection , record.doc );
		let holder = Holder::past( tx , &from.instance , from.reach , place , &moment )?;
		Ok( ( holder.ok_or_else( Failure::no_file )? , shown ) )
	}

	fn find(
		tx: &Tx ,
		from: &From<'_> ,
		id: Uuid ,
		want: Access ,
		is_done: bool ,
	) -> Result<( Holder , Record )> {
		let record =
			find( tx , id )?.filter( |record| record.is_done == is_done && record.gone.is_none() );
		// One that knows nothing of its doc sees only what it brought there itself.
		let is_own = |record: &Record| {
			from.only.is_none_or( |only| {
				( record.collection , record.doc ) == only.doc && record.by == Some( only.by )
			})
		};
		let record = record.filter( is_own ).ok_or_else( Failure::no_file )?;
		let place = ( record.collection , record.doc );
		let holder = Holder::of( tx , &from.instance , from.reach , place , want )?;
		Ok( ( holder.ok_or_else( Failure::no_file )? , record ) )
	}

	/// Saves one piece of a file, as the shell sealed it.
	fn send( self: &Arc<Self> , call: &mut Call , input: &Input ) -> Result<Json> {
		let bytes = call.came_beside.take().ok_or_else( || {
			Failure::bad_request( "A piece of a file has to come with this request." )
		})?;
		let from = self.from( call )?;
		let id = read_id( input , "file" )?;
		let number = input.optional_number( "piece" )?.ok_or_else( || missing( "piece" ) )?;
		if from.is_lambda {
			let next = self.writers.push( id , from.reach , number , &bytes )?;
			return Ok( Json::object( [ ( "arrived" , next.into() ) ] ) );
		}
		if hash_piece( &bytes ) != input.text( "hash" )? {
			return Err( Failure::bad_file( "The piece did not arrive as it was sent." ).into() );
		}
		let _writing = self.begin( id , number );
		let look = |tx: &Tx| Self::find( tx , &from , id , Access::Write , false );
		let ( _ , record ) = from.instance.database.view( look )?;
		if number >= record.pieces()
			|| bytes.len() as u64 != record.length_of( number ) + BODY_GROWS as u64
		{
			return Err( Failure::bad_file( "This piece does not fit into its file." ).into() );
		}
		if !record.arrived.contains( &number ) {
			self.check_room( bytes.len() as u64 )?;
			let file = self.open( &from.instance , id )?;
			file.write_all_at( &bytes , record.start_of( number ) )?;
			// It counts only once the disk has it.
			file.sync_data()?;
		}
		drop( bytes );
		let work = |tx: &WriteTx| {
			let ( _ , mut record ) = Self::find( tx , &from , id , Access::Write , false )?;
			record.arrived.insert( number );
			record.touched_at = Timestamp::now();
			save( tx , id , &record )?;
			Ok( record )
		};
		let answer =
			|record: &Record| Json::object( [ ( "arrived" , ( record.arrived.len() as u64 ).into() ) ] );
		self.change( call , &from , work , answer ).map( |( _ , json )| json )
	}

	/// Waits until nobody else writes this piece.
	fn begin( &self , id: Uuid , number: u64 ) -> Writing<'_> {
		let mut writing = self.writing.lock().unwrap_or_else( PoisonError::into_inner );
		while !writing.insert( ( id , number ) ) {
			writing = self.written.wait( writing ).unwrap_or_else( PoisonError::into_inner );
		}
		Writing { attached: self , piece: ( id , number ) }
	}

	/// Says which pieces are there of a file that is not finished.
	fn arrived( self: &Arc<Self> , call: &mut Call , input: &Input ) -> Result<Json> {
		let ( from , id ) = ( self.from( call )? , read_id( input , "file" )? );
		from.instance.database.view( |tx| {
			let ( _ , record ) = Self::find( tx , &from , id , Access::Read , false )?;
			Ok( progress( id , &record ) )
		})
	}

	/// Gives a file its real size, if it was begun before anybody knew that, as a recording is. It
	/// was begun with the most that it can have.
	fn trim( self: &Arc<Self> , call: &mut Call , input: &Input ) -> Result<Json> {
		let ( from , id ) = ( self.from( call )? , read_id( input , "file" )? );
		let size = input.optional_number( "size" )?.ok_or_else( || missing( "size" ) )?;
		let info = read_info( input )?;
		let work = |tx: &WriteTx| {
			let ( holder , mut record ) = Self::find( tx , &from , id , Access::Write , false )?;
			let before = record.size;
			let arrived = record.arrived.clone();
			let lengths: Vec<_> =
				arrived.iter().map( |number| record.length_of( *number ) ).collect();
			record.size = size;
			let fits = |( number , length ): ( &u64 , &u64 )| {
				*number < record.pieces() && record.length_of( *number ) == *length
			};
			if record.is_from_lambda || size > before || !arrived.iter().zip( &lengths ).all( fits )
			{
				return Err(
					Failure::bad_input( "size" , "The file cannot have this size." ).into()
				);
			}
			let files = Self::keys_to_show( tx , &from , &holder )?;
			if let Some( files ) = files {
				check_info( &key_of( &files , id , &record )? , id , &info , Some( size ) )?;
			}
			record.info = URL_SAFE_NO_PAD.encode( &info );
			record.touched_at = Timestamp::now();
			save( tx , id , &record )?;
			Ok( record )
		};
		self.change( call , &from , work , |record| progress( id , record ) ).map( |( _ , json )| json )
	}

	/// Makes a file count, once every piece is there.
	fn finish( self: &Arc<Self> , call: &mut Call , input: &Input ) -> Result<Json> {
		let ( from , id ) = ( self.from( call )? , read_id( input , "file" )? );
		if from.is_lambda {
			if let Some( writer ) = self.writers.take( id , from.reach ) {
				return writer.finish();
			}
			// The answer can have been lost.
			return self.details( call , input );
		}
		let work = |tx: &WriteTx| {
			// The answer can have been lost.
			if find( tx , id )?.is_some_and( |record| record.is_done ) {
				return Self::find( tx , &from , id , Access::Write , true ).map( |_| Vec::new() );
			}
			let ( _ , mut record ) = Self::find( tx , &from , id , Access::Write , false )?;
			if record.is_from_lambda {
				return Err( Failure::bad_file( "A lambda still sends this file." ).into() );
			}
			let missing = record.pieces() - record.arrived.len() as u64;
			if missing > 0 {
				let failure = Failure::bad_file( "Some pieces of the file are missing." );
				return Err( failure.with( "missing" , missing ).into() );
			}
			let gone = complete( tx , id , &mut record )?;
			note_change( tx , call , &from , id , FileChange::Added )?;
			Ok( gone )
		};
		let ( gone , answer ) =
			self.change( call , &from , work , |_| Json::object( [ ( "id" , id.into() ) ] ) )?;
		unlink( &self.settings.data_dir , from.instance.id , &gone );
		Ok( answer )
	}

	/// Makes a file of a lambda count.
	fn keep_new( self: Arc<Self> , new: &mut FileWriter ) -> Result<Json> {
		let from = From {
			reach: &new.reach ,
			instance: Arc::clone( &new.instance ) ,
			is_lambda: true ,
			only: new.only ,
		};
		new.info.size = new.record.size;
		let sealed = seal_file_info( &new.key , new.id , new.info.write().as_bytes() );
		let ( id , size ) = ( new.id , new.record.size );
		let database = &from.instance.database;
		let _turn =
			database.turn( from.reach.asker() , LONGEST_WAIT ).ok_or_else( Failure::no_room )?;
		let ( gone , answer ) = database.update( |tx| {
			let _going = from.reach.ending.hold().ok_or_else( Failure::key_expired )?;
			let ( holder , mut record ) = Self::find( tx , &from , id , Access::Write , false )?;
			let place = &holder.collection;
			if self.room_of( tx , from.reach , place , id )?.is_some_and( |room| size > room ) {
				return Err( self.no_room( from.reach.account , Some( place ) )?.into() );
			}
			record.size = size;
			record.info = URL_SAFE_NO_PAD.encode( &sealed );
			let gone = complete( tx , id , &mut record )?;
			undo::record_change(
				tx ,
				( new.origin.clone() , from.reach ) ,
				&from.instance ,
				id ,
				FileChange::Added ,
			)?;
			let files = holder.files_keys( tx , &from.instance , from.reach )?;
			let answer = self.show( tx , &from , &holder , Some( &files ) , ( id , &record ) )?;
			if let Some( retry ) = &new.retry {
				// What the file is called can come from an end-to-end doc.
				let short = retry.is_keyed().then( || Json::object( [ ( "id" , id.into() ) ] ) );
				retry.save_with( tx , short.as_ref().unwrap_or( &answer ) )?;
			}
			Ok( ( gone , answer ) )
		})?;
		unlink( &self.settings.data_dir , new.instance.id , &gone );
		Ok( answer )
	}

	/// Forgets a file of a lambda that did not come whole.
	fn drop_new( &self , instance: &Instance , id: Uuid ) {
		let dropped = instance.database.update( |tx| match find( tx , id )? {
			Some( record ) if !record.is_done => remove( tx , id , &record ) ,
			_ => Ok( Vec::new() ) ,
		});
		match dropped {
			Ok( gone ) => unlink( &self.settings.data_dir , instance.id , &gone ) ,
			Err( error ) => log!( "[error] a file that did not come whole: {error:#}" ) ,
		}
	}

	fn cancel( self: &Arc<Self> , call: &mut Call , input: &Input ) -> Result<Json> {
		let ( from , id ) = ( self.from( call )? , read_id( input , "file" )? );
		if from.is_lambda {
			drop( self.writers.take( id , from.reach ) );
			return Ok( Json::object( [ ( "id" , id.into() ) ] ) );
		}
		self.remove( call , input , false )
	}

	fn delete( self: &Arc<Self> , call: &mut Call , input: &Input ) -> Result<Json> {
		self.remove( call , input , true )
	}

	fn remove( &self , call: &Call , input: &Input , is_done: bool ) -> Result<Json> {
		let ( from , id ) = ( self.from( call )? , read_id( input , "file" )? );
		let for_good = input.flag( "for_good" )?;
		let work = |tx: &WriteTx| {
			let ( holder , record ) = Self::find( tx , &from , id , Access::Write , is_done )?;
			check_free( tx , call , input , holder.doc )?;
			if is_done && for_good && record.copy_of.is_none() {
				holder.check_erase( tx , from.reach )?;
			}
			// A small copy can be made again.
			if !is_done
				|| for_good || record.copy_of.is_some()
				|| holder.collection.keep.is_throwaway
			{
				let keep = &holder.collection.keep;
				if is_done && record.copy_of.is_none() && !keep.is_throwaway {
					// A backup still has it.
					let until = Timestamp::now() + keep.in_trash();
					early::note( tx , early::Kind::File , holder.collection.id , id , until )?;
				}
				return remove( tx , id , &record );
			}
			let gone = Gone { at: Timestamp::now() , by: holder.collection.standing( from.reach ) };
			mark( tx , id , &record , Some( gone ) )?;
			note_change( tx , call , &from , id , FileChange::Deleted )?;
			Ok( Vec::new() )
		};
		let ( gone , answer ) =
			self.change( call , &from , work , |_| Json::object( [ ( "id" , id.into() ) ] ) )?;
		unlink( &self.settings.data_dir , from.instance.id , &gone );
		Ok( answer )
	}

	/// Gives a page one sealed piece of a file, and a lambda what opens all of it.
	fn read( self: &Arc<Self> , call: &mut Call , input: &Input ) -> Result<Json> {
		if call.came_beside.is_none() {
			let message = "The contents of a file do not come with this kind of request.";
			return Err( Failure::not_supported( message ).into() );
		}
		let ( from , id ) = ( self.from( call )? , read_id( input , "file" )? );
		let ( holder , record ) =
			from.instance.database.view( |tx| Self::find_at( tx , call , &from , id , input ) )?;
		if !from.is_lambda {
			let number = input.optional_number( "piece" )?.ok_or_else( || missing( "piece" ) )?;
			if number >= record.pieces() {
				return Err( Failure::bad_file( "The file has no such piece." ).into() );
			}
			let mut held = Held::of( Share::Answers );
			let size = usize::try_from( record.length_of( number ) )? + BODY_GROWS;
			if !held.grow( size ) {
				return Err( Failure::no_room().into() );
			}
			let bytes = read_sealed( &self.open( &from.instance , id )? , &record , number )?;
			call.gives_beside = Some( Beside::Piece( HeldBytes { bytes , held: Some( held ) } ) );
			return Ok( Json::object( [ ( "id" , id.into() ) , ( "piece" , number.into() ) ] ) );
		}
		// Which copy it is, if the caller wants a small one.
		let ( id , record ) = match input.optional_text( "copy" )? {
			None => ( id , record ) ,
			Some( name ) => {
				check_copy( name )?;
				match record.copies.get( name ) {
					None => ( id , record ) ,
					Some( copy ) => {
						let find = |tx: &Tx| Self::find( tx , &from , *copy , Access::Read , true );
						( *copy , from.instance.database.view( find )?.1 )
					}
				}
			}
		};
		let ( key , answer ) = from.instance.database.view( |tx| {
			let files = holder.files_keys( tx , &from.instance , from.reach )?;
			let answer = self.show( tx , &from , &holder , Some( &files ) , ( id , &record ) )?;
			Ok( ( key_of( &files , id , &record )? , answer ) )
		})?;
		let file = self.open( &from.instance , id )?;
		let ( pieces , piece ) = ( record.pieces() , record.piece );
		let reader = FileReader {
			file ,
			key ,
			id ,
			record ,
			account: from.reach.account ,
			ending: from.reach.ending.clone() ,
		};
		if let Some( number ) = input.optional_number( "piece" )? {
			let mut held = Held::of( Share::Answers );
			// Open, and sealed again on its way.
			if !held.grow( usize::try_from( 2 * piece.min( reader.size() ) )? + BODY_GROWS ) {
				return Err( Failure::no_room().into() );
			}
			// One without anything in it has no pieces.
			let bytes = if number < pieces { reader.read( number )? } else { Vec::new() };
			call.gives_beside = Some( Beside::Piece( HeldBytes { bytes , held: Some( held ) } ) );
			let Json::Object( mut answer ) = answer else { return Ok( answer ) };
			answer.insert( "pieces".to_owned() , pieces.into() );
			return Ok( Json::Object( answer ) );
		}
		call.gives_beside = Some( Beside::Reader( Box::new( reader ) ) );
		Ok( answer )
	}

	/// Opens a file that a lambda can read, for something else that the host does for it.
	pub( crate ) fn reader( &self , call: &Call , id: Uuid ) -> Result<FileReader> {
		let from = self.from( call )?;
		let ( key , record ) = from.instance.database.view( |tx| {
			let ( holder , record ) = Self::find( tx , &from , id , Access::Read , true )?;
			let files = holder.files_keys( tx , &from.instance , from.reach )?;
			Ok( ( key_of( &files , id , &record )? , record ) )
		})?;
		let file = self.open( &from.instance , id )?;
		Ok( FileReader {
			file ,
			key ,
			id ,
			record ,
			account: from.reach.account ,
			ending: from.reach.ending.clone() ,
		})
	}

	fn details( self: &Arc<Self> , call: &mut Call , input: &Input ) -> Result<Json> {
		let ( from , id ) = ( self.from( call )? , read_id( input , "file" )? );
		from.instance.database.view( |tx| {
			let ( holder , record ) = Self::find_at( tx , call , &from , id , input )?;
			let files = Self::keys_to_show( tx , &from , &holder )?;
			self.show( tx , &from , &holder , files.as_ref() , ( id , &record ) )
		})
	}

	/// Gives the files of a doc, but not the small copies by themselves. A page can also ask for
	/// those that are not finished.
	fn list( self: &Arc<Self> , call: &mut Call , input: &Input ) -> Result<Json> {
		let from = self.from( call )?;
		let is_done = !input.flag( "unfinished" )?;
		let mut after =
			input.value( "after" ).is_some().then( || read_id( input , "after" ) ).transpose()?;
		from.instance.database.view( |tx| {
			let moment = moment_of( tx , call , input )?;
			let holder = match &moment {
				Some( moment ) => Holder::named_past( tx , call , &from.instance , input , moment )? ,
				None => Holder::named( tx , &from.instance , from.reach , input , Access::Read )? ,
			};
			let files = Self::keys_to_show( tx , &from , &holder )?;
			let mut items = Vec::new();
			loop {
				let found = of_doc( tx , ( holder.collection.id , holder.doc ) , after , STEP )?;
				let is_end = found.len() < STEP;
				for id in found {
					after = Some( id );
					let record =
						find( tx , id )?.context( "a doc has a file that is not there" )?;
					if record.is_done != is_done || record.copy_of.is_some() {
						continue;
					}
					let shown = match &moment {
						Some( moment ) => undo::at( tx , moment , id , record )? ,
						None => Some( record ).filter( |record| record.gone.is_none() ) ,
					};
					let Some( record ) = shown else { continue };
					let shown =
						self.show( tx , &from , &holder , files.as_ref() , ( id , &record ) )?;
					call.hold( &shown , shown.texts() as u64 )?;
					items.push( shown );
				}
				if is_end || items.len() >= STEP {
					let after = after.filter( |_| !is_end ).map( |id| ( "after" , id.into() ) );
					let items = ( "items" , Json::List( items ) );
					return Ok( Json::object( [ items ].into_iter().chain( after ) ) );
				}
			}
		})
	}

	/// The keys for the files of a doc, if the caller gets anything that only they open.
	fn keys_to_show( tx: &Tx , from: &From<'_> , holder: &Holder ) -> Result<Option<FilesKeys>> {
		if holder.is_sealed() && !from.is_lambda {
			return Ok( None );
		}
		holder.files_keys( tx , &from.instance , from.reach ).map( Some )
	}

	/// How a caller sees a file. A lambda gets what is known of it. A page gets that sealed, with
	/// the file's key: wrapped if the host does not know it.
	fn show(
		&self ,
		tx: &Tx ,
		from: &From<'_> ,
		holder: &Holder ,
		files: Option<&FilesKeys> ,
		( id , record ): ( Uuid , &Record ) ,
	) -> Result<Json> {
		let part = |id: Uuid , record: &Record| -> Result<Vec<( &'static str , Json )>> {
			let mut parts = vec![ ( "id" , id.into() ) , ( "size" , record.size.into() ) ];
			if from.is_lambda {
				let key = key_of( files.context( "the key for files" )? , id , record )?;
				let info = open_info( &key , id , record )?;
				parts.extend( [ ( "name" , info.name.into() ) , ( "type" , info.kind.into() ) ] );
				return Ok( parts );
			}
			parts.extend( [
				( "piece" , record.piece.into() ) ,
				( "info" , record.info.as_str().into() ) ,
				( "older_keys" , record.older_keys.into() ) ,
				match files {
					None => ( "key" , record.key.as_str().into() ) ,
					Some( files ) => ( "file_key" , key_of( files , id , record )?.reveal().into() ) ,
				} ,
			]);
			Ok( parts )
		};
		let mut copies = BTreeMap::new();
		for ( name , copy ) in &record.copies {
			let found = find( tx , *copy )?.context( "a file has a copy that is not there" )?;
			copies.insert( name.clone() , Json::object( part( *copy , &found )? ) );
		}
		let mut parts = part( id , record )?;
		if from.only.is_none() {
			parts.extend( [
				( "collection" , holder.collection.name.as_str().into() ) ,
				( "doc" , holder.id().into() ) ,
			]);
		}
		parts.extend( [
			( "created_at" , record.created_at.into() ) ,
			( "copies" , Json::Object( copies ) ) ,
		]);
		Ok( Json::object( parts ) )
	}

	/// Gives a file another name. A page sends all that is known of it, sealed anew.
	fn rename( self: &Arc<Self> , call: &mut Call , input: &Input ) -> Result<Json> {
		let ( from , id ) = ( self.from( call )? , read_id( input , "file" )? );
		let work = |tx: &WriteTx| {
			let ( holder , mut record ) = Self::find( tx , &from , id , Access::Write , true )?;
			check_free( tx , call , input , holder.doc )?;
			let files = Self::keys_to_show( tx , &from , &holder )?;
			let key = files.map( |files| key_of( &files , id , &record ) ).transpose()?;
			let sealed = if from.is_lambda {
				let key = key.context( "the key for files" )?;
				let mut info = open_info( &key , id , &record )?;
				input.text( "name" )?.clone_into( &mut info.name );
				info::check_name( &info.name )?;
				seal_file_info( &key , id , info.write().as_bytes() )
			} else {
				let sealed = read_info( input )?;
				if let Some( key ) = key {
					check_info( &key , id , &sealed , Some( record.size ) )?;
				}
				sealed
			};
			let after = URL_SAFE_NO_PAD.encode( sealed );
			let before = std::mem::replace( &mut record.info , after.clone() );
			save( tx , id , &record )?;
			note_change( tx , call , &from , id , FileChange::Renamed { before , after } )
		};
		self.change( call , &from , work , |()| Json::object( [ ( "id" , id.into() ) ] ) )
			.map( |( () , json )| json )
	}

	/// Removes uploads to which nothing came for long, and bytes that no record names. Those are
	/// left by a stop of the host, or by a check that was undone.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn sweep( &self , instance: &Instance ) -> Result<()> {
		let folder = folder_of( &self.settings.data_dir , instance.id );
		if !folder.exists() {
			return Ok( () );
		}
		let oldest = Timestamp::now() - self.settings.uploads;
		let is_over = |record: &Record| !record.is_done && record.touched_at < oldest;
		let names: Vec<_> = fs::read_dir( &folder )?
			.map( |entry| Ok( entry?.file_name() ) )
			.collect::<io::Result<_>>()?;
		let ( mut known , mut old ) = ( HashSet::new() , Vec::new() );
		instance.database.view( |tx| {
			let mut after: Option<Vec<u8>> = None;
			loop {
				let found = tx.list::<Record>( FILES , &[] , after.as_deref() , STEP )?;
				let Some( ( last , _ ) ) = found.last() else { return Ok( () ) };
				after = Some( last.clone() );
				for ( place , record ) in found {
					let id = Uuid::from_slice( &place )?;
					known.insert( id );
					old.extend( is_over( &record ).then_some( id ) );
				}
			}
		})?;
		let gone = RefCell::new( Vec::new() );
		self.in_steps( instance , &old , |tx , id| {
			// Something can have come since.
			if let Some( record ) = find( tx , *id )?.filter( is_over ) {
				gone.borrow_mut().extend( remove( tx , *id , &record )? );
			}
			Ok( () )
		})?;
		// Files that are left after an error have no record any more, and go with the next look.
		unlink( &self.settings.data_dir , instance.id , &gone.into_inner() );
		let id_of = |name: &OsString| name.to_str().and_then( |name| name.parse::<Uuid>().ok() );
		let left: Vec<_> = names
			.into_iter()
			.filter( |name| id_of( name ).is_none_or( |id| !known.contains( &id ) ) )
			.collect();
		// An upload saves its record in the transaction that makes its file, so none can begin while
		// this looks again.
		self.in_steps( instance , &left , |tx , name| match id_of( name ) {
			Some( id ) if find( tx , id )?.is_some() => Ok( () ) ,
			Some( id ) => {
				let file = What::File { instance: instance.id , id };
				Ok( backup::delete( &self.settings.data_dir , &file )? )
			}
			None => Ok( fs::remove_file( folder.join( name ) )? ) ,
		})
	}

	/// Does something with each of many in transactions that are short, as others wait for them.
	fn in_steps<T>(
		&self ,
		instance: &Instance ,
		mut left: &[ T ] ,
		work: impl Fn( &WriteTx , &T ) -> Result<()> ,
	) -> Result<()> {
		while !left.is_empty() {
			let turn = instance.database.turn( Asker::HOST , LONGEST_WAIT );
			let _turn = turn.ok_or_else( Failure::no_room )?;
			let count = instance.database.update( |tx| {
				let start = Instant::now();
				for ( count , one ) in left.iter().enumerate() {
					if count > 0 && start.elapsed() > trash::LONGEST_STEP {
						return Ok( count );
					}
					work( tx , one )?;
				}
				Ok( left.len() )
			})?;
			left = &left[ count.. ];
		}
		Ok( () )
	}
}

/// What the files of an account take, in bytes.
///
/// # Errors
///
/// Those of the disk.
pub( crate ) fn size_of_files( tx: &Tx , account: Uuid ) -> Result<u64> {
	let own = lists::with_behind( tx , account )?;
	let own = tx.all::<Record>( FILES )?.into_iter().filter( |( _ , one )| own.contains( &one.account ) );
	Ok( own.map( |( _ , one )| one.size ).sum() )
}

/// Runs until the module is gone.
fn sweep_often( attached: &Weak<Attached> , gone: &Receiver<()> ) {
	loop {
		if let Some( attached ) = attached.upgrade() {
			attached.writers.sweep();
			for instance in attached.people.instances() {
				if let Err( error ) = caught( || attached.sweep( &instance ) ) {
					log!( "[error] old uploads: {error:#}" );
				}
			}
		}
		if !matches!( gone.recv_timeout( LOOK_FOR_OLD ) , Err( RecvTimeoutError::Timeout ) ) {
			return;
		}
	}
}

/// One piece that is written. Another one of the same number can come when this goes.
struct Writing<'a> {
	attached: &'a Attached ,
	piece: ( Uuid , u64 ) ,
}

impl Drop for Writing<'_> {
	fn drop( &mut self ) {
		let mut writing = self.attached.writing.lock().unwrap_or_else( PoisonError::into_inner );
		writing.remove( &self.piece );
		self.attached.written.notify_all();
	}
}

/// Marks a file as finished. If it is a small copy, its original gets it, and the one that it
/// had before is given.
fn complete( tx: &WriteTx , id: Uuid , record: &mut Record ) -> Result<Vec<Uuid>> {
	let mut gone = Vec::new();
	( record.is_done , record.touched_at ) = ( true , Timestamp::now() );
	record.arrived.clear();
	if let Some( ( original , name ) ) = &record.copy_of {
		let found = find( tx , *original )?.filter( |found| found.gone.is_none() );
		let mut found = found.ok_or_else( Failure::no_file )?;
		if let Some( old ) = found.copies.insert( name.clone() , id )
			&& let Some( old_record ) = find( tx , old )?
		{
			save( tx , *original , &found )?;
			gone = remove( tx , old , &old_record )?;
		} else {
			save( tx , *original , &found )?;
		}
	}
	save( tx , id , record )?;
	Ok( gone )
}

/// Checks that a small copy is one of a file of the same doc, and not of another copy.
fn check_original( tx: &Tx , record: &Record ) -> Result<()> {
	let Some( ( original , _ ) ) = &record.copy_of else { return Ok( () ) };
	let found = find( tx , *original )?.filter( |found| {
		( found.collection , found.doc ) == ( record.collection , record.doc )
			&& found.copy_of.is_none()
			&& found.gone.is_none()
	});
	found.map( |_| () ).ok_or_else( || Failure::no_file().into() )
}

/// What a page needs to send the pieces of a file, or the rest of them.
fn progress( id: Uuid , record: &Record ) -> Json {
	let arrived = record.arrived.iter().map( |number| ( *number ).into() ).collect();
	Json::object( [
		( "id" , id.into() ) ,
		( "piece" , record.piece.into() ) ,
		( "pieces" , record.pieces().into() ) ,
		( "arrived" , Json::List( arrived ) ) ,
	])
}

fn key_of( files: &FilesKeys , id: Uuid , record: &Record ) -> Result<FileKey> {
	let wrapped = URL_SAFE_NO_PAD.decode( &record.key )?;
	let files = files.of( record.older_keys ).context( "the key for files" )?;
	unwrap_file_key( files , record.doc , id , &wrapped ).context( "the key of a file" )
}

fn open_info( key: &FileKey , id: Uuid , record: &Record ) -> Result<Info> {
	let sealed = URL_SAFE_NO_PAD.decode( &record.info )?;
	Ok( Info::read( &open_file_info( key , id , &sealed ).context( "what is known of a file" )? )? )
}

/// Checks what a shell says of a file whose key the host knows.
fn check_info( key: &FileKey , id: Uuid , sealed: &[ u8 ] , size: Option<u64> ) -> Result<() , Failure> {
	let wrong = || Failure::bad_input( "info" , "This does not describe the file." );
	let info = Info::read( &open_file_info( key , id , sealed ).map_err( |_| wrong() )? )?;
	size.is_none_or( |size| size == info.size ).then_some( () ).ok_or_else( wrong )
}

fn read_info( input: &Input ) -> Result<Vec<u8> , Failure> {
	let info = read_bytes( input , "info" )?;
	if ( BODY_GROWS..=LONGEST_INFO ).contains( &info.len() ) {
		return Ok( info );
	}
	Err( Failure::bad_input( "info" , "This does not describe a file." ) )
}

/// Reads which file this is a small copy of, if it is one.
fn read_copy( input: &Input ) -> Result<Option<( Uuid , String )> , Failure> {
	if input.value( "copy_of" ).is_none() {
		return Ok( None );
	}
	let name = input.text( "copy" )?;
	check_copy( name )?;
	Ok( Some( ( read_id( input , "copy_of" )? , name.to_owned() ) ) )
}

fn check_copy( name: &str ) -> Result<() , Failure> {
	let wrong = || Failure::bad_input( "copy" , "A small copy is small or medium." );
	COPIES.contains( &name ).then_some( () ).ok_or_else( wrong )
}

fn read_id( input: &Input , name: &str ) -> Result<Uuid , Failure> {
	let wrong = |_| Failure::bad_input( name , &format!( "{name} must be a UUID in lowercase." ) );
	input.text( name )?.parse().map_err( wrong )
}

fn missing( name: &str ) -> Failure {
	Failure::bad_input( name , &format!( "{name} is missing." ) )
}

/// Fails if the doc of a file only follows another one. The shell says when it is the mirror that
/// brings or takes the file.
fn check_free( tx: &Tx , call: &Call , input: &Input , doc: Uuid ) -> Result<()> {
	if call.caller.kind() == Kind::Page && input.flag( "mirror" )? {
		return Ok( () );
	}
	mirrored::check_open( tx , doc )
}
