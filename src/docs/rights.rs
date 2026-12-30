//! What accounts signed for their API keys, and the keys of collections that their browsers sealed
//! for them. The host keeps both, and can open neither without the secret of the key.

use std::cell::RefCell;
use std::collections::{ BTreeMap , BTreeSet , HashMap , HashSet };

use anyhow::{ Context as _ , Result };
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{ Deserialize , Serialize };

use super::adding::wanted_of;
use super::escrow::{ number_of , source_of };
use super::query::each_doc;
use super::sealed::{ Confirmed , feed_place , read_bytes , read_number , state_of };
use super::{ Docs , Meta , collection , doc_place , is_there , knows };
use crate::api_keys::rights::{ Right , RightKind , RightsList , Wrong };
use crate::collections::Collection;
use crate::encryption::{ DocChange , Statement , SubkeyOf , Uuid , WRAPPED_KEY_SIZE };
use crate::json::Json;
use crate::lists::{ self , Sight };
use crate::owner::AccountKeys;
use crate::people::Instance;
use crate::pick::Reaches;
use crate::store::{ DOC_META , KEY_SUBKEYS , RIGHTS , RIGHTS_LISTS , Tx , WriteTx };
use crate::wire::{ Access , Call , Failure , Input };

/// How many docs one answer names that have to be signed anew, and how many keys of single docs it
/// asks for.
const MOST: usize = 500;
/// How many sealed keys come with one request.
const MOST_SEALED: usize = 5000;
/// How long one of them is at most, in Base64url.
const LONGEST: usize = 2000;

/// A text that an account signed.
#[ derive( Clone , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
pub( super ) struct SignedText {
	pub text: String ,
	/// In Base64url.
	pub signature: String ,
	/// Which key of the account signed it.
	pub key_number: u64 ,
}

/// One key that a browser sealed for an API key.
#[ derive( Serialize , Deserialize ) ]
pub( super ) struct Subkey {
	pub account: Uuid ,
	/// In Base64url.
	pub sealed: String ,
}

impl SignedText {
	pub fn show( self ) -> Json {
		Json::object( [
			( "text" , self.text.into() ) ,
			( "signature" , self.signature.into() ) ,
			( "key_number" , self.key_number.into() ) ,
		])
	}
}

/// What was signed for an API key, also for one that was stopped.
pub( super ) fn kept_right( tx: &Tx , key: Uuid ) -> Result<Option<( SignedText , Right )>> {
	let Some( kept ) = tx.get::<SignedText>( RIGHTS , key.as_bytes() )? else { return Ok( None ) };
	let right = Right::read( &kept.text ).ok().context( "a right that was saved" )?;
	Ok( Some( ( kept , right ) ) )
}

pub( super ) fn kept_list( tx: &Tx , account: Uuid ) -> Result<Option<SignedText>> {
	tx.get( RIGHTS_LISTS , account.as_bytes() )
}

/// Which rights of an account count now.
pub( super ) fn newest_list( tx: &Tx , account: Uuid ) -> Result<Option<RightsList>> {
	let Some( kept ) = kept_list( tx , account )? else { return Ok( None ) };
	Ok( Some( RightsList::read( &kept.text ).ok().context( "a list of rights that was saved" )? ) )
}

/// The key of the API key that changed a doc last.
fn right_of( meta: &Meta ) -> Option<Uuid> {
	meta.sealed.as_ref().and_then( |sealed| sealed.right )
}

/// Finds out which API keys of an account changed something that counts no more.
struct Ended<'a> {
	tx: &'a Tx ,
	account: Uuid ,
	/// Those that count.
	good: &'a BTreeSet<Uuid> ,
	known: RefCell<HashMap<Uuid , bool>> ,
}

impl Ended<'_> {
	fn has( &self , key: Uuid ) -> Result<bool> {
		if self.good.contains( &key ) {
			return Ok( false );
		}
		if let Some( known ) = self.known.borrow().get( &key ) {
			return Ok( *known );
		}
		let is_own =
			kept_right( self.tx , key )?.is_some_and( |( _ , right )| right.account == self.account );
		self.known.borrow_mut().insert( key , is_own );
		Ok( is_own )
	}
}

/// What is known of the docs of an instance, as far as the API keys of one account need it.
#[ derive( Default ) ]
struct Looked {
	/// Under what the docs of a collection are.
	sources: HashMap<Uuid , BTreeSet<( Uuid , u64 )>> ,
	/// Docs whose key was sealed by itself: the collection, the doc, under what it is, and its key.
	single: Vec<( Uuid , Uuid , ( Uuid , u64 ) , String )> ,
	/// The API keys whose changes still count. A doc that was deleted needs none.
	used: HashSet<Uuid> ,
	/// The docs that an API key in question changed last, and that the account can sign anew.
	last: Vec<Json> ,
	/// What an API key in question deleted, and the account did not sign yet.
	deletions: Vec<Json> ,
}

fn look(
	tx: &Tx ,
	instance: &Instance ,
	account: Uuid ,
	own: &HashSet<Uuid> ,
	good: &BTreeSet<Uuid> ,
) -> Result<Looked> {
	let ( mut found , sight ) = ( Looked::default() , Sight::new( tx , account ) );
	let ended = Ended { tx , account , good , known: RefCell::default() };
	for collection in instance.collections.all() {
		let sources = found.sources.entry( collection.id ).or_default();
		each_doc( tx , collection.id , |doc , meta| {
			if let Some( key ) = right_of( &meta )
				&& found.deletions.len() < MOST
				&& meta.says_deleted()
				&& meta.signer() == account
				&& meta.sealed.as_ref().is_some_and( |sealed| sealed.confirmed.is_none() )
				&& ended.has( key )?
			{
				found.deletions.push( Json::object( [
					( "collection" , collection.name.as_str().into() ) ,
					( "uuid" , doc.into() ) ,
				]));
			}
			if meta.is_gone_for_good() {
				return Ok( () );
			}
			let Some( ( whose , wrapped_for ) ) = source_of( &meta ) else { return Ok( () ) };
			if let Some( key ) = right_of( &meta )
				&& is_there( &collection , &meta )
				&& ended.has( key )?
			{
				found.used.insert( key );
				if found.last.len() < MOST && knows( &sight , &meta )? {
					found.last.push( Json::object( [
						( "collection" , collection.name.as_str().into() ) ,
						( "id" , meta.id.as_str().into() ) ,
						( "uuid" , doc.into() ) ,
					]));
				}
			}
			if !own.contains( &whose ) {
				return Ok( () );
			}
			let source = ( whose , number_of( wrapped_for ) );
			if URL_SAFE_NO_PAD.decode( &meta.key )?.len() == WRAPPED_KEY_SIZE {
				sources.insert( source );
			} else {
				found.single.push( ( collection.id , doc , source , meta.key.clone() ) );
			}
			Ok( () )
		})?;
	}
	Ok( found )
}

/// What a browser still has to seal for one API key.
fn wanted(
	tx: &Tx ,
	right: &Right ,
	looked: &Looked ,
	newest: &BTreeMap<Uuid , u64> ,
	account: Uuid ,
) -> Result<Vec<Json>> {
	if right.kind != RightKind::Key {
		return Ok( Vec::new() );
	}
	let mut wanted = BTreeMap::<( Uuid , u64 ) , ( BTreeSet<Uuid> , Vec<Json> )>::new();
	let has = |( whose , number ): ( Uuid , u64 ) , item| {
		let of = SubkeyOf { key: right.id , whose , number , item };
		Ok::<_ , anyhow::Error>( tx.get::<Subkey>( KEY_SUBKEYS , &of.place() )?.is_some() )
	};
	for ( collection , sources ) in &looked.sources {
		if right.may( *collection ).is_none() {
			continue;
		}
		let mut all = sources.clone();
		// New docs go under the newest, also when there is none yet.
		let lists: BTreeSet<_> = sources.iter().map( |( whose , _ )| *whose ).collect();
		all.extend(
			lists.iter()
				.chain( [ &account ] )
				.filter_map( |whose| newest.get( whose ).map( |number| ( *whose , *number ) ) ) ,
		);
		for source in all {
			if !has( source , *collection )? {
				wanted.entry( source ).or_default().0.insert( *collection );
			}
		}
	}
	let mut count = 0;
	for ( collection , doc , source , key ) in &looked.single {
		if count < MOST && right.may( *collection ).is_some() && !has( *source , *doc )? {
			count += 1;
			wanted.entry( *source ).or_default().1.push( Json::object( [
				( "collection" , ( *collection ).into() ) ,
				( "uuid" , ( *doc ).into() ) ,
				( "key" , key.as_str().into() ) ,
			]));
		}
	}
	let shown = wanted.into_iter().map( |( ( whose , number ) , ( collections , docs ) )| {
		let kind = if whose == account { "account" } else { "list" };
		Json::object( [
			( kind , whose.into() ) ,
			( "number" , number.into() ) ,
			( "collections" , Json::List( collections.into_iter().map( Json::from ).collect() ) ) ,
			( "docs" , Json::List( docs ) ) ,
		])
	});
	Ok( shown.collect() )
}

fn refused( field: &str , wrong: Wrong ) -> Failure {
	match wrong {
		Wrong::Order => Failure::changed( None ) ,
		Wrong::TooMany => Failure::bad_input( field , "These are too many." ) ,
		Wrong::Text | Wrong::Keys | Wrong::Number => {
			Failure::bad_input( field , "This is not what an account signs for its API keys." )
		}
	}
}

impl Docs {
	/// What an account signed for its API keys, and what a browser of it has to do for them.
	pub( super ) fn read_rights( &self , call: &Call , _: &Input ) -> Result<Json> {
		let reach = call.reach()?;
		let ( instance , account ) = ( self.instance( reach )? , reach.account );
		let number = self.people.number_of_key( account )?;
		let access = instance.follows().keys_of( account );
		let mut alive = self.people.api_keys_of( account )?;
		if access == Reaches::None {
			alive.clear();
		}
		instance.database.view( |tx| {
			let signed = kept_list( tx , account )?;
			let list = newest_list( tx , account )?;
			let of_lambdas = wanted_of( tx , &instance , account )?;
			alive.extend( of_lambdas.iter().map( |one| one.right.id ) );
			let ( mut rights , mut good , mut ended ) =
				( Vec::new() , BTreeSet::new() , BTreeSet::new() );
			for id in list.iter().flat_map( |list| list.rights.keys() ) {
				if alive.contains( id ) {
					let ( kept , right ) = kept_right( tx , *id )?.context( "a right is missing" )?;
					rights.push( ( kept , right ) );
					good.insert( *id );
				} else {
					ended.insert( *id );
				}
			}
			let collections = instance.collections.all();
			let named = collections.iter().filter( |one| reach.reads( &one.name ) );
			let named = named.map( |one| ( one.name.clone() , one.id.into() ) ).collect();
			let mut shown = vec![
				( "instance" , instance.id.into() ) ,
				( "list" , signed.map( SignedText::show ).into() ) ,
				( "collections" , Json::Object( named ) ) ,
			];
			let ( mut own , mut newest ) = ( HashSet::from( [ account ] ) , BTreeMap::new() );
			newest.extend( number.map( |number| ( account , number ) ) );
			for ( _ , id ) in lists::of_account( tx , account )? {
				let Some( ( head , list ) ) = lists::find( tx , id )? else { continue };
				if !head.no_keys && !head.is_hosts {
					own.insert( id );
					newest.insert( id , list.secret.number );
				}
			}
			let looked = if list.is_some() {
				look( tx , &instance , account , &own , &good )?
			} else {
				Looked::default()
			};
			let mut items = Vec::new();
			for ( kept , right ) in rights {
				let wanted = wanted( tx , &right , &looked , &newest , account )?;
				let Json::Object( mut one ) = kept.show() else { continue };
				one.insert( "id".to_owned() , right.id.into() );
				one.insert( "wanted".to_owned() , Json::List( wanted ) );
				items.push( Json::Object( one ) );
			}
			let over = ended.iter().map( |id| {
				let is_used = looked.used.contains( id );
				Json::object( [ ( "id" , ( *id ).into() ) , ( "is_used" , is_used.into() ) ] )
			});
			shown.push( ( "ended" , Json::List( over.collect() ) ) );
			shown.push( ( "rights" , Json::List( items ) ) );
			shown.push( ( "docs" , Json::List( looked.last ) ) );
			shown.push( ( "deletions" , Json::List( looked.deletions ) ) );
			let shown = Json::object( shown );
			call.hold( &shown , super::read::size_of( &shown ) )?;
			Ok( shown )
		})
	}

	/// Saves rights, the list of those that count, and what a browser sealed for API keys.
	pub( super ) fn save_rights( &self , call: &Call , input: &Input ) -> Result<Json> {
		let reach = call.reach()?;
		let ( instance , account ) = ( self.instance( reach )? , reach.account );
		let alive = self.people.api_keys_of( account )?;
		let keys = self.people.account_keys( account )?.ok_or_else( Failure::bad_signature )?;
		if read_number( input , "key_number" )? != keys.number {
			return Err( Failure::other_account_key( keys.number ).into() );
		}
		let signed = |one: &Input , statement: fn( &str ) -> Statement| {
			let ( text , signature ) = ( one.text( "text" )? , read_bytes( one , "signature" )? );
			let checked = keys.sign.check( &statement( text ) , &signature );
			checked.map_err( |_| Failure::bad_signature() )?;
			Ok::<_ , Failure>( SignedText {
				text: text.to_owned() ,
				signature: URL_SAFE_NO_PAD.encode( signature ) ,
				key_number: keys.number ,
			})
		};
		let objects = |name: &str| match input.value( name ) {
			Some( _ ) => input.objects( name ) ,
			None => Ok( Vec::new() ) ,
		};
		let mut rights = Vec::new();
		for one in objects( "rights" )? {
			let kept = signed( &one , Statement::account_right )?;
			let right = Right::read( &kept.text ).map_err( |wrong| refused( "rights" , wrong ) )?;
			let is_known = right.kind != RightKind::Key || alive.contains( &right.id );
			if right.account != account || !is_known {
				return Err( Failure::not_found( "There is no such key." ).into() );
			}
			rights.push( ( kept , right ) );
		}
		let has_keys = rights.iter().any( |( _ , right )| right.kind == RightKind::Key );
		if has_keys && instance.follows().keys_of( account ) == Reaches::None {
			return Err( Failure::pick_not_allowed( "API keys can open no docs here." ).into() );
		}
		let list = match objects( "list" )?.first() {
			Some( one ) => {
				let kept = signed( one , Statement::account_rights )?;
				let list =
					RightsList::read( &kept.text ).map_err( |wrong| refused( "list" , wrong ) )?;
				Some( ( kept , list ) )
			}
			None => None ,
		};
		let subkeys = objects( "subkeys" )?;
		if subkeys.len() > MOST_SEALED {
			return Err( Failure::bad_input( "subkeys" , "These are too many." ).into() );
		}
		let deletions = objects( "deletions" )?;
		if deletions.len() > MOST {
			return Err( Failure::bad_input( "deletions" , "These are too many." ).into() );
		}
		instance.database.update( |tx| {
			for one in &deletions {
				let collection = collection( reach , &instance , one , Access::Read )?;
				confirm( tx , &instance , &collection , ( account , &keys ) , one )?;
			}
			for ( kept , right ) in &rights {
				if right.kind == RightKind::Lambda {
					let all = wanted_of( tx , &instance , account )?;
					let asked = all.into_iter().find( |one| one.right.id == right.id );
					let is_asked = asked.is_some_and( |one| {
						let signer = instance.keys.lambda( one.right.lambda ).public();
						right.signer().as_ref() == Some( &signer )
							&& right.lambda.as_ref() == Some( &one.name )
							&& right.named().as_ref() == Some( &one.collections )
					});
					if !is_asked {
						let message = "Nothing asks for this any more.";
						return Err( Failure::not_found( message ).into() );
					}
				}
				if let Some( ( _ , old ) ) = kept_right( tx , right.id )? {
					let is_same = ( &old.account , &old.sign , &old.seal , old.kind )
						== ( &account , &right.sign , &right.seal , right.kind );
					if !is_same {
						return Err( refused( "rights" , Wrong::Keys ).into() );
					}
				}
				tx.put( RIGHTS , right.id.as_bytes() , kept )?;
			}
			if let Some( ( kept , list ) ) = &list {
				save_list( tx , &instance , account , kept , list )?;
			} else if !rights.is_empty() {
				return Err( refused( "list" , Wrong::Text ).into() );
			}
			let newest = newest_list( tx , account )?;
			for one in &subkeys {
				let wrong =
					|| Failure::bad_input( "subkeys" , "These are not keys for an API key." );
				let id = |name| one.text( name )?.parse::<Uuid>().map_err( |_| wrong() );
				let of = SubkeyOf {
					key: id( "key" )? ,
					whose: id( "whose" )? ,
					number: read_number( one , "number" )? ,
					item: id( "item" )? ,
				};
				let is_own = of.whose == account
					|| lists::of_account( tx , account )?
						.iter()
						.any( |( _ , list )| *list == of.whose );
				let is_good =
					newest.as_ref().is_some_and( |list| list.rights.contains_key( &of.key ) );
				let sealed = one.text( "sealed" )?;
				if !is_own || !is_good || sealed.len() > LONGEST {
					return Err( wrong().into() );
				}
				let kept = Subkey { account , sealed: sealed.to_owned() };
				tx.put( KEY_SUBKEYS , &of.place() , &kept )?;
			}
			Ok( Json::Null )
		})
	}

	/// Says whether API keys can open the docs of a list. That is for whoever manages it.
	pub( super ) fn allow_keys( &self , call: &Call , input: &Input ) -> Result<Json> {
		let reach = call.reach()?;
		let instance = self.instance( reach )?;
		let wrong = |_| Failure::bad_input( "list" , "list must be a UUID in lowercase." );
		let list: Uuid = input.text( "list" )?.parse().map_err( wrong )?;
		let is_allowed = input.flag( "allowed" )?;
		instance.database.update( |tx| {
			let own = Sight::new( tx , reach.account ).in_list( list )?;
			if !own.is_some_and( |own| own.manages ) {
				return Err( Failure::not_allowed( "Only who manages it can do that." ).into() );
			}
			lists::allow_keys( tx , list , is_allowed )?;
			if !is_allowed {
				for place in tx.places( KEY_SUBKEYS , &[] , None , usize::MAX )? {
					if SubkeyOf::read( &place ).is_some_and( |of| of.whose == list ) {
						tx.delete( KEY_SUBKEYS , &place )?;
					}
				}
			}
			Ok( Json::Null )
		})
	}
}

/// Keeps that an account signed what one of its API keys deleted. Every device hears of the doc again,
/// because one that knew the doc did not take the deletion without that.
fn confirm(
	tx: &WriteTx ,
	instance: &Instance ,
	from: &Collection ,
	( account , keys ): ( Uuid , &AccountKeys ) ,
	input: &Input ,
) -> Result<()> {
	let wrong = || Failure::bad_input( "deletions" , "No API key of yours deleted this." );
	let doc: Uuid = input.text( "uuid" )?.parse().map_err( |_| wrong() )?;
	let place = doc_place( from.id , doc );
	let mut meta: Meta = tx.get( DOC_META , &place )?.ok_or_else( wrong )?;
	let is_own = meta.says_deleted() && meta.signer() == account && right_of( &meta ).is_some();
	if !is_own || meta.revision != read_number( input , "revision" )? {
		return Err( wrong().into() );
	}
	let body = tx.body( &place )?.context( "a doc has no body" )?;
	let signature = read_bytes( input , "signature" )?;
	let sealed = meta.sealed.as_ref().ok_or_else( wrong )?;
	let change = DocChange {
		instance: instance.id ,
		collection: from.id ,
		doc ,
		account ,
		revision: meta.revision ,
		deleted: true ,
		action: meta.action ,
		key_number: sealed.key_number ,
		key: &URL_SAFE_NO_PAD.decode( &meta.key )? ,
		body: &body ,
		files_keys: &URL_SAFE_NO_PAD.decode( meta.files_keys.as_deref().unwrap_or_default() )? ,
		id: &meta.id ,
	};
	let checked = keys.sign.check( &state_of( &change , meta.list ) , &signature );
	checked.map_err( |_| Failure::bad_signature() )?;
	if let Some( sealed ) = &mut meta.sealed {
		let signature = URL_SAFE_NO_PAD.encode( signature );
		sealed.confirmed = Some( Confirmed { key_number: keys.number , signature } );
	}
	let ( bucket , old ) = feed_place( from.id , &meta );
	tx.delete( bucket , &old )?;
	meta.change = Collection::next_change( tx , from.id , true )?;
	let ( bucket , new ) = feed_place( from.id , &meta );
	tx.put( bucket , &new , &doc )?;
	tx.put( DOC_META , &place , &meta )
}

fn save_list(
	tx: &WriteTx ,
	instance: &Instance ,
	account: Uuid ,
	kept: &SignedText ,
	list: &RightsList ,
) -> Result<()> {
	let old = kept_list( tx , account )?;
	let before = newest_list( tx , account )?;
	let before = before.as_ref().zip( old.as_ref().map( |old| old.text.as_str() ) );
	if list.account != account {
		return Err( refused( "list" , Wrong::Text ).into() );
	}
	list.follows( before ).map_err( |wrong| refused( "list" , wrong ) )?;
	for id in list.rights.keys() {
		let is_there = kept_right( tx , *id )?
			.is_some_and( |( kept , right )| right.account == account && list.has( *id , &kept.text ) );
		if !is_there {
			return Err( refused( "list" , Wrong::Text ).into() );
		}
	}
	let good: BTreeSet<_> = list.rights.keys().copied().collect();
	let mut going = Vec::new();
	for id in before.iter().flat_map( |( old , _ )| old.rights.keys() ) {
		if !good.contains( id ) {
			going.push( *id );
		}
	}
	if !going.is_empty() {
		let used = look( tx , instance , account , &HashSet::new() , &good )?.used;
		if going.iter().any( |id| used.contains( id ) ) {
			// No device would take what they signed any more.
			return Err( Failure::changed( None ).into() );
		}
	}
	for id in going {
		tx.delete_all( KEY_SUBKEYS , id.as_bytes() )?;
	}
	tx.put( RIGHTS_LISTS , account.as_bytes() , kept )
}

/// Deletes what was sealed for API keys that are not there any more, or that may open nothing.
/// `is_good` gets the key and its account.
pub( crate ) fn forget_subkeys( tx: &WriteTx , is_good: impl Fn( Uuid , Uuid ) -> bool ) -> Result<()> {
	for ( place , kept ) in tx.all::<Subkey>( KEY_SUBKEYS )? {
		let of = SubkeyOf::read( &place ).context( "the place of a sealed key" )?;
		if !is_good( of.key , kept.account ) {
			tx.delete( KEY_SUBKEYS , &place )?;
		}
	}
	Ok( () )
}

/// Whether anything is sealed for an API key.
pub( crate ) fn has_subkeys( tx: &Tx ) -> Result<bool> {
	Ok( !tx.places( KEY_SUBKEYS , &[] , None , 1 )?.is_empty() )
}

/// The accounts on a list that have an API key which opens its docs.
pub( crate ) fn opened_by_keys( tx: &Tx , list: Uuid ) -> Result<BTreeSet<Uuid>> {
	let mut found = BTreeSet::new();
	for account in lists::accounts_in( tx , list )? {
		let newest = newest_list( tx , account )?;
		for key in newest.iter().flat_map( |newest| newest.rights.keys() ) {
			let prefix = [ key.as_bytes() , list.as_bytes() ].concat();
			if !tx.places( KEY_SUBKEYS , &prefix , None , 1 )?.is_empty() {
				found.insert( account );
				break;
			}
		}
	}
	Ok( found )
}

/// Takes what was signed for an API key along with a doc from another database. That can come from
/// anybody if there are `keys`, which are the keys of accounts that are the same in both. Then
/// only a list that was signed with one of them counts here.
pub( super ) fn take(
	from: &Tx ,
	out: &WriteTx ,
	meta: &Meta ,
	keys: Option<&BTreeSet<( Uuid , u64 )>> ,
) -> Result<()> {
	right_of( meta ).map_or( Ok( () ) , |key| take_key( from , out , key , keys ) )
}

pub( super ) fn take_key(
	from: &Tx ,
	out: &WriteTx ,
	key: Uuid ,
	keys: Option<&BTreeSet<( Uuid , u64 )>> ,
) -> Result<()> {
	let Some( ( kept , right ) ) = kept_right( from , key )? else { return Ok( () ) };
	if out.get::<SignedText>( RIGHTS , key.as_bytes() )?.is_none() {
		out.put( RIGHTS , key.as_bytes() , &kept )?;
	}
	let account = right.account;
	let counts =
		|kept: &SignedText| keys.is_none_or( |keys| keys.contains( &( account , kept.key_number ) ) );
	let Some( signed ) = kept_list( from , account )?.filter( counts ) else { return Ok( () ) };
	let Ok( list ) = RightsList::read( &signed.text ) else { return Ok( () ) };
	if list.number <= newest_list( out , account )?.map_or( 0 , |own| own.number ) {
		return Ok( () );
	}
	// A list says which text of each right counts, so it comes with all of them or not at all.
	let fits = |tx: &Tx , id: Uuid| {
		let found = kept_right( tx , id )?.filter( |( _ , right )| right.account == account );
		Ok::<_ , anyhow::Error>(
			found.map( |( kept , _ )| kept ).filter( |kept| list.has( id , &kept.text ) ) ,
		)
	};
	let mut coming = Vec::new();
	for id in list.rights.keys() {
		if fits( out , *id )?.is_some() {
			continue;
		}
		let is_others = kept_right( out , *id )?.is_some_and( |( _ , right )| right.account != account );
		let Some( kept ) = fits( from , *id )?.filter( counts ).filter( |_| !is_others ) else {
			return Ok( () );
		};
		coming.push( ( *id , kept ) );
	}
	for ( id , kept ) in coming {
		out.put( RIGHTS , id.as_bytes() , &kept )?;
	}
	out.put( RIGHTS_LISTS , account.as_bytes() , &signed )
}

/// Whether what an account signed for the API key that made a state was signed with one of `keys`. A
/// state that no API key made needs nothing.
pub( super ) fn is_known( tx: &Tx , meta: &Meta , keys: &BTreeSet<( Uuid , u64 )> ) -> Result<bool> {
	let Some( key ) = right_of( meta ) else { return Ok( true ) };
	let found = kept_right( tx , key )?;
	Ok( found.is_some_and( |( kept , right )| keys.contains( &( right.account , kept.key_number ) ) ) )
}
