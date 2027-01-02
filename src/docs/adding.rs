//! What a lambda adds that runs with nobody there, where it can open nothing: a webhook, a schedule
//! or a trigger. Its person signed that before, for this lambda and these collections. The host
//! makes a new key for each doc, seals it for the account, and forgets it.

use std::collections::{ BTreeMap , BTreeSet };

use anyhow::Result;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use jiff::Timestamp;
use serde::{ Deserialize , Serialize };

use super::fields::What;
use super::rights::{ kept_right , newest_list };
use super::write::Writer;
use super::{ Docs , id_place };
use crate::actions::How;
use crate::api_keys::rights::{ May , Right , RightKind };
use crate::collections::{ Collection , Encryption };
use crate::encryption::{ DocKey , SignKey , Statement , Uuid , made_doc_id , seal_doc_key_for_account };
use crate::hooks;
use crate::json::{ Json , Object };
use crate::owner::AccountKeys;
use crate::people::Instance;
use crate::pieces::Piece;
use crate::schedules::{ self , Does };
use crate::store::{ DOC_IDS , Tx };
use crate::wire::{ Access , Failure , Reach };

/// Whether browsers are asked to sign such rights. The version before the one that first has this on
/// reads them already, so that going back a version loses nothing.
const ARE_SIGNED: bool = true;

/// The right that a webhook or schedule asks its person to sign, and the lambda that it is for.
#[ derive( Clone , Copy , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
pub struct Allowed {
	pub id: Uuid ,
	pub lambda: Uuid ,
}

/// One right that is asked for, with everything that its text has to say.
pub( crate ) struct Wanted {
	pub right: Allowed ,
	/// The full name of the lambda.
	pub name: String ,
	pub collections: BTreeSet<Uuid> ,
}

/// All rights that the webhooks and schedules of an account ask for now.
pub( super ) fn wanted_of( tx: &Tx , instance: &Instance , account: Uuid ) -> Result<Vec<Wanted>> {
	let mut found = schedules::rights_of( tx , instance , account )?;
	found.extend( hooks::rights_of( tx , instance , account )? );
	Ok( found )
}

/// What one call can add with, if its account signed that and it still counts.
pub( super ) struct Adder {
	right: Right ,
	signer: SignKey ,
	pub keys: AccountKeys ,
}

impl Adder {
	/// `keys` are the newest of the account. There is none for a lambda that the one with the right
	/// calls, because its key is another one.
	pub fn of(
		tx: &Tx ,
		instance: &Instance ,
		reach: &Reach ,
		keys: AccountKeys ,
	) -> Result<Option<Self>> {
		let Some( id ) = reach.alone.and_then( |alone| alone.right ) else { return Ok( None ) };
		if reach.run.is_none() || !is_signed( tx , reach.account , id )? {
			return Ok( None );
		}
		let signer = instance.keys.lambda( reach.piece );
		let right = kept_right( tx , id )?.map( |( _ , right )| right );
		let right = right.filter( |right| right.signer().as_ref() == Some( &signer.public() ) );
		Ok( right.map( |right| Self { right , signer , keys } ) )
	}

	pub fn may_add( &self , collection: Uuid ) -> bool {
		self.right.may( collection ) == Some( May::Add )
	}

	/// The right, which each doc names.
	pub fn id( &self ) -> Uuid {
		self.right.id
	}

	/// Signs a new doc or its note, in Base64url.
	pub fn sign( &self , statement: &Statement ) -> String {
		super::escrow::sign( &self.signer , statement )
	}
}

/// Whether an account signed a right for a lambda, and it still counts.
pub( crate ) fn is_signed( tx: &Tx , account: Uuid , id: Uuid ) -> Result<bool> {
	let Some( ( kept , right ) ) = kept_right( tx , id )? else { return Ok( false ) };
	let list = newest_list( tx , account )?;
	Ok( right.kind == RightKind::Lambda
		&& right.account == account
		&& right.id == id
		&& list.is_some_and( |list| list.has( id , &kept.text ) ) )
}

/// The collections where a lambda needs a signed right to add something: those that it can only add
/// to, and that the host cannot open for this account.
pub( crate ) fn closed_among(
	instance: &Instance ,
	account: Uuid ,
	collections: &BTreeMap<String , Does> ,
) -> BTreeSet<Uuid> {
	let adds = collections.iter().filter( |( _ , does )| **does == Does::Add );
	let found = adds.filter_map( |( name , _ )| instance.collections.find( name ) );
	found.filter( |one| is_closed( instance , account , one ) ).map( |one| one.id ).collect()
}

/// Whether the host can open nothing that an account makes in a collection.
pub( crate ) fn is_closed( instance: &Instance , account: Uuid , collection: &Collection ) -> bool {
	let follows = instance.follows();
	if collection.is_written() {
		return false;
	}
	let is_sealed = collection.encryption == Encryption::EndToEnd || follows.closes( account );
	is_sealed && !follows.opens( account )
}

/// The right that a webhook or schedule needs, if it needs one. That from before stays if it says
/// the same. Another one always has a new ID, so what was signed with the old one is still found.
pub( crate ) fn right_for(
	tx: &Tx ,
	instance: &Instance ,
	account: Uuid ,
	( lambda , collections ): ( &Piece , &BTreeMap<String , Does> ) ,
	had: Option<Allowed> ,
) -> Result<Option<Allowed>> {
	let closed = closed_among( instance , account , collections );
	if closed.is_empty() || !ARE_SIGNED {
		return Ok( None );
	}
	if let Some( had ) = had.filter( |had| had.lambda == lambda.id ) {
		let is_same = match kept_right( tx , had.id )? {
			None => true ,
			Some( ( _ , right ) ) => {
				right.account == account
					&& right.lambda.as_ref() == Some( &lambda.name )
					&& right.named().as_ref() == Some( &closed )
			}
		};
		if is_same {
			return Ok( Some( had ) );
		}
	}
	Ok( Some( Allowed { id: Uuid::random() , lambda: lambda.id } ) )
}

/// What a browser has to sign so that a lambda can add, and whether that counts already.
pub( crate ) fn show_right(
	tx: &Tx ,
	instance: &Instance ,
	account: Uuid ,
	wanted: &Wanted ,
) -> Result<Json> {
	let sign = instance.keys.lambda( wanted.right.lambda ).public();
	let ids = wanted.collections.iter().map( |id| Json::from( *id ) ).collect();
	Ok( Json::object( [
		( "id" , wanted.right.id.into() ) ,
		( "lambda" , wanted.name.as_str().into() ) ,
		( "sign" , URL_SAFE_NO_PAD.encode( sign.as_bytes() ).into() ) ,
		( "collections" , Json::List( ids ) ) ,
		( "is_signed" , is_signed( tx , account , wanted.right.id )?.into() ) ,
	]))
}

impl Docs {
	/// The newest keys of an account, if a call of a lambda adds something where it can open nothing.
	pub( super ) fn keys_to_add( &self , reach: &Reach ) -> Result<Option<AccountKeys>> {
		let has_right = reach.alone.is_some_and( |alone| alone.right.is_some() );
		if has_right { self.people.account_keys( reach.account ) } else { Ok( None ) }
	}
}

impl Writer<'_> {
	/// Makes a doc for a lambda that can only add. It never hears whether the ID was there before:
	/// the answer is the same, and the doc is left out.
	pub( super ) fn add(
		&mut self ,
		collection: &Collection ,
		id: Option<String> ,
		what: What ,
		delete_at: Option<Option<Timestamp>> ,
	) -> Result<Object> {
		self.check_add( collection )?;
		let is_closed = is_closed( self.instance , self.account , collection );
		let may_add = self.adder.as_ref().is_some_and( |adder| adder.may_add( collection.id ) );
		if is_closed && !may_add {
			let message = "This lambda was not allowed to add docs there.";
			return Err( Failure::not_allowed( message ).into() );
		}
		let id = id.unwrap_or_else( || Uuid::random().to_string() );
		let doc = if is_closed {
			made_doc_id( self.action , collection.id , &id )
		} else {
			Uuid::random()
		};
		let data = self.checked( what , Object::new() )?.0.data;
		// Also one that is gone for good, or a repeat could bring back what somebody deleted.
		if self.look_up( collection , &id )?.is_some() {
			return Ok( Object::from( [
				( "id".to_owned() , id.into() ) ,
				( "uuid".to_owned() , doc.into() ) ,
				( "revision".to_owned() , 1_u64.into() ) ,
			]));
		}
		if !is_closed {
			return self.make(
				collection ,
				Some( id ) ,
				What::Create( data ) ,
				delete_at ,
				&Default::default() ,
			);
		}
		let ( data , _ ) = self.body( What::Create( data ) , Object::new() )?;
		let ( key , mut meta ) = ( DocKey::random() , self.new_meta( id , Encryption::EndToEnd ) );
		if let Some( Adder { keys , .. } ) = self.adder.as_deref() {
			let sealed =
				seal_doc_key_for_account( &keys.seal , collection.id , doc , keys.number , &key );
			meta.key = URL_SAFE_NO_PAD.encode( sealed );
		}
		meta.delete_at = delete_at.flatten();
		let noted = self.noted( collection , How::Made , &Object::new() , &data );
		self.tx.put( DOC_IDS , &id_place( self.instance , collection.id , &meta.id ) , &doc )?;
		self.save_keyed( collection , ( doc , &key ) , None , meta , &data , noted )
	}
}

/// Whether a caller can only add to a collection.
pub( super ) fn only_adds( reach: &Reach , collection: &str ) -> bool {
	reach.collections.get( collection ) == Some( &Access::Add )
}
