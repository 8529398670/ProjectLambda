//! Checks every doc of an instance, as the test of a restore does it: the host opens what it can
//! read, and of anything else it checks who signed it.

use std::collections::HashMap;

use anyhow::{ Context as _ , Result , ensure };
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;

use super::copies::Kept;
use super::permits::signer_of;
use super::rights::{ SignedText , kept_right };
use super::sealed::{ note_of , state_of };
use super::{ AT_ONCE , Meta , doc_key , doc_place , parse_body };
use crate::actions::{ self , Action , LARGEST , Part };
use crate::api_keys::rights::{ Right , RightsList };
use crate::carry::SignedIn;
use crate::carry::went::{ Kind , Ways };
use crate::encryption::{ DocChange , DocNote , SignPublicKey , Statement , Uuid , open_body };
use crate::lists;
use crate::owner::read_sign_key;
use crate::people::Instance;
use crate::store::{ ACTION_PARTS , ACTIONS , Bucket , COPIES , DOC_META , RIGHTS , RIGHTS_LISTS , Tx };

/// The public keys of accounts, by the account and the number of the key.
pub( crate ) type Signers = HashMap<( Uuid , u64 ) , SignPublicKey>;

/// What was found.
#[ derive( Clone , Debug , Default , PartialEq , Eq ) ]
pub( crate ) struct Found {
	pub docs: u64 ,
	pub copies: u64 ,
	pub notes: u64 ,
	/// Those that were signed with a key of which the host has no public half any more.
	pub unknown: u64 ,
	/// What is wrong, by what it is about.
	pub wrong: Vec<String> ,
}

struct Checker<'a> {
	tx: &'a Tx ,
	instance: &'a Instance ,
	signers: &'a Signers ,
	ways: &'a Ways ,
	found: Found ,
}

/// Whether a signature could be checked.
enum Signed {
	Right ,
	Unknown ,
}

pub( crate ) fn check_all(
	tx: &Tx ,
	instance: &Instance ,
	signers: &Signers ,
	ways: &Ways ,
) -> Result<Found> {
	let mut checker = Checker { tx , instance , signers , ways , found: Found::default() };
	checker.each::<Meta>( DOC_META , |own , place , meta| {
		own.found.docs += 1;
		let ( collection , doc ) = read_place( place )?;
		// A browser signed it again when it was carried.
		ensure!( meta.signed_in.is_none() , "the newest state was signed elsewhere" );
		let body = tx.body( &doc_place( collection , doc ) )?;
		match body {
			None if meta.is_gone_for_good() => Ok( Signed::Right ) ,
			body => own.state( collection , doc , meta , &body.context( "it has no body" )? ) ,
		}
	})?;
	checker.each::<Kept>( COPIES , |own , place , kept| {
		own.found.copies += 1;
		let ( collection , doc ) = read_place( place )?;
		let body = tx.old_body( place )?.context( "it has no body" )?;
		own.state( collection , doc , &kept.meta , &body )
	})?;
	checker.each::<Action>( ACTIONS , |_ , _ , action| {
		ensure!( action.number <= LARGEST , "its number is too large" );
		Ok( Signed::Right )
	})?;
	checker.each::<Part>( ACTION_PARTS , |own , place , part| {
		own.found.notes += 1;
		own.note( place , part )
	})?;
	checker.each::<SignedText>( RIGHTS_LISTS , |own , place , kept| {
		let account = Uuid::from_slice( place )?;
		let list = RightsList::read( &kept.text ).ok().context( "it is no list of rights" )?;
		ensure!( list.account == account , "it is of another account" );
		for id in list.rights.keys() {
			let is_other =
				kept_right( own.tx , *id )?.is_some_and( |( kept , _ )| !list.has( *id , &kept.text ) );
			ensure!( !is_other , "it names another text of a right" );
		}
		own.text( account , kept , &Statement::account_rights( &kept.text ) )
	})?;
	checker.each::<SignedText>( RIGHTS , |own , place , kept| {
		let right = Right::read( &kept.text ).ok().context( "it is no right" )?;
		ensure!( right.id == Uuid::from_slice( place )? , "it is of another API key" );
		own.text( right.account , kept , &Statement::account_right( &kept.text ) )
	})?;
	Ok( checker.found )
}

fn read_place( place: &[ u8 ] ) -> Result<( Uuid , Uuid )> {
	ensure!( place.len() >= 32 , "it is in no place for docs" );
	Ok( ( Uuid::from_slice( &place[ ..16 ] )? , Uuid::from_slice( &place[ 16..32 ] )? ) )
}

impl Checker<'_> {
	/// Goes through a bucket. A record that does not open was found before.
	fn each<T: serde::de::DeserializeOwned>(
		&mut self ,
		bucket: Bucket ,
		check: impl Fn( &mut Self , &[ u8 ] , &T ) -> Result<Signed> ,
	) -> Result<()> {
		let mut after = None::<Vec<u8>>;
		loop {
			let places = self.tx.places( bucket , &[] , after.as_deref() , AT_ONCE )?;
			for place in &places {
				let checked = self
					.tx
					.get::<T>( bucket , place )
					.and_then( |record| check( self , place , &record.context( "it is gone" )? ) );
				match checked {
					Ok( Signed::Right ) => {}
					Ok( Signed::Unknown ) => self.found.unknown += 1 ,
					Err( error ) => {
						let name = place
							.iter()
							.map( |byte| format!( "{byte:02x}" ) )
							.collect::<String>();
						self.found.wrong.push( format!( "{} {name}: {error:#}" , bucket.name() ) );
					}
				}
			}
			if places.len() < AT_ONCE {
				return Ok( () );
			}
			after = places.last().cloned();
		}
	}

	/// What an account signed by itself.
	fn text( &self , account: Uuid , kept: &SignedText , statement: &Statement ) -> Result<Signed> {
		let by_account = ( None , None , None );
		self.signature( account , kept.key_number , by_account , statement , &kept.signature )
	}

	/// Where something was signed: here, or in the place that it says if its account is the same as
	/// the one here.
	fn place(
		&self ,
		collection: Uuid ,
		account: Uuid ,
		signed_in: Option<&SignedIn> ,
	) -> Result<SignedIn> {
		let Some( place ) = signed_in else {
			return Ok( SignedIn { instance: self.instance.id , collection , account , id: None } );
		};
		let is_same = self.ways.same( Kind::Account , account ).contains( &place.account );
		ensure!( is_same , "nothing says that it was carried from {}" , place.account );
		Ok( place.clone() )
	}

	/// One state of a doc, now or earlier.
	fn state( &self , collection: Uuid , doc: Uuid , meta: &Meta , body: &[ u8 ] ) -> Result<Signed> {
		if let Some( under ) = meta.list {
			ensure!( lists::has_version( self.tx , under )? , "its list is not there" );
		}
		let Some( sealed ) = &meta.sealed else {
			let key = doc_key( self.instance , doc , meta )?;
			let body = open_body( &key , doc , meta.revision , body ).context( "its body" )?;
			return parse_body( &body ).map( |_| Signed::Right );
		};
		let ( key , files_keys ) = (
			URL_SAFE_NO_PAD.decode( &meta.key )? ,
			URL_SAFE_NO_PAD.decode( meta.files_keys.as_deref().unwrap_or_default() )? ,
		);
		let at = self.place( collection , meta.signer() , meta.signed_in.as_deref() )?;
		let change = DocChange {
			instance: at.instance ,
			collection: at.collection ,
			doc ,
			account: at.account ,
			revision: meta.revision ,
			deleted: meta.says_deleted() ,
			action: meta.action ,
			key_number: sealed.key_number ,
			key: &key ,
			body ,
			files_keys: &files_keys ,
			id: at.id.as_deref().unwrap_or( &meta.id ) ,
		};
		let statement = state_of( &change , meta.list );
		if let Some( confirmed ) = &sealed.confirmed {
			let by_account = ( None , None , None );
			self.signature(
				at.account ,
				confirmed.key_number ,
				by_account ,
				&statement ,
				&confirmed.signature ,
			)?;
		}
		self.signature(
			at.account ,
			sealed.key_number ,
			( sealed.permit , sealed.lambda.as_deref() , sealed.right ) ,
			&statement ,
			&sealed.signature ,
		)
	}

	fn note( &self , place: &[ u8 ] , part: &Part ) -> Result<Signed> {
		let action = Uuid::from_slice( place.get( ..16 ).context( "it is in no place for parts" )? )?;
		let number = u64::from_be_bytes( place[ 16.. ].try_into()? );
		ensure!( number <= LARGEST , "its number is too large" );
		let actions::Kept::Sealed( note ) = actions::note( self.tx , action , number )? else {
			return Ok( Signed::Right );
		};
		let own: Action =
			self.tx.get( ACTIONS , action.as_bytes() )?.context( "its action is gone" )?;
		let raw = URL_SAFE_NO_PAD.decode( &note.note )?;
		let by = note.list.map_or( own.account , |( _ , by )| by );
		let at = self.place( part.collection , by , note.signed_in.as_deref() )?;
		let about = DocNote {
			instance: at.instance ,
			collection: at.collection ,
			doc: part.subject.id() ,
			account: at.account ,
			revision: part.revision ,
			action: part.action ,
			key_number: note.key_number ,
			note: &raw ,
		};
		let statement = note_of( &about , note.list.map( |( under , _ )| under ) );
		self.signature(
			at.account ,
			note.key_number ,
			( note.permit , note.lambda.as_deref() , note.right ) ,
			&statement ,
			&note.signature ,
		)
	}

	fn signature(
		&self ,
		account: Uuid ,
		number: u64 ,
		( permit , lambda , right ): ( Option<Uuid> , Option<&str> , Option<Uuid> ) ,
		statement: &Statement ,
		signature: &str ,
	) -> Result<Signed> {
		let signature = URL_SAFE_NO_PAD.decode( signature )?;
		if let Some( lambda ) = lambda {
			let signer = read_sign_key( lambda ).context( "the key of a lambda" )?;
			signer.check( statement , &signature )?;
			return Ok( Signed::Right );
		}
		if let Some( key ) = right {
			// The API key signed it, and the account what that key may do.
			let ( kept , right ) = kept_right( self.tx , key )?.context( "a right is missing" )?;
			ensure!( right.account == account , "it is a right of another account" );
			right.signer().context( "a right has no key" )?.check( statement , &signature )?;
			let Some( signer ) = self.signers.get( &( account , kept.key_number ) ) else {
				return Ok( Signed::Unknown );
			};
			let signature = URL_SAFE_NO_PAD.decode( &kept.signature )?;
			signer.check( &Statement::account_right( &kept.text ) , &signature )?;
			return Ok( Signed::Right );
		}
		let Some( permit ) = permit else {
			let Some( signer ) = self.signers.get( &( account , number ) ) else {
				return Ok( Signed::Unknown );
			};
			signer.check( statement , &signature )?;
			return Ok( Signed::Right );
		};
		// The lambda signed it, and the account what that lambda may do.
		let ( signer , of_account ) = signer_of( self.tx , permit )?;
		signer.check( statement , &signature )?;
		let Some( account ) = self.signers.get( &( account , of_account.number ) ) else {
			return Ok( Signed::Unknown );
		};
		account.check( &Statement::lambda_permit( &of_account.text ) , &of_account.signature )?;
		Ok( Signed::Right )
	}
}
