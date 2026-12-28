//! Docs that the host opens by itself, although they are end-to-end. The owner picked that for
//! everybody who has them, and their browsers sealed the keys of the collections for the host.
//! It can read with these, and never sign as a person: what a lambda changes, the lambda signs.

use std::cell::RefCell;
use std::collections::{ BTreeMap , BTreeSet , HashMap };
use std::rc::Rc;
use std::sync::Arc;

use anyhow::{ Context as _ , Result };
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use jiff::Timestamp;
use serde::{ Deserialize , Serialize };
use zeroize::{ Zeroize as _ , Zeroizing };

use super::opened::ByKey;
use super::query::each_doc;
use super::{ Docs , Meta , doc_place };
use crate::encryption::{
	CollectionKey , DocKey , InstanceKeys , SignKey , Statement , Uuid , WRAPPED_KEY_SIZE , WrappedFor ,
	open_body , open_escrow , seal_escrow , unwrap_for_collection , wrap_for_collection ,
};
use crate::json::Json;
use crate::lists;
use crate::people::Instance;
use crate::pick::Follows;
use crate::store::{ DOC_META , ESCROW , Tx , WriteTx };
use crate::wire::{ Call , Failure , Input , Reach };

/// How many keys of single docs one answer asks for.
const MOST: usize = 1000;

/// What a browser seals for one key of an account, or one secret of a list. All of the keys are in
/// base64url.
#[ derive( Clone , Default , Serialize , Deserialize ) ]
#[ serde( deny_unknown_fields ) ]
struct Given {
	/// By the collection, what wraps the keys of its docs.
	collections: BTreeMap<Uuid , String> ,
	/// By the doc, the keys of those that a lambda made. They are sealed in another way.
	docs: BTreeMap<Uuid , String> ,
}

/// The same as it is kept: sealed for the instance.
#[ derive( Clone , Debug , Serialize , Deserialize ) ]
struct Kept {
	sealed: String ,
}

impl Drop for Given {
	fn drop( &mut self ) {
		self.collections.values_mut().chain( self.docs.values_mut() ).for_each( |key| key.zeroize() );
	}
}

fn place_of( whose: Uuid , number: u64 ) -> Vec<u8> {
	[ whose.as_bytes() , &number.to_be_bytes()[ .. ] ].concat()
}

fn read_place( place: &[ u8 ] ) -> Result<( Uuid , u64 )> {
	let ( whose , number ) = place.split_at_checked( 16 ).context( "the place of sealed keys" )?;
	Ok( ( Uuid::from_slice( whose )? , u64::from_be_bytes( number.try_into()? ) ) )
}

impl Given {
	fn open( keys: &InstanceKeys , instance: Uuid , place: &[ u8 ] , sealed: &str ) -> Result<Self> {
		let ( whose , number ) = read_place( place )?;
		let raw = URL_SAFE_NO_PAD.decode( sealed )?;
		let raw = open_escrow( &keys.escrow() , instance , whose , number , &raw )
			.context( "the keys that are sealed for the host" )?;
		serde_json::from_slice( &raw ).context( "the keys for the host" )
	}

	fn seal( &self , keys: &InstanceKeys , instance: Uuid , place: &[ u8 ] ) -> Result<Kept> {
		let ( whose , number ) = read_place( place )?;
		let raw = Zeroizing::new( serde_json::to_vec( self )? );
		let sealed = seal_escrow( &keys.escrow().public() , instance , whose , number , &raw );
		Ok( Kept { sealed: URL_SAFE_NO_PAD.encode( sealed ) } )
	}

	fn collection( &self , id: Uuid ) -> Option<CollectionKey> {
		CollectionKey::read( URL_SAFE_NO_PAD.decode( self.collections.get( &id )?.as_str() ).ok()? )
	}
}

/// Whose keys open a doc: the list that it is under, or else the account that has it.
pub( super ) fn source_of( meta: &Meta ) -> Option<( Uuid , WrappedFor )> {
	let sealed = meta.sealed.as_ref()?;
	Some( match meta.list {
		Some( under ) => ( under.list , WrappedFor::List( under.list , under.secret ) ) ,
		None => ( meta.owner , WrappedFor::Account( sealed.key_number ) ) ,
	})
}

pub( super ) const fn number_of( whose: WrappedFor ) -> u64 {
	match whose {
		WrappedFor::Account( number ) | WrappedFor::List( _ , number ) => number ,
	}
}

/// Whether the owner picked that the host can open what this account or everybody on this list
/// has.
fn is_open( tx: &Tx , follows: &Follows , whose: Uuid ) -> Result<bool> {
	Ok( follows.opens( whose ) || follows.opens_all( &lists::accounts_in( tx , whose )? ) )
}

/// The keys that were opened already, by whose they are and their number.
type Opened = HashMap<( Uuid , u64 ) , Option<Rc<Given>>>;

/// What one call of a lambda can open with these keys, and one request with an API key also with that
/// key.
pub( super ) struct Escrow<'a> {
	tx: &'a Tx ,
	instance: &'a Instance ,
	follows: Arc<Follows> ,
	lambda: Uuid ,
	opened: RefCell<Opened> ,
	/// What the API key of the request opens.
	pub by_key: Option<ByKey<'a>> ,
}

impl<'a> Escrow<'a> {
	/// There is none for a page, for somebody without an account, or if nothing opens here: the
	/// owner did not pick it for anybody, and no account signed anything for this API key.
	pub fn of( tx: &'a Tx , instance: &'a Instance , reach: &Reach ) -> Result<Option<Rc<Self>>> {
		if reach.run.is_none() && reach.key.is_none() || reach.visit.is_some() {
			return Ok( None );
		}
		let ( follows , by_key ) = ( instance.follows() , ByKey::of( tx , reach )? );
		if !follows.opens_any() && by_key.is_none() {
			return Ok( None );
		}
		let ( lambda , opened ) = ( reach.piece , RefCell::default() );
		Ok( Some( Rc::new( Self { tx , instance , follows , lambda , opened , by_key } ) ) )
	}

	/// The keys of an account or a list, if they are here and may still be used.
	fn given( &self , whose: Uuid , number: u64 ) -> Result<Option<Rc<Given>>> {
		if let Some( found ) = self.opened.borrow().get( &( whose , number ) ) {
			return Ok( found.clone() );
		}
		let place = place_of( whose , number );
		let found = match self.tx.get::<Kept>( ESCROW , &place )? {
			Some( kept ) if is_open( self.tx , &self.follows , whose )? => {
				let given =
					Given::open( &self.instance.keys , self.instance.id , &place , &kept.sealed )?;
				Some( Rc::new( given ) )
			}
			_ => None ,
		};
		self.opened.borrow_mut().insert( ( whose , number ) , found.clone() );
		Ok( found )
	}

	/// The key of an end-to-end doc, if the host can open it.
	pub fn key( &self , collection: Uuid , doc: Uuid , meta: &Meta ) -> Result<Option<DocKey>> {
		let own = self.own_key( collection , doc , meta )?;
		match &self.by_key {
			Some( by_key ) if own.is_none() => by_key.key( collection , doc , meta ) ,
			_ => Ok( own ) ,
		}
	}

	/// The same for a doc that is about to be changed.
	pub fn key_to_change(
		&self ,
		collection: Uuid ,
		doc: Uuid ,
		meta: &Meta ,
	) -> Result<Option<DocKey>> {
		if let Some( key ) = self.own_key( collection , doc , meta )? {
			return Ok( Some( key ) );
		}
		let Some( by_key ) = &self.by_key else { return Ok( None ) };
		if !by_key.may_change( collection ) {
			return Err( Failure::key_not_allowed( "This key can only read that." ).into() );
		}
		by_key.key( collection , doc , meta )
	}

	/// What signs a change instead of the lambda: the API key, for a doc that only it opens, or for
	/// a new one that the host could not open.
	pub fn signs_by_key(
		&self ,
		( account , collection ): ( Uuid , Uuid ) ,
		old: Option<( Uuid , &Meta )> ,
	) -> Result<Option<&ByKey<'a>>> {
		let Some( by_key ) = &self.by_key else { return Ok( None ) };
		let is_own = match old {
			Some( ( doc , meta ) ) => self.own_key( collection , doc , meta )?.is_some() ,
			None => self.wraps_new( account , collection )?.is_some() ,
		};
		Ok( ( !is_own && by_key.may_change( collection ) ).then_some( by_key ) )
	}

	/// What wraps the keys of new docs that the host can open, with the number of the account's key.
	fn wraps_new( &self , account: Uuid , collection: Uuid ) -> Result<Option<( CollectionKey , u64 )>> {
		let Some( number ) = self.number_of( account )? else { return Ok( None ) };
		let given = self.given( account , number )?;
		Ok( given.and_then( |given| given.collection( collection ) ).map( |wraps| ( wraps , number ) ) )
	}

	/// The key of a doc that opens without an API key.
	pub fn own_key( &self , collection: Uuid , doc: Uuid , meta: &Meta ) -> Result<Option<DocKey>> {
		let Some( ( whose , wrapped_for ) ) = source_of( meta ) else { return Ok( None ) };
		let Some( given ) = self.given( whose , number_of( wrapped_for ) )? else { return Ok( None ) };
		open_key( &given , collection , doc , meta , wrapped_for )
	}

	/// What a new doc of an account gets: its key, that key wrapped as a browser does it, and the
	/// number of the account's key.
	pub fn make(
		&self ,
		account: Uuid ,
		collection: Uuid ,
		doc: Uuid ,
	) -> Result<Option<( DocKey , Vec<u8> , u64 )>> {
		let Some( ( wraps , number ) ) = self.wraps_new( account , collection )? else {
			return Ok( None );
		};
		let key = DocKey::random();
		let whose = WrappedFor::Account( number );
		let wrapped = wrap_for_collection( &wraps , collection , doc , whose , &key );
		Ok( Some( ( key , wrapped , number ) ) )
	}

	/// The number of the newest key of an account that the host has something of.
	pub fn number_of( &self , account: Uuid ) -> Result<Option<u64>> {
		let place = self.tx.places( ESCROW , account.as_bytes() , None , usize::MAX )?.pop();
		place.map( |place| Ok( read_place( &place )?.1 ) ).transpose()
	}

	/// What signs the changes of the lambda, or those with an API key in docs that the host can open
	/// anyway.
	pub fn signer( &self ) -> SignKey {
		self.instance.keys.lambda( self.lambda )
	}
}

/// Signs a change or its note, in base64url.
pub( super ) fn sign( signer: &SignKey , statement: &Statement ) -> String {
	URL_SAFE_NO_PAD.encode( signer.sign( statement ) )
}

fn open_key(
	given: &Given ,
	collection: Uuid ,
	doc: Uuid ,
	meta: &Meta ,
	whose: WrappedFor ,
) -> Result<Option<DocKey>> {
	if let Some( key ) = given.docs.get( &doc ) {
		let wrapped = URL_SAFE_NO_PAD.decode( &meta.key )?;
		if wrapped.len() != WRAPPED_KEY_SIZE {
			return Ok( URL_SAFE_NO_PAD.decode( key.as_str() ).ok().and_then( DocKey::read ) );
		}
	}
	let Some( key ) = given.collection( collection ) else { return Ok( None ) };
	let wrapped = URL_SAFE_NO_PAD.decode( &meta.key )?;
	Ok( unwrap_for_collection( &key , collection , doc , whose , &wrapped ).ok() )
}

/// Whether the first of two keys for a collection is better: the other one opens none of the docs
/// of this source, and it does open one.
fn is_better(
	tx: &Tx ,
	( new , old ): ( &Given , &Given ) ,
	collection: Uuid ,
	whose: Uuid ,
	number: u64 ,
) -> Result<bool> {
	let ( mut opens_new , mut opens_old ) = ( false , false );
	each_doc( tx , collection , |doc , meta| {
		let Some( ( source , wrapped_for ) ) = source_of( &meta ) else { return Ok( () ) };
		if opens_old || ( source , number_of( wrapped_for ) ) != ( whose , number ) {
			return Ok( () );
		}
		let wrapped = URL_SAFE_NO_PAD.decode( &meta.key )?;
		let opens = |given: &Given| {
			given.collection( collection ).is_some_and( |key| {
				unwrap_for_collection( &key , collection , doc , wrapped_for , &wrapped ).is_ok()
			})
		};
		( opens_new , opens_old ) = ( opens_new || opens( new ) , opens( old ) );
		Ok( () )
	})?;
	Ok( opens_new && !opens_old )
}

/// Whether a key opens a doc as it is now.
fn opens_doc( tx: &Tx , collections: &[ Uuid ] , doc: Uuid , key: &str ) -> Result<bool> {
	let Some( key ) = URL_SAFE_NO_PAD.decode( key ).ok().and_then( DocKey::read ) else {
		return Ok( false );
	};
	for collection in collections {
		let place = doc_place( *collection , doc );
		if let Some( meta ) = tx.get::<Meta>( DOC_META , &place )?
			&& let Some( body ) = tx.body( &place )?
		{
			return Ok( open_body( &key , doc , meta.revision , &body ).is_ok() );
		}
	}
	Ok( false )
}

/// What the host still needs of one account or list.
#[ derive( Default ) ]
struct Wanted {
	collections: BTreeSet<Uuid> ,
	/// Those of them for which it has a key that does not open a doc.
	wrong: BTreeSet<Uuid> ,
	docs: Vec<Json> ,
}

impl Docs {
	pub( super ) fn show_wanted( &self , call: &Call , _: &Input ) -> Result<Json> {
		let reach = call.reach()?;
		let newest = self.people.number_of_key( reach.account )?;
		Self::wanted( &*self.instance( reach )? , reach.account , newest )
	}

	pub( super ) fn save_escrow( &self , call: &Call , input: &Input ) -> Result<Json> {
		let reach = call.reach()?;
		let newest = self.people.number_of_key( reach.account )?;
		Self::take_escrow( &*self.instance( reach )? , reach.account , newest , input )?;
		Ok( Json::Null )
	}

	/// What a browser of an account still has to seal for the host. Nothing, unless the owner
	/// picked that the host can open the account's docs.
	fn wanted( instance: &Instance , account: Uuid , newest: Option<u64> ) -> Result<Json> {
		let follows = instance.follows();
		let nothing = Json::object( [ ( "keys" , Json::List( Vec::new() ) ) ] );
		if !follows.opens( account ) {
			return Ok( nothing );
		}
		let mut wanted = BTreeMap::<( Uuid , u64 ) , Wanted>::new();
		instance.database.view( |tx| {
			let mut own = HashMap::from( [ ( account , true ) ] );
			for ( _ , list ) in lists::of_account( tx , account )? {
				own.insert( list , is_open( tx , &follows , list )? );
			}
			let mut count = 0;
			let given = RefCell::<HashMap<_ , Option<Given>>>::default();
			for collection in instance.collections.all() {
				if let Some( number ) = newest {
					wanted
						.entry( ( account , number ) )
						.or_default()
						.collections
						.insert( collection.id );
				}
				each_doc( tx , collection.id , |doc , meta| {
					let Some( ( whose , wrapped_for ) ) = source_of( &meta ) else { return Ok( () ) };
					if meta.is_gone_for_good() || own.get( &whose ) != Some( &true ) {
						return Ok( () );
					}
					let number = number_of( wrapped_for );
					let place = place_of( whose , number );
					let mut given = given.borrow_mut();
					if !given.contains_key( &place ) {
						let kept: Option<Kept> = tx.get( ESCROW , &place )?;
						let opened = kept
							.map( |kept| {
								Given::open(
									&instance.keys ,
									instance.id ,
									&place ,
									&kept.sealed ,
								)
							})
							.transpose()?;
						given.insert( place.clone() , opened );
					}
					let known = given.get( &place ).and_then( Option::as_ref );
					let has = match known {
						Some( known ) => {
							open_key( known , collection.id , doc , &meta , wrapped_for )?
								.is_some()
						}
						None => false ,
					};
					if has {
						return Ok( () );
					}
					let one = wanted.entry( ( whose , number ) ).or_default();
					one.collections.insert( collection.id );
					let is_wrapped =
						URL_SAFE_NO_PAD.decode( &meta.key )?.len() == WRAPPED_KEY_SIZE;
					if is_wrapped {
						one.wrong.insert( collection.id );
					}
					if !is_wrapped && count < MOST {
						count += 1;
						one.docs.push( Json::object( [
							( "collection" , collection.id.into() ) ,
							( "uuid" , doc.into() ) ,
							( "key" , meta.key.as_str().into() ) ,
						]));
					}
					Ok( () )
				})?;
			}
			for ( ( whose , number ) , one ) in &mut wanted {
				let place = place_of( *whose , *number );
				if let Some( kept ) = tx.get::<Kept>( ESCROW , &place )? {
					let known =
						Given::open( &instance.keys , instance.id , &place , &kept.sealed )?;
					one.collections.retain( |id| {
						one.wrong.contains( id ) || !known.collections.contains_key( id )
					});
				}
			}
			Ok( () )
		})?;
		wanted.retain( |_ , one| !one.collections.is_empty() || !one.docs.is_empty() );
		if wanted.is_empty() {
			return Ok( nothing );
		}
		let keys = wanted.into_iter().map( |( ( whose , number ) , one )| {
			let kind = if whose == account { "account" } else { "list" };
			let collections = one.collections.into_iter().map( Json::from ).collect();
			Json::object( [
				( kind , whose.into() ) ,
				( "number" , number.into() ) ,
				( "collections" , Json::List( collections ) ) ,
				( "docs" , Json::List( one.docs ) ) ,
			])
		});
		let seal = URL_SAFE_NO_PAD.encode( instance.keys.escrow().public().as_bytes() );
		Ok( Json::object( [
			( "instance" , instance.id.into() ) ,
			( "box" , seal.into() ) ,
			( "keys" , Json::List( keys.collect() ) ) ,
		]))
	}

	/// Saves what a browser of an account sealed for the host, beside what is there already.
	fn take_escrow(
		instance: &Instance ,
		account: Uuid ,
		newest: Option<u64> ,
		input: &Input ,
	) -> Result<()> {
		let collections: Vec<_> = instance.collections.all().iter().map( |one| one.id ).collect();
		let follows = instance.follows();
		instance.database.update( |tx| {
			for one in input.objects( "keys" )? {
				let wrong = || Failure::bad_input( "keys" , "These are not keys for the host." );
				let whose: Uuid = one.text( "id" )?.parse().map_err( |_| wrong() )?;
				let number = one.optional_number( "number" )?.filter( |number| *number > 0 );
				let number = number.ok_or_else( wrong )?;
				let is_own = whose == account
					|| lists::of_account( tx , account )?.iter().any( |( _ , list )| *list == whose );
				if !is_own || !is_open( tx , &follows , whose )? {
					return Err(
						Failure::pick_not_allowed( "The host cannot open these docs." ).into()
					);
				}
				// Keys for a secret that there is not yet could only be wrong.
				let last = if whose == account {
					newest
				} else {
					lists::find( tx , whose )?.map( |( _ , list )| list.secret.number )
				};
				if last.is_none_or( |last| number > last ) {
					return Err( wrong().into() );
				}
				let place = place_of( whose , number );
				let new = Given::open( &instance.keys , instance.id , &place , one.text( "sealed" )? );
				let mut new = new.map_err( |_| wrong() )?;
				let mut wrong_docs = Vec::new();
				for ( doc , key ) in &new.docs {
					if !opens_doc( tx , &collections , *doc , key )? {
						wrong_docs.push( *doc );
					}
				}
				new.docs.retain( |doc , _| !wrong_docs.contains( doc ) );
				if let Some( kept ) = tx.get::<Kept>( ESCROW , &place )? {
					let mut old =
						Given::open( &instance.keys , instance.id , &place , &kept.sealed )?;
					// What came first stays, so that nobody on a list can spoil it for the others,
					// unless it opens nothing.
					let mut better = Vec::new();
					for ( id , key ) in &new.collections {
						if old.collections.get( id ).is_some_and( |kept| kept != key )
							&& is_better( tx , ( &new , &old ) , *id , whose , number )?
						{
							better.push( *id );
						}
					}
					let mut kept = std::mem::take( &mut old.collections );
					kept.retain( |id , _| !better.contains( id ) );
					new.collections.extend( kept );
					new.docs.extend( std::mem::take( &mut old.docs ) );
				}
				tx.put( ESCROW , &place , &new.seal( &instance.keys , instance.id , &place )? )?;
			}
			Ok( () )
		})
	}
}

/// The accounts whose keys the host has and may not keep, now that the owner picked something else.
pub( crate ) fn accounts_to_close( tx: &Tx , follows: &Follows ) -> Result<BTreeSet<Uuid>> {
	let mut found = BTreeSet::new();
	for place in tx.places( ESCROW , &[] , None , usize::MAX )? {
		let ( whose , _ ) = read_place( &place )?;
		if lists::find( tx , whose )?.is_none() && !follows.opens( whose ) {
			found.insert( whose );
		}
	}
	Ok( found )
}

/// Whether there is anything that `close` would delete.
pub( crate ) fn has_to_close( tx: &Tx , follows: &Follows ) -> Result<bool> {
	for place in tx.places( ESCROW , &[] , None , usize::MAX )? {
		if !is_open( tx , follows , read_place( &place )?.0 )? {
			return Ok( true );
		}
	}
	Ok( false )
}

/// Deletes the keys that the host may not have any more. The lists among them need a new secret,
/// so that a copy of these keys opens nothing that comes later.
pub( crate ) fn close( tx: &WriteTx , follows: &Follows , now: Timestamp ) -> Result<()> {
	for place in tx.places( ESCROW , &[] , None , usize::MAX )? {
		let ( whose , _ ) = read_place( &place )?;
		if is_open( tx , follows , whose )? {
			continue;
		}
		tx.delete( ESCROW , &place )?;
		if lists::find( tx , whose )?.is_some() {
			lists::mark_due( tx , whose , now )?;
		}
	}
	Ok( () )
}

/// Seals all of them for another `secret.key`.
pub( super ) fn reseal(
	from: &Tx ,
	out: &WriteTx ,
	instance: Uuid ,
	old: &InstanceKeys ,
	new: &InstanceKeys ,
) -> Result<()> {
	for ( place , kept ) in from.all::<Kept>( ESCROW )? {
		let given = Given::open( old , instance , &place , &kept.sealed )?;
		out.put( ESCROW , &place , &given.seal( new , instance , &place )? )?;
	}
	Ok( () )
}

/// How many docs of a collection are different with another pick.
#[ derive( Clone , Copy , Debug , Default , PartialEq , Eq ) ]
pub( crate ) struct Moves {
	/// Those that the host can read, and that browsers would close.
	pub closes: u64 ,
	/// Those that the host cannot open, and could.
	pub opens: u64 ,
	/// Those that it can open, and could not any more.
	pub shuts: u64 ,
}

impl Moves {
	pub fn is_nothing( &self ) -> bool {
		*self == Self::default()
	}
}

/// What would become different with another pick, by the collection.
pub( crate ) fn preview(
	instance: &Instance ,
	old: &Follows ,
	new: &Follows ,
) -> Result<BTreeMap<Uuid , Moves>> {
	instance.database.view( |tx| {
		let mut found = BTreeMap::new();
		let mut known = HashMap::new();
		for collection in instance.collections.all() {
			let mut moves = Moves::default();
			each_doc( tx , collection.id , |_ , meta| {
				if meta.is_gone_for_good() {
					return Ok( () );
				}
				let Some( ( whose , _ ) ) = source_of( &meta ) else {
					moves.closes +=
						u64::from( new.closes( meta.owner ) && !old.closes( meta.owner ) );
					return Ok( () );
				};
				let ( was , is ) = match known.get( &whose ) {
					Some( both ) => *both ,
					None => {
						let both = ( is_open( tx , old , whose )? , is_open( tx , new , whose )? );
						known.insert( whose , both );
						both
					}
				};
				moves.opens += u64::from( is && !was );
				moves.shuts += u64::from( was && !is );
				Ok( () )
			})?;
			found.insert( collection.id , moves );
		}
		Ok( found )
	})
}
