//! Lists that go along: into an export, from there into this host, and with the list of who may
//! get in, which a restore takes from later than the backup.

use std::collections::{ BTreeMap , BTreeSet };

use anyhow::{ Context as _ , Result };
use jiff::Timestamp;
use serde_json::Value;

use super::groups::{ everyone_of , people_on };
use super::save::{ follow , forget_account , put_group };
use super::stands::Stands;
use super::store::{
	EVERYONE , Head , JOINED , Reaches , SealedSecret , Version , find , opens , pair , version_place ,
};
use super::text::{ Kind , List , Who };
use crate::encryption::Uuid;
use crate::json::Json;
use crate::store::{
	Bucket , GUESTS , LIST_HEADS , LIST_KEYS , LIST_NUMBERS , LIST_OLDER , LISTS , LISTS_OF , STANDS , Tx ,
	WriteTx ,
};

/// Everything about who is on a list. What hangs on docs is not in here.
pub( crate ) const BUCKETS: [ Bucket; 8 ] =
	[ LISTS , LIST_HEADS , LIST_KEYS , LIST_OLDER , LISTS_OF , LIST_NUMBERS , STANDS , GUESTS ];

/// Those of them where a place begins with the UUID of the list.
const BY_LIST: [ Bucket; 4 ] = [ LISTS , LIST_HEADS , LIST_KEYS , LIST_OLDER ];

/// Accounts that an export and this host have both, and those of their keys that are the same.
#[ derive( Clone , Copy , Debug ) ]
pub( crate ) struct Common<'a> {
	pub accounts: &'a BTreeSet<Uuid> ,
	pub keys: &'a BTreeSet<( Uuid , u64 )> ,
}

/// These lists, with the groups that are on them.
fn with_groups( tx: &Tx , lists: &BTreeSet<Uuid> ) -> Result<BTreeSet<Uuid>> {
	let mut all = lists.clone();
	for id in lists {
		let ( _ , list ) = find( tx , *id )?.context( "a doc is under a list that is not there" )?;
		all.extend( list.groups() );
	}
	Ok( all )
}

/// Writes some lists into an export, with everybody who gets to them.
pub( crate ) fn copy_some( from: &Tx , out: &WriteTx , lists: &BTreeSet<Uuid> ) -> Result<()> {
	let all = with_groups( from , lists )?;
	for id in &all {
		copy( from , out , *id )?;
	}
	for ( place , reaches ) in from.all::<Reaches>( LISTS_OF )? {
		if all.contains( &Uuid::from_slice( &place[ 16.. ] )? ) {
			out.put( LISTS_OF , &place , &reaches )?;
		}
	}
	for ( place , stands ) in from.all::<Stands>( STANDS )? {
		out.put( STANDS , &place , &stands )?;
	}
	if let Some( joined ) = from.get::<u64>( LIST_NUMBERS , JOINED )? {
		out.put( LIST_NUMBERS , JOINED , &joined )?;
	}
	match super::store::everyone( from )? {
		Some( everyone ) if all.contains( &everyone ) => out.put( LIST_NUMBERS , EVERYONE , &everyone ) ,
		_ => Ok( () ) ,
	}
}

fn copy( from: &Tx , out: &WriteTx , id: Uuid ) -> Result<()> {
	for bucket in BY_LIST {
		for ( place , value ) in from.list::<Value>( bucket , id.as_bytes() , None , usize::MAX )? {
			out.put( bucket , &place , &value )?;
		}
	}
	Ok( () )
}

/// Whether docs of an export can be here under the list that they are under there: it is here and
/// went on from there, or it can come along as it is.
pub( crate ) fn fits( here: &Tx , there: &Tx , id: Uuid , common: Common<'_> ) -> Result<bool> {
	let Some( ( head , list ) ) = find( there , id )? else { return Ok( false ) };
	if here.get::<Head>( LIST_HEADS , id.as_bytes() )?.is_some() {
		let place = version_place( id , head.number );
		let text = |tx: &Tx| {
			Ok::<_ , anyhow::Error>( tx.get::<Version>( LISTS , &place )?.map( |one| one.text ) )
		};
		return Ok( text( here )? == text( there )? );
	}
	if !comes( there , &head , &list , common )? {
		return Ok( false );
	}
	for group in list.groups() {
		if !fits( here , there , group , common )? {
			return Ok( false );
		}
	}
	Ok( true )
}

/// Whether everybody on a list is here, with the keys that it was signed and sealed with.
fn comes( there: &Tx , head: &Head , list: &List , common: Common<'_> ) -> Result<bool> {
	let Common { accounts , keys } = common;
	if !list.accounts().all( |account| accounts.contains( &account ) ) {
		return Ok( false );
	}
	if head.is_hosts {
		return Ok( true );
	}
	let versions = there.list::<Version>( LISTS , list.id.as_bytes() , None , usize::MAX )?;
	if !versions.iter().all( |( _ , one )| keys.contains( &( one.by , one.key_number ) ) ) {
		return Ok( false );
	}
	for account in list.accounts() {
		let sealed: Option<SealedSecret> = there.get( LIST_KEYS , &pair( list.id , account ) )?;
		if sealed.is_some_and( |sealed| !keys.contains( &( account , sealed.number ) ) ) {
			return Ok( false );
		}
	}
	Ok( true )
}

/// Brings a list of an export along as it is, with its groups, unless it is here already. Nobody
/// signed that an admin named a group or who named it, so an admin has to name it again before
/// settings mean it.
pub( crate ) fn take_in(
	there: &Tx ,
	out: &WriteTx ,
	instance: Uuid ,
	id: Uuid ,
	now: Timestamp ,
) -> Result<()> {
	if out.get::<Head>( LIST_HEADS , id.as_bytes() )?.is_some() {
		return Ok( () );
	}
	let ( head , list ) = find( there , id )?.context( "a doc is under a list that is not there" )?;
	for group in list.groups() {
		take_in( there , out , instance , group , now )?;
	}
	copy( there , out , id )?;
	out.put( LIST_HEADS , id.as_bytes() , &Head { is_admins: false , named_by: None , ..head } )?;
	for group in list.groups() {
		put_group( out , group , id )?;
	}
	if id == everyone_of( instance ) && super::store::everyone( out )?.is_none() {
		out.put( LIST_NUMBERS , EVERYONE , &id )?;
	}
	follow( out , &list , None , now )
}

/// Who has the docs of a place after they were carried to another one.
#[ derive( Clone , Debug , Default ) ]
pub( crate ) struct Heritage {
	/// The accounts of the old place, each with the one in the new place.
	pub accounts: BTreeMap<Uuid , Uuid> ,
	/// The same for groups, with the secret of the old one sealed for the new one.
	pub groups: BTreeMap<Uuid , ( Uuid , SealedSecret )> ,
}

/// Brings a list along to another place, so that old copies from under it can be checked and opened
/// there. Nobody is on it there, and nobody can change it. One that is at home there stays as it is.
pub( crate ) fn carry_in(
	from: &Tx ,
	out: &WriteTx ,
	id: Uuid ,
	heritage: &Heritage ,
	now: Timestamp ,
) -> Result<()> {
	let ( head , list ) = find( from , id )?.context( "a doc is under a list that is not there" )?;
	let there: Option<Head> = out.get( LIST_HEADS , id.as_bytes() )?;
	if there.as_ref().is_some_and( |there| there.heirs.is_none() ) {
		return Ok( () );
	}
	for group in list.groups() {
		carry_in( from , out , group , heritage , now )?;
	}
	let was = head.heirs.clone().unwrap_or_default();
	let before = there.as_ref().and_then( |there| there.heirs.clone() );
	let mut heirs = before.clone().unwrap_or_default();
	let on = people_on( from , &list.members )?;
	for ( old , new ) in &heritage.accounts {
		let all = super::with_behind( from , *old )?;
		let first = all.iter().find_map( |one| was.accounts.get( one ) ).copied();
		let first = first.or_else( || all.iter().find( |one| on.contains( one ) ).copied() );
		if let Some( first ) = first {
			heirs.accounts.insert( *new , first );
		}
	}
	let next = heritage.groups.get( &id );
	heirs.group = next.map( |( group , _ )| *group ).or( was.group );
	let is_same =
		there.is_some_and( |there| there.number == head.number ) && before.as_ref() == Some( &heirs );
	if !is_same {
		copy( from , out , id )?;
		for ( account , first ) in &heirs.accounts {
			let at = out.get::<u64>( LIST_NUMBERS , JOINED )?.unwrap_or( 0 ) + 1;
			out.put( LIST_NUMBERS , JOINED , &at )?;
			let reaches = Reaches { at , opens: opens( out , &list , *first )? };
			out.put( LISTS_OF , &pair( *account , id ) , &reaches )?;
		}
		for group in list.groups() {
			put_group( out , group , id )?;
		}
		let gone = head.gone.or_else( || ( list.kind == Kind::Group ).then_some( now ) );
		let head = Head {
			is_admins: false ,
			named_by: None ,
			due: None ,
			next_end: None ,
			gone ,
			heirs: Some( heirs ) ,
			..head
		};
		out.put( LIST_HEADS , id.as_bytes() , &head )?;
	}
	match ( next , was.group ) {
		( Some( ( group , key ) ) , _ ) => out.replace( LIST_KEYS , &pair( id , *group ) , key ) ,
		( None , Some( group ) ) => carry_in( from , out , group , heritage , now ) ,
		_ => Ok( () ) ,
	}
}

/// The accounts of other places that are on lists which came along from there, or signed them.
pub( crate ) fn signers_elsewhere( tx: &Tx ) -> Result<BTreeSet<Uuid>> {
	let mut found = BTreeSet::new();
	for ( place , head ) in tx.all::<Head>( LIST_HEADS )? {
		if head.heirs.is_none() {
			continue;
		}
		for ( _ , version ) in tx.list::<Version>( LISTS , &place , None , usize::MAX )? {
			found.insert( version.by );
			found.extend( List::read( &version.text ).iter().flat_map( List::accounts ) );
		}
	}
	Ok( found )
}

/// Whether one account can open what is under a list of an export with a key that it has here.
pub( crate ) fn opens_for(
	there: &Tx ,
	id: Uuid ,
	account: Uuid ,
	keys: &BTreeSet<( Uuid , u64 )> ,
) -> Result<bool> {
	let Some( ( head , list ) ) = find( there , id )? else { return Ok( false ) };
	if head.is_hosts {
		return Ok( false );
	}
	let has = |list: Uuid| {
		let sealed: Option<SealedSecret> = there.get( LIST_KEYS , &pair( list , account ) )?;
		Ok::<_ , anyhow::Error>(
			sealed.is_some_and( |sealed| keys.contains( &( account , sealed.number ) ) ) ,
		)
	};
	if has( id )? {
		return Ok( true );
	}
	for group in list.groups() {
		if there.get::<SealedSecret>( LIST_KEYS , &pair( id , group ) )?.is_some() && has( group )? {
			return Ok( true );
		}
	}
	Ok( false )
}

/// The accounts that are on some lists of an export or in their groups.
pub( crate ) fn everybody_on( there: &Tx , lists: &BTreeSet<Uuid> ) -> Result<BTreeSet<Uuid>> {
	let mut found = BTreeSet::new();
	for id in with_groups( there , lists )? {
		// The group of everybody becomes the one that is here.
		if super::store::everyone( there )? != Some( id ) {
			found.extend( find( there , id )?.iter().flat_map( |( _ , list )| list.accounts() ) );
		}
	}
	Ok( found )
}

/// Says who is on some lists of an export, so that a browser can make them anew for others. Those
/// that the account can open come with all that it needs for that.
pub( crate ) fn outline( there: &Tx , lists: &BTreeSet<Uuid> , account: Uuid ) -> Result<Json> {
	let everyone = super::store::everyone( there )?;
	let mut shown = Vec::new();
	for id in with_groups( there , lists )? {
		let ( head , list ) = find( there , id )?.context( "it was just there" )?;
		let members = list.members.iter().filter_map( |member| {
			let ( name , id ) = match member.who()? {
				Who::Account( id ) => ( "account" , id ) ,
				Who::Group( id ) => ( "group" , id ) ,
			};
			Some( Json::object( [
				( name , id.into() ) ,
				( "can" , member.can.as_str().into() ) ,
				( "manages" , member.manages.into() ) ,
				( "until" , member.until.into() ) ,
			]))
		});
		shown.push( Json::object( [
			( "id" , id.into() ) ,
			( "kind" , if list.kind == Kind::Group { "group" } else { "list" }.into() ) ,
			( "name" , head.name.clone().into() ) ,
			( "is_everyone" , ( everyone == Some( id ) ).into() ) ,
			( "members" , Json::List( members.collect() ) ) ,
			( "sealed" , super::store::read( there , account , id , 0 , |_| false )?.into() ) ,
		]));
	}
	Ok( Json::List( shown ) )
}

/// Puts the lists of an instance in the place of those of a backup, so that nobody is on one again
/// who was taken off since. Whoever came to the host only after the backup is not here, so their
/// secrets go.
pub( crate ) fn replace(
	tx: &WriteTx ,
	records: &BTreeMap<&'static str , Vec<( Vec<u8> , Value )>> ,
	is_here: impl Fn( Uuid ) -> bool ,
	now: Timestamp ,
) -> Result<()> {
	for bucket in BUCKETS {
		let Some( all ) = records.get( bucket.name() ) else { continue };
		tx.delete_all( bucket , &[] )?;
		for ( place , value ) in all {
			tx.put( bucket , place , value )?;
		}
	}
	let merged = super::merged( tx )?;
	let is_here = |account: Uuid| is_here( merged.get( &account ).copied().unwrap_or( account ) );
	let mut away = BTreeSet::new();
	for place in tx.places( LIST_HEADS , &[] , None , usize::MAX )? {
		let ( _ , list ) = find( tx , Uuid::from_slice( &place )? )?.context( "it was just there" )?;
		away.extend( list.accounts().filter( |account| !is_here( *account ) ) );
	}
	away.into_iter().try_for_each( |account| forget_account( tx , account , now ) )
}
