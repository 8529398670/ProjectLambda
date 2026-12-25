//! Docs that the host cannot open. It gets each new state sealed and signed by the shell
//! that the page runs in, checks what it can, and gives it back as it came.

use std::sync::Arc;

use anyhow::{ Context as _ , Result };
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use jiff::Timestamp;
use serde::{ Deserialize , Serialize };

use super::fields::What;
use super::permits::{ Permits , hold };
use super::read::{ STEP , describe , size_of };
use super::trash::{ describe_gone , read_delete_at };
use super::write::{ KeptNote , Noted , Writer , answer };
use super::{
	Docs , Meta , check_id , collection , doc_place , id_place , is_own , may , no_doc , read_data ,
};
use crate::actions::{ self , How , Note , Numbered , SealedNote };
use crate::collections::{ Collection , Encryption , SavedMode };
use crate::encryption::{
	BODY_GROWS , DocChange , DocKey , DocNote , SignedMode , Statement , Uuid , WRAPPED_KEY_SIZE ,
	count_files_keys , seal_body , seal_note ,
};
use crate::json::{ Json , Object , write_object };
use crate::keys::Ending;
use crate::owner::AccountKeys;
use crate::people::Instance;
use crate::room::Held;
use crate::store::{ DOC_CHANGES , DOC_IDS , DOC_META };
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
	delete_at: Option<Option<Timestamp>> ,
	key: String ,
	/// The keys of its older files, if it has some, and how many. The device wraps them with each
	/// new key of the doc.
	files_keys: Option<String> ,
	older: u64 ,
	sealed: Sealed ,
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

/// Reads the note of a change, and checks who signed it.
fn read_note(
	input: &Input ,
	keys: &AccountKeys ,
	change: &DocChange ,
	most: u64 ,
) -> Result<KeptNote , Failure> {
	let ( note , signature ) = ( read_bytes( input , "note" )? , read_bytes( input , "note_signature" )? );
	if note.len() < BODY_GROWS {
		return Err( Failure::bad_input( "note" , "This is not a sealed note." ) );
	}
	if note.len() as u64 > most {
		return Err( Failure::too_big( most , note.len() as u64 ) );
	}
	let statement = Statement::doc_undo( &DocNote {
		instance: change.instance ,
		collection: change.collection ,
		doc: change.doc ,
		account: change.account ,
		revision: change.revision ,
		action: change.action ,
		key_number: change.key_number ,
		note: &note ,
	} );
	keys.sign.check( &statement , &signature ).map_err( |_| Failure::bad_signature() )?;
	let kept = SealedNote {
		key: URL_SAFE_NO_PAD.encode( change.key ) ,
		key_number: change.key_number ,
		note: URL_SAFE_NO_PAD.encode( note ) ,
		signature: URL_SAFE_NO_PAD.encode( signature ) ,
		permit: None ,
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
		keys.sign
			.check( &Statement::doc_change( &change ) , &signature )
			.map_err( |_| Failure::bad_signature() )?;
		let most = NOTE_TAKES * limits.doc;
		let note = if collection.keep.is_throwaway {
			None
		} else {
			Some( read_note( input , keys , &change , most )? )
		};
		Ok( Self {
			collection ,
			doc ,
			id: id.to_owned() ,
			revision ,
			deleted ,
			restore ,
			delete_at: read_delete_at( input )? ,
			key: URL_SAFE_NO_PAD.encode( key ) ,
			files_keys: files_keys.map( |keys| URL_SAFE_NO_PAD.encode( keys ) ) ,
			older ,
			sealed: Sealed {
				key_number ,
				signature: URL_SAFE_NO_PAD.encode( signature ) ,
				permit: None ,
			} ,
			body ,
			note ,
			parts: input.optional_number( "parts" )? ,
		} )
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
			let is_there = may( self.account , &collection , &meta , Access::Write );
			let is_in_trash = meta.gone.is_some() && is_own( self.account , &meta );
			if if restore { !is_in_trash } else { !is_there } {
				return Err( no_doc().into() );
			}
			if meta.sealed.is_none() || saved != doc {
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
		// Deleting always works, also when the disk is full.
		if !deleted {
			self.take_room( ( put.body.len() - BODY_GROWS ) as u64 )?;
		}
		let mut meta = match &old {
			Some( old ) => self.next_meta( &collection , old , deleted ) ,
			None => self.new_meta( id , Encryption::EndToEnd ) ,
		};
		( meta.files_keys , meta.has_new_files ) = ( put.files_keys , false );
		meta.delete_at = put.delete_at.unwrap_or( meta.delete_at );
		( meta.key , meta.sealed ) = ( put.key , Some( put.sealed ) );
		if let Some( ( actions::Kept::Sealed( note ) , _ ) ) = put.note.as_ref().filter( |_| !deleted ) {
			self.take_room( note.note.len() as u64 )?;
		}
		self.save_doc( &collection , doc , old.as_ref() , &mut meta , &put.body , put.note )?;
		Ok( Json::object( [
			( "id" , meta.id.into() ) ,
			( "uuid" , doc.into() ) ,
			( "revision" , revision.into() ) ,
			( "created_at" , meta.created_at.into() ) ,
			( "changed_at" , meta.changed_at.into() ) ,
		] ) )
	}
}

impl Writer<'_> {
	/// Makes an end-to-end doc for the lambda of a keyed call.
	pub( super ) fn make_keyed(
		&mut self ,
		collection: &Collection ,
		id: Option<String> ,
		what: What ,
		delete_at: Option<Option<Timestamp>> ,
	) -> Result<Object> {
		let keyed = self.keyed.ok_or_else( Failure::end_to_end )?;
		let id = id.unwrap_or_else( || Uuid::random().to_string() );
		let ( doc , key , wrapped ) = keyed.make( collection.id , &id ).ok_or_else( || {
			Failure::not_allowed( "This lambda was not allowed to add docs there." )
		} )?;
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
		let keyed = self.keyed.ok_or_else( Failure::end_to_end )?;
		let key = keyed.key( collection , doc ).ok_or_else( || Failure::no_key( &meta.id ) )?;
		if !keyed.may_change( collection , doc , &meta.id ) {
			let message = "This lambda was not allowed to change that doc.";
			return Err( Failure::not_allowed( message ).into() );
		}
		Ok( key )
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
		let keyed = self.keyed.ok_or_else( Failure::end_to_end )?;
		// It leaves the key of a doc as it is.
		let key_number =
			meta.sealed.as_ref().map_or( keyed.key_number , |sealed| sealed.key_number );
		let body = seal_body( key , doc , meta.revision , write_object( data ).as_bytes() );
		let signature = keyed.sign( &DocChange {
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
		} );
		// First, so that the permit stays if the state before has it too.
		hold( self.tx , keyed )?;
		meta.sealed = Some( Sealed { key_number , signature , permit: Some( keyed.id ) } );
		let kept = noted.map( |Noted { name , changes }| {
			let is_same = changes.is_empty();
			let label = self.recorder.as_ref().and_then( |recorder| recorder.label() );
			let note = Note { label: label.map( str::to_owned ) , name , changes }.write();
			let note = seal_note( key , doc , meta.revision , meta.action , note.as_bytes() );
			let signature = keyed.sign_note( &DocNote {
				instance: self.instance.id ,
				collection: collection.id ,
				doc ,
				account: self.account ,
				revision: meta.revision ,
				action: meta.action ,
				key_number ,
				note: &note ,
			} );
			let kept = SealedNote {
				key: meta.key.clone() ,
				key_number ,
				note: URL_SAFE_NO_PAD.encode( note ) ,
				signature ,
				permit: Some( keyed.id ) ,
			};
			( actions::Kept::Sealed( kept ) , is_same )
		} );
		if kept.is_some() && !meta.is_gone_for_good() {
			hold( self.tx , keyed )?;
		}
		self.save_doc( collection , doc , old , &mut meta , &body , kept )?;
		Ok( answer( &meta , doc ) )
	}
}

impl Docs {
	/// Gives the docs of a collection that changed after a number, in the order of their
	/// last changes, and deleted ones too. The shell keeps a copy with it.
	pub( super ) fn changes( &self , call: &Call , input: &Input ) -> Result<Json> {
		let reach = call.reach()?;
		let instance = self.instance( reach )?;
		let collection = collection( reach , &instance , input , Access::Read )?;
		let prefix = collection.id.as_bytes();
		let mut last = input.optional_number( "after" )?.unwrap_or( 0 );
		instance.database.view( |tx| {
			let newest = Collection::state( tx , collection.id )?.newest_change;
			let answer = |items: Vec<Json> , permits: &Permits , last: u64 , more: bool| {
				let parts = [
					( "items" , Json::List( items ) ) ,
					( "last" , last.into() ) ,
					( "newest" , newest.into() ) ,
					( "more" , more.into() ) ,
				];
				Ok( Json::object( parts.into_iter().chain( permits.field( tx )? ) ) )
			};
			let ( mut items , mut size , mut permits ) = ( Vec::new() , 0 , Permits::default() );
			let clock = self.clock();
			loop {
				let after = change_place( collection.id , last );
				let found = tx.list::<Uuid>( DOC_CHANGES , prefix , Some( &after ) , STEP )?;
				let end = found.len() < STEP;
				for ( at , doc ) in found {
					let number = u64::from_be_bytes( at[ prefix.len().. ].try_into()? );
					let place = doc_place( collection.id , doc );
					let meta: Meta = tx.get( DOC_META , &place )?.expect( "it changed" );
					if is_own( reach.account , &meta ) {
						if !items.is_empty() && clock.is_over() {
							return answer( items , &permits , last , true );
						}
						let mut shown = describe( &meta , doc );
						shown.insert( "change".to_owned() , number.into() );
						shown.extend( describe_gone( &meta ) );
						if let Some( sealed ) = &meta.sealed {
							let body = tx.body( &place )?.expect( "every doc has a body" );
							shown.insert( "sealed".to_owned() , sealed.show( &meta , &body ) );
						} else if meta.gone.is_none() {
							let ( data , _held ) =
								read_data( tx , &instance , collection.id , doc , &meta )?;
							// As text, so that no JSON reader on the way loses digits.
							shown.insert( "data".to_owned() , write_object( &data ).into() );
						}
						let shown = Json::Object( shown );
						let own = size_of( &shown );
						size += own;
						// There is at least one, or the caller would not get on.
						if size > self.settings.limits.call && !items.is_empty() {
							return answer( items , &permits , last , true );
						}
						size += permits.add( tx , &meta )?;
						call.hold( &shown , own )?;
						items.push( shown );
					}
					last = number;
				}
				if end {
					return answer( items , &permits , last , false );
				}
			}
		} )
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
		} )?;
		drop( going );
		if !is_newest {
			return Err( Failure::changed( None ).into() );
		}
		Ok( Json::object( [] ) )
	}
}

impl Sealed {
	/// All that a device needs to check and open the doc.
	pub fn show( &self , meta: &Meta , body: &[ u8 ] ) -> Json {
		let parts = [
			( "action" , meta.action.into() ) ,
			( "key" , meta.key.as_str().into() ) ,
			( "key_number" , self.key_number.into() ) ,
			( "body" , URL_SAFE_NO_PAD.encode( body ).into() ) ,
			( "signature" , self.signature.as_str().into() ) ,
		];
		let files_keys =
			meta.files_keys.as_ref().map( |keys| ( "files_keys" , keys.as_str().into() ) );
		let new_files = meta.has_new_files.then( || ( "new_files" , true.into() ) );
		let permit = self.permit.map( |id| ( "permit" , id.into() ) );
		Json::object( parts.into_iter().chain( permit ).chain( files_keys ).chain( new_files ) )
	}
}

/// How a shell gets the note of a part.
pub( super ) fn show_note( Numbered { part , .. }: &Numbered , note: &SealedNote ) -> Json {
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
	Json::object( parts.into_iter().chain( permit ) )
}

impl Meta {
	/// How many keys older files were attached with.
	pub fn older_files_keys( &self ) -> Result<u64> {
		let Some( keys ) = &self.files_keys else { return Ok( 0 ) };
		count_files_keys( URL_SAFE_NO_PAD.decode( keys )?.len() ).context( "the keys of older files" )
	}
}

fn read_number( input: &Input , name: &str ) -> Result<u64 , Failure> {
	let wrong = || Failure::bad_input( name , &format!( "{name} must be 1 or more." ) );
	input.optional_number( name )?.filter( |number| *number > 0 ).ok_or_else( wrong )
}

pub( crate ) fn read_bytes( input: &Input , name: &str ) -> Result<Vec<u8> , Failure> {
	let wrong = |_| Failure::bad_input( name , &format!( "{name} must be in base64url." ) );
	URL_SAFE_NO_PAD.decode( input.text( name )? ).map_err( wrong )
}

/// Where the doc is that made a change, in `doc_changes`.
pub( super ) fn change_place( collection: Uuid , number: u64 ) -> Vec<u8> {
	[ collection.as_bytes() , &number.to_be_bytes()[ .. ] ].concat()
}
