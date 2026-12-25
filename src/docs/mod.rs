//! The docs of the collections: reading them, changing them, and who may do that.

pub( crate ) mod check;
mod copies;
mod fields;
mod history;
mod holder;
mod past;
pub mod paths;
mod permits;
mod query;
mod read;
mod reader;
mod sealed;
#[ cfg( test ) ]
mod tests;
mod trash;
mod undo;
mod write;

pub( crate ) use copies::size_of_copies;
#[ cfg( test ) ]
pub( crate ) use fields::try_change;
pub( crate ) use holder::{ FilesKeys , Holder };
pub( crate ) use past::moment_of;
pub( crate ) use permits::release;
pub( crate ) use sealed::read_bytes;
pub( crate ) use trash::{ Due , Lost , read_cursor , show_gone , write_cursor };

use std::path::PathBuf;
use std::sync::{ Arc , OnceLock };
use std::time::{ Duration , Instant };

use anyhow::{ Context as _ , Result };
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use jiff::Timestamp;
use serde::{ Deserialize , Serialize };

use self::fields::CHANGES;
use self::sealed::Sealed;
use self::trash::Gone;
use crate::actions;
use crate::attached;
use crate::backup::early;
use crate::collections::{ Collection , Encryption };
use crate::disk::Space;
use crate::encryption::{
	DocKey , InstanceKeys , Uuid , hash_doc_id , open_body , unwrap_doc_key , wrap_doc_key ,
};
use crate::indexes::Memory;
use crate::json::{ Json , NO_ROOM , Object };
use crate::lambdas::TakeBack;
use crate::people::{ Instance , People };
use crate::room::{ Held , Turns };
use crate::store::{
	Bucket , COPIES , DOC_BODY , DOC_CHANGES , DOC_IDS , DOC_INDEX , DOC_META , Database , RETRY_KEYS ,
	RETRY_TIMES , TO_DELETE , Tx ,
};
use crate::wire::{ Access , Call , Failure , Input , Kind , Limits , Reach , Registry , Verb };

/// How deep objects and lists can be inside each other in a doc, with `data`
/// itself as the first. A request can be a little deeper, so a doc always fits in
/// one.
const DEEPEST: usize = 100;

/// What this module needs to know from the settings.
#[ derive( Clone ) ]
pub struct Settings {
	pub data_dir: PathBuf ,
	pub space: Space ,
	pub limits: Limits ,
	/// How long a call can open docs or save them. One that shows many stops there and says
	/// where to go on.
	pub time: Duration ,
}

/// How long a call can take to open docs or save them, as nobody else can save meanwhile.
pub const LONGEST: Duration = Duration::from_secs( 3 );

/// How many records are read at once.
const AT_ONCE: usize = 1000;

/// How long a call can wait for its turn.
const LONGEST_WAIT: Duration = Duration::from_secs( 10 );

/// The `docs.*` verbs.
pub struct Docs {
	settings: Settings ,
	people: Arc<People> ,
	indexes: Memory<Meta> ,
	/// Those of queries.
	turns: Turns ,
	/// What takes back what lambdas did elsewhere.
	taker: OnceLock<Arc<dyn TakeBack>> ,
}

/// What the host knows of a doc without opening its body.
#[ derive( Clone , Debug , Serialize , Deserialize ) ]
struct Meta {
	id: String ,
	/// An account.
	owner: Uuid ,
	mode: Encryption ,
	revision: u64 ,
	created_at: Timestamp ,
	changed_at: Timestamp ,
	/// The action that changed it last.
	action: Uuid ,
	/// Whose change that was.
	by: Uuid ,
	/// Since when its states are joined and none of them was kept.
	joined_at: Timestamp ,
	/// Whether it is deleted. Its record stays, so that every device can see that.
	gone: Option<Gone> ,
	/// When it deletes itself, if someone chose a time.
	delete_at: Option<Timestamp> ,
	/// The doc's own key, wrapped, in Base64url.
	key: String ,
	/// Only for an end-to-end doc. Its key is wrapped for its account and not for the
	/// host.
	sealed: Option<Sealed> ,
	/// The number of its last change in its collection.
	change: u64 ,
	/// The keys of files that were attached while the doc had another key, wrapped with the one
	/// it has, in Base64url.
	files_keys: Option<String> ,
	/// Whether files were attached with the key that it has.
	has_new_files: bool ,
}

impl Clock {
	fn is_over( &self ) -> bool {
		Instant::now() >= self.0
	}
}

/// Decides whether an account may read or change a doc. Every verb asks here, and
/// nowhere else.
fn may( account: Uuid , collection: &Collection , doc: &Meta , want: Access ) -> bool {
	let is_there = doc.gone.is_none() && !doc.is_over( &collection.keep );
	match want {
		Access::Read | Access::Write => is_there && is_own( account , doc ) ,
	}
}

/// Whether an account may know of a doc even when it is deleted.
fn is_own( account: Uuid , doc: &Meta ) -> bool {
	doc.owner == account
}

/// Counts the time from when it is made.
struct Clock( Instant );

impl Docs {
	fn clock( &self ) -> Clock {
		Clock( Instant::now() + self.settings.time )
	}

	#[ must_use ]
	pub fn new( settings: Settings , people: Arc<People> ) -> Arc<Self> {
		let ( indexes , turns ) = ( Memory::default() , Turns::new( 2 ) );
		Arc::new( Self { settings , people , indexes , turns , taker: OnceLock::new() } )
	}

	/// Says what takes back what lambdas did elsewhere. There is nothing before that.
	pub fn take_calls_back_with( &self , taker: Arc<dyn TakeBack> ) {
		drop( self.taker.set( taker ) );
	}

	/// Forgets what is in memory of an instance, after its database was put back.
	pub fn forget( &self , instance: &Instance ) {
		let mut held = self.indexes.hold();
		for collection in instance.collections.all() {
			held.forget( collection.stamp );
		}
	}

	/// How many docs of a collection are not deleted, and what all of them take on the disk, in
	/// bytes.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub( crate ) fn size_of( instance: &Instance , collection: Uuid ) -> Result<( u64 , u64 )> {
		instance.database.view( |tx| {
			let prefix = collection.as_bytes();
			let mut bytes = 0;
			for bucket in [ DOC_META , DOC_BODY , DOC_INDEX ] {
				bytes += tx.size_of( bucket , prefix )?;
			}
			let ( mut count , mut after ) = ( 0 , None::<Vec<u8>> );
			loop {
				let part = tx.list::<Meta>( DOC_META , prefix , after.as_deref() , AT_ONCE )?;
				count += part.iter().filter( |( _ , meta )| meta.gone.is_none() ).count() as u64;
				if part.len() < AT_ONCE {
					return Ok( ( count , bytes ) );
				}
				after = part.last().map( |( place , _ )| place.clone() );
			}
		} )
	}

	/// How much the old copies of a collection take, and those of its deleted docs, in bytes.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub( crate ) fn size_of_old( instance: &Instance , collection: Uuid ) -> Result<( u64 , u64 )> {
		instance.database.view( |tx| trash::size_of_old( tx , collection ) )
	}

	/// Puts a collection out of reach, with every doc and file in it.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub( crate ) fn remove_collection(
		&self ,
		instance: &Instance ,
		collection: &Collection ,
		now: Timestamp ,
	) -> Result<()> {
		instance.collections.remove( collection , &instance.database , now )?;
		self.indexes.hold().forget( collection.stamp );
		Ok( () )
	}

	/// Deletes a removed collection for good, with every doc and file in it. It could have come
	/// back until `until`.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub( crate ) fn purge_collection(
		&self ,
		instance: &Instance ,
		collection: Uuid ,
		until: Timestamp ,
	) -> Result<()> {
		let prefix = collection.as_bytes();
		let gone = instance.collections.purge( collection , &instance.database , |tx| {
			early::note( tx , early::Kind::Collection , collection , collection , until )?;
			copies::remove_all( tx , prefix )?;
			for ( _ , meta ) in tx.list::<Meta>( DOC_META , prefix , None , usize::MAX )? {
				if let Some( permit ) = permits::permit_of( &meta ) {
					permits::release( tx , permit )?;
				}
			}
			for bucket in [ DOC_META , DOC_BODY , DOC_IDS , DOC_INDEX , DOC_CHANGES , TO_DELETE ] {
				tx.delete_all( bucket , prefix )?;
			}
			actions::forget( tx , collection , None )?;
			attached::remove_of_collection( tx , collection )
		} )?;
		attached::unlink( &self.settings.data_dir , instance.id , &gone );
		Ok( () )
	}

	/// Adds the verbs of this module.
	pub fn register( self: Arc<Self> , registry: &mut Registry ) {
		const CALLERS: &[ Kind ] = &[ Kind::Page , Kind::Lambda ];
		let docs = self;
		let mut add = |name , changes , run: fn( &Self , &Call , &Input ) -> Result<Json>| {
			let docs = Arc::clone( &docs );
			let verb = Verb { name , callers: CALLERS , changes , before_setup: false };
			registry.add( verb , move |call , input| run( &docs , call , input ) );
		};
		add( "docs.get" , false , Self::get );
		add( "docs.list" , false , Self::list );
		add( "docs.query" , false , Self::query );
		add( "docs.batch" , true , Self::batch );
		add( "docs.trash" , false , Self::trash );
		add( "docs.restore" , true , Self::restore );
		add( "docs.purge" , true , Self::purge );
		for ( name , changes , run ) in [
			( "docs.changes" , false , Self::changes as fn( &Self , &Call , &Input ) -> Result<Json> ) ,
			( "docs.copies" , false , Self::copies ) ,
			( "docs.since" , false , Self::since ) ,
			( "docs.go_back" , true , Self::go_back ) ,
			( "actions.list" , false , Self::list_actions ) ,
			( "actions.look_back" , false , Self::look_back ) ,
			( "actions.go_back" , true , Self::go_back_to ) ,
			( "actions.next" , false , Self::next_action ) ,
			( "actions.undo" , true , Self::undo ) ,
			( "actions.redo" , true , Self::redo ) ,
			( "collections.sign_mode" , true , Self::sign_mode ) ,
		] {
			let docs = Arc::clone( &docs );
			let verb = Verb { name , callers: &[ Kind::Page ] , changes , before_setup: false };
			registry.add( verb , move |call , input| run( &docs , call , input ) );
		}
		for name in CHANGES {
			let docs = Arc::clone( &docs );
			let verb = Verb { name , callers: CALLERS , changes: true , before_setup: false };
			registry.add( verb , move |call , input| docs.write( name , call , input ) );
		}
	}

	/// The instance that a key is for.
	fn instance( &self , reach: &Reach ) -> Result<Arc<Instance> , Failure> {
		self.people.instance( reach.instance ).ok_or_else( Failure::key_expired )
	}
}

/// Finds the collection that a request names, if its key reaches it.
pub( crate ) fn collection(
	reach: &Reach ,
	instance: &Instance ,
	input: &Input ,
	want: Access ,
) -> Result<Arc<Collection> , Failure> {
	let name = input.text( "collection" )?;
	let access = reach.collections.get( name ).ok_or_else( || Failure::not_listed( name ) )?;
	if *access < want {
		let message = format!( "This page or lambda can only read {name}." );
		return Err( Failure::not_allowed( &message ) );
	}
	let found = instance.collections.find( name );
	found.ok_or_else( || Failure::not_found( &format!( "There is no collection called {name}." ) ) )
}

fn no_doc() -> Failure {
	Failure::not_found( "There is no such doc." )
}

/// Checks an ID. It has to be good in an address, where `.` and `..` mean
/// something else.
pub( crate ) fn check_id<'a>( field: &str , id: &'a str ) -> Result<&'a str , Failure> {
	let plain = |byte: u8| byte.is_ascii_alphanumeric() || b"._~-".contains( &byte );
	let good = ( 1..=128 ).contains( &id.len() ) && id.bytes().all( plain ) && id != "." && id != "..";
	if good {
		Ok( id )
	} else {
		let message = "An ID has 1 to 128 letters, digits, dots, dashes, _ and ~.";
		Err( Failure::bad_input( field , message ) )
	}
}

/// Where the parts of a doc are, in `doc_meta` and in `doc_body`.
fn doc_place( collection: Uuid , doc: Uuid ) -> Vec<u8> {
	[ collection.as_bytes() , doc.as_bytes() ].concat()
}

/// Where the UUID for an ID is, in `doc_ids`.
fn id_place( instance: &Instance , collection: Uuid , id: &str ) -> Vec<u8> {
	[ collection.as_bytes() , &hash_doc_id( &instance.keys.doc_ids , id )[ .. ] ].concat()
}

/// The UUID of the doc with this ID, whoever may see it.
pub( crate ) fn doc_of( instance: &Instance , collection: Uuid , id: &str ) -> Result<Option<Uuid>> {
	instance.database.view( |tx| tx.get( DOC_IDS , &id_place( instance , collection , id ) ) )
}

/// Finds a doc by its ID, whoever may see it.
fn find( tx: &Tx , instance: &Instance , collection: Uuid , id: &str ) -> Result<Option<( Uuid , Meta )>> {
	let Some( doc ) = tx.get::<Uuid>( DOC_IDS , &id_place( instance , collection , id ) )? else {
		return Ok( None );
	};
	let meta = tx.get( DOC_META , &doc_place( collection , doc ) )?.context( "an ID has no doc" )?;
	Ok( Some( ( doc , meta ) ) )
}

fn doc_key( instance: &Instance , doc: Uuid , meta: &Meta ) -> Result<DocKey> {
	let wrapped = URL_SAFE_NO_PAD.decode( &meta.key ).context( "the key of a doc" )?;
	unwrap_doc_key( &instance.keys.doc_keys , doc , &wrapped ).context( "the key of a doc" )
}

/// Writes an instance's database into another one, for other keys of the host. The keys of docs that
/// the host reads are wrapped anew, and the hidden IDs follow from the new key.
pub( crate ) fn reseal(
	from: &Database ,
	to: &Database ,
	old: &InstanceKeys ,
	new: &InstanceKeys ,
) -> Result<()> {
	let rewrap = |doc: Uuid , meta: &mut Meta| -> Result<()> {
		if meta.sealed.is_none() && !meta.key.is_empty() {
			let key = unwrap_doc_key( &old.doc_keys , doc , &URL_SAFE_NO_PAD.decode( &meta.key )? )
				.context( "the key of a doc" )?;
			meta.key = URL_SAFE_NO_PAD.encode( wrap_doc_key( &new.doc_keys , doc , &key ) );
		}
		Ok( () )
	};
	let doc_in = |place: &[ u8 ]| {
		Uuid::from_slice( place.get( 16..32 ).context( "the place of a doc" )? )
			.context( "the place of a doc" )
	};
	// Requests are known by a hash with the old key.
	let without = [ DOC_META , COPIES , DOC_IDS , RETRY_KEYS , RETRY_TIMES ];
	from.write_anew( to , &without , |out| {
		each::<Meta>( from , DOC_META , |tx , place , mut meta| {
			let doc = doc_in( place )?;
			let ( collection , id ) = ( &place[ ..16 ] , meta.id.clone() );
			let hidden = |keys: &InstanceKeys| {
				[ collection , &hash_doc_id( &keys.doc_ids , &id )[ .. ] ].concat()
			};
			// Another doc can have the ID by now.
			if tx.get::<Uuid>( DOC_IDS , &hidden( old ) )? == Some( doc ) {
				out.put( DOC_IDS , &hidden( new ) , &doc )?;
			}
			rewrap( doc , &mut meta )?;
			out.put( DOC_META , place , &meta )
		} )?;
		each::<copies::Kept>( from , COPIES , |_ , place , mut kept| {
			rewrap( doc_in( place )? , &mut kept.meta )?;
			out.put( COPIES , place , &kept )
		} )
	} )
}

/// Goes through a bucket, some records at a time.
fn each<T: serde::de::DeserializeOwned>(
	database: &Database ,
	bucket: Bucket ,
	mut work: impl FnMut( &Tx , &[ u8 ] , T ) -> Result<()> ,
) -> Result<()> {
	database.view( |tx| {
		let mut after = None::<Vec<u8>>;
		loop {
			let found = tx.list::<T>( bucket , &[] , after.as_deref() , AT_ONCE )?;
			let is_end = found.len() < AT_ONCE;
			after = found.last().map( |( place , _ )| place.clone() );
			for ( place , record ) in found {
				work( tx , &place , record )?;
			}
			if is_end {
				return Ok( () );
			}
		}
	} )
}

/// What is in a host-readable doc.
fn read_data(
	tx: &Tx ,
	instance: &Instance ,
	collection: Uuid ,
	doc: Uuid ,
	meta: &Meta ,
) -> Result<( Object , Held )> {
	let sealed = tx.body( &doc_place( collection , doc ) )?.context( "a doc has no body" )?;
	let key = doc_key( instance , doc , meta )?;
	let body = open_body( &key , doc , meta.revision , &sealed ).context( "the body of a doc" )?;
	parse_body( &body )
}

/// Gives what is in a doc, with the memory that it takes for as long as it is needed.
fn parse_body( body: &[ u8 ] ) -> Result<( Object , Held )> {
	match Json::parse_doc( body ) {
		Ok( ( Json::Object( data ) , held ) ) => Ok( ( data , held ) ) ,
		Err( NO_ROOM ) => Err( Failure::no_room().into() ) ,
		_ => anyhow::bail!( "the body of a doc is not an object" ) ,
	}
}
