use std::collections::BTreeSet;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use jiff::Timestamp;

use super::fields::{ CHANGES , Changed , What };
use super::sealed::{ Put , change_place };
use super::{
	Docs , LONGEST_WAIT , Meta , check_id , collection , doc_key , doc_place , find , id_place , may ,
	no_doc , read_data ,
};
use crate::attached;
use crate::collections::{ Collection , Encryption };
use crate::disk::Stage;
use crate::encryption::{ DocKey , Uuid , seal_body , unwrap_files_key , wrap_doc_key , wrap_files_key };
use crate::indexes::Entry as Indexed;
use crate::json::{ Json , MOST_VALUES , Object , write_object };
use crate::lambdas::Keyed;
use crate::people::Instance;
use crate::room::{ Held , Share };
use crate::store::{ DOC_CHANGES , DOC_IDS , DOC_INDEX , DOC_META , WriteTx };
use crate::wire::{ Access , Call , Failure , Input , Reach };

/// About what a doc takes besides its body, in bytes.
const AROUND: u64 = 1024;

/// How much the index entries of one call can take in memory, in bytes.
const MOST_INDEXED: u64 = 4 * 1024 * 1024;

/// When a change can go again that met one of the settings of its collection.
const AFTER_SETTINGS: Duration = Duration::from_secs( 1 );

/// One change that was asked for. All that can be checked without the database is
/// checked.
struct Change {
	collection: Arc<Collection> ,
	/// Only `docs.create` can be without one.
	id: Option<String> ,
	base: Option<u64> ,
	/// Whether to make the doc if there is none.
	create: bool ,
	what: What ,
	/// The number of a lock that nobody else may have taken since.
	lock: Option<u64> ,
}

/// One entry of a batch.
enum Entry {
	Plain( Change ) ,
	Sealed( Put ) ,
}

/// What all changes of one call have in common.
pub( super ) struct Writer<'a> {
	docs: &'a Docs ,
	pub tx: &'a WriteTx ,
	pub instance: &'a Instance ,
	pub account: Uuid ,
	pub action: Uuid ,
	/// What a lambda has to open end-to-end docs with.
	pub keyed: Option<&'a Keyed> ,
	pub now: Timestamp ,
	/// How many bytes can still be written, once that was needed.
	room: Option<u64> ,
	/// What the indexes in memory get once all of it is saved.
	indexed: Vec<( Uuid , Uuid , Option<Indexed<Meta>> )> ,
	/// How much memory they take, in bytes.
	indexed_size: u64 ,
	/// The collections whose entries took too much. The next query reads them again.
	unread: BTreeSet<Uuid> ,
	/// The files that go from the disk once all of it is saved.
	gone: Vec<Uuid> ,
}

impl Docs {
	/// Runs one of the verbs that change one doc.
	pub( super ) fn write( &self , verb: &str , call: &Call , input: &Input ) -> Result<Json> {
		let reach = call.reach()?;
		let instance = self.instance( reach )?;
		let _copies = room_for_copies( call , input )?;
		let change = read_change( reach , &instance , verb , input )?;
		let locks: Vec<_> = change.lock.into_iter().collect();
		self.save( call , reach , &instance , &locks , |writer| writer.run( change ) )
	}

	/// Runs many changes, or none if one of them fails.
	pub( super ) fn batch( &self , call: &Call , input: &Input ) -> Result<Json> {
		let reach = call.reach()?;
		let instance = self.instance( reach )?;
		let _copies = room_for_copies( call , input )?;
		let sent = input.list( "changes" )?;
		let ( most , count ) = ( self.settings.limits.batch , sent.len() as u64 );
		if count > most {
			return Err( Failure::too_big( most , count ).into() );
		}
		let keys = self.people.account_keys( reach.account )?;
		// Reading them all first keeps other writers waiting less.
		let mut changes = Vec::new();
		for ( index , one ) in sent.iter().enumerate() {
			let read = read_entry( one ).and_then( |( verb , input )| {
				if verb == "docs.put" {
					let limits = &self.settings.limits;
					Put::read( call , &instance , limits , keys.as_ref() , &input )
						.map( Entry::Sealed )
				} else {
					read_change( reach , &instance , verb , &input ).map( Entry::Plain )
				}
			} );
			changes.push( read.map_err( |failure| failure.with( "index" , index as u64 ) )? );
		}
		if changes.is_empty() {
			return Ok( Json::object( [ ( "results" , Json::List( Vec::new() ) ) ] ) );
		}
		let locks = changes.iter().filter_map( |change| match change {
			Entry::Plain( change ) => change.lock ,
			Entry::Sealed( _ ) => None ,
		} );
		let locks: Vec<_> = input.optional_number( "lock" )?.into_iter().chain( locks ).collect();
		self.save( call , reach , &instance , &locks , |writer| {
			let mut results = Vec::new();
			let clock = self.clock();
			for ( index , change ) in changes.into_iter().enumerate() {
				if index > 0 && clock.is_over() {
					return Err( Failure::timed_out().into() );
				}
				let done = match change {
					Entry::Plain( change ) => writer.run( change ) ,
					Entry::Sealed( put ) => writer.put_sealed( put ) ,
				};
				results.push( done.map_err( |error| at( error , index ) )? );
			}
			Ok( Json::object( [ ( "results" , Json::List( results ) ) ] ) )
		} )
	}

	fn save(
		&self ,
		call: &Call ,
		reach: &Reach ,
		instance: &Instance ,
		locks: &[ u64 ] ,
		work: impl FnOnce( &mut Writer ) -> Result<Json> ,
	) -> Result<Json> {
		let _turn = instance
			.database
			.turn( reach.ending.asker() , LONGEST_WAIT )
			.ok_or_else( Failure::no_room )?;
		// While it is held, no query sees the disk without the change or the memory.
		let mut held = None;
		// A call that has ended changes nothing more, even if it asked before. Nor does a page
		// whose device was removed.
		let mut going = None;
		// Nobody takes the locks before all of it is saved.
		let mut still = None;
		let ( mut indexed , mut unread , mut gone ) = ( Vec::new() , BTreeSet::new() , Vec::new() );
		let saved = instance.database.update( |tx| {
			still = instance.locks.check( locks )?;
			going = Some( reach.ending.hold().ok_or_else( Failure::key_expired )? );
			// Whole seconds are always written with the same length, so they sort as
			// texts too.
			let now = Timestamp::from_second( Timestamp::now().as_second() )?;
			let ( account , action ) = ( reach.account , call.action_id );
			let room = None;
			let mut writer = Writer {
				docs: self ,
				tx ,
				instance ,
				account ,
				action ,
				keyed: reach.keyed.as_deref() ,
				now ,
				room ,
				indexed: Vec::new() ,
				indexed_size: 0 ,
				unread: BTreeSet::new() ,
				gone: Vec::new() ,
			};
			let done = work( &mut writer )?;
			if let Some( retry ) = &call.retry {
				retry.save_with( tx , &done )?;
			}
			( indexed , unread , gone ) = ( writer.indexed , writer.unread , writer.gone );
			if !indexed.is_empty() || !unread.is_empty() {
				held = Some( self.indexes.hold() );
			}
			Ok( done )
		} );
		drop( ( going , still ) );
		if saved.is_ok() {
			attached::unlink( &self.settings.data_dir , instance.id , &gone );
		}
		if let Some( mut held ) = held {
			for collection in unread {
				held.forget( collection );
			}
			for ( collection , doc , entry ) in indexed {
				if saved.is_ok() {
					held.put( collection , doc , entry );
				} else {
					held.forget( collection );
				}
			}
		}
		saved
	}
}

/// Takes the memory for the copies of what a call saves, besides the request itself. They wait
/// for their turn together.
fn room_for_copies( call: &Call , input: &Input ) -> Result<Held , Failure> {
	let mut held = Held::within( Share::Known , call.part.clone() );
	if held.grow( 3 * input.texts() ) { Ok( held ) } else { Err( Failure::no_room() ) }
}

/// What every verb answers that changed a doc.
pub( super ) fn answer( meta: &Meta , doc: Uuid ) -> Object {
	Object::from( [
		( "id".to_owned() , meta.id.as_str().into() ) ,
		( "uuid".to_owned() , doc.into() ) ,
		( "revision".to_owned() , meta.revision.into() ) ,
	] )
}

/// Says which change of a batch an error is about.
fn at( error: anyhow::Error , index: usize ) -> anyhow::Error {
	match error.downcast::<Failure>() {
		Ok( failure ) => failure.with( "index" , index as u64 ).into() ,
		Err( error ) => error.context( format!( "change {index} of a batch" ) ) ,
	}
}

/// Reads one entry of a batch.
fn read_entry( entry: &Json ) -> Result<( &str , Input ) , Failure> {
	let wrong = |message: &str| Err( Failure::bad_input( "changes" , message ) );
	let Json::Object( entry ) = entry else { return wrong( "A change must be an object." ) };
	match ( entry.get( "verb" ) , entry.get( "input" ) ) {
		( Some( Json::Text( verb ) ) , _ )
			if verb != "docs.put" && !CHANGES.contains( &verb.as_str() ) =>
		{
			wrong( "A batch cannot have that verb in it." )
		}
		( Some( Json::Text( verb ) ) , Some( Json::Object( input ) ) ) => {
			Ok( ( verb , Input::from( input.clone() ) ) )
		}
		_ => wrong( "A change needs a verb and an input." ) ,
	}
}

fn read_change(
	reach: &Reach ,
	instance: &Instance ,
	verb: &str ,
	input: &Input ,
) -> Result<Change , Failure> {
	let collection = collection( reach , instance , input , Access::Write )?;
	let what = What::read( verb , input )?;
	let creates = matches!( what , What::Create( _ ) );
	let id = if creates { input.optional_text( "id" )? } else { Some( input.text( "id" )? ) };
	let id = id.map( |id| check_id( "id" , id ).map( str::to_owned ) ).transpose()?;
	let base = if creates { None } else { input.optional_number( "base_revision" )? };
	let create = match what {
		What::Create( _ ) => true ,
		What::Set( _ ) | What::Replace( _ ) => input.flag( "create" )? ,
		_ => false ,
	};
	let lock = input.optional_number( "lock" )?;
	Ok( Change { collection , id , base , create , what , lock } )
}

impl Writer<'_> {
	/// Makes one change, and gives what its verb answers.
	fn run( &mut self , change: Change ) -> Result<Json> {
		let Change { collection , id , base , create , what , .. } = change;
		let found = match &id {
			Some( id ) => find( self.tx , self.instance , collection.id , id )? ,
			None => None ,
		};
		if matches!( what , What::Create( _ ) ) {
			if found.is_some() {
				return Err( Failure::id_taken().into() );
			}
			return self.make( &collection , id , what ).map( Json::Object );
		}

		if found.as_ref().is_some_and( |( _ , meta )| !may( self.account , meta , Access::Write ) ) {
			return Err( no_doc().into() );
		}
		if self.keyed.is_none() && found.as_ref().is_some_and( |( _ , meta )| meta.sealed.is_some() ) {
			return Err( Failure::end_to_end().into() );
		}
		let revision = found.as_ref().map( |( _ , meta )| meta.revision );
		if base.is_some() && base != revision {
			return Err( Failure::changed( revision ).into() );
		}
		let shows_created = matches!( what , What::Set( _ ) | What::Replace( _ ) );
		let created = found.is_none();
		let mut done = match found {
			Some( ( doc , meta ) ) if meta.sealed.is_some() => {
				self.change_keyed( &collection , doc , meta , what )?
			}
			Some( ( doc , meta ) ) => self.change( &collection , doc , meta , what )? ,
			None if create => self.make( &collection , id , what )? ,
			None => return Err( no_doc().into() ) ,
		};
		if shows_created {
			done.insert( "created".to_owned() , created.into() );
		}
		Ok( Json::Object( done ) )
	}

	fn make( &mut self , collection: &Collection , id: Option<String> , what: What ) -> Result<Object> {
		if collection.encryption == Encryption::EndToEnd {
			return self.make_keyed( collection , id , what );
		}
		let doc = Uuid::random();
		let id = id.unwrap_or_else( || doc.to_string() );
		let ( data , _ ) = self.body( what , Object::new() )?;
		let key = DocKey::random();
		let mut meta = self.new_meta( id , Encryption::HostReadable );
		meta.key = URL_SAFE_NO_PAD.encode( wrap_doc_key( &self.instance.keys.doc_keys , doc , &key ) );
		self.tx.put( DOC_IDS , &id_place( self.instance , collection.id , &meta.id ) , &doc )?;
		self.put( collection , doc , &key , &mut meta , &data )
	}

	/// What a doc has before it is saved for the first time.
	pub fn new_meta( &self , id: String , mode: Encryption ) -> Meta {
		Meta {
			id ,
			owner: self.account ,
			mode ,
			revision: 1 ,
			created_at: self.now ,
			changed_at: self.now ,
			action: self.action ,
			deleted: false ,
			key: String::new() ,
			sealed: None ,
			change: 0 ,
			files_key: None ,
		}
	}

	fn change(
		&mut self ,
		collection: &Collection ,
		doc: Uuid ,
		mut meta: Meta ,
		what: What ,
	) -> Result<Object> {
		let ( old , _held ) = if matches!( what , What::Replace( _ ) ) {
			( Object::new() , Held::of( Share::Answers ) )
		} else {
			read_data( self.tx , self.instance , collection.id , doc , &meta )?
		};
		// The body is sealed for its revision, so a deleted doc is sealed again too.
		let ( data , more ) = if matches!( what , What::Delete ) {
			meta.deleted = true;
			( old , None )
		} else {
			self.body( what , old )?
		};
		let key = doc_key( self.instance , doc , &meta )?;
		self.keep_files( collection.id , doc , &mut meta , &key )?;
		meta.revision += 1;
		meta.changed_at = self.now;
		meta.action = self.action;
		let mut done = self.put( collection , doc , &key , &mut meta , &data )?;
		done.extend( more.map( |( name , value )| ( name.to_owned() , value ) ) );
		Ok( done )
	}

	/// Makes the new body of a doc, and checks that it may be saved. It also gives what
	/// the verb answers besides the usual.
	pub fn body(
		&mut self ,
		what: What ,
		old: Object ,
	) -> Result<( Object , Option<( &'static str , Json )> )> {
		let Changed { data , more } = what.apply( old )?;
		let ( limit , size ) = ( self.docs.settings.limits.doc , write_object( &data ).len() as u64 );
		if size > limit {
			return Err( Failure::too_big( limit , size ).into() );
		}
		// Whoever reads it needs the memory for all of them.
		let count = data.values().map( Json::count ).sum::<usize>();
		if count > MOST_VALUES {
			return Err( Failure::too_big( MOST_VALUES as u64 , count as u64 ).into() );
		}
		self.take_room( size )?;
		Ok( ( data , more ) )
	}

	/// Checks that there is room for a doc of this size.
	pub fn take_room( &mut self , size: u64 ) -> Result<()> {
		let room = match self.room {
			Some( room ) => room ,
			None => self.docs.settings.space.left_in( Stage::OnlyDocs )? ,
		};
		self.room = Some( room.checked_sub( size + AROUND ).ok_or_else( Failure::out_of_space )? );
		Ok( () )
	}

	fn put(
		&mut self ,
		collection: &Collection ,
		doc: Uuid ,
		key: &DocKey ,
		meta: &mut Meta ,
		data: &Object ,
	) -> Result<Object> {
		let place = doc_place( collection.id , doc );
		if collection.indexes.is_empty() || meta.deleted {
			self.tx.delete( DOC_INDEX , &place )?;
		} else {
			let record = collection.indexes.record( data );
			let room = self.room.unwrap_or( 0 );
			self.room =
				Some( room.checked_sub( record.size() ).ok_or_else( Failure::out_of_space )? );
			self.tx.put( DOC_INDEX , &place , &record )?;
			let entry = record.open( meta.clone() )?;
			self.indexed_size += entry.size();
			self.indexed.push( ( collection.stamp , doc , Some( entry ) ) );
			if self.indexed_size > MOST_INDEXED {
				self.unread.extend( self.indexed.drain( .. ).map( |( collection , .. )| collection ) );
				self.indexed_size = 0;
			}
		}
		if meta.deleted {
			self.indexed.push( ( collection.stamp , doc , None ) );
		}
		let body = write_object( data );
		self.save_doc(
			collection ,
			doc ,
			meta ,
			&seal_body( key , doc , meta.revision , body.as_bytes() ) ,
		)?;
		Ok( answer( meta , doc ) )
	}

	/// Wraps the key for a doc's files for its next revision, for which the doc keeps its own key.
	/// The files of a deleted doc go with it.
	pub fn keep_files(
		&mut self ,
		collection: Uuid ,
		doc: Uuid ,
		meta: &mut Meta ,
		key: &DocKey ,
	) -> Result<()> {
		let Some( wrapped ) = &meta.files_key else { return Ok( () ) };
		if meta.deleted {
			return self.remove_files( collection , doc , meta );
		}
		let wrapped = URL_SAFE_NO_PAD.decode( wrapped )?;
		let files = unwrap_files_key( key , doc , meta.revision , &wrapped );
		// One that a device wrapped wrongly opens for nobody, and must not keep the doc from
		// being saved.
		if let Ok( files ) = files {
			let wrapped = wrap_files_key( key , doc , meta.revision + 1 , &files );
			meta.files_key = Some( URL_SAFE_NO_PAD.encode( wrapped ) );
		}
		Ok( () )
	}

	pub fn remove_files( &mut self , collection: Uuid , doc: Uuid , meta: &mut Meta ) -> Result<()> {
		if meta.files_key.take().is_some() {
			self.gone.extend( attached::remove_of_doc( self.tx , collection , doc )? );
		}
		Ok( () )
	}

	/// Writes a doc, and gives the change a number.
	pub fn save_doc(
		&self ,
		collection: &Collection ,
		doc: Uuid ,
		meta: &mut Meta ,
		body: &[ u8 ] ,
	) -> Result<()> {
		// The owner can have changed its settings or removed it while this call waited.
		if !self.instance.collections.is_current( collection ) {
			return Err( Failure::too_busy( AFTER_SETTINGS ).into() );
		}
		if meta.change > 0 {
			self.tx.delete( DOC_CHANGES , &change_place( collection.id , meta.change ) )?;
		}
		meta.change = Collection::next_change( self.tx , collection.id , meta.sealed.is_some() )?;
		self.tx.put( DOC_CHANGES , &change_place( collection.id , meta.change ) , &doc )?;
		let place = doc_place( collection.id , doc );
		self.tx.put_body( &place , body )?;
		self.tx.put( DOC_META , &place , meta )
	}
}
