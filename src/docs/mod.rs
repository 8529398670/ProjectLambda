//! The docs of the collections: reading them, changing them, and who may do that.

mod adding;
pub( crate ) mod apart;
pub( crate ) mod carrying;
pub( crate ) mod check;
mod copies;
mod escrow;
mod fields;
mod handing;
mod history;
mod holder;
mod joining;
pub( crate ) mod mirrored;
mod news;
mod once;
mod opened;
mod past;
pub mod paths;
mod permits;
mod query;
mod read;
mod reader;
mod reseal;
mod rights;
mod sealed;
mod share_again;
mod shares;
mod sharing;
mod take_in;
#[ cfg( test ) ]
mod tests;
mod trash;
mod undo;
mod weight;
mod why;
mod write;
mod written;

pub( crate ) use crate::actions::Shared;
pub( crate ) use adding::{ Allowed , Wanted , closed_among , is_closed , right_for , show_right };
pub( crate ) use copies::{ size_of_copies , size_of_docs };
pub( crate ) use escrow::{ Moves , accounts_to_close , close as close_escrow , has_to_close , preview };
#[ cfg( test ) ]
pub( crate ) use fields::try_change;
pub( crate ) use handing::{ Goes , Left , LeftIn };
pub( crate ) use holder::{ FilesKeys , Holder };
pub( crate ) use news::{ Change , list_of , note_files , open_place };
pub( crate ) use past::moment_of;
pub( crate ) use permits::release;
pub( crate ) use permits::take as take_permit;
pub( crate ) use read::read_limit;
pub( crate ) use reseal::{ Chosen , copy_some , owned_in , reseal };
pub( crate ) use rights::{ forget_subkeys , has_subkeys };
pub( crate ) use sealed::read_bytes;
pub( crate ) use sharing::{ is_read_by , is_shared_by , may_add };
pub use take_in::{ Counts , Fit , Into , Taking };
pub( crate ) use take_in::{ forget_import , take_actions };
pub( crate ) use trash::{ Due , Lost , read_cursor , show_gone , write_cursor };
pub( crate ) use why::{ Kept , opens_doc , what_keeps , who_can_share };

use std::path::PathBuf;
use std::sync::{ Arc , Mutex , OnceLock };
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
use crate::carry::SignedIn;
use crate::collections::{ Collection , Encryption };
use crate::disk::Space;
use crate::encryption::{ DocKey , Uuid , hash_doc_id , open_body , unwrap_doc_key };
use crate::indexes::Memory;
use crate::json::{ Json , NO_ROOM , Object };
use crate::lambdas::TakeBack;
use crate::links;
use crate::lists::text::{ Can , Rights };
use crate::lists::{ Sight , Under };
use crate::people::{ Instance , People };
use crate::room::{ Asker , Held , Turns };
use crate::store::{
	Bucket , COPIES , DOC_BODY , DOC_CHANGES , DOC_IDS , DOC_INDEX , DOC_META , LIST_CHANGES , LOST ,
	TO_DELETE , Tx , WriteTx ,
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

/// How many long looks at how docs were one account can have, with those that wait.
const LOOKS: usize = 4;

/// How long a call can wait for its turn.
const LONGEST_WAIT: Duration = Duration::from_secs( 10 );

/// How many records of a collection go at once, before it looks at the time.
const PURGED_AT_ONCE: usize = 100;

/// Takes some of what a removed collection has away, and says whether there was any. The files that
/// went are added to `gone`.
fn purge_some( tx: &WriteTx , collection: Uuid , gone: &mut Vec<Uuid> ) -> Result<bool> {
	let prefix = collection.as_bytes();
	let metas = tx.list::<Meta>( DOC_META , prefix , None , PURGED_AT_ONCE )?;
	for ( place , meta ) in &metas {
		if let Some( permit ) = permits::permit_of( meta ) {
			permits::release( tx , permit )?;
		}
		tx.delete( DOC_META , place )?;
	}
	if !metas.is_empty() {
		return Ok( true );
	}
	for bucket in [ DOC_BODY , DOC_IDS , DOC_INDEX , DOC_CHANGES , TO_DELETE ] {
		let places = tx.places( bucket , prefix , None , PURGED_AT_ONCE )?;
		for place in &places {
			tx.delete( bucket , place )?;
		}
		if !places.is_empty() {
			return Ok( true );
		}
	}
	let files = attached::remove_of_collection( tx , collection , PURGED_AT_ONCE )?;
	let has_files = !files.is_empty();
	gone.extend( files );
	Ok( has_files
		|| copies::remove_some( tx , prefix )?
		|| links::remove_entries( tx , collection , PURGED_AT_ONCE )? )
}

/// The `docs.*` verbs.
pub struct Docs {
	settings: Settings ,
	people: Arc<People> ,
	indexes: Memory<Meta> ,
	/// Those of queries.
	turns: Turns ,
	/// Those of long looks at how docs were.
	looks: Turns ,
	/// Held by whoever takes a turn of a mirror, so that both sides stay as that one saw them.
	mirroring: Mutex<()> ,
	/// The docs for which a device took one, so that the other side goes on.
	turned: Mutex<Vec<mirrored::Turned>> ,
	/// What takes back what lambdas did elsewhere.
	taker: OnceLock<Arc<dyn TakeBack>> ,
}

/// What the docs of a collection come to.
#[ derive( Clone , Copy , Debug , Default ) ]
pub( crate ) struct Size {
	/// How many there are that are not deleted.
	pub docs: u64 ,
	/// How many of those the host cannot read.
	pub sealed: u64 ,
	/// What all of them take on the disk, in bytes.
	pub bytes: u64 ,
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
	/// The list that says who else can use it. Without one only its owner can.
	#[ serde( default , skip_serializing_if = "Option::is_none" ) ]
	list: Option<Under> ,
	/// The action that its newest number in the collection is of, if that is not `action`.
	#[ serde( default , skip_serializing_if = "Option::is_none" ) ]
	numbered_by: Option<Uuid> ,
	/// Whether it has that number because of its files.
	#[ serde( default , skip_serializing_if = "std::ops::Not::not" ) ]
	is_of_files: bool ,
	/// Where it was signed, if the doc was carried since. Only old copies have that, because a
	/// browser signs the newest state again.
	#[ serde( default , skip_serializing_if = "Option::is_none" ) ]
	signed_in: Option<Box<SignedIn>> ,
	/// The move that brings it here, until that is over. Nobody sees it before the move counts.
	#[ serde( default , skip_serializing_if = "Option::is_none" ) ]
	arriving: Option<Uuid> ,
	/// The account that had it, if another one stands for that since a merge and changed the doc.
	#[ serde( default , skip_serializing_if = "Option::is_none" ) ]
	side: Option<Uuid> ,
	/// In a collection that only lambdas write, the person whose call made it, or whose it was before.
	#[ serde( default , skip_serializing_if = "Option::is_none" ) ]
	maker: Option<Uuid> ,
	/// The full name of the lambda that changed it last there.
	#[ serde( default , skip_serializing_if = "Option::is_none" ) ]
	through: Option<String> ,
	/// Who sends messages to everybody else who has it open there. Without them nobody does.
	#[ serde( default , skip_serializing_if = "Option::is_none" ) ]
	senders: Option<written::Senders> ,
}

impl Meta {
	/// Whose key signed it, or the permit of the lambda that did.
	fn signer( &self ) -> Uuid {
		if self.list.is_some() { self.by } else { self.owner }
	}
}

impl Clock {
	fn is_over( &self ) -> bool {
		Instant::now() >= self.0
	}
}

/// What somebody may do with a doc. Every verb asks here, and nowhere else. There is nothing if
/// they may not know of it. One that is deleted counts too.
fn rights( sight: &Sight , doc: &Meta ) -> Result<Option<Rights>> {
	if let Some( carry ) = doc.arriving
		&& !carrying::counts( sight.tx , carry )?
	{
		return Ok( None );
	}
	sight.of( doc.owner , doc.list.map( |under| under.list ) , doc.sealed.is_some() )
}

/// What a call can see of a collection.
fn sight_in<'a>( tx: &'a Tx , reach: &Reach , collection: &Collection ) -> Sight<'a> {
	Sight::new( tx , collection.standing( reach ) )
}

/// Whether somebody may know of a doc even when it is deleted.
fn knows( sight: &Sight , doc: &Meta ) -> Result<bool> {
	Ok( rights( sight , doc )?.is_some() )
}

fn is_there( collection: &Collection , doc: &Meta ) -> bool {
	doc.gone.is_none() && !doc.is_over( &collection.keep )
}

/// Whether somebody may read a doc that is there.
fn may_read( sight: &Sight , collection: &Collection , doc: &Meta ) -> Result<bool> {
	Ok( is_there( collection , doc ) && knows( sight , doc )? )
}

/// Fails if somebody may not do this with a doc. Whoever can read it is told so.
fn check_right( sight: &Sight , doc: &Meta , want: Can ) -> Result<()> {
	let own = rights( sight , doc )?.ok_or_else( no_doc )?.can;
	match own {
		_ if own >= want => Ok( () ) ,
		Can::Add => Err( Failure::add_only().into() ) ,
		_ => Err( Failure::read_only().into() ) ,
	}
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
		let looks = Turns::new( 2 ).with_most( LOOKS ).with_one_left();
		let ( mirroring , turned ) = ( Mutex::default() , Mutex::default() );
		let taker = OnceLock::new();
		Arc::new( Self { settings , people , indexes , turns , looks , mirroring , turned , taker } )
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

	/// How many docs of a collection there are, and what they take.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub( crate ) fn size_of( instance: &Instance , collection: Uuid ) -> Result<Size> {
		instance.database.view( |tx| {
			let prefix = collection.as_bytes();
			let mut bytes = 0;
			for bucket in [ DOC_META , DOC_BODY , DOC_INDEX ] {
				bytes += tx.size_of( bucket , prefix )?;
			}
			let ( mut size , mut after ) = ( Size { bytes , ..Size::default() } , None::<Vec<u8>> );
			loop {
				let part = tx.list::<Meta>( DOC_META , prefix , after.as_deref() , AT_ONCE )?;
				for ( _ , meta ) in part.iter().filter( |( _ , meta )| meta.gone.is_none() ) {
					size.docs += 1;
					size.sealed += u64::from( meta.sealed.is_some() );
				}
				if part.len() < AT_ONCE {
					return Ok( size );
				}
				after = part.last().map( |( place , _ )| place.clone() );
			}
		})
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
	/// back until `until`. One that was `removed` at some moment and came back since stays, and then this
	/// says no.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub( crate ) fn purge_collection(
		&self ,
		instance: &Instance ,
		collection: Uuid ,
		until: Timestamp ,
		removed: Option<Timestamp> ,
	) -> Result<bool> {
		let database = &instance.database;
		let turn = || database.turn( Asker::HOST , LONGEST_WAIT ).ok_or_else( Failure::no_room );
		// From here on it cannot come back. If the host stops, the next round goes on with it.
		let is_going = instance.collections.begin_purge( collection , database , removed , |tx| {
			early::note( tx , early::Kind::Collection , collection , collection , until )
		})?;
		if !is_going {
			return Ok( false );
		}
		loop {
			let _turn = turn()?;
			let ( gone , is_end ) = database.update( |tx| {
				let ( mut gone , start ) = ( Vec::new() , Instant::now() );
				while purge_some( tx , collection , &mut gone )? {
					if start.elapsed() > trash::LONGEST_STEP {
						return Ok( ( gone , false ) );
					}
				}
				Ok( ( gone , true ) )
			})?;
			attached::unlink( &self.settings.data_dir , instance.id , &gone );
			if is_end {
				break;
			}
		}
		// Here the collection is not first in the place, so finding them takes longer.
		for bucket in [ LIST_CHANGES , LOST ] {
			let is_own = |place: &Vec<u8>| place[ 16..32 ] == *collection.as_bytes();
			let all = database.view( |tx| tx.places( bucket , &[] , None , usize::MAX ) )?;
			let own = all.into_iter().filter( is_own ).collect::<Vec<_>>();
			for some in own.chunks( AT_ONCE ) {
				let _turn = turn()?;
				database
					.update( |tx| some.iter().try_for_each( |place| tx.delete( bucket , place ) ) )?;
			}
		}
		let _turn = turn()?;
		instance.collections.purge( collection , database , |tx| {
			actions::forget( tx , collection , None )?;
			links::remove_boxes( tx , collection )
		})?;
		Ok( true )
	}

	/// Adds the verbs of this module.
	pub fn register( self: Arc<Self> , registry: &mut Registry ) {
		const CALLERS: &[ Kind ] = &[ Kind::Page , Kind::Lambda ];
		// Links can be used to look at docs, and for nothing else here.
		const LOOKERS: &[ Kind ] = &[ Kind::Page , Kind::Lambda , Kind::Visitor ];
		let docs = self;
		let mut add = |name , changes , run: fn( &Self , &Call , &Input ) -> Result<Json>| {
			let docs = Arc::clone( &docs );
			let callers = if [ "docs.get" , "docs.list" , "docs.query" ].contains( &name ) {
				LOOKERS
			} else {
				CALLERS
			};
			let verb = Verb { name , callers , changes , before_setup: false };
			registry.add( verb , move |call , input| run( &docs , call , input ) );
		};
		add( "docs.get" , false , Self::get );
		add( "docs.list" , false , Self::list );
		add( "docs.query" , false , Self::query );
		add( "docs.batch" , true , Self::batch );
		add( "docs.trash" , false , Self::trash );
		add( "docs.restore" , true , Self::restore );
		add( "docs.purge" , true , Self::purge );
		add( "people.find" , false , Self::find_people );
		for ( name , changes , run ) in [
			( "docs.changes" , false , Self::changes as fn( &Self , &Call , &Input ) -> Result<Json> ) ,
			( "docs.copies" , false , Self::copies ) ,
			( "docs.since" , false , Self::since ) ,
			( "docs.go_back" , true , Self::go_back ) ,
			( "docs.waited" , true , Self::waited ) ,
			( "actions.list" , false , Self::list_actions ) ,
			( "actions.look_back" , false , Self::look_back ) ,
			( "actions.go_back" , true , Self::go_back_to ) ,
			( "actions.next" , false , Self::next_action ) ,
			( "actions.undo" , true , Self::undo ) ,
			( "actions.redo" , true , Self::redo ) ,
			( "collections.sign_mode" , true , Self::sign_mode ) ,
			( "docs.key" , false , Self::key_of ) ,
			( "docs.open_up" , true , Self::open_up ) ,
			( "docs.give" , true , Self::give_away ) ,
			( "docs.move" , true , Self::move_to_list ) ,
			( "groups.delete" , true , Self::delete_group ) ,
			( "groups.join" , true , Self::join_groups ) ,
			( "groups.joined" , false , Self::joined_groups ) ,
			( "groups.join_due" , true , Self::join_due ) ,
			( "groups.part" , true , Self::part_groups ) ,
			( "groups.parted" , true , Self::parted_groups ) ,
			( "docs.shared_before" , false , Self::shared_before ) ,
			( "docs.forget_before" , true , Self::forget_before ) ,
			( "groups.list" , false , Self::list_groups ) ,
			( "groups.move" , true , Self::move_to_group ) ,
			( "groups.rename" , true , Self::rename_group ) ,
			( "lists.due" , false , Self::lists_due ) ,
			( "lists.read" , false , Self::read_lists ) ,
			( "lists.save" , true , Self::save_list ) ,
			( "escrow.wanted" , false , Self::show_wanted ) ,
			( "escrow.save" , true , Self::save_escrow ) ,
			( "lists.keys" , true , Self::allow_keys ) ,
			( "rights.read" , false , Self::read_rights ) ,
			( "rights.save" , true , Self::save_rights ) ,
		] {
			let docs = Arc::clone( &docs );
			const PAGES: &[ Kind ] = &[ Kind::Page , Kind::Visitor ];
			let callers = if name == "docs.changes" { PAGES } else { &PAGES[ ..1 ] };
			let verb = Verb { name , callers , changes , before_setup: false };
			registry.add( verb , move |call , input| run( &docs , call , input ) );
		}
		for name in CHANGES {
			let docs = Arc::clone( &docs );
			// A page has one of its own by this name, which its shell does.
			let callers = if name == "docs.share" { &[ Kind::Lambda ] } else { CALLERS };
			let verb = Verb { name , callers , changes: true , before_setup: false };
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
		let does = if *access == Access::Add { "add to" } else { "read" };
		let message = format!( "This page or lambda can only {does} {name}." );
		return Err( Failure::not_allowed( &message ) );
	}
	let found = instance.collections.find( name );
	let missing = || Failure::not_found( &format!( "There is no collection called {name}." ) );
	let found = found.ok_or_else( missing )?;
	if want != Access::Read {
		written::check_writer( reach , &found )?;
	}
	Ok( found )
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

/// The same in a transaction, for a doc that is not gone for good.
pub( crate ) fn find_in(
	tx: &Tx ,
	instance: &Instance ,
	collection: Uuid ,
	id: &str ,
) -> Result<Option<Uuid>> {
	let found = find( tx , instance , collection , id )?;
	Ok( found.filter( |( _ , meta )| !meta.is_gone_for_good() ).map( |( doc , _ )| doc ) )
}

/// Checks that every doc and every old copy is in a collection and of an account that `has` knows.
pub( crate ) fn check_places( tx: &Tx , has: impl Fn( Uuid , Uuid ) -> bool ) -> Result<()> {
	let check = |place: &[ u8 ] , meta: &Meta| {
		let collection = Uuid::from_slice( place.get( ..16 ).context( "the place of a doc" )? )?;
		anyhow::ensure!( has( collection , meta.owner ) , "a doc is of nobody, or in no collection" );
		check_id( "id" , &meta.id )?;
		Ok( () )
	};
	each::<Meta>( tx , DOC_META , |place , meta| check( place , &meta ) )?;
	each::<copies::Kept>( tx , COPIES , |place , kept| check( place , &kept.meta ) )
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

/// Goes through a bucket, some records at a time.
fn each<T: serde::de::DeserializeOwned>(
	tx: &Tx ,
	bucket: Bucket ,
	mut work: impl FnMut( &[ u8 ] , T ) -> Result<()> ,
) -> Result<()> {
	let mut after = None::<Vec<u8>>;
	loop {
		let found = tx.list::<T>( bucket , &[] , after.as_deref() , AT_ONCE )?;
		let is_end = found.len() < AT_ONCE;
		after = found.last().map( |( place , _ )| place.clone() );
		for ( place , record ) in found {
			work( &place , record )?;
		}
		if is_end {
			return Ok( () );
		}
	}
}

/// The titles of the docs of an account, for tests.
#[ cfg( test ) ]
pub( crate ) fn titles_of( instance: &Instance , collection: &str , account: Uuid ) -> Vec<String> {
	let Some( collection ) = instance.collections.find( collection ) else { return Vec::new() };
	let read = |tx: &Tx| {
		let mut titles = Vec::new();
		for ( place , meta ) in
			tx.list::<Meta>( DOC_META , collection.id.as_bytes() , None , usize::MAX )?
		{
			if meta.owner == account && meta.gone.is_none() {
				let doc = Uuid::from_slice( &place[ 16.. ] )?;
				let data = read_data( tx , instance , collection.id , doc , &meta )?.0;
				if let Some( Json::Text( title ) ) = data.get( "title" ) {
					titles.push( title.clone() );
				}
			}
		}
		Ok( titles )
	};
	instance.database.view( read ).unwrap()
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
