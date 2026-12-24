//! What a call has when its lambda may open end-to-end docs: their keys, and the permit of
//! the account that says which of them it may change. All of it is only in memory, and is
//! wiped when the call ends.

use std::collections::{ HashMap , HashSet };
use std::fmt;
use std::sync::{ Arc , Mutex , MutexGuard , PoisonError };

use anyhow::Result;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use jiff::Timestamp;
use serde::Deserialize;

use crate::encryption::{
	BoxPublicKey , DocChange , DocKey , DocNote , SignKey , Statement , Uuid , made_doc_id ,
	seal_doc_key_for_account , short_hash ,
};
use crate::json::{ Json , Object };
use crate::owner::AccountKeys;
use crate::people::Instance;
use crate::pieces::Piece;
use crate::wire::{ Access , Failure , Input , Reach };

/// How many docs one call can open.
const MOST: usize = 10_000;

/// The keys and the permit of one call.
pub struct Keyed {
	/// Stands for exactly this permit. Docs that the lambda changed name it.
	pub id: Uuid ,
	/// The permit as the account signed it.
	pub text: String ,
	/// In Base64url.
	pub signature: String ,
	/// Which key of the account signed it. New docs get their keys sealed to the same.
	pub key_number: u64 ,
	permit: Arc<Permit> ,
	/// The key of the lambda in the permit, which covers what that one calls too.
	signer: Arc<SignKey> ,
	account: BoxPublicKey ,
	/// The collections in which the lambda may change something, as far as the permit goes.
	writes: HashSet<Uuid> ,
	/// What the lambda has that called this one, if one did.
	above: Option<Arc<Self>> ,
	/// By the UUIDs of the collection and the doc.
	keys: Mutex<HashMap<( Uuid , Uuid ) , DocKey>> ,
}

/// What an account signs for one call.
#[ derive( Deserialize ) ]
#[ serde( deny_unknown_fields ) ]
struct Permit {
	/// Its full name.
	lambda: String ,
	/// Its public key, in Base64url.
	sign: String ,
	instance: Uuid ,
	account: Uuid ,
	action: Uuid ,
	/// Until when the call can start.
	ends: Timestamp ,
	collections: HashMap<Uuid , Rights> ,
}

/// What the lambda may change in one collection.
#[ derive( Deserialize ) ]
#[ serde( deny_unknown_fields ) ]
struct Rights {
	/// With the revision that each doc had when the account signed this, and the short hash of
	/// its sealed key. Devices use them to tell a change of this call from a later one.
	change: HashMap<Uuid , ( u64 , Uuid )> ,
	create: bool ,
}

/// Keeps the keys and the permit out of every log.
impl fmt::Debug for Keyed {
	fn fmt( &self , out: &mut fmt::Formatter<'_> ) -> fmt::Result {
		write!( out , "[keyed {}]" , self.id )
	}
}

impl PartialEq for Keyed {
	fn eq( &self , other: &Self ) -> bool {
		self.id == other.id
	}
}

impl Eq for Keyed {}

impl Keyed {
	/// Reads what the shell sent for a call, if it sent something. `newest` are the newest
	/// keys of the account. With the lambda is the name that its caller lists it by.
	///
	/// # Errors
	///
	/// If the account did not sign it, or signed it for something else.
	pub fn read(
		action: Uuid ,
		reach: &Reach ,
		( lambda , called ): ( &Piece , &str ) ,
		instance: &Instance ,
		newest: Option<&AccountKeys> ,
		input: &Input ,
	) -> Result<Option<Self> , Failure> {
		let docs = match input.value( "docs" ) {
			None => return Ok( None ) ,
			Some( Json::Object( docs ) ) => Input::from( docs.clone() ) ,
			Some( _ ) => return Err( Failure::bad_input( "docs" , "docs must be an object." ) ) ,
		};
		let newest = newest.ok_or_else( Failure::bad_signature )?;
		let ( text , signature ) = ( docs.text( "permit" )? , docs.text( "signature" )? );
		if docs.optional_number( "key_number" )? != Some( newest.number ) {
			return Err( Failure::other_account_key( newest.number ) );
		}
		let raw = URL_SAFE_NO_PAD.decode( signature ).map_err( |_| Failure::bad_signature() )?;
		newest
			.sign
			.check( &Statement::lambda_permit( text ) , &raw )
			.map_err( |_| Failure::bad_signature() )?;

		let permit: Permit = serde_json::from_str( text )
			.map_err( |_| Failure::bad_input( "docs" , "This is not a permit." ) )?;
		let signer = instance.keys.lambda( lambda.id );
		let fits = permit.lambda == called
			&& permit.sign == URL_SAFE_NO_PAD.encode( signer.public().as_bytes() )
			&& permit.instance == instance.id
			&& permit.account == reach.account
			&& permit.action == action;
		if !fits {
			return Err( Failure::not_allowed( "The permit is for something else." ) );
		}
		if permit.ends <= Timestamp::now() {
			return Err( Failure::not_allowed( "The permit has ended." ) );
		}

		// Only what both the page and the lambda list.
		let mut allowed = HashMap::new();
		for ( name , own ) in &lambda.collections {
			let found = instance.collections.find( name );
			if let ( Some( access ) , Some( found ) ) = ( reach.collections.get( name ) , found ) {
				allowed.insert( found.id , *access.min( own ) );
			}
		}
		for ( collection , rights ) in &permit.collections {
			let writes = rights.create || !rights.change.is_empty();
			if writes && allowed.get( collection ) != Some( &Access::Write ) {
				let message = "The page and the lambda cannot both write there.";
				return Err( Failure::not_allowed( message ) );
			}
		}
		let keys = read_keys( docs.value( "keys" ) )?;
		if keys.keys().any( |( collection , _ )| !allowed.contains_key( collection ) ) {
			let message = "The page and the lambda do not both list that collection.";
			return Err( Failure::not_allowed( message ) );
		}
		Ok( Some( Self {
			id: short_hash( text ) ,
			text: text.to_owned() ,
			signature: signature.to_owned() ,
			key_number: newest.number ,
			writes: permit.collections.keys().copied().collect() ,
			permit: Arc::new( permit ) ,
			signer: Arc::new( signer ) ,
			account: newest.seal.clone() ,
			above: None ,
			keys: Mutex::new( keys ) ,
		} ) )
	}

	/// Makes what a lambda gets that this one calls: the keys of the docs that it names, by
	/// their collections.
	///
	/// # Errors
	///
	/// If this one does not have such a key itself, or the other one does not list the
	/// collection.
	pub fn below(
		self: &Arc<Self> ,
		lambda: &Piece ,
		instance: &Instance ,
		named: HashMap<Uuid , Vec<Uuid>> ,
	) -> Result<Self , Failure> {
		let listed: HashMap<_ , _> = lambda
			.collections
			.iter()
			.filter_map( |( name , access )| Some( ( instance.collections.find( name )?.id , *access ) ) )
			.collect();
		let mut keys = HashMap::new();
		let mut writes = HashSet::new();
		for ( collection , docs ) in named {
			let Some( access ) = listed.get( &collection ) else {
				let message = "The lambda does not list the collection of these docs.";
				return Err( Failure::not_allowed( message ) );
			};
			if *access == Access::Write && self.writes.contains( &collection ) {
				writes.insert( collection );
			}
			for doc in docs {
				let key = self.key( collection , doc ).ok_or_else( Failure::no_key_to_pass )?;
				keys.insert( ( collection , doc ) , key );
			}
		}
		Ok( Self {
			id: self.id ,
			text: self.text.clone() ,
			signature: self.signature.clone() ,
			key_number: self.key_number ,
			permit: Arc::clone( &self.permit ) ,
			signer: Arc::clone( &self.signer ) ,
			account: self.account.clone() ,
			writes ,
			above: Some( Arc::clone( self ) ) ,
			keys: Mutex::new( keys ) ,
		} )
	}

	/// The key of a doc, if this call has it.
	#[ must_use ]
	pub fn key( &self , collection: Uuid , doc: Uuid ) -> Option<DocKey> {
		self.lock().get( &( collection , doc ) ).cloned()
	}

	/// Whether the lambda may change a doc. It may always change one that it made in this
	/// call.
	#[ must_use ]
	pub fn may_change( &self , collection: Uuid , doc: Uuid , id: &str ) -> bool {
		let rights = self.permit.collections.get( &collection );
		rights.filter( |_| self.writes.contains( &collection ) ).is_some_and( |rights| {
			rights.change.contains_key( &doc )
				|| rights.create && made_doc_id( self.permit.action , collection , id ) == doc
		} )
	}

	/// Gives a new doc its UUID, its key, and that key sealed for the account. There is none
	/// if the lambda may not add docs there.
	#[ must_use ]
	pub fn make( &self , collection: Uuid , id: &str ) -> Option<( Uuid , DocKey , Vec<u8> )> {
		if !self.writes.contains( &collection ) || !self.permit.collections.get( &collection )?.create
		{
			return None;
		}
		let doc = made_doc_id( self.permit.action , collection , id );
		let key = DocKey::random();
		let sealed =
			seal_doc_key_for_account( &self.account , collection , doc , self.key_number , &key );
		// Those that called this one get its ID with the answer, and can open it too.
		let mut has = Some( self );
		while let Some( keyed ) = has {
			keyed.lock().insert( ( collection , doc ) , key.clone() );
			has = keyed.above.as_deref();
		}
		Some( ( doc , key , sealed ) )
	}

	/// Signs a change for the lambda, in Base64url.
	#[ must_use ]
	pub fn sign( &self , change: &DocChange<'_> ) -> String {
		URL_SAFE_NO_PAD.encode( self.signer.sign( &Statement::doc_change( change ) ) )
	}

	/// The same for the note about it.
	pub fn sign_note( &self , note: &DocNote<'_> ) -> String {
		URL_SAFE_NO_PAD.encode( self.signer.sign( &Statement::doc_undo( note ) ) )
	}

	fn lock( &self ) -> MutexGuard<'_ , HashMap<( Uuid , Uuid ) , DocKey>> {
		// A panic cannot leave the list half changed.
		self.keys.lock().unwrap_or_else( PoisonError::into_inner )
	}
}

/// Reads the keys of docs, which are in one object for each collection.
fn read_keys( keys: Option<&Json> ) -> Result<HashMap<( Uuid , Uuid ) , DocKey> , Failure> {
	let wrong = || Failure::bad_input( "docs" , "These are not the keys of docs." );
	let object = |value: &'_ Json| -> Result<Object , Failure> {
		match value {
			Json::Object( object ) => Ok( object.clone() ) ,
			_ => Err( wrong() ) ,
		}
	};
	let mut read = HashMap::new();
	for ( collection , docs ) in object( keys.ok_or_else( wrong )? )? {
		let collection = collection.parse().map_err( |_| wrong() )?;
		for ( doc , key ) in object( &docs )? {
			let Json::Text( key ) = key else { return Err( wrong() ) };
			let key = URL_SAFE_NO_PAD.decode( key ).ok().and_then( DocKey::read );
			let doc = doc.parse().map_err( |_| wrong() )?;
			read.insert( ( collection , doc ) , key.ok_or_else( wrong )? );
		}
	}
	if read.len() > MOST {
		return Err( Failure::too_big( MOST as u64 , read.len() as u64 ) );
	}
	Ok( read )
}
