use std::collections::{ BTreeMap , BTreeSet };

use anyhow::{ Context as _ , Result };
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::Deserialize;

use super::list::{ HolderKind , List , Version , Wrong };
use super::{
	HolderRecord , Whose , newest , place_of , read_box_key , read_place , read_sign_key , whose_holder ,
};
use crate::encryption::{ BoxPublicKey , SignPublicKey , Statement , Uuid };
use crate::store::WriteTx;
use crate::wire::{ Failure , Input };

/// More than any sealed secret or anchor has, in letters.
pub( crate ) const LONGEST_KEY: usize = 4_000;

/// More than the keys of one app have, in letters: about a thousand collections, or
/// fewer with several keys each.
pub( crate ) const LONGEST_APP_KEYS: usize = 100_000;

/// A new version of the list, with everything that belongs to it. All of it is saved,
/// or nothing.
#[ derive( Debug ) ]
pub struct Change {
	whose: Whose ,
	version: Version ,
	signature: Vec<u8> ,
	list: List ,
	/// Those that are new, or all of them if the secret is.
	holders: BTreeMap<Uuid , HolderRecord> ,
	accounts: Vec<AccountKey> ,
}

/// The secret of an account under one number, and its public halves if this is the
/// newest one.
#[ derive( Debug ) ]
struct AccountKey {
	account: Uuid ,
	number: u64 ,
	/// Sealed with a key that follows from the secret of the owner or person.
	key: String ,
	public: Option<Version> ,
}

/// What is signed about an account by whoever has it.
#[ derive( Deserialize ) ]
#[ serde( deny_unknown_fields ) ]
struct AccountPublic {
	account: Uuid ,
	number: u64 ,
	#[ serde( rename = "box" ) ]
	seal: String ,
	sign: String ,
}

/// The public halves of an account's newest key.
#[ derive( Debug ) ]
pub struct AccountKeys {
	pub number: u64 ,
	pub seal: BoxPublicKey ,
	pub sign: SignPublicKey ,
}

impl AccountKeys {
	/// Reads the text that was signed. Its signature was checked before it was
	/// saved.
	///
	/// # Errors
	///
	/// If it is not such a text.
	pub fn read( text: &str ) -> Result<Self> {
		let read: AccountPublic = serde_json::from_str( text )?;
		read.keys().context( "the public keys of an account" )
	}
}

impl AccountPublic {
	fn keys( &self ) -> Option<AccountKeys> {
		let ( seal , sign ) = ( read_box_key( &self.seal )? , read_sign_key( &self.sign )? );
		Some( AccountKeys { number: self.number , seal , sign } )
	}
}

impl From<Wrong> for Failure {
	fn from( wrong: Wrong ) -> Self {
		match wrong {
			Wrong::TooLate => Self::list_changed() ,
			Wrong::Signature => Self::bad_signature() ,
			Wrong::List( problem ) => Self::bad_input( "list" , problem ) ,
		}
	}
}

impl Change {
	/// The accounts that get new keys with it.
	pub fn renewed( &self ) -> BTreeSet<Uuid> {
		self.accounts.iter().map( |one| one.account ).collect()
	}

	/// Reads a change as a browser sends it, without looking at what is there already.
	///
	/// # Errors
	///
	/// `bad_input` if it is not one.
	pub fn read( input: &Input , whose: Whose ) -> Result<Self , Failure> {
		let version = Version {
			text: input.text( "list" )?.to_owned() ,
			signature: input.text( "signature" )?.to_owned() ,
		};
		let signature = read_signature( &version.signature )?;
		let list = List::read( &version.text , whose )?;
		let mut holders = BTreeMap::new();
		for value in input.objects( "holders" )? {
			let ( id , record ) = read_holder( &value , &list )?;
			if holders.insert( id , record ).is_some() {
				return Err( Failure::bad_input( "holders" , "A holder is there twice." ) );
			}
		}
		let accounts = input
			.objects( "accounts" )?
			.iter()
			.map( |value| read_account( value , &list ) )
			.collect::<Result<_ , _>>()?;
		Ok( Self { whose , version , signature , list , holders , accounts } )
	}

	/// Whose list it is.
	pub fn whose( &self ) -> Whose {
		self.whose
	}

	/// The number and the hash of the owner's text that somebody else's list names.
	pub fn known_owner( &self ) -> Option<( u64 , &str )> {
		self.list.owner.as_ref().map( |known| ( known.number , known.hash.as_str() ) )
	}

	/// The one account of a first list.
	///
	/// # Errors
	///
	/// `bad_input` if there is not exactly one, with its first key.
	pub fn first_account( &self ) -> Result<Uuid , Failure> {
		match self.accounts.as_slice() {
			[ one ] if one.number == 1 && one.public.is_some() => Ok( one.account ) ,
			_ => Err( Failure::bad_input( "accounts" , "The first list needs the first account." ) ) ,
		}
	}

	/// Saves it, if everything about it holds, and says whether it has a new
	/// secret. `own` is the device that asks, `first` is the number
	/// that the key of a first list has, `is_device` says whether a session is
	/// there and has these two public keys, and `put_public` saves the text and
	/// signature of an account's public keys, and says whether there is such an account.
	///
	/// # Errors
	///
	/// `changed` if another device was first, `bad_signature` or `bad_input` if it is not
	/// right, and those of the disk.
	pub fn save(
		self ,
		tx: &WriteTx ,
		own: Option<Uuid> ,
		first: u64 ,
		is_device: impl Fn( Uuid , &str , &str ) -> Result<bool> ,
		put_public: impl Fn( Uuid , &str , &str ) -> Result<bool> ,
	) -> Result<bool> {
		let whose = self.whose;
		let before = newest( tx , whose )?;
		self.list
			.follows( before.as_ref() , first , &self.version.text , &self.signature )
			.map_err( Failure::from )?;
		let old = before
			.map( |before| List::read( &before.text , whose ) )
			.transpose()
			.map_err( Failure::from )?;
		let new_secret = old.as_ref().is_none_or( |old| old.sign != self.list.sign );

		// Whoever is taken off the list has seen the secret, so it has to change. Only a
		// device that leaves by itself wipes it.
		let is_taken_off = |id: Uuid| self.list.holder( id ).is_none() && Some( id ) != own;
		if !new_secret
			&& old.as_ref().is_some_and( |old| old.holders.iter().any( |one| is_taken_off( one.id ) ) )
		{
			let problem = "Taking something off the list needs a new key.";
			return Err( Failure::bad_input( "holders" , problem ).into() );
		}

		// Everyone who stays can open the secret, and whoever is gone leaves nothing.
		for holder in &self.list.holders {
			let kept = whose.holder( tx , holder.id )?;
			let sent = self.holders.get( &holder.id ).cloned();
			let is_new = sent.is_some();
			let record = match ( sent , kept ) {
				( Some( mut sent ) , kept ) => {
					// Only the holder itself can make an anchor, and an old one still holds.
					let same = kept.filter( |kept| kept.sign == sent.sign );
					sent.anchor = sent.anchor.or( same.and_then( |kept| kept.anchor ) );
					Some( sent )
				}
				( None , kept ) => kept.filter( |_| !new_secret ) ,
			};
			let Some( record ) = record else {
				let problem = "A holder on the list has no sealed secret.";
				return Err( Failure::bad_input( "holders" , problem ).into() );
			};
			// Only a device remembers the host by itself.
			if holder.kind != HolderKind::Device && record.anchor.is_none() {
				return Err( Failure::bad_input( "anchor" , "anchor is missing." ).into() );
			}
			let seal = read_box_key( &record.seal ).map( |key| key.fingerprint() );
			if record.kind != holder.kind
				|| record.sign != holder.sign
				|| seal.as_ref() != Some( &holder.seal )
			{
				let problem = "A holder is not the one that is on the list.";
				return Err( Failure::bad_input( "holders" , problem ).into() );
			}
			let was_there = old.as_ref().is_some_and( |old| old.holder( holder.id ).is_some() );
			if holder.kind == HolderKind::Device
				&& !was_there && !is_device( holder.id , &record.seal , &record.sign )?
			{
				return Err( Failure::bad_input( "holders" , "A device is not signed in." ).into() );
			}
			// It signs in whoever has it on their list, so it can be on only one.
			if holder.kind != HolderKind::Device
				&& !was_there && whose_holder( tx , holder.id )?.is_some_and( |other| other != whose )
			{
				let problem = "A holder is on the list of somebody else.";
				return Err( Failure::bad_input( "holders" , problem ).into() );
			}
			if is_new {
				tx.put( whose.holders() , &whose.place( holder.id.as_bytes() ) , &record )?;
			}
		}
		for ( place , _ ) in whose.all::<HolderRecord>( tx , whose.holders() )? {
			if self.list.holder( Uuid::from_slice( &place )? ).is_none() {
				tx.delete( whose.holders() , &whose.place( &place ) )?;
			}
		}

		let first = if old.is_none() { first } else { 1 };
		self.save_accounts( tx , new_secret , first , put_public )?;
		tx.put( whose.lists() , &whose.place( &self.list.number.to_be_bytes() ) , &self.version )?;
		Ok( new_secret )
	}

	fn save_accounts(
		&self ,
		tx: &WriteTx ,
		new_secret: bool ,
		first: u64 ,
		put_public: impl Fn( Uuid , &str , &str ) -> Result<bool> ,
	) -> Result<()> {
		let wrong = |problem| Err( Failure::bad_input( "accounts" , problem ).into() );
		let mut newest = BTreeMap::new();
		let mut kept = BTreeSet::new();
		for ( place , _ ) in self.whose.all::<String>( tx , self.whose.keys() )? {
			// They are in the order of their numbers.
			let ( account , number ) = read_place( &place )?;
			newest.insert( account , number );
			kept.insert( ( account , number ) );
		}
		let mut signed = BTreeSet::new();
		for one in &self.accounts {
			let last = newest.get( &one.account ).copied().unwrap_or( first - 1 );
			if one.number == 0 || one.number > last + 1 {
				return wrong( "The number of an account's key is not right." );
			}
			let is_old = kept.remove( &( one.account , one.number ) );
			if is_old && !new_secret {
				return wrong( "An account has that key already." );
			}
			if !is_old {
				newest.insert( one.account , one.number );
			}
			let place = self.whose.place( &place_of( one.account , one.number ) );
			tx.put( self.whose.keys() , &place , &one.key )?;
		}
		// What only the old secret opens would be lost.
		if new_secret && !kept.is_empty() {
			return wrong( "A key of an account is missing." );
		}
		for one in &self.accounts {
			let Some( public ) = &one.public else { continue };
			if newest.get( &one.account ) != Some( &one.number ) {
				return wrong( "Only an account's newest public keys are signed." );
			}
			if !put_public( one.account , &public.text , &public.signature )? {
				return wrong( "There is no such account." );
			}
			signed.insert( one.account );
		}
		if self.accounts.iter().any( |one| !signed.contains( &one.account ) ) {
			return wrong( "The public keys of an account are missing." );
		}
		Ok( () )
	}
}

/// Saves the first key of an account that is made later, and gives the number of the key with the
/// text and the signature of its public halves. A host whose owner has no key needs none.
///
/// # Errors
///
/// `changed` if there is a newer key, `bad_signature` or `bad_input` if it is not right,
/// and those of the disk.
pub( crate ) fn add_account(
	tx: &WriteTx ,
	whose: Whose ,
	input: &Input ,
) -> Result<Option<( u64 , String , String )>> {
	let Some( newest ) = newest( tx , whose )? else { return Ok( None ) };
	let list = List::read( &newest.text , whose ).map_err( Failure::from )?;
	// Every account has a new key along with each new one of theirs.
	if input.optional_number( "number" )?.is_some_and( |number| number != list.key_number ) {
		return Err( Failure::list_changed().into() );
	}
	let AccountKey { account , number , key , public } = read_account( input , &list )?;
	let missing = || Failure::bad_input( "public" , "public is missing." );
	let public = public.ok_or_else( missing )?;
	tx.put( whose.keys() , &whose.place( &place_of( account , number ) ) , &key )?;
	Ok( Some( ( number , public.text , public.signature ) ) )
}

pub( super ) fn read_signature( text: &str ) -> Result<Vec<u8> , Failure> {
	URL_SAFE_NO_PAD.decode( text ).map_err( |_| Failure::bad_signature() )
}

/// Reads the ID that a browser chose for something.
///
/// # Errors
///
/// `bad_input` if it is not one.
pub( crate ) fn read_id( input: &Input ) -> Result<Uuid , Failure> {
	read_id_of( input , "id" )
}

/// The same of any field.
///
/// # Errors
///
/// `bad_input` if it is not one.
pub( crate ) fn read_id_of( input: &Input , name: &str ) -> Result<Uuid , Failure> {
	let wrong = |_| Failure::bad_input( name , "An ID must be a UUID in lowercase." );
	input.text( name )?.parse().map_err( wrong )
}

/// Reads something that only a browser can open, so its form is all there is to check.
///
/// # Errors
///
/// `bad_input` if it is not in base64url or has more than `longest` letters.
pub( crate ) fn read_sealed( input: &Input , name: &str , longest: usize ) -> Result<String , Failure> {
	let text = input.text( name )?;
	if text.len() > longest || URL_SAFE_NO_PAD.decode( text ).map_or( true , |raw| raw.is_empty() ) {
		return Err( Failure::bad_input( name , "This is not something sealed." ) );
	}
	Ok( text.to_owned() )
}

fn read_holder( input: &Input , list: &List ) -> Result<( Uuid , HolderRecord ) , Failure> {
	let id = read_id( input )?;
	let wrong = |problem| Failure::bad_input( "holders" , problem );
	let kind = list.holder( id ).ok_or_else( || wrong( "A holder is not on the list." ) )?.kind;
	let ( seal , sign ) = ( input.text( "box" )? , input.text( "sign" )? );
	if read_box_key( seal ).is_none() || read_sign_key( sign ).is_none() {
		return Err( wrong( "The keys of a holder are not good." ) );
	}
	let has_anchor = kind != HolderKind::Device && input.value( "anchor" ).is_some();
	let anchor = has_anchor.then( || read_sealed( input , "anchor" , LONGEST_KEY ) ).transpose()?;
	let key = read_sealed( input , "key" , LONGEST_KEY )?;
	Ok( ( id , HolderRecord { kind , seal: seal.to_owned() , sign: sign.to_owned() , key , anchor } ) )
}

fn read_account( input: &Input , list: &List ) -> Result<AccountKey , Failure> {
	let account = read_id( input )?;
	let number = input.optional_number( "number" )?;
	let number = number.ok_or_else( || Failure::bad_input( "number" , "number is missing." ) )?;
	let key = read_sealed( input , "key" , LONGEST_KEY )?;
	let public = match input.optional_text( "public" )? {
		None => None ,
		Some( text ) => {
			let wrong =
				|| Failure::bad_input( "public" , "The public keys of an account are not good." );
			let signature = input.text( "signature" )?;
			let read: AccountPublic = serde_json::from_str( text ).map_err( |_| wrong() )?;
			if read.keys().is_none() || ( read.account , read.number ) != ( account , number ) {
				return Err( wrong() );
			}
			list.signer()?
				.check( &Statement::account_public( text ) , &read_signature( signature )? )
				.map_err( |_| Failure::bad_signature() )?;
			Some( Version { text: text.to_owned() , signature: signature.to_owned() } )
		}
	};
	Ok( AccountKey { account , number , key , public } )
}
