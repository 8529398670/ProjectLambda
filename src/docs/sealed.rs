//! Docs that the host cannot open. It gets each new state sealed and signed by the shell
//! that the page runs in, checks what it can, and gives it back as it came.

use std::sync::Arc;

use anyhow::{ Context as _ , Result };
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use jiff::Timestamp;
use serde::{ Deserialize , Serialize };

use super::adding::{ self , Adder };
use super::escrow::{ self , Escrow };
use super::fields::What;
use super::opened::{ ByKey , NewKey };
use super::permits::{ Permits , hold };
use super::read::{ STEP , describe , say_closed , size_of };
use super::reader::Reader;
use super::trash::{ describe_gone , read_delete_at };
use super::write::{ KeptNote , Noted , Writer , answer };
use super::{
	Clock , Docs , Meta , check_id , check_right , collection , doc_place , id_place , is_there , knows ,
	no_doc , read_data ,
};
use crate::actions::{ self , How , Note , Numbered , SealedNote };
use crate::collections::{ Collection , Encryption , SavedMode };
use crate::encryption::{
	BODY_GROWS , DocChange , DocKey , DocNote , FilesKey , SignKey , SignedMode , Statement , Uuid ,
	WRAPPED_KEY_SIZE , count_files_keys , seal_body , seal_note , unwrap_files_keys , wrap_files_keys ,
};
use crate::json::{ Json , Object , write_object };
use crate::keys::Ending;
use crate::lambdas::Keyed;
use crate::lists::text::Can;
use crate::lists::{ self , Position , Sight , Under };
use crate::owner::AccountKeys;
use crate::people::Instance;
use crate::room::Held;
use crate::store::{ Bucket , DOC_CHANGES , DOC_IDS , DOC_META , LIST_CHANGES , LOST , Tx , WriteTx };
use crate::wire::{ Access , Call , Failure , Input , Kind , Limits };

/// What the host has of an end-to-end doc besides its sealed body. Any device checks the
/// signature again.
#[ derive( Clone , Debug , Serialize , Deserialize ) ]
pub( super ) struct Sealed {
	/// Which key of the account the doc's key is wrapped for. It signed the doc too, unless
	/// a lambda did.
	pub key_number: u64 ,
	/// In Base64url.
	pub signature: String ,
	/// The permit of the call that changed it, if that was a lambda. The lambda's key signed
	/// the doc then.
	pub permit: Option<Uuid> ,
	/// The public key of a lambda that changed it without one, in Base64url. Devices take that
	/// only where the owner picked that the host can open the docs of everybody who has it.
	#[ serde( default , skip_serializing_if = "Option::is_none" ) ]
	pub lambda: Option<String> ,
	/// The API key that changed it, or what was signed for a lambda that made it. What its account
	/// signed for that says what it is signed with.
	#[ serde( default , skip_serializing_if = "Option::is_none" ) ]
	pub right: Option<Uuid> ,
	/// Only for a doc that an API key deleted: the account signed it too when the key was stopped.
	#[ serde( default , skip_serializing_if = "Option::is_none" ) ]
	pub confirmed: Option<Confirmed> ,
}

/// The signature of an account under what one of its API keys did.
#[ derive( Clone , Debug , Serialize , Deserialize ) ]
pub( super ) struct Confirmed {
	pub key_number: u64 ,
	/// In Base64url.
	pub signature: String ,
}

/// How long an object with nothing in it is.
const EMPTY: usize = 2;

/// The new state of a doc, as `docs.put` has it. All that can be checked without the
/// database is checked.
pub( super ) struct Put {
	collection: Arc<Collection> ,
	doc: Uuid ,
	id: String ,
	revision: u64 ,
	deleted: bool ,
	/// Whether the doc is in the trash and comes back.
	restore: bool ,
	/// Whether the host can read the doc until now.
	closes: bool ,
	delete_at: Option<Option<Timestamp>> ,
	key: String ,
	/// The keys of its older files, if it has some, and how many. The device wraps them with each
	/// new key of the doc.
	files_keys: Option<String> ,
	older: u64 ,
	sealed: Sealed ,
	/// What the signature says of the list that the doc is under now.
	list: Option<Under> ,
	body: Vec<u8> ,
	/// How it is taken back, and whether nothing became different. Docs that nobody keeps have
	/// none.
	note: Option<KeptNote> ,
	/// How many changes of the doc this one takes back, if it is a part of that.
	pub parts: Option<u64> ,
}

/// How much longer a note can be than the largest doc has. It has what was there before and what
/// is there now.
const NOTE_TAKES: u64 = 3;

/// What is signed for a new state of a doc.
pub( super ) fn state_of( change: &DocChange , list: Option<Under> ) -> Statement {
	match list {
		Some( under ) => Statement::doc_shared( change , under.into() ) ,
		None => Statement::doc_change( change ) ,
	}
}

/// What is signed for the note about a change.
pub( super ) fn note_of( note: &DocNote , list: Option<Under> ) -> Statement {
	match list {
		Some( under ) => Statement::doc_shared_undo( note , under.list , under.number ) ,
		None => Statement::doc_undo( note ) ,
	}
}

/// Reads which list a doc is saved under, if it is under one.
fn read_under( input: &Input ) -> Result<Option<Under> , Failure> {
	if input.value( "list" ).is_none() {
		return Ok( None );
	}
	let wrong = |_| Failure::bad_input( "list" , "list must be a UUID in lowercase." );
	Ok( Some( Under {
		list: input.text( "list" )?.parse().map_err( wrong )? ,
		number: read_number( input , "list_number" )? ,
		secret: read_number( input , "secret_number" )? ,
	}))
}

/// Reads the note of a change, and checks who signed it.
fn read_note(
	input: &Input ,
	keys: &AccountKeys ,
	( change , list ): ( &DocChange , Option<Under> ) ,
	most: u64 ,
) -> Result<KeptNote , Failure> {
	let ( note , signature ) = ( read_bytes( input , "note" )? , read_bytes( input , "note_signature" )? );
	if note.len() < BODY_GROWS {
		return Err( Failure::bad_input( "note" , "This is not a sealed note." ) );
	}
	if note.len() as u64 > most {
		return Err( Failure::too_big( most , note.len() as u64 ) );
	}
	let about = DocNote {
		instance: change.instance ,
		collection: change.collection ,
		doc: change.doc ,
		account: change.account ,
		revision: change.revision ,
		action: change.action ,
		key_number: change.key_number ,
		note: &note ,
	};
	keys.sign.check( &note_of( &about , list ) , &signature ).map_err( |_| Failure::bad_signature() )?;
	let kept = SealedNote {
		key: URL_SAFE_NO_PAD.encode( change.key ) ,
		key_number: change.key_number ,
		note: URL_SAFE_NO_PAD.encode( note ) ,
		signature: URL_SAFE_NO_PAD.encode( signature ) ,
		permit: None ,
		lambda: None ,
		right: None ,
		list: list.map( |under| ( under , change.account ) ) ,
		signed_in: None ,
	};
	Ok( ( actions::Kept::Sealed( kept ) , input.flag( "same" )? ) )
}

impl Put {
	pub fn doc( &self ) -> Uuid {
		self.doc
	}

	/// Reads an entry of a batch. `keys` are the newest ones of the account.
	pub fn read(
		call: &Call ,
		instance: &Instance ,
		limits: &Limits ,
		keys: Option<&AccountKeys> ,
		input: &Input ,
	) -> Result<Self , Failure> {
		if call.caller.kind() != Kind::Page {
			return Err( Failure::not_allowed( "Only the shell can do that." ) );
		}
		let reach = call.reach()?;
		let collection = collection( reach , instance , input , Access::Write )?;
		let id = check_id( "id" , input.text( "id" )? )?;
		let doc = input.text( "uuid" )?.parse();
		let doc =
			doc.map_err( |_| Failure::bad_input( "uuid" , "uuid must be a UUID in lowercase." ) )?;
		let ( number , bytes ) = ( |name| read_number( input , name ) , |name| read_bytes( input , name ) );
		let ( revision , key_number ) = ( number( "revision" )? , number( "key_number" )? );
		let ( key , body , signature ) = ( bytes( "key" )? , bytes( "body" )? , bytes( "signature" )? );
		if key.len() != WRAPPED_KEY_SIZE {
			return Err( Failure::bad_input( "key" , "This is not the key of a doc." ) );
		}
		let files_keys = input.value( "files_keys" ).map( |_| bytes( "files_keys" ) ).transpose()?;
		let older = files_keys.as_ref().map_or( Some( 0 ) , |keys| count_files_keys( keys.len() ) );
		let wrong = || Failure::bad_input( "files_keys" , "These are not the keys of files." );
		let older = older.ok_or_else( wrong )?;
		let Some( size ) = body.len().checked_sub( BODY_GROWS ) else {
			return Err( Failure::bad_input( "body" , "This is not a sealed doc." ) );
		};
		if size as u64 > limits.doc {
			return Err( Failure::too_big( limits.doc , size as u64 ) );
		}
		let ( deleted , restore ) = ( input.flag( "deleted" )? , input.flag( "restore" )? );
		if deleted && size > EMPTY {
			return Err( Failure::bad_input( "body" , "A deleted doc has nothing in it." ) );
		}

		let keys = keys.ok_or_else( Failure::bad_signature )?;
		if keys.number != key_number {
			return Err( Failure::other_account_key( keys.number ) );
		}
		let change = DocChange {
			instance: instance.id ,
			collection: collection.id ,
			doc ,
			account: reach.account ,
			revision ,
			deleted ,
			action: call.action_id ,
			key_number ,
			key: &key ,
			body: &body ,
			files_keys: files_keys.as_deref().unwrap_or_default() ,
			id ,
		};
		let list = read_under( input )?;
		keys.sign
			.check( &state_of( &change , list ) , &signature )
			.map_err( |_| Failure::bad_signature() )?;
		let most = NOTE_TAKES * limits.doc;
		let note = if collection.keep.is_throwaway {
			None
		} else {
			Some( read_note( input , keys , ( &change , list ) , most )? )
		};
		Ok( Self {
			collection ,
			doc ,
			id: id.to_owned() ,
			revision ,
			deleted ,
			restore ,
			closes: input.flag( "closes" )? ,
			delete_at: read_delete_at( input )? ,
			key: URL_SAFE_NO_PAD.encode( key ) ,
			files_keys: files_keys.map( |keys| URL_SAFE_NO_PAD.encode( keys ) ) ,
			older ,
			sealed: Sealed {
				key_number ,
				signature: URL_SAFE_NO_PAD.encode( signature ) ,
				permit: None ,
				lambda: None ,
				right: None ,
				confirmed: None ,
			} ,
			list ,
			body ,
			note ,
			parts: input.optional_number( "parts" )? ,
		})
	}
}

impl Writer<'_> {
	/// Saves what `docs.put` has.
	pub( super ) fn put_sealed( &mut self , put: Put ) -> Result<Json> {
		let Put { collection , doc , id , revision , deleted , restore , .. } = put;
		let found = self.look_up( &collection , &id )?;
		let found = found.filter( |( _ , meta )| !meta.is_gone_for_good() );
		let old = if let Some( ( saved , meta ) ) = found {
			if revision == 1 {
				return Err( Failure::id_taken().into() );
			}
			let fits = if restore { meta.gone.is_some() } else { is_there( &collection , &meta ) };
			if !fits || !knows( &self.sight , &meta )? {
				return Err( no_doc().into() );
			}
			// Someone who can only add saves all of it too, and each device looks at what is new.
			let is_ending = put.delete_at.is_some_and( |at| at != meta.delete_at );
			let is_more = deleted || restore || is_ending;
			check_right( &self.sight , &meta , if is_more { Can::Change } else { Can::Add } )?;
			let is_right = if put.closes {
				// It takes away what was there before, so it is for whoever manages the doc.
				if meta.sealed.is_none() && !self.may_share( &meta )? {
					return Err( Failure::not_allowed(
						"Only somebody who manages the doc can close it." ,
					)
					.into() );
				}
				meta.sealed.is_none() && self.is_closed( &collection ) && !deleted
			} else {
				meta.sealed.is_some()
			};
			if !is_right || saved != doc {
				let message = "This is not the end-to-end doc with that ID.";
				return Err( Failure::bad_input( "uuid" , message ).into() );
			}
			if meta.revision + 1 != revision {
				return Err( Failure::changed( Some( meta.revision ) ).into() );
			}
			if meta.older_files_keys()? + u64::from( meta.has_new_files ) != put.older {
				// The device does not know yet of the newest files, so it has to look again.
				return Err( Failure::changed( Some( meta.revision ) ).into() );
			}
			Some( meta )
		} else {
			if restore {
				return Err( no_doc().into() );
			}
			if revision != 1 {
				return Err( Failure::changed( None ).into() );
			}
			self.check_add( &collection )?;
			if deleted {
				let message = "A doc that is not there cannot be deleted.";
				return Err( Failure::bad_input( "deleted" , message ).into() );
			}
			if self.tx.get::<Meta>( DOC_META , &doc_place( collection.id , doc ) )?.is_some() {
				let message = "There is already a doc with this UUID.";
				return Err( Failure::bad_input( "uuid" , message ).into() );
			}
			self.tx.put( DOC_IDS , &id_place( self.instance , collection.id , &id ) , &doc )?;
			None
		};
		self.check_list( old.as_ref() , put.list , true )?;
		// Deleting always works, also when the disk is full.
		if !deleted {
			self.take_room( ( put.body.len() - BODY_GROWS ) as u64 )?;
		}
		let mut meta = match &old {
			Some( old ) => self.next_meta( &collection , old , deleted ) ,
			None => self.new_meta( id , Encryption::EndToEnd ) ,
		};
		( meta.files_keys , meta.has_new_files ) = ( put.files_keys , false );
		meta.mode = Encryption::EndToEnd;
		meta.delete_at = put.delete_at.unwrap_or( meta.delete_at );
		( meta.key , meta.sealed , meta.list ) = ( put.key , Some( put.sealed ) , put.list );
		if let Some( ( actions::Kept::Sealed( note ) , _ ) ) = put.note.as_ref().filter( |_| !deleted ) {
			self.take_room( note.note.len() as u64 )?;
		}
		if put.closes {
			// Nothing stays that the host could still open.
			self.leave_index( &collection , doc )?;
			super::copies::remove_all( self.tx , &doc_place( collection.id , doc ) )?;
			actions::forget( self.tx , collection.id , Some( doc ) )?;
			self.keeps_old = false;
		}
		let saved = self.save_doc( &collection , doc , old.as_ref() , &mut meta , &put.body , put.note );
		self.keeps_old = true;
		saved?;
		Ok( Json::object( [
			( "id" , meta.id.into() ) ,
			( "uuid" , doc.into() ) ,
			( "revision" , revision.into() ) ,
			( "created_at" , meta.created_at.into() ) ,
			( "changed_at" , meta.changed_at.into() ) ,
		]))
	}
}

/// Gives a doc a new key, as every device does with a change, so that what a stopped API key opened
/// before opens nothing that comes later.
fn renew(
	by_key: &ByKey ,
	collection: Uuid ,
	( doc , old ): ( Uuid , &DocKey ) ,
	meta: &mut Meta ,
) -> Result<NewKey> {
	let made = by_key.make( collection , doc , meta.list.map( |under| under.list ) )?;
	let new = made.ok_or_else( Failure::end_to_end )?;
	let mut files = match &meta.files_keys {
		Some( wrapped ) => unwrap_files_keys( old , doc , &URL_SAFE_NO_PAD.decode( wrapped )? )
			.map_err( |_| Failure::no_key( &meta.id ) )? ,
		None => Vec::new() ,
	};
	if meta.has_new_files {
		files.push( FilesKey::of( old ) );
	}
	meta.has_new_files = false;
	meta.files_keys = ( !files.is_empty() )
		.then( || URL_SAFE_NO_PAD.encode( wrap_files_keys( &new.key , doc , &files ) ) );
	meta.key = URL_SAFE_NO_PAD.encode( &new.wrapped );
	if let Some( under ) = &mut meta.list {
		under.secret = new.number;
	}
	Ok( new )
}

/// Who signs what a lambda changes.
enum Hand<'a> {
	/// The lambda of the permit that an account signed for this call.
	Keyed( &'a Keyed ) ,
	/// The lambda itself, for docs that the host can open.
	Own( Box<SignKey> ) ,
	/// The API key of the request.
	Right( &'a ByKey<'a> ) ,
	/// A lambda that can open nothing, for a new doc.
	Adds( &'a Adder ) ,
}

impl Hand<'_> {
	fn sign( &self , statement: &Statement ) -> String {
		match self {
			Self::Keyed( keyed ) => keyed.sign( statement ) ,
			Self::Own( signer ) => escrow::sign( signer , statement ) ,
			Self::Right( by_key ) => escrow::sign( by_key.signer() , statement ) ,
			Self::Adds( adder ) => adder.sign( statement ) ,
		}
	}

	fn permit( &self ) -> Option<Uuid> {
		if let Self::Keyed( keyed ) = self { Some( keyed.id ) } else { None }
	}

	fn lambda( &self ) -> Option<String> {
		let Self::Own( signer ) = self else { return None };
		Some( URL_SAFE_NO_PAD.encode( signer.public().as_bytes() ) )
	}

	fn right( &self ) -> Option<Uuid> {
		match self {
			Self::Right( by_key ) => Some( by_key.id() ) ,
			Self::Adds( adder ) => Some( adder.id() ) ,
			_ => None ,
		}
	}

	fn hold( &self , tx: &WriteTx ) -> Result<()> {
		if let Self::Keyed( keyed ) = self { hold( tx , keyed ) } else { Ok( () ) }
	}
}

impl Writer<'_> {
	/// Whether new docs of a collection are end-to-end for whoever makes the changes.
	pub( super ) fn is_closed( &self , collection: &Collection ) -> bool {
		!collection.is_written()
			&& ( collection.encryption == Encryption::EndToEnd
				|| self.instance.follows().closes( self.account ) )
	}

	/// Checks that a doc can be under this list after a change. Only who manages it puts it under
	/// another one, and only where they may add something.
	pub( super ) fn check_list(
		&self ,
		old: Option<&Meta> ,
		new: Option<Under> ,
		is_sealed: bool ,
	) -> Result<()> {
		let was = old.and_then( |old| old.list );
		let is_same = was.map( |was| was.list ) == new.map( |new| new.list );
		if let Some( old ) = old
			&& !is_same && !self.may_share( old )?
		{
			return Err( Failure::not_allowed( "You cannot change who sees this doc." ).into() );
		}
		let Some( new ) = new else {
			if was.is_some() {
				let message = "A doc that was shared stays under a list.";
				return Err( Failure::bad_input( "list" , message ).into() );
			}
			return Ok( () );
		};
		let ( head , list ) =
			lists::find( self.tx , new.list )?.ok_or_else( Failure::sharing_changed )?;
		if head.gone.is_some() || is_sealed && head.is_hosts {
			return Err( Failure::bad_list( "No doc can go under this list." ).into() );
		}
		if new.number != list.number || is_sealed && new.secret != list.secret.number {
			return Err( Failure::sharing_changed().into() );
		}
		if old.is_none() || !is_same {
			let own = self.sight.in_list( new.list )?.ok_or_else( Failure::sharing_changed )?;
			if own.can < Can::Add {
				return Err( Failure::read_only().into() );
			}
		}
		Ok( () )
	}

	/// Makes an end-to-end doc for the lambda of a keyed call.
	pub( super ) fn make_keyed(
		&mut self ,
		collection: &Collection ,
		id: Option<String> ,
		what: What ,
		delete_at: Option<Option<Timestamp>> ,
	) -> Result<Object> {
		let id = id.unwrap_or_else( || Uuid::random().to_string() );
		let made = self.keyed.and_then( |keyed| keyed.make( collection.id , &id ) );
		let ( doc , key , wrapped ) = if let Some( made ) = made {
			made
		} else {
			let doc = Uuid::random();
			let made = match &self.escrow {
				Some( escrow )
					if escrow.signs_by_key( ( self.account , collection.id ) , None )?.is_some() =>
				{
					// It gets another one when it is signed.
					Some( ( DocKey::random() , Vec::new() , 0 ) )
				}
				Some( escrow ) => escrow.make( self.account , collection.id , doc )? ,
				None => None ,
			};
			let ( key , wrapped , _ ) = made.ok_or_else( || match self.keyed {
				Some( _ ) => {
					Failure::not_allowed( "This lambda was not allowed to add docs there." )
				}
				None => Failure::end_to_end() ,
			})?;
			( doc , key , wrapped )
		};
		let ( data , _ ) = self.body( what , Object::new() )?;
		let noted = self.noted( collection , How::Made , &Object::new() , &data );
		let mut meta = self.new_meta( id , Encryption::EndToEnd );
		meta.key = URL_SAFE_NO_PAD.encode( &wrapped );
		meta.delete_at = delete_at.flatten();
		self.tx.put( DOC_IDS , &id_place( self.instance , collection.id , &meta.id ) , &doc )?;
		self.save_keyed( collection , ( doc , &key ) , None , meta , &data , noted )
	}

	/// The key of an end-to-end doc, if the lambda of a keyed call may change it.
	pub( super ) fn key_to_change(
		&self ,
		collection: Uuid ,
		doc: Uuid ,
		meta: &Meta ,
	) -> Result<DocKey> {
		let given = self.keyed.and_then( |keyed| Some( ( keyed , keyed.key( collection , doc )? ) ) );
		let Some( ( keyed , key ) ) = given else {
			let missing = || match self.keyed {
				Some( _ ) => Failure::no_key( &meta.id ) ,
				None => Failure::end_to_end() ,
			};
			let found = match &self.escrow {
				Some( escrow ) => escrow.key_to_change( collection , doc , meta )? ,
				None => None ,
			};
			return Ok( found.ok_or_else( missing )? );
		};
		if !keyed.may_change( collection , doc , &meta.id ) {
			let message = "This lambda was not allowed to change that doc.";
			return Err( Failure::not_allowed( message ).into() );
		}
		Ok( key )
	}

	/// The key of an end-to-end doc that the host can open by itself.
	pub( super ) fn host_key(
		&self ,
		collection: Uuid ,
		doc: Uuid ,
		meta: &Meta ,
	) -> Result<Option<DocKey>> {
		self.escrow.as_ref().map_or( Ok( None ) , |escrow| escrow.key( collection , doc , meta ) )
	}

	/// Who signs a change of a lambda: the one of the permit, or else the lambda itself.
	fn hand<'b>(
		keyed: Option<&'b Keyed> ,
		escrow: Option<&'b Escrow> ,
		account: Uuid ,
		( collection , doc ): ( Uuid , Uuid ) ,
		old: Option<&Meta> ,
	) -> Result<Hand<'b>> {
		if let Some( keyed ) = keyed.filter( |keyed| keyed.key( collection , doc ).is_some() ) {
			return Ok( Hand::Keyed( keyed ) );
		}
		let escrow = escrow.ok_or_else( Failure::end_to_end )?;
		let old = old.map( |old| ( doc , old ) );
		if let Some( by_key ) = escrow.signs_by_key( ( account , collection ) , old )? {
			return Ok( Hand::Right( by_key ) );
		}
		Ok( Hand::Own( Box::new( escrow.signer() ) ) )
	}

	/// Opens an end-to-end doc that the lambda of a keyed call is about to change.
	pub( super ) fn open_keyed(
		&self ,
		collection: &Collection ,
		doc: Uuid ,
		meta: &Meta ,
	) -> Result<( DocKey , ( Object , Held ) )> {
		let body = self.tx.body( &doc_place( collection.id , doc ) )?;
		let body = body.context( "a doc has no body" )?;
		// Also when it is to be deleted. The key can be from before another device gave the doc
		// a new one, and then no device would take what is signed here.
		let data = self.open_state( collection , doc , meta , &body )?;
		Ok( ( self.key_to_change( collection.id , doc , meta )? , data ) )
	}

	/// Seals and signs a doc as the lambda of a keyed call, and saves it.
	pub( super ) fn save_keyed(
		&mut self ,
		collection: &Collection ,
		( doc , key ): ( Uuid , &DocKey ) ,
		old: Option<&Meta> ,
		mut meta: Meta ,
		data: &Object ,
		noted: Option<Noted> ,
	) -> Result<Object> {
		let escrow = self.escrow.clone();
		let is_closed = adding::is_closed( self.instance , self.account , collection );
		let adder = self
			.adder
			.clone()
			.filter( |adder| old.is_none() && is_closed && adder.may_add( collection.id ) );
		let hand = match &adder {
			Some( adder ) => Hand::Adds( adder ) ,
			None => Self::hand(
				self.keyed ,
				escrow.as_deref() ,
				self.account ,
				( collection.id , doc ) ,
				old ,
			)? ,
		};
		// It leaves the key of a doc as it is, also when its list has a newer secret.
		if let Some( under ) = &mut meta.list {
			let list = self.sight.list( under.list )?.context( "a doc is under no list" )?;
			under.number = list.number;
		}
		let new = match &hand {
			Hand::Right( by_key ) => Some( renew( by_key , collection.id , ( doc , key ) , &mut meta )? ) ,
			_ => None ,
		};
		let key = new.as_ref().map_or( key , |new| &new.key );
		// Without a permit it says nothing under a list, because no key of the account is in use.
		let key_number = match ( &meta.sealed , &hand ) {
			( _ , Hand::Adds( adder ) ) => adder.keys.number ,
			( _ , Hand::Keyed( keyed ) ) if meta.list.is_some() => keyed.key_number ,
			( _ , Hand::Right( _ ) ) if meta.list.is_none() => {
				new.as_ref().map_or( 0 , |new| new.number )
			}
			( Some( sealed ) , _ ) => sealed.key_number ,
			( None , Hand::Right( _ ) ) => return Err( Failure::end_to_end().into() ) ,
			( None , Hand::Keyed( keyed ) ) => keyed.key_number ,
			( None , Hand::Own( _ ) ) => self
				.escrow
				.as_ref()
				.map_or( Ok( None ) , |escrow| escrow.number_of( self.account ) )?
				.ok_or_else( Failure::end_to_end )? ,
		};
		let body = seal_body( key , doc , meta.revision , write_object( data ).as_bytes() );
		let change = DocChange {
			instance: self.instance.id ,
			collection: collection.id ,
			doc ,
			account: self.account ,
			revision: meta.revision ,
			deleted: meta.gone.is_some() ,
			action: meta.action ,
			key_number ,
			key: &URL_SAFE_NO_PAD.decode( &meta.key )? ,
			body: &body ,
			files_keys: &URL_SAFE_NO_PAD
				.decode( meta.files_keys.as_deref().unwrap_or_default() )? ,
			id: &meta.id ,
		};
		let signature = hand.sign( &state_of( &change , meta.list ) );
		// First, so that the permit stays if the state before has it too.
		hand.hold( self.tx )?;
		let ( permit , lambda , right ) = ( hand.permit() , hand.lambda() , hand.right() );
		meta.sealed = Some( Sealed {
			key_number ,
			signature ,
			permit ,
			lambda: lambda.clone() ,
			right ,
			confirmed: None ,
		});
		let kept = noted.map( |Noted { name , changes }| {
			let is_same = changes.is_empty();
			let label = self.recorder.as_ref().and_then( |recorder| recorder.label() );
			let note = Note { label: label.map( str::to_owned ) , name , changes }.write();
			let note = seal_note( key , doc , meta.revision , meta.action , note.as_bytes() );
			let about = DocNote {
				instance: self.instance.id ,
				collection: collection.id ,
				doc ,
				account: self.account ,
				revision: meta.revision ,
				action: meta.action ,
				key_number ,
				note: &note ,
			};
			let signature = hand.sign( &note_of( &about , meta.list ) );
			let kept = SealedNote {
				key: meta.key.clone() ,
				key_number ,
				note: URL_SAFE_NO_PAD.encode( note ) ,
				signature ,
				permit ,
				lambda ,
				right ,
				list: meta.list.map( |under| ( under , self.account ) ) ,
				signed_in: None ,
			};
			( actions::Kept::Sealed( kept ) , is_same )
		});
		if kept.is_some() && !meta.is_gone_for_good() {
			hand.hold( self.tx )?;
		}
		self.save_doc( collection , doc , old , &mut meta , &body , kept )?;
		Ok( answer( &meta , doc ) )
	}
}

impl Docs {
	/// Gives the docs of a collection that changed since a browser asked last, in the order of
	/// their last changes, deleted ones too, and what the account cannot read any more. The shell
	/// keeps a copy with it. Everything under a list that the account came to since comes last.
	pub( super ) fn changes( &self , call: &Call , input: &Input ) -> Result<Json> {
		let reach = call.reach()?;
		let instance = self.instance( reach )?;
		let collection = collection( reach , &instance , input , Access::Read )?;
		let given = input.optional_text( "after" )?.unwrap_or_default();
		instance.database.view( |tx| {
			let found = self.changes_after( call , &instance , tx , &collection , given , None )?;
			let parts = [
				( "items" , Json::List( found.items ) ) ,
				( "lost" , Json::List( found.lost ) ) ,
				( "lists" , Json::List( found.lists ) ) ,
				( "next" , found.next.into() ) ,
				( "more" , ( !found.is_all ).into() ) ,
			];
			let anew = found.is_ahead.then( || ( "anew" , true.into() ) );
			let more = say_closed( found.closed ).into_iter().chain( found.permits.field( tx )? );
			Ok( Json::object( parts.into_iter().chain( anew ).chain( more ) ) )
		})
	}

	/// The same for a call and a collection that are known. With a number for `brief` the docs are
	/// only named, and at most that many.
	pub( super ) fn changes_after(
		&self ,
		call: &Call ,
		instance: &Instance ,
		tx: &Tx ,
		collection: &Collection ,
		given: &str ,
		brief: Option<usize> ,
	) -> Result<Found> {
		let reach = call.reach()?;
		let ( id , key ) = ( collection.id , &instance.keys.records );
		let known = Position::read( key , id , reach.account , Some( given ) )?;
		let newest = Collection::state( tx , id )?.newest_change;
		// The host was put back to an earlier time, so the browser cannot go on from there.
		// It hears of what came with a merge, or went when that was taken apart, as if it was new here.
		let since = lists::since( tx , reach.account )?;
		let is_ahead = known.change > newest || known.joined < since && !given.is_empty();
		let start = Position { joined: since , ..Position::default() };
		let mut at = if is_ahead || given.is_empty() { start } else { known };
		let mut lists = Vec::new();
		for ( joined , list ) in lists::of_account( tx , reach.account )? {
			let prefix = [ list.as_bytes() , id.as_bytes() ].concat();
			if !tx.places( LIST_CHANGES , &prefix , None , 1 )?.is_empty() {
				lists.push( ( joined , list , prefix ) );
			}
		}
		let mut part = Part {
			docs: self ,
			call ,
			tx ,
			instance ,
			collection ,
			brief ,
			named: Vec::new() ,
			sight: Sight::new( tx , reach.account ) ,
			clock: self.clock() ,
			items: Vec::new() ,
			lost: Vec::new() ,
			size: 0 ,
			closed: 0 ,
			permits: Permits::default() ,
		};
		let mut feeds = vec![ ( DOC_CHANGES , id.as_bytes().to_vec() ) ];
		for account in lists::with_behind( tx , reach.account )? {
			feeds.push( ( LOST , [ account.as_bytes() , id.as_bytes() ].concat() ) );
		}
		let is_known = |joined: &u64| *joined <= at.joined;
		feeds.extend(
			lists.iter()
				.filter( |( joined , .. )| is_known( joined ) )
				.map( |( .. , prefix )| ( LIST_CHANGES , prefix.clone() ) ) ,
		);
		let mut is_all = part.take( &feeds , &mut at.change , newest )?;
		for ( joined , _ , prefix ) in &lists {
			if !is_all {
				break;
			}
			if *joined <= at.joined {
				continue;
			}
			let feed = [ ( LIST_CHANGES , prefix.clone() ) ];
			is_all = part.take( &feed , &mut at.within , newest )?;
			if is_all {
				( at.joined , at.within ) = ( *joined , 0 );
			}
		}
		let heads = lists.iter().map( |( _ , list , _ )| {
			let found = lists::find( tx , *list )?.context( "a list is not there" )?.1;
			Ok( Json::object( [ ( "id" , ( *list ).into() ) , ( "number" , found.number.into() ) ] ) )
		});
		let heads = heads.collect::<Result<Vec<_>>>()?;
		// The same text says that nothing is new.
		let next = if at == known && !given.is_empty() {
			given.to_owned()
		} else {
			at.show( key , id , reach.account )
		};
		let Part { items , named , lost , permits , closed , .. } = part;
		Ok( Found { items , named , lost , permits , closed , lists: heads , next , is_all , is_ahead } )
	}
}

/// What changed after a position.
pub( super ) struct Found {
	pub items: Vec<Json> ,
	/// The docs in `items`, if they are only named.
	pub named: Vec<Uuid> ,
	pub lost: Vec<Json> ,
	pub lists: Vec<Json> ,
	pub permits: Permits ,
	pub closed: u64 ,
	pub next: String ,
	/// Whether that is all of it.
	pub is_all: bool ,
	/// Whether the position is one of a time that was taken back.
	pub is_ahead: bool ,
}

/// What one answer about changes has so far.
struct Part<'a> {
	docs: &'a Docs ,
	call: &'a Call ,
	tx: &'a Tx ,
	instance: &'a Instance ,
	collection: &'a Collection ,
	brief: Option<usize> ,
	named: Vec<Uuid> ,
	sight: Sight<'a> ,
	clock: Clock ,
	items: Vec<Json> ,
	lost: Vec<Json> ,
	size: u64 ,
	/// How many docs there are that an API key cannot open.
	closed: u64 ,
	permits: Permits ,
}

impl Part<'_> {
	/// Goes through some feeds together, in the order of the changes, from the one after `last` to
	/// `newest`. It says whether all of it had room, and `last` is how far it came.
	fn take( &mut self , feeds: &[ ( Bucket , Vec<u8> ) ] , last: &mut u64 , newest: u64 ) -> Result<bool> {
		loop {
			let ( mut found , mut until ) = ( Vec::new() , newest );
			for ( bucket , prefix ) in feeds {
				let after = [ &prefix[ .. ] , &last.to_be_bytes() ].concat();
				let some = self.tx.places( *bucket , prefix , Some( &after ) , STEP )?;
				let is_end = some.len() < STEP;
				for place in some {
					let number = u64::from_be_bytes( place[ prefix.len().. ].try_into()? );
					found.push( ( number , *bucket , place ) );
				}
				if !is_end {
					// What the others have after that comes with the next step.
					until = until.min( found[ found.len() - 1 ].0 );
				}
			}
			found.sort_unstable_by_key( |( number , .. )| *number );
			for ( number , bucket , place ) in found {
				if number > until {
					break;
				}
				if !self.add( number , bucket , &place )? {
					return Ok( false );
				}
				*last = number;
			}
			*last = until.max( *last );
			if until == newest {
				return Ok( true );
			}
		}
	}

	/// Whether somebody gets to what they lost in another way, or again.
	fn is_kept( &self , lost: &lists::Lost ) -> Result<bool> {
		if let Some( list ) = lost.list {
			let there = lists::of_account( self.tx , self.call.reach()?.account )?;
			return Ok( there.iter().any( |( _ , one )| *one == list ) );
		}
		let Some( doc ) = lost.doc else { return Ok( false ) };
		let meta: Option<Meta> = self.tx.get( DOC_META , &doc_place( self.collection.id , doc ) )?;
		Ok( meta.map( |meta| knows( &self.sight , &meta ) ).transpose()?.unwrap_or_default() )
	}

	/// Adds what one change was about. It says whether there was room for that.
	fn add( &mut self , number: u64 , bucket: Bucket , place: &[ u8 ] ) -> Result<bool> {
		if bucket == LOST {
			let lost: lists::Lost = self.tx.get( LOST , place )?.context( "it was just there" )?;
			if self.is_kept( &lost )? {
				return Ok( true );
			}
			let doc = lost.doc.map( |doc| ( "uuid" , doc.into() ) );
			let list = lost.list.map( |list| ( "list" , list.into() ) );
			self.lost.push( Json::object( doc.into_iter().chain( list ) ) );
			return Ok( true );
		}
		let ( tx , collection ) = ( self.tx , self.collection.id );
		let doc: Uuid = tx.get( bucket , place )?.context( "it was just there" )?;
		let place = doc_place( collection , doc );
		let meta: Meta = tx.get( DOC_META , &place )?.context( "a change has no doc" )?;
		if !knows( &self.sight , &meta )? {
			return Ok( true );
		}
		if !self.items.is_empty() && self.clock.is_over() {
			return Ok( false );
		}
		let hides = self.call.reach()?.visit.is_some();
		if let Some( most ) = self.brief {
			if self.items.len() >= most {
				return Ok( false );
			}
			let whose = [
				( "by" , Some( meta.by ).filter( |by| *by != collection ).into() ) ,
				( "action" , meta.numbered_by.unwrap_or( meta.action ).into() ) ,
			];
			let parts = [
				( "id" , meta.id.as_str().into() ) ,
				( "uuid" , doc.into() ) ,
				( "revision" , meta.revision.into() ) ,
				( "deleted" , meta.gone.is_some().into() ) ,
				( "files" , meta.is_of_files.into() ) ,
			];
			let whose = whose.into_iter().filter( |_| !hides );
			self.named.push( doc );
			self.items.push( Json::object( parts.into_iter().chain( whose ) ) );
			return Ok( true );
		}
		let is_key = self.call.caller.kind() == Kind::Key;
		let mut shown = describe( &self.sight , &meta , ( collection , doc ) , hides )?;
		shown.insert( "change".to_owned() , number.into() );
		shown.extend( describe_gone( &meta ) );
		if is_key && meta.gone.is_none() && meta.sealed.is_some() {
			let reader = Reader::new( tx , self.instance , self.collection , self.call )?;
			let body = tx.body( &place )?.context( "every doc has a body" )?;
			let Some( ( data , _held ) ) = reader.data_of( doc , &meta , &body )? else {
				self.closed += 1;
				return Ok( true );
			};
			shown.insert( "data".to_owned() , write_object( &data ).into() );
		} else if is_key {
			// It learns of one that is gone, and gets nothing sealed.
			if meta.gone.is_none() {
				let ( data , _held ) = read_data( tx , self.instance , collection , doc , &meta )?;
				shown.insert( "data".to_owned() , write_object( &data ).into() );
			}
		} else if let Some( sealed ) = &meta.sealed {
			let body = tx.body( &place )?.context( "every doc has a body" )?;
			shown.insert( "sealed".to_owned() , sealed.show( &meta , &body , hides ) );
		} else if meta.gone.is_none() {
			let ( data , _held ) = read_data( tx , self.instance , collection , doc , &meta )?;
			// As text, so that no JSON reader on the way loses digits.
			shown.insert( "data".to_owned() , write_object( &data ).into() );
		}
		let shown = Json::Object( shown );
		let own = size_of( &shown );
		self.size += own;
		// There is at least one, or the caller would not get on.
		if self.size > self.docs.settings.limits.call && !self.items.is_empty() {
			return Ok( false );
		}
		if !hides && !is_key {
			self.size += self.permits.add( tx , &meta )?;
		}
		self.call.hold( &shown , own )?;
		self.items.push( shown );
		Ok( true )
	}
}

/// The length of 32 bytes in Base64url.
const PROOF_LENGTH: usize = 43;

impl Docs {
	/// Saves what an account signed about who can read a collection.
	pub( super ) fn sign_mode( &self , call: &Call , input: &Input ) -> Result<Json> {
		let reach = call.reach()?;
		let instance = self.instance( reach )?;
		let collection = collection( reach , &instance , input , Access::Write )?;
		self.save_mode( &instance , collection.id , reach.account , Some( &reach.ending ) , input )
	}

	/// The same for an account and a collection that were found in another way.
	pub( crate ) fn save_mode(
		&self ,
		instance: &Instance ,
		collection: Uuid ,
		account: Uuid ,
		ending: Option<&Ending> ,
		input: &Input ,
	) -> Result<Json> {
		let ( encryption , signed ) = match input.text( "mode" )? {
			"host-readable" => ( Encryption::HostReadable , SignedMode::HostReadable ) ,
			"end-to-end" => ( Encryption::EndToEnd , SignedMode::EndToEnd ) ,
			_ => {
				let message = "mode must be host-readable or end-to-end.";
				return Err( Failure::bad_input( "mode" , message ).into() );
			}
		};
		let number = read_number( input , "number" )?;
		let key_number = read_number( input , "key_number" )?;
		let signature = read_bytes( input , "signature" )?;
		let keys = self.people.account_keys( account )?.ok_or_else( Failure::bad_signature )?;
		if keys.number != key_number {
			return Err( Failure::other_account_key( keys.number ).into() );
		}
		let statement = Statement::collection_mode( instance.id , collection , number , signed );
		keys.sign.check( &statement , &signature ).map_err( |_| Failure::bad_signature() )?;
		// Only a browser with the key of this collection can make or check it.
		let proof = URL_SAFE_NO_PAD.encode( read_bytes( input , "proof" )? );
		if proof.len() > PROOF_LENGTH {
			return Err( Failure::bad_input( "proof" , "proof must be 32 bytes." ).into() );
		}
		let signature = URL_SAFE_NO_PAD.encode( signature );
		let mode = SavedMode { number , encryption , key_number , signature , proof };
		// A device that was removed while its request waited changes nothing more.
		let mut going = None;
		let is_newest = instance.database.update( |tx| {
			if let Some( ending ) = ending {
				going = Some( ending.hold().ok_or_else( Failure::key_expired )? );
			}
			Collection::save_mode( tx , collection , account , mode )
		})?;
		drop( going );
		if !is_newest {
			return Err( Failure::changed( None ).into() );
		}
		Ok( Json::object( [] ) )
	}
}

impl Sealed {
	/// All that a device needs to check and open the doc.
	/// `hides` leaves out what says who signed it.
	pub fn show( &self , meta: &Meta , body: &[ u8 ] , hides: bool ) -> Json {
		let parts = [
			( "action" , meta.action.into() ) ,
			( "key" , meta.key.as_str().into() ) ,
			( "body" , URL_SAFE_NO_PAD.encode( body ).into() ) ,
		];
		let signed = [
			( "key_number" , self.key_number.into() ) ,
			( "signature" , self.signature.as_str().into() ) ,
		];
		let permit = self.permit.map( |id| ( "permit" , id.into() ) );
		let lambda = self.lambda.as_ref().map( |key| ( "lambda" , key.as_str().into() ) );
		let right = self.right.map( |key| ( "right" , key.into() ) );
		let confirmed = self.confirmed.as_ref().map( |one| {
			let parts = [
				( "key_number" , one.key_number.into() ) ,
				( "signature" , one.signature.as_str().into() ) ,
			];
			( "confirmed" , Json::object( parts ) )
		});
		let signed = signed.into_iter().chain( permit ).chain( lambda ).chain( right ).chain( confirmed );
		let signed = signed.filter( |_| !hides );
		let files_keys =
			meta.files_keys.as_ref().map( |keys| ( "files_keys" , keys.as_str().into() ) );
		let new_files = meta.has_new_files.then( || ( "new_files" , true.into() ) );
		let signed_in = meta.signed_in.as_ref().filter( |_| !hides );
		let signed_in = signed_in.map( |place| ( "signed_in" , place.to_json() ) );
		let more = files_keys.into_iter().chain( new_files ).chain( signed_in );
		Json::object( parts.into_iter().chain( signed ).chain( more ) )
	}
}

/// How a shell gets the note of a part.
pub( super ) fn show_under( under: Under ) -> Json {
	Json::object( [
		( "id" , under.list.into() ) ,
		( "number" , under.number.into() ) ,
		( "secret" , under.secret.into() ) ,
	])
}

pub( super ) fn show_note(
	Numbered { part , .. }: &Numbered ,
	note: &SealedNote ,
	other: Option<Uuid> ,
) -> Json {
	let ( before , after ) = part.delete_at;
	let delete_at = Json::object( [ ( "before" , before.into() ) , ( "after" , after.into() ) ] );
	let parts = [
		( "revision" , part.revision.into() ) ,
		( "action" , part.action.into() ) ,
		( "key" , note.key.as_str().into() ) ,
		( "key_number" , note.key_number.into() ) ,
		( "note" , note.note.as_str().into() ) ,
		( "signature" , note.signature.as_str().into() ) ,
		( "delete_at" , delete_at ) ,
		( "changed_at" , part.before.map( |before| before.changed_at ).into() ) ,
		( "ended_at" , part.before.and_then( |before| before.ended_at ).into() ) ,
	];
	let permit = note.permit.map( |permit| ( "permit" , permit.into() ) );
	let list = note.list.map( |( under , by )| {
		let before = part.before.and_then( |before| before.by );
		[ ( "list" , show_under( under ) ) , ( "by" , by.into() ) , ( "changed_by" , before.into() ) ]
	});
	// Without a list it is of the account itself, or of one that was merged with it.
	let other = other.filter( |_| note.list.is_none() ).map( |by| ( "by" , by.into() ) );
	let lambda = note.lambda.as_ref().map( |key| ( "lambda" , key.as_str().into() ) );
	let right = note.right.map( |key| ( "right" , key.into() ) );
	let signed_in = note.signed_in.as_ref().map( |place| ( "signed_in" , place.to_json() ) );
	let signer = permit.into_iter().chain( lambda ).chain( right ).chain( signed_in ).chain( other );
	Json::object( parts.into_iter().chain( signer ).chain( list.into_iter().flatten() ) )
}

impl Meta {
	/// How many keys older files were attached with.
	pub fn older_files_keys( &self ) -> Result<u64> {
		let Some( keys ) = &self.files_keys else { return Ok( 0 ) };
		count_files_keys( URL_SAFE_NO_PAD.decode( keys )?.len() ).context( "the keys of older files" )
	}
}

pub( super ) fn read_number( input: &Input , name: &str ) -> Result<u64 , Failure> {
	let wrong = || Failure::bad_input( name , &format!( "{name} must be 1 or more." ) );
	input.optional_number( name )?.filter( |number| *number > 0 ).ok_or_else( wrong )
}

pub( crate ) fn read_bytes( input: &Input , name: &str ) -> Result<Vec<u8> , Failure> {
	let wrong = |_| Failure::bad_input( name , &format!( "{name} must be in base64url." ) );
	URL_SAFE_NO_PAD.decode( input.text( name )? ).map_err( wrong )
}

/// Where a doc says which change of its collection was its last one.
pub( super ) fn feed_place( collection: Uuid , meta: &Meta ) -> ( Bucket , Vec<u8> ) {
	let place = [ collection.as_bytes() , &meta.change.to_be_bytes()[ .. ] ].concat();
	match meta.list {
		Some( under ) => ( LIST_CHANGES , [ under.list.as_bytes() , &place[ .. ] ].concat() ) ,
		None => ( DOC_CHANGES , place ) ,
	}
}
