use std::collections::BTreeSet;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use jiff::Timestamp;

use super::adding::{ Adder , only_adds };
use super::carrying::check_held;
use super::copies::{ Kept , body_of , copy_place };
use super::escrow::Escrow;
use super::fields::{ CHANGES , Changed , What };
use super::history::read_back_to;
use super::mirrored;
use super::once::Once;
use super::reader::Reader;
use super::sealed::{ Put , feed_place };
use super::sharing::Placing;
use super::trash::{ Gone , list_due , read_delete_at };
use super::undo::{ self , Undoes };
use super::{
	Docs , LONGEST_WAIT , Meta , check_id , check_right , collection , doc_key , doc_place , find ,
	id_place , is_there , knows , no_doc , read_data ,
};
use crate::actions::{ self , Change as Step , How , Note , Origin , Part , Recorder , Subject , name_of };
use crate::attached;
use crate::carry::mirrors;
use crate::collections::{ Collection , Encryption };
use crate::disk::Stage;
use crate::encryption::{ DocKey , Uuid , seal_body , wrap_doc_key };
use crate::indexes::Entry as Indexed;
use crate::json::{ Json , MOST_VALUES , Object , write_object };
use crate::keeping::trusted_now;
use crate::lambdas::Keyed;
use crate::links::{ self , OfDocs };
use crate::lists::text::Can;
use crate::lists::{ self , Sight };
use crate::people::Instance;
use crate::room::{ Held , Share };
use crate::store::{ COPIES , DOC_IDS , DOC_INDEX , DOC_META , WriteTx };
use crate::wire::{ Access , Call , Failure , Input , Kind , Reach };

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
	/// When the doc deletes itself, if that is to change.
	delete_at: Option<Option<Timestamp>> ,
	/// The number of a lock that nobody else may have taken since.
	lock: Option<u64> ,
	/// Who sees it, if it is a new one.
	placing: Placing ,
	/// Whether its caller can only add, and so hears nothing of what is there.
	only_adds: bool ,
}

/// Whose changes a writer makes.
pub( super ) struct Who<'a> {
	pub( super ) account: Uuid ,
	pub( super ) action: Uuid ,
	pub( super ) keyed: Option<&'a Keyed> ,
	/// Who makes them, if that can be a lambda or somebody with an API key.
	pub( super ) opens: Option<&'a Reach> ,
	/// Without one it is the moment when the turn comes.
	pub( super ) now: Option<Timestamp> ,
	/// What the changes are a part of. What the host does by itself cannot be taken back.
	pub( super ) origin: Option<Origin> ,
}

/// What a change did to a doc, for the note that says how it is taken back.
pub( super ) struct Noted {
	pub name: String ,
	pub changes: Vec<Step> ,
}

/// The note of a change, as it is saved, and whether nothing became different.
pub( super ) type KeptNote = ( actions::Kept , bool );

impl Who<'_> {
	/// The host itself, when something's time is over.
	pub fn host( now: Timestamp ) -> Self {
		let account = Uuid( [ 0; 16 ] );
		Self {
			account ,
			action: Uuid::random() ,
			keyed: None ,
			opens: None ,
			now: Some( now ) ,
			origin: None ,
		}
	}
}

/// One entry of a batch.
enum Entry {
	Plain( Box<Change> ) ,
	Sealed( Box<Put> ) ,
}

/// What all changes of one call have in common.
pub( super ) struct Writer<'a> {
	pub docs: &'a Docs ,
	pub tx: &'a WriteTx ,
	pub instance: &'a Instance ,
	pub account: Uuid ,
	/// What the account may do.
	pub sight: Sight<'a> ,
	pub action: Uuid ,
	/// What a lambda has to open end-to-end docs with.
	pub keyed: Option<&'a Keyed> ,
	/// What the host can open by itself.
	pub escrow: Option<Rc<Escrow<'a>>> ,
	/// What a lambda adds with that can open nothing.
	pub adder: Option<Rc<Adder>> ,
	pub now: Timestamp ,
	/// How many bytes can still be written, once that was needed.
	room: Option<u64> ,
	/// What the indexes in memory get once all of it is saved.
	indexed: Vec<( Uuid , Uuid , Option<Indexed<Meta>> )> ,
	/// How much memory they take, in bytes.
	indexed_size: u64 ,
	/// The collections whose entries took too much. The next query reads them again.
	pub( super ) unread: BTreeSet<Uuid> ,
	/// The files that go from the disk once all of it is saved.
	pub gone: Vec<Uuid> ,
	/// The drop boxes of all docs, once one of them is deleted for good.
	pub boxes: Option<OfDocs> ,
	pub recorder: Option<Recorder> ,
	/// Whether the state before a change is kept.
	pub keeps_old: bool ,
	/// Whether each such state is kept by itself, also if one person saves twice within minutes.
	pub keeps_all: bool ,
	/// Whether it is a mirror that writes. Nobody else changes a doc that only follows another one.
	pub is_mirror: bool ,
	/// What a page, a lambda or a script reaches that makes them.
	pub reach: Option<&'a Reach> ,
	/// Whether something changed that only lambdas write, so that no undo of docs takes it back.
	pub is_written: bool ,
}

impl Docs {
	/// Runs one of the verbs that change one doc.
	pub( super ) fn write( &self , verb: &str , call: &Call , input: &Input ) -> Result<Json> {
		let reach = call.reach()?;
		let instance = self.instance( reach )?;
		let _copies = room_for_copies( call , input )?;
		let change = read_change( reach , &instance , verb , input )?;
		let locks: Vec<_> = change.lock.into_iter().collect();
		let once = Once::read( input )?;
		if once.is_some() && call.caller.kind() != Kind::Page {
			return Err( Failure::not_allowed( "Only a page can do that." ).into() );
		}
		self.save( call , reach , &instance , &locks , |writer| {
			if let Some( once ) = once {
				once.check( writer.tx , reach.account )?;
				once.note( writer.tx , reach.account )?;
			}
			writer.run( change )
		})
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
		let ( undoes , once ) = ( Undoes::read( input )? , Once::read( input )? );
		if ( undoes.is_some() || once.is_some() ) && call.caller.kind() != Kind::Page {
			return Err( Failure::not_allowed( "Only a page can do that." ).into() );
		}
		if let Some( undoes ) = undoes {
			let mut entries = Vec::new();
			for ( index , one ) in sent.iter().enumerate() {
				let read = read_entry( one ).and_then( |( verb , input )| match verb {
					"docs.undo" => undo::Entry::read( &input ) ,
					"docs.put" => {
						let limits = &self.settings.limits;
						Put::read( call , &instance , limits , keys.as_ref() , &input )
							.map( |put| undo::Entry::Sealed( Box::new( put ) ) )
					}
					_ => Err( Failure::bad_input( "changes" , "That verb takes nothing back." ) ) ,
				});
				entries.push( read.map_err( |failure| failure.with( "index" , index as u64 ) )? );
			}
			return self.undo_batch( call , reach , &instance , &undoes , entries );
		}
		// Of two values that met in one field, the history has both.
		let keeps_all = input.flag( "keeps_all" )?;
		// A device that plays a side of a mirror saves with the doc what that side said.
		let of_mirror = input.optional_object( "mirror" )?.cloned().map( Input::from );
		let _mirroring = of_mirror.is_some().then( || self.mirroring() );
		let of_mirror = of_mirror
			.map( |said| {
				if call.caller.kind() != Kind::Page {
					return Err( Failure::not_allowed( "Only the shell can do that." ).into() );
				}
				mirrors::read_turn( &self.people , reach , &said )
			})
			.transpose()?;
		// Reading them all first keeps other writers waiting less.
		let mut changes = Vec::new();
		for ( index , one ) in sent.iter().enumerate() {
			let read = read_entry( one ).and_then( |( verb , input )| {
				if verb == "docs.put" {
					let limits = &self.settings.limits;
					Put::read( call , &instance , limits , keys.as_ref() , &input )
						.map( |put| Entry::Sealed( Box::new( put ) ) )
				} else if verb == "docs.undo" {
					Err( Failure::bad_input( "undoes" , "undoes must say what is taken back." ) )
				} else {
					read_change( reach , &instance , verb , &input )
						.map( |change| Entry::Plain( Box::new( change ) ) )
				}
			});
			changes.push( read.map_err( |failure| failure.with( "index" , index as u64 ) )? );
		}
		if let Some( said ) = &of_mirror {
			let is_of = |change: &Entry| match change {
				Entry::Plain( _ ) => false ,
				Entry::Sealed( put ) => put.doc() == said.doc ,
			};
			if !changes.iter().all( is_of ) {
				return Err( Failure::bad_input( "changes" , "This is another doc." ).into() );
			}
		}
		if changes.is_empty() && of_mirror.is_none() {
			// This only asks whether it was saved before.
			if let Some( once ) = once {
				instance.database.view( |tx| once.check( tx , reach.account ) )?;
			}
			return Ok( Json::object( [ ( "results" , Json::List( Vec::new() ) ) ] ) );
		}
		let locks = changes.iter().filter_map( |change| match change {
			Entry::Plain( change ) => change.lock ,
			Entry::Sealed( _ ) => None ,
		});
		let locks: Vec<_> = input.optional_number( "lock" )?.into_iter().chain( locks ).collect();
		let mut origin = Origin::of( call , reach );
		if call.caller.kind() == Kind::Page {
			origin.back_to = instance.database.view( |tx| read_back_to( tx , reach , input ) )?;
		}
		if let Some( said ) = &of_mirror {
			said.sign( &mut origin );
		}
		let saved = self.save_as( origin , call , reach , &instance , &locks , |writer| {
			if let Some( said ) = &of_mirror {
				said.check( writer.tx )?;
				writer.is_mirror = true;
			}
			if let Some( once ) = once {
				once.check( writer.tx , reach.account )?;
				once.note( writer.tx , reach.account )?;
			}
			writer.keeps_all = keeps_all;
			let mut results = Vec::new();
			let clock = self.clock();
			for ( index , change ) in changes.into_iter().enumerate() {
				if index > 0 && clock.is_over() {
					return Err( Failure::timed_out().into() );
				}
				let done = match change {
					Entry::Plain( change ) => writer.run( *change ) ,
					Entry::Sealed( put ) => writer.put_sealed( *put ) ,
				};
				results.push( done.map_err( |error| at( error , index ) )? );
			}
			if let Some( said ) = &of_mirror {
				said.save( writer.tx )?;
			}
			Ok( Json::object( [ ( "results" , Json::List( results ) ) ] ) )
		})?;
		if let Some( said ) = of_mirror {
			self.note_turn( said.turned );
		}
		Ok( saved )
	}

	/// Makes the earlier state of a doc the newest one.
	pub( super ) fn go_back( &self , call: &Call , input: &Input ) -> Result<Json> {
		let reach = call.reach()?;
		let instance = self.instance( reach )?;
		let collection = collection( reach , &instance , input , Access::Write )?;
		let id = check_id( "id" , input.text( "id" )? )?;
		let revision = input.optional_number( "revision" )?;
		let wrong = || Failure::bad_input( "revision" , "revision must be 1 or more." );
		let revision = revision.filter( |revision| *revision > 0 ).ok_or_else( wrong )?;
		self.save( call , reach , &instance , &[] , |writer| {
			writer.enter( &collection )?;
			writer.go_back( &collection , id , revision ).map( Json::Object )
		})
	}

	/// Brings a doc back from the trash.
	pub( super ) fn restore( &self , call: &Call , input: &Input ) -> Result<Json> {
		let reach = call.reach()?;
		let instance = self.instance( reach )?;
		let collection = collection( reach , &instance , input , Access::Write )?;
		let id = check_id( "id" , input.text( "id" )? )?;
		self.end_due( &instance , &collection , trusted_now() )?;
		self.save( call , reach , &instance , &[] , |writer| {
			writer.enter( &collection )?;
			writer.restore( &collection , id ).map( Json::Object )
		})
	}

	pub( super ) fn save(
		&self ,
		call: &Call ,
		reach: &Reach ,
		instance: &Instance ,
		locks: &[ u64 ] ,
		work: impl FnOnce( &mut Writer ) -> Result<Json> ,
	) -> Result<Json> {
		self.save_as( Origin::of( call , reach ) , call , reach , instance , locks , work )
	}

	/// The same as a part of any action.
	pub( super ) fn save_as(
		&self ,
		origin: Origin ,
		call: &Call ,
		reach: &Reach ,
		instance: &Instance ,
		locks: &[ u64 ] ,
		work: impl FnOnce( &mut Writer ) -> Result<Json> ,
	) -> Result<Json> {
		let _turn =
			instance.database.turn( reach.asker() , LONGEST_WAIT ).ok_or_else( Failure::no_room )?;
		// A call that has ended changes nothing more, even if it asked before. Nor does a page
		// whose device was removed.
		let mut going = None;
		// Nobody takes the locks before all of it is saved.
		let mut still = None;
		let who = Who {
			account: reach.account ,
			action: call.action_id ,
			keyed: reach.keyed.as_deref() ,
			opens: Some( reach ) ,
			now: None ,
			origin: Some( origin ) ,
		};
		let mut is_written = false;
		let saved = self.commit( instance , who , |writer| {
			still = instance.locks.check( locks )?;
			going = Some( reach.ending.hold().ok_or_else( Failure::key_expired )? );
			let done = work( writer )?;
			if let Some( retry ) = &call.retry {
				retry.save_with( writer.tx , &done )?;
			}
			is_written = writer.is_written;
			Ok( done )
		});
		drop( ( going , still ) );
		if is_written && saved.is_ok() {
			reach.note_written();
		}
		saved
	}

	/// Saves all that `work` does, or nothing of it. The indexes in memory change with it.
	pub( super ) fn commit<T>(
		&self ,
		instance: &Instance ,
		who: Who ,
		work: impl FnOnce( &mut Writer ) -> Result<T> ,
	) -> Result<T> {
		// While it is held, no query sees the disk without the change or the memory.
		let mut held = None;
		let ( mut indexed , mut unread , mut gone ) = ( Vec::new() , BTreeSet::new() , Vec::new() );
		let mut keys = who.opens.map_or( Ok( None ) , |reach| self.keys_to_add( reach ) )?;
		let saved = instance.database.update( |tx| {
			let escrow = match who.opens {
				Some( reach ) => Escrow::of( tx , instance , reach )? ,
				None => None ,
			};
			let adder = match ( who.opens , keys.take() ) {
				( Some( reach ) , Some( keys ) ) => Adder::of( tx , instance , reach , keys )? ,
				_ => None ,
			};
			// Whole seconds are always written with the same length, so they sort as
			// texts too.
			let now = who.now.unwrap_or_else( Timestamp::now );
			let now = Timestamp::from_second( now.as_second() )?;
			let mut writer = Writer {
				docs: self ,
				tx ,
				instance ,
				account: who.account ,
				sight: Sight::new( tx , who.account ) ,
				action: who.action ,
				keyed: who.keyed ,
				escrow ,
				adder: adder.map( Rc::new ) ,
				now ,
				room: None ,
				indexed: Vec::new() ,
				indexed_size: 0 ,
				unread: BTreeSet::new() ,
				gone: Vec::new() ,
				boxes: None ,
				recorder: who.origin.map( |origin| Recorder::new( origin , now ) ) ,
				keeps_old: true ,
				keeps_all: false ,
				is_mirror: false ,
				reach: who.opens ,
				is_written: false ,
			};
			let done = work( &mut writer )?;
			if let Some( recorder ) = writer.recorder.take() {
				recorder.finish( tx )?;
			}
			( indexed , unread , gone ) = ( writer.indexed , writer.unread , writer.gone );
			if !indexed.is_empty() || !unread.is_empty() {
				held = Some( self.indexes.hold() );
			}
			Ok( done )
		});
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
	])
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
			if verb != "docs.put"
				&& verb != "docs.undo"
				&& !CHANGES.contains( &verb.as_str() ) =>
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
	let what = What::read( verb , input )?;
	let creates = matches!( what , What::Create( _ ) );
	let only_adds = creates && only_adds( reach , input.text( "collection" )? );
	let want = if only_adds { Access::Add } else { Access::Write };
	let collection = collection( reach , instance , input , want )?;
	let id = if creates { input.optional_text( "id" )? } else { Some( input.text( "id" )? ) };
	let id = id.map( |id| check_id( "id" , id ).map( str::to_owned ) ).transpose()?;
	let base = if creates { None } else { input.optional_number( "base_revision" )? };
	let create = match what {
		What::Create( _ ) => true ,
		What::Set( _ ) | What::Replace( _ ) => input.flag( "create" )? ,
		_ => false ,
	};
	let delete_at = match what {
		What::Create( _ ) | What::Set( _ ) => read_delete_at( input )? ,
		_ => None ,
	};
	let ( lock , placing ) = ( input.optional_number( "lock" )? , Placing::read( input )? );
	Ok( Change { collection , id , base , create , what , delete_at , lock , placing , only_adds } )
}

impl Writer<'_> {
	/// Makes one change, and gives what its verb answers.
	fn run( &mut self , change: Change ) -> Result<Json> {
		let Change { collection , id , base , create , what , delete_at , placing , .. } = change;
		self.enter( &collection )?;
		placing.check( &collection , self.instance.is_test )?;
		if matches!( what , What::Share ) && !collection.is_written() && !self.instance.is_test {
			let problem = "Only the docs of a collection with written_by are shared like this.";
			return Err( Failure::bad_input( "collection" , problem ).into() );
		}
		if change.only_adds {
			placing.check_nothing()?;
			return self.add( &collection , id , what , delete_at ).map( Json::Object );
		}
		let found = match &id {
			Some( id ) => self.look_up( &collection , id )? ,
			None => None ,
		};
		// Its ID is free again.
		let found = found.filter( |( _ , meta )| !meta.is_gone_for_good() );
		if matches!( what , What::Create( _ ) ) {
			if found.is_some() {
				return Err( Failure::id_taken().into() );
			}
			return self.make( &collection , id , what , delete_at , &placing ).map( Json::Object );
		}

		if let Some( ( _ , meta ) ) = &found {
			if !is_there( &collection , meta ) || !knows( &self.sight , meta )? {
				return Err( no_doc().into() );
			}
			check_right( &self.sight , meta , what.needs() )?;
		}
		if self.keyed.is_none()
			&& let Some( ( doc , meta ) ) = found.as_ref().filter( |( _ , meta )| meta.sealed.is_some() )
			&& self.host_key( collection.id , *doc , meta )?.is_none()
		{
			return Err( Failure::end_to_end().into() );
		}
		let revision = found.as_ref().map( |( _ , meta )| meta.revision );
		if base.is_some() && base != revision {
			return Err( Failure::changed( revision ).into() );
		}
		let shows_created = matches!( what , What::Set( _ ) | What::Replace( _ ) );
		let created = found.is_none();
		let mut done = match found {
			Some( ( doc , meta ) ) => {
				self.change( &collection , ( doc , &meta ) , what , delete_at , &placing )?
			}
			None if create => self.make( &collection , id , what , delete_at , &placing )? ,
			None => return Err( no_doc().into() ) ,
		};
		if shows_created {
			done.insert( "created".to_owned() , created.into() );
		}
		Ok( Json::Object( done ) )
	}

	/// Finds a doc by its ID, whoever may see it. One whose time is over is deleted first.
	pub fn look_up( &mut self , collection: &Collection , id: &str ) -> Result<Option<( Uuid , Meta )>> {
		match find( self.tx , self.instance , collection.id , id )? {
			Some( ( doc , meta ) ) if meta.is_over( &collection.keep ) => {
				Ok( self.end( collection , doc , meta )?.map( |meta| ( doc , meta ) ) )
			}
			found => Ok( found ) ,
		}
	}

	pub fn make(
		&mut self ,
		collection: &Collection ,
		id: Option<String> ,
		what: What ,
		delete_at: Option<Option<Timestamp>> ,
		placing: &Placing ,
	) -> Result<Object> {
		self.check_add( collection )?;
		if self.is_closed( collection ) {
			placing.check_nothing()?;
			return self.make_keyed( collection , id , what , delete_at );
		}
		let doc = Uuid::random();
		let id = id.unwrap_or_else( || doc.to_string() );
		let ( data , _ ) = self.body( what , Object::new() )?;
		let key = DocKey::random();
		let mut meta = self.new_meta( id , Encryption::HostReadable );
		meta.key = URL_SAFE_NO_PAD.encode( wrap_doc_key( &self.instance.keys.doc_keys , doc , &key ) );
		meta.delete_at = delete_at.flatten();
		meta.list = self.place( collection , placing )?;
		if collection.is_written() {
			meta.maker = self.reach.map( |reach| reach.account );
			if let Some( asked ) = &placing.can_send {
				meta.senders = self.senders( asked , meta.list )?;
			}
		}
		self.tx.put( DOC_IDS , &id_place( self.instance , collection.id , &meta.id ) , &doc )?;
		let noted = self.noted( collection , How::Made , &Object::new() , &data );
		self.put( collection , ( doc , &key ) , None , meta , &data , noted )
	}

	/// What the note about a change says. Docs that nobody keeps have none.
	pub fn noted(
		&self ,
		collection: &Collection ,
		how: How ,
		before: &Object ,
		after: &Object ,
	) -> Option<Noted> {
		if collection.keep.is_throwaway || self.recorder.is_none() {
			return None;
		}
		let shown = if matches!( how , How::Deleted ) { before } else { after };
		let name = name_of( shown , collection.keep.name_field.as_ref() );
		Some( Noted { name , changes: how.changes( before , after ) } )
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
			by: self.account ,
			joined_at: self.now ,
			gone: None ,
			delete_at: None ,
			key: String::new() ,
			sealed: None ,
			change: 0 ,
			files_keys: None ,
			has_new_files: false ,
			list: None ,
			numbered_by: None ,
			is_of_files: false ,
			signed_in: None ,
			arriving: None ,
			side: None ,
			maker: None ,
			through: self.lambda() ,
			senders: None ,
		}
	}

	/// The name of the lambda that changes something which only lambdas write.
	fn lambda( &self ) -> Option<String> {
		self.reach.filter( |reach| reach.account != self.account ).map( |reach| reach.name.clone() )
	}

	/// What a doc has after its next change, besides what is in it.
	pub fn next_meta( &self , collection: &Collection , old: &Meta , is_gone: bool ) -> Meta {
		let gone = is_gone.then_some( Gone {
			at: self.now ,
			by: Some( self.account ) ,
			for_good: collection.keep.is_throwaway ,
		});
		Meta {
			revision: old.revision + 1 ,
			changed_at: self.now ,
			action: self.action ,
			by: self.account ,
			gone ,
			// One that comes back would go again at once.
			delete_at: old.delete_at.filter( |at| *at > self.now ) ,
			signed_in: None ,
			arriving: None ,
			through: self.lambda().or_else( || old.through.clone() ) ,
			..old.clone()
		}
	}

	fn change(
		&mut self ,
		collection: &Collection ,
		( doc , old ): ( Uuid , &Meta ) ,
		what: What ,
		delete_at: Option<Option<Timestamp>> ,
		placing: &Placing ,
	) -> Result<Object> {
		let ( is_gone , shares ) = ( matches!( what , What::Delete ) , matches!( what , What::Share ) );
		let ( key , ( data , _held ) ) = if old.sealed.is_some() {
			self.open_keyed( collection , doc , old )?
		} else {
			let key = doc_key( self.instance , doc , old )?;
			( key , read_data( self.tx , self.instance , collection.id , doc , old )? )
		};
		let ( how , before ) = ( what.how() , data.clone() );
		let ( data , more ) = match what {
			// This always works, also when the disk is full.
			What::Delete => ( Object::new() , None ) ,
			What::Replace( _ ) => self.body( what , Object::new() )? ,
			_ => self.body( what , data )? ,
		};
		let mut meta = self.next_meta( collection , old , is_gone );
		meta.delete_at = delete_at.unwrap_or( meta.delete_at );
		if collection.is_written() && shares {
			if placing.seen_by.is_some() {
				meta.list = self.place( collection , placing )?;
			}
			if let Some( asked ) = &placing.can_send {
				meta.senders = self.senders( asked , meta.list )?;
			}
		}
		let noted = self.noted( collection , how , &before , &data );
		let mut done = self.put( collection , ( doc , &key ) , Some( old ) , meta , &data , noted )?;
		done.extend( more.map( |( name , value )| ( name.to_owned() , value ) ) );
		Ok( done )
	}

	/// Makes `data` what is in a doc, which can be deleted.
	fn bring(
		&mut self ,
		collection: &Collection ,
		doc: Uuid ,
		old: &Meta ,
		key: &DocKey ,
		data: Object ,
		noted: Option<Noted> ,
	) -> Result<Object> {
		let ( data , _ ) = self.body( What::Replace( data ) , Object::new() )?;
		let meta = self.next_meta( collection , old , false );
		self.put( collection , ( doc , key ) , Some( old ) , meta , &data , noted )
	}

	fn go_back( &mut self , collection: &Collection , id: &str , revision: u64 ) -> Result<Object> {
		let found = self.look_up( collection , id )?;
		let found = found.filter( |( _ , meta )| is_there( collection , meta ) );
		let ( doc , meta ) = found.ok_or_else( no_doc )?;
		check_right( &self.sight , &meta , Can::Change )?;
		let place = copy_place( collection.id , doc , revision );
		let kept: Option<Kept> = self.tx.get( COPIES , &place )?;
		let kept = kept.ok_or_else( || Failure::not_found( "There is no such old copy." ) )?;
		if meta.sealed.is_some() || kept.meta.sealed.is_some() {
			return Err( Failure::end_to_end().into() );
		}
		let body = body_of( self.tx , collection.id , doc , revision )?;
		let ( data , _held ) = self.open_state( collection , doc , &kept.meta , &body )?;
		let key = doc_key( self.instance , doc , &meta )?;
		let ( before , _held ) = read_data( self.tx , self.instance , collection.id , doc , &meta )?;
		let noted = self.noted( collection , How::Whole , &before , &data );
		self.bring( collection , doc , &meta , &key , data , noted )
	}

	pub fn restore( &mut self , collection: &Collection , id: &str ) -> Result<Object> {
		let ( doc , meta ) = self.in_trash( collection , id )?;
		let ( was , body ) = self.before_trash( collection.id , doc , &meta )?;
		let key = if was.sealed.is_none() {
			doc_key( self.instance , doc , &meta )?
		} else {
			self.key_to_change( collection.id , doc , &meta )?
		};
		let ( data , _held ) = self.open_state( collection , doc , &was , &body )?;
		let noted = self.noted( collection , How::Restored , &Object::new() , &data );
		self.bring( collection , doc , &meta , &key , data , noted )
	}

	/// Opens any state of a doc.
	pub fn open_state(
		&self ,
		collection: &Collection ,
		doc: Uuid ,
		meta: &Meta ,
		body: &[ u8 ] ,
	) -> Result<( Object , Held )> {
		let reader = Reader {
			tx: self.tx ,
			instance: self.instance ,
			collection: collection.id ,
			keyed: self.keyed ,
			escrow: self.escrow.clone() ,
			gives_sealed: false ,
			hides: false ,
			sight: None ,
		};
		Ok( reader.data_of( doc , meta , body )?.ok_or_else( || Failure::no_key( &meta.id ) )? )
	}

	/// Makes the new body of a doc, and checks that it may be saved. It also gives what
	/// the verb answers besides the usual.
	pub fn body(
		&mut self ,
		what: What ,
		old: Object ,
	) -> Result<( Object , Option<( &'static str , Json )> )> {
		let ( Changed { data , more } , size ) = self.checked( what , old )?;
		self.take_room( size )?;
		Ok( ( data , more ) )
	}

	/// The same without taking any room, and with its size in bytes.
	pub fn checked( &self , what: What , old: Object ) -> Result<( Changed , u64 )> {
		let changed = what.apply( old )?;
		let data = &changed.data;
		let ( limit , size ) = ( self.docs.settings.limits.doc , write_object( data ).len() as u64 );
		if size > limit {
			return Err( Failure::too_big( limit , size ).into() );
		}
		// Whoever reads it needs the memory for all of them.
		let count = data.values().map( Json::count ).sum::<usize>();
		if count > MOST_VALUES {
			return Err( Failure::too_big( MOST_VALUES as u64 , count as u64 ).into() );
		}
		Ok( ( changed , size ) )
	}

	/// Checks that there is room for a doc of this size.
	pub fn take_room( &mut self , size: u64 ) -> Result<()> {
		let room = match self.room {
			Some( room ) => room ,
			None => self.docs.settings.space.left_in( Stage::OnlyDocs )? ,
		};
		self.room = Some( room.checked_sub( size + AROUND ).ok_or_else( Failure::out_of_space )? );
		self.docs.people.add_storage( self.account , size + AROUND );
		Ok( () )
	}

	pub fn put(
		&mut self ,
		collection: &Collection ,
		( doc , key ): ( Uuid , &DocKey ) ,
		old: Option<&Meta> ,
		mut meta: Meta ,
		data: &Object ,
		noted: Option<Noted> ,
	) -> Result<Object> {
		if meta.mode == Encryption::EndToEnd {
			return self.save_keyed( collection , ( doc , key ) , old , meta , data , noted );
		}
		let place = doc_place( collection.id , doc );
		if meta.gone.is_some() {
			self.leave_index( collection , doc )?;
		} else if collection.indexes.is_empty() {
			self.tx.delete( DOC_INDEX , &place )?;
		} else {
			let record = collection.indexes.record( data );
			let room = self.room.unwrap_or( 0 );
			self.room =
				Some( room.checked_sub( record.size() ).ok_or_else( Failure::out_of_space )? );
			self.tx.replace( DOC_INDEX , &place , &record )?;
			let entry = record.open( meta.clone() )?;
			self.indexed_size += entry.size();
			self.indexed.push( ( collection.stamp , doc , Some( entry ) ) );
			if self.indexed_size > MOST_INDEXED {
				self.unread.extend( self.indexed.drain( .. ).map( |( collection , .. )| collection ) );
				self.indexed_size = 0;
			}
		}
		let body = seal_body( key , doc , meta.revision , write_object( data ).as_bytes() );
		let kept = noted.map( |Noted { name , changes }| {
			let is_same = changes.is_empty();
			( actions::Kept::Open( Note { label: None , name , changes }.write() ) , is_same )
		});
		self.save_doc( collection , doc , old , &mut meta , &body , kept )?;
		Ok( answer( &meta , doc ) )
	}

	/// Adds a change of a doc to the action.
	fn record(
		&mut self ,
		collection: &Collection ,
		doc: Uuid ,
		old: Option<&Meta> ,
		meta: &Meta ,
		( kept , is_same ): KeptNote ,
	) -> Result<()> {
		let part = Part {
			collection: collection.id ,
			subject: Subject::Doc( doc ) ,
			revision: meta.revision ,
			action: meta.action ,
			at: self.now ,
			delete_at: ( old.and_then( |old| old.delete_at ) , meta.delete_at ) ,
			before: old.map( |old| actions::Before {
				changed_at: old.changed_at ,
				is_deleted: old.gone.is_some_and( |gone| gone.by.is_some() ) ,
				ended_at: old.gone.filter( |gone| gone.by.is_none() ).map( |gone| gone.at ) ,
				by: Some( old.by ) ,
				list: old.list.map( |under| under.list ) ,
			}) ,
			is_same: is_same && old.is_some_and( |old| old.delete_at == meta.delete_at ) ,
			is_back: false ,
			size: 0 ,
			list: meta.list.map( |under| under.list ) ,
			is_lambdas: collection.is_written() ,
		};
		self.is_written |= collection.is_written();
		// Deleting always works, also when the disk is full.
		if meta.gone.is_none()
			&& let actions::Kept::Open( note ) = &kept
		{
			self.take_room( note.len() as u64 )?;
		}
		match &mut self.recorder {
			Some( recorder ) => recorder.add( self.tx , part , &kept ) ,
			None => Ok( () ) ,
		}
	}

	/// No query finds a deleted doc.
	pub fn leave_index( &mut self , collection: &Collection , doc: Uuid ) -> Result<()> {
		self.tx.delete( DOC_INDEX , &doc_place( collection.id , doc ) )?;
		self.indexed.push( ( collection.stamp , doc , None ) );
		Ok( () )
	}

	/// Gives the last change of a doc a number, so that every device hears of it.
	pub fn number( &self , collection: Uuid , doc: Uuid , meta: &mut Meta ) -> Result<()> {
		check_held( self.tx , meta )?;
		if meta.change > 0 {
			let ( bucket , place ) = feed_place( collection , meta );
			self.tx.delete( bucket , &place )?;
		}
		meta.change = Collection::next_change( self.tx , collection , meta.sealed.is_some() )?;
		// What a lambda changes belongs to the action of whoever called it.
		let action = self.recorder.as_ref().map( Recorder::group );
		meta.numbered_by = action.filter( |action| *action != meta.action );
		meta.is_of_files = false;
		let ( bucket , place ) = feed_place( collection , meta );
		self.tx.put( bucket , &place , &doc )
	}

	/// Moves a doc from the list it was under, and tells whoever cannot read it any more.
	pub fn leave_list(
		&self ,
		collection: Uuid ,
		doc: Uuid ,
		old: &Meta ,
		new: &mut Meta ,
	) -> Result<()> {
		let ( was , now ) = ( old.list.map( |one| one.list ) , new.list.map( |one| one.list ) );
		if was == now {
			return Ok( () );
		}
		let ( bucket , place ) = feed_place( collection , old );
		self.tx.delete( bucket , &place )?;
		new.change = 0;
		let mut could = match was {
			Some( list ) => lists::accounts_in( self.tx , list )? ,
			None => BTreeSet::from( [ self.sight.front( old.owner )? ] ) ,
		};
		// Whoever has a link looks at it too.
		if let Some( list ) = was {
			could.extend( links::views_of( self.tx , list )? );
		}
		for account in could {
			if !knows( &Sight::new( self.tx , account ) , new )? {
				lists::lose_doc( self.tx , account , collection , doc , self.now )?;
			}
		}
		Ok( () )
	}

	/// Writes a doc, and keeps the state from before.
	pub fn save_doc(
		&mut self ,
		collection: &Collection ,
		doc: Uuid ,
		old: Option<&Meta> ,
		meta: &mut Meta ,
		body: &[ u8 ] ,
		kept: Option<KeptNote> ,
	) -> Result<()> {
		// The owner can have changed its settings or removed it while this call waited.
		if !self.instance.collections.is_current( collection ) {
			return Err( Failure::too_busy( AFTER_SETTINGS ).into() );
		}
		// Whatever way a change came here, a person or a mirror makes none of these.
		if collection.is_written() && ![ collection.id , Uuid( [ 0; 16 ] ) ].contains( &self.account ) {
			return Err( Failure::only_lambdas( &collection.name ).into() );
		}
		// Whoever has it can delete it and bring it back, and nothing else.
		if !self.is_mirror && meta.gone.is_none() && old.is_some_and( |old| old.gone.is_none() ) {
			mirrored::check_open( self.tx , doc )?;
		}
		// Whoever stands for the owner signed it with their own key. So it is theirs from then on, and
		// the one before is kept for when the merge is taken apart.
		if meta.sealed.is_some()
			&& meta.list.is_none()
			&& meta.owner != self.account
			&& self.sight.is_own( meta.owner )?
		{
			meta.side.get_or_insert( meta.owner );
			meta.owner = self.account;
		}
		if old.is_none() {
			// Changes are always saved, also when a person has no room left.
			let more = body.len() as u64;
			if collection.is_written() {
				self.docs.people.take_storage_in( self.tx , collection , more )?;
			} else {
				self.docs.people.take_storage( self.tx , self.account , more )?;
			}
		}
		if let Some( old ) = old {
			self.leave_list( collection.id , doc , old , meta )?;
			if self.keeps_old {
				self.keep_old( collection , doc , old , meta )?;
			}
			if meta.is_gone_for_good() {
				self.remove_files( collection.id , doc , old )?;
				meta.has_new_files = false;
			}
		}
		list_due( self.tx , collection.id , doc , old , Some( meta ) )?;
		self.number( collection.id , doc , meta )?;
		let place = doc_place( collection.id , doc );
		self.tx.put_body( &place , body )?;
		self.tx.put( DOC_META , &place , meta )?;
		// Nothing of a doc that is gone for good can come back.
		if meta.is_gone_for_good() {
			return actions::forget( self.tx , collection.id , Some( doc ) );
		}
		match kept {
			Some( kept ) => self.record( collection , doc , old , meta , kept ) ,
			None => actions::skip( self.tx , collection.id ) ,
		}
	}
}
