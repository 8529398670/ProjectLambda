//! Docs that the host cannot open. It gets each new state sealed and signed by the shell
//! that the page runs in, checks what it can, and gives it back as it came.

use std::sync::Arc;

use anyhow::{ Context as _ , Result };
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{ Deserialize , Serialize };

use super::fields::What;
use super::permits::{ Permits , hold , permit_of , release };
use super::read::{ STEP , describe , size_of };
use super::reader::Reader;
use super::write::{ Writer , answer };
use super::{
	Docs , Meta , check_id , collection , doc_place , find , id_place , is_own , may , no_doc , read_data ,
};
use crate::collections::{ Collection , Encryption , SavedMode };
use crate::encryption::{
	BODY_GROWS , DocChange , DocKey , SignedMode , Statement , Uuid , WRAPPED_KEY_SIZE ,
	count_files_keys , seal_body ,
};
use crate::json::{ Json , Object , write_object };
use crate::keys::Ending;
use crate::owner::AccountKeys;
use crate::people::Instance;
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
	signature: String ,
	/// The permit of the call that changed it, if that was a lambda. The lambda's key signed
	/// the doc then.
	pub permit: Option<Uuid> ,
}

/// The new state of a doc, as `docs.put` has it. All that can be checked without the
/// database is checked.
pub( super ) struct Put {
	collection: Arc<Collection> ,
	doc: Uuid ,
	id: String ,
	revision: u64 ,
	deleted: bool ,
	key: String ,
	/// The keys of its older files, if it has some, and how many. The device wraps them with each
	/// new key of the doc.
	files_keys: Option<String> ,
	older: u64 ,
	sealed: Sealed ,
	body: Vec<u8> ,
}

impl Put {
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
		let deleted = input.flag( "deleted" )?;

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
		Ok( Self {
			collection ,
			doc ,
			id: id.to_owned() ,
			revision ,
			deleted ,
			key: URL_SAFE_NO_PAD.encode( key ) ,
			files_keys: files_keys.map( |keys| URL_SAFE_NO_PAD.encode( keys ) ) ,
			older ,
			sealed: Sealed {
				key_number ,
				signature: URL_SAFE_NO_PAD.encode( signature ) ,
				permit: None ,
			} ,
			body ,
		} )
	}
}

impl Writer<'_> {
	/// Saves what `docs.put` has.
	pub( super ) fn put_sealed( &mut self , put: Put ) -> Result<Json> {
		let Put { collection , doc , id , revision , deleted , key , files_keys , older , sealed , body } =
			put;
		let found = find( self.tx , self.instance , collection.id , &id )?;
		let mut meta = if let Some( ( saved , meta ) ) = found {
			if revision == 1 {
				return Err( Failure::id_taken().into() );
			}
			if !may( self.account , &meta , Access::Write ) {
				return Err( no_doc().into() );
			}
			if meta.sealed.is_none() || saved != doc {
				let message = "This is not the end-to-end doc with that ID.";
				return Err( Failure::bad_input( "uuid" , message ).into() );
			}
			if meta.revision + 1 != revision {
				return Err( Failure::changed( Some( meta.revision ) ).into() );
			}
			meta
		} else {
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
			self.new_meta( id , Encryption::EndToEnd )
		};
		// Deleting always works, also when the disk is full. The data stays as it was, so that
		// the doc can come back.
		let was = self.tx.body( &doc_place( collection.id , doc ) )?.map_or( 0 , |old| old.len() );
		if !deleted || body.len() > was {
			self.take_room( ( body.len() - BODY_GROWS ) as u64 )?;
		}
		if deleted {
			self.remove_files( collection.id , doc , &mut meta )?;
		} else if meta.older_files_keys()? + u64::from( meta.has_new_files ) != older {
			// The device does not know yet of the newest files, so it has to look again.
			return Err( Failure::changed( Some( meta.revision ) ).into() );
		} else {
			( meta.files_keys , meta.has_new_files ) = ( files_keys , false );
		}
		( meta.revision , meta.deleted ) = ( revision , deleted );
		( meta.changed_at , meta.action ) = ( self.now , self.action );
		if let Some( old ) = permit_of( &meta ) {
			release( self.tx , old )?;
		}
		( meta.key , meta.sealed ) = ( key , Some( sealed ) );
		self.save_doc( &collection , doc , &mut meta , &body )?;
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
	) -> Result<Object> {
		let keyed = self.keyed.ok_or_else( Failure::end_to_end )?;
		let id = id.unwrap_or_else( || Uuid::random().to_string() );
		let ( doc , key , wrapped ) = keyed.make( collection.id , &id ).ok_or_else( || {
			Failure::not_allowed( "This lambda was not allowed to add docs there." )
		} )?;
		let ( data , _ ) = self.body( what , Object::new() )?;
		let mut meta = self.new_meta( id , Encryption::EndToEnd );
		meta.key = URL_SAFE_NO_PAD.encode( &wrapped );
		self.tx.put( DOC_IDS , &id_place( self.instance , collection.id , &meta.id ) , &doc )?;
		self.save_keyed( collection , doc , &key , meta , keyed.key_number , &data )
	}

	/// Changes an end-to-end doc for the lambda of a keyed call.
	pub( super ) fn change_keyed(
		&mut self ,
		collection: &Collection ,
		doc: Uuid ,
		mut meta: Meta ,
		what: What ,
	) -> Result<Object> {
		let keyed = self.keyed.ok_or_else( Failure::end_to_end )?;
		let reader = Reader {
			tx: self.tx ,
			instance: self.instance ,
			collection: collection.id ,
			keyed: Some( keyed ) ,
			gives_sealed: false ,
		};
		let ( Some( ( old , _held ) ) , Some( key ) ) =
			( reader.data( doc , &meta )? , keyed.key( collection.id , doc ) )
		else {
			return Err( Failure::no_key( &meta.id ).into() );
		};
		if !keyed.may_change( collection.id , doc , &meta.id ) {
			let message = "This lambda was not allowed to change that doc.";
			return Err( Failure::not_allowed( message ).into() );
		}
		let ( data , more ) = match what {
			What::Delete => {
				// The data stays, so that the doc can come back.
				meta.deleted = true;
				( old , None )
			}
			What::Replace( _ ) => self.body( what , Object::new() )? ,
			_ => self.body( what , old )? ,
		};
		( meta.changed_at , meta.action ) = ( self.now , self.action );
		if meta.deleted {
			self.remove_files( collection.id , doc , &mut meta )?;
		}
		meta.revision += 1;
		let key_number = meta.sealed.as_ref().map_or( 0 , |sealed| sealed.key_number );
		let mut done = self.save_keyed( collection , doc , &key , meta , key_number , &data )?;
		done.extend( more.map( |( name , value )| ( name.to_owned() , value ) ) );
		Ok( done )
	}

	/// Seals and signs a doc as the lambda of a keyed call, and saves it.
	fn save_keyed(
		&mut self ,
		collection: &Collection ,
		doc: Uuid ,
		key: &DocKey ,
		mut meta: Meta ,
		key_number: u64 ,
		data: &Object ,
	) -> Result<Object> {
		let keyed = self.keyed.ok_or_else( Failure::end_to_end )?;
		let body = seal_body( key , doc , meta.revision , write_object( data ).as_bytes() );
		let signature = keyed.sign( &DocChange {
			instance: self.instance.id ,
			collection: collection.id ,
			doc ,
			account: self.account ,
			revision: meta.revision ,
			deleted: meta.deleted ,
			action: meta.action ,
			key_number ,
			key: &URL_SAFE_NO_PAD.decode( &meta.key )? ,
			body: &body ,
			files_keys: &URL_SAFE_NO_PAD
				.decode( meta.files_keys.as_deref().unwrap_or_default() )? ,
			id: &meta.id ,
		} );
		let old = permit_of( &meta );
		if old != Some( keyed.id ) {
			if let Some( old ) = old {
				release( self.tx , old )?;
			}
			hold( self.tx , keyed )?;
		}
		meta.sealed = Some( Sealed { key_number , signature , permit: Some( keyed.id ) } );
		self.save_doc( collection , doc , &mut meta , &body )?;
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
						if meta.deleted {
							shown.insert( "deleted".to_owned() , true.into() );
						}
						if let Some( sealed ) = &meta.sealed {
							let body = tx.body( &place )?.expect( "every doc has a body" );
							shown.insert( "sealed".to_owned() , sealed.show( &meta , &body ) );
						} else if !meta.deleted {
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
