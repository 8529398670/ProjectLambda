//! Groups, the group of everybody, the lists that the host makes for docs that it can read, and
//! what the browsers of managers still have to do.

use std::collections::BTreeSet;

use anyhow::Result;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use jiff::Timestamp;

use super::guests::guest;
use super::save::{ Known , follow };
use super::stands::{ acts_as , all as all_stands , fronts };
use super::store::{ Head , SealedSecret , Version , accounts_in , everyone , find , pair , version_place };
use super::text::{ Can , Kind , List , Who };
use super::{ Sight , Under , of_account };
use crate::encryption::{ BOX_PUBLIC_SIZE , KEY_SIZE , Uuid , list_id_for };
use crate::json::Json;
use crate::store::{ LIST_CHANGES , LIST_HEADS , LIST_KEYS , LIST_NUMBERS , LISTS , Tx , WriteTx };
use crate::wire::Failure;

/// Where `LIST_NUMBERS` has the lists that the host made, by what they are for.
const HOSTS: &[ u8 ] = b"hosts";

/// The UUID that the group of everybody in an instance has.
pub( crate ) fn everyone_of( instance: Uuid ) -> Uuid {
	list_id_for( "list.everyone" , &[ instance.as_bytes() ] )
}

fn no_group() -> Failure {
	Failure::not_found( "There is no such group." )
}

/// Shows a group to somebody. Without rights in it they only see that it is there.
fn show( sight: &Sight , id: Uuid , head: &Head , list: &List ) -> Result<Json> {
	let own = sight.in_list( id )?;
	let named_by = head.named_by.map( |by| sight.front( by ) ).transpose()?;
	Ok( Json::object( [
		( "id" , id.into() ) ,
		( "name" , head.name.clone().into() ) ,
		( "is_everyone" , ( everyone( sight.tx )? == Some( id ) ).into() ) ,
		( "members" , ( list.members.len() as u64 ).into() ) ,
		( "can" , own.map( |own| own.can.as_str() ).into() ) ,
		( "manages" , own.is_some_and( |own| own.manages ).into() ) ,
		( "due" , head.due.into() ) ,
		( "is_admins" , head.is_admins.into() ) ,
		( "is_own_name" , ( named_by == Some( sight.account ) ).into() ) ,
	]))
}

/// Who has to have named a group for its name to be enough. Anybody else could give a group a name
/// that others look for.
#[ derive( Clone , Copy , Debug , PartialEq , Eq ) ]
pub( crate ) enum NamedBy {
	/// For settings, which hold for everybody.
	Admin ,
	/// For what an account does itself: an admin, or that account.
	AdminOrSelf ,
}

impl NamedBy {
	fn fits( self , account: Uuid , head: &Head ) -> bool {
		head.is_admins || self == Self::AdminOrSelf && head.named_by == Some( account )
	}
}

/// The groups that an account is in, or with `all` every one of the instance.
pub( crate ) fn groups_of( sight: &Sight , all: bool ) -> Result<Vec<Json>> {
	let tx = sight.tx;
	let ids: BTreeSet<Uuid> = if all {
		let heads = tx.places( LIST_HEADS , &[] , None , usize::MAX )?;
		heads.iter().map( |place| Uuid::from_slice( place ) ).collect::<Result<_ , _>>()?
	} else {
		let own = of_account( tx , sight.account )?.into_iter().map( |( _ , id )| id );
		own.chain( everyone_for( sight )? ).collect()
	};
	let mut found = Vec::new();
	for id in ids {
		if let Some( ( head , list ) ) = find( tx , id )?
			&& list.kind == Kind::Group
			&& head.gone.is_none()
		{
			found.push( ( head.name.clone() , show( sight , id , &head , &list )? ) );
		}
	}
	found.sort_by( |( one , _ ) , ( other , _ )| one.cmp( other ) );
	Ok( found.into_iter().map( |( _ , shown )| shown ).collect() )
}

/// The groups of an instance that somebody made, with their names.
pub( crate ) fn made_groups( tx: &Tx ) -> Result<Vec<( Uuid , String )>> {
	let everyone = everyone( tx )?;
	let mut found = Vec::new();
	for ( place , head ) in tx.all::<Head>( LIST_HEADS )? {
		let id = Uuid::from_slice( &place )?;
		if let Some( name ) = head.name.filter( |_| head.gone.is_none() && everyone != Some( id ) ) {
			found.push( ( id , name ) );
		}
	}
	found.sort_by( |( _ , one ) , ( _ , other )| one.cmp( other ) );
	Ok( found )
}

/// The same with who is in each.
pub( crate ) fn groups_with_members( tx: &Tx ) -> Result<Vec<( Uuid , String , Vec<Uuid> )>> {
	let mut found = Vec::new();
	for ( id , name ) in made_groups( tx )? {
		if let Some( ( _ , list ) ) = find( tx , id )?
			&& list.kind == Kind::Group
		{
			found.push( ( id , name , list.accounts().collect() ) );
		}
	}
	Ok( found )
}

/// Which of these accounts are not in a group yet, if `manager` can put them there.
pub( crate ) fn missing_in(
	tx: &Tx ,
	manager: Uuid ,
	group: Uuid ,
	accounts: &BTreeSet<Uuid> ,
) -> Result<Vec<Uuid>> {
	let Some( ( head , list ) ) = find( tx , group )? else { return Ok( Vec::new() ) };
	if head.gone.is_some() || list.kind != Kind::Group {
		return Ok( Vec::new() );
	}
	if !list.is_managed_by( acts_as( tx , &list , manager , false )? ) {
		return Ok( Vec::new() );
	}
	let there = fronts( tx , list.accounts().collect() )?;
	Ok( accounts.difference( &there ).copied().collect() )
}

/// Finds a group of an account by its UUID or its name. A name that two of them have means none.
pub( crate ) fn group_for( sight: &Sight , name: &str , by: NamedBy ) -> Result<Option<Uuid>> {
	let id = name.parse::<Uuid>().ok();
	let mut named = Vec::new();
	for own in own_groups( sight )? {
		if id.is_some_and( |id| id != own ) {
			continue;
		}
		if let Some( ( head , list ) ) = find( sight.tx , own )?
			&& list.kind == Kind::Group
			&& head.gone.is_none()
			&& ( id.is_some()
				|| head.name.as_deref() == Some( name ) && by.fits( sight.account , &head ) )
		{
			named.push( own );
		}
	}
	Ok( if let [ one ] = named[ .. ] { Some( one ) } else { None } )
}

/// Gives a group another name. Admins may do it too.
pub( crate ) fn rename_group(
	tx: &WriteTx ,
	( account , is_admin ): ( Uuid , bool ) ,
	id: Uuid ,
	name: &str ,
) -> Result<()> {
	let name = name.trim();
	if !( 1..=100 ).contains( &name.chars().count() ) {
		return Err( Failure::bad_input( "name" , "A group has a name of 1 to 100 letters." ).into() );
	}
	let head = own_group( tx , ( account , is_admin ) , id )?;
	tx.put(
		LIST_HEADS ,
		id.as_bytes() ,
		&Head {
			name: Some( name.to_owned() ) ,
			is_admins: is_admin ,
			named_by: Some( account ) ,
			..head
		} ,
	)
}

fn own_group( tx: &Tx , ( account , is_admin ): ( Uuid , bool ) , id: Uuid ) -> Result<Head> {
	let sight = Sight::new( tx , account );
	let found = find( tx , id )?;
	let found = found.filter( |( head , list )| list.kind == Kind::Group && head.gone.is_none() );
	let ( head , _ ) = found.ok_or_else( no_group )?;
	let own = sight.in_list( id )?;
	if own.is_none() && !is_admin {
		return Err( no_group().into() );
	}
	if everyone( tx )? == Some( id ) || !is_admin && !own.is_some_and( |own| own.manages ) {
		return Err( Failure::not_allowed( "You cannot change this group." ).into() );
	}
	Ok( head )
}

/// Deletes a group that has nothing under it. `is_there` says whether a doc of a collection is
/// still there, also in the trash.
pub( crate ) fn delete_group(
	tx: &WriteTx ,
	who: ( Uuid , bool ) ,
	id: Uuid ,
	now: Timestamp ,
	is_there: impl Fn( Uuid , Uuid ) -> Result<bool> ,
) -> Result<()> {
	let head = own_group( tx , who , id )?;
	let mut all = vec![ id ];
	all.extend( super::save::lists_with( tx , id )? );
	for list in all {
		for ( place , doc ) in tx.list::<Uuid>( LIST_CHANGES , list.as_bytes() , None , usize::MAX )? {
			if is_there( Uuid::from_slice( &place[ 16..32 ] )? , doc )? {
				let problem =
					"There are still docs that this group can use. Move or delete them first.";
				return Err( Failure::bad_list( problem ).into() );
			}
		}
	}
	tx.put( LIST_HEADS , id.as_bytes() , &Head { name: None , gone: Some( now ) , ..head } )
}

/// How many lists of other docs have a group on them. Those docs are not the group's.
pub( crate ) fn count_with( tx: &Tx , id: Uuid ) -> Result<u64> {
	let mut found = 0;
	for list in super::save::lists_with( tx , id )? {
		let is_used = !tx.places( LIST_CHANGES , list.as_bytes() , None , 1 )?.is_empty();
		found += u64::from( is_used );
	}
	Ok( found )
}

/// Ends a group whatever is there.
pub( crate ) fn end_group( tx: &WriteTx , id: Uuid , now: Timestamp ) -> Result<()> {
	let Some( ( head , _ ) ) = find( tx , id )? else { return Ok( () ) };
	tx.put( LIST_HEADS , id.as_bytes() , &Head { name: None , gone: Some( now ) , ..head } )
}

/// Ends a group whose own docs are all gone, if nothing else was shared with it.
pub( crate ) fn end_unused( tx: &WriteTx , id: Uuid , now: Timestamp ) -> Result<()> {
	if count_with( tx , id )? == 0 { end_group( tx , id , now ) } else { Ok( () ) }
}

/// The list for new docs of somebody that a group can use in a lesser way than its members can. The
/// host makes it, once, and only for docs that it can read.
fn place_for(
	tx: &WriteTx ,
	maker: Uuid ,
	collection: Uuid ,
	group: Uuid ,
	can: Can ,
	now: Timestamp ,
) -> Result<Under> {
	let what =
		[ maker.as_bytes() , collection.as_bytes() , group.as_bytes() , can.as_str().as_bytes() ];
	let on = Json::object( [ ( "group" , group.into() ) , ( "can" , can.as_str().into() ) ] );
	host_list( tx , maker , &what , vec![ on ] , now )
}

/// Somebody who can read what is under a list of the host.
#[ derive( Clone , Copy , Debug , PartialEq , Eq ) ]
pub( crate ) struct Reader {
	pub who: Who ,
	pub until: Option<Timestamp> ,
}

impl Reader {
	pub fn of( who: Who ) -> Self {
		Self { who , until: None }
	}
}

/// The list for docs of a collection that these can read. `manager` alone can change them, and is
/// either an account or a collection that only lambdas write.
pub( crate ) fn place_readers(
	tx: &WriteTx ,
	manager: Uuid ,
	collection: Uuid ,
	readers: &[ Reader ] ,
	now: Timestamp ,
) -> Result<Under> {
	let members: Vec<_> = readers
		.iter()
		.map( |Reader { who , until }| {
			let ( name , id ) = match who {
				Who::Account( id ) => ( "account" , *id ) ,
				Who::Group( id ) => ( "group" , *id ) ,
			};
			let parts = [ ( name , id.into() ) , ( "can" , Can::Read.as_str().into() ) ];
			Json::object( parts.into_iter().chain( until.map( |until| ( "until" , until.into() ) ) ) )
		})
		.collect();
	let said = Json::List( members.clone() ).to_string();
	let what = [ manager.as_bytes() , collection.as_bytes() , b"readers" , said.as_bytes() ];
	host_list( tx , manager , &what , members , now )
}

/// The list of the host for `what`, which it makes once.
fn host_list(
	tx: &WriteTx ,
	maker: Uuid ,
	what: &[ &[ u8 ] ] ,
	others: Vec<Json> ,
	now: Timestamp ,
) -> Result<Under> {
	// Its UUID follows from nothing, or somebody could make a list of their own there first.
	let place = [ HOSTS , list_id_for( "list.host" , what ).as_bytes() ].concat();
	let known: Option<Uuid> = tx.get( LIST_NUMBERS , &place )?;
	let id = known.unwrap_or_else( Uuid::random );
	if known.is_none() {
		tx.put( LIST_NUMBERS , &place , &id )?;
		// Nothing is sealed with it. The text has to be one like all others.
		let raw = |size: usize| {
			let parts = std::iter::repeat_with( || Uuid::random().0 ).flatten();
			URL_SAFE_NO_PAD.encode( parts.take( size ).collect::<Vec<u8>>() )
		};
		let own = Json::object( [
			( "account" , maker.into() ) ,
			( "can" , "change".into() ) ,
			( "manages" , true.into() ) ,
		]);
		let members = [ own ].into_iter().chain( others ).collect();
		let secret = Json::object( [
			( "number" , 1_u64.into() ) ,
			( "check" , raw( KEY_SIZE ).into() ) ,
			( "box" , raw( BOX_PUBLIC_SIZE ).into() ) ,
		]);
		let text = Json::object( [
			( "id" , id.into() ) ,
			( "kind" , "list".into() ) ,
			( "number" , 1_u64.into() ) ,
			( "secret" , secret ) ,
			( "members" , Json::List( members ) ) ,
		])
		.to_string();
		let list = List::read( &text )
			.map_err( |wrong| anyhow::anyhow!( "a list of the host: {wrong:?}" ) )?;
		let version = Version { text , signature: String::new() , by: maker , key_number: 0 };
		tx.put( LISTS , &version_place( id , 1 ) , &version )?;
		let head = Head {
			number: 1 ,
			name: None ,
			is_admins: false ,
			named_by: None ,
			due: None ,
			next_end: None ,
			is_hosts: true ,
			gone: None ,
			no_keys: false ,
			heirs: None ,
		};
		tx.put( LIST_HEADS , id.as_bytes() , &head )?;
		for group in list.groups() {
			super::save::put_group( tx , group , id )?;
		}
		follow( tx , &list , None , now )?;
	}
	Ok( Under { list: id , number: 1 , secret: 1 } )
}

/// Where a new doc of somebody goes that a group can use, if the host can read it.
pub( crate ) fn place(
	tx: &WriteTx ,
	maker: Uuid ,
	collection: Uuid ,
	( group , can ): ( Uuid , Option<Can> ) ,
	now: Timestamp ,
) -> Result<Under> {
	match can {
		Some( can ) if can != Can::Change || everyone( tx )? == Some( group ) => {
			place_for( tx , maker , collection , group , can , now )
		}
		_ => {
			let ( head , list ) = find( tx , group )?.ok_or_else( no_group )?;
			Ok( Under { list: group , number: head.number , secret: list.secret.number } )
		}
	}
}

/// What the group of everybody has to have.
pub( crate ) struct Everyone {
	pub id: Uuid ,
	/// Each account, with whether it can change something and whether it manages the group.
	pub accounts: Vec<( Uuid , bool , bool )> ,
}

/// Whether somebody on a list that an account manages has no key for it yet, although they could.
/// Any browser of whoever manages it gives them one as soon as it opens the host.
pub( crate ) fn waits_for( tx: &Tx , account: Uuid , known: &Known ) -> Result<bool> {
	let due = due( tx , account , known , false , None )?;
	let Json::Object( due ) = due else { return Ok( false ) };
	let Some( Json::List( items ) ) = due.get( "items" ) else { return Ok( false ) };
	Ok( items.iter().any( |item| {
		matches!( item , Json::Object( item ) if matches!( item.get( "waiting" ) , Some( Json::List( who ) ) if !who.is_empty() ) )
	}))
}

/// The accounts of some members, with those in their groups.
pub( crate ) fn people_on( tx: &Tx , members: &[ super::text::Member ] ) -> Result<BTreeSet<Uuid>> {
	let mut found = BTreeSet::new();
	for who in members.iter().filter_map( super::text::Member::who ) {
		match who {
			Who::Account( id ) => drop( found.insert( id ) ) ,
			Who::Group( id ) => {
				found.extend( find( tx , id )?.iter().flat_map( |( _ , list )| list.accounts() ) );
			}
		}
	}
	Ok( found )
}

/// What the browser of an account can do now for the lists that it manages: make a new secret,
/// give it to somebody who has keys only now, take somebody off who is gone, and give one that
/// nobody manages to one of its people. `known` has all accounts of the instance.
pub( crate ) fn due(
	tx: &Tx ,
	account: Uuid ,
	known: &Known ,
	is_owner: bool ,
	wanted: Option<&Everyone> ,
) -> Result<Json> {
	let shown = |ids: Vec<Uuid>| Json::List( ids.into_iter().map( Json::from ).collect() );
	let mut items = Vec::new();
	for ( _ , id ) in of_account( tx , account )? {
		let Some( ( head , list ) ) = find( tx , id )? else { continue };
		let as_whom = acts_as( tx , &list , account , false )?;
		if !list.is_managed_by( as_whom ) || head.is_hosts || head.gone.is_some() {
			continue;
		}
		let gone: Vec<_> = list.accounts().filter( |id| !known.contains_key( id ) ).collect();
		let mut waiting = Vec::new();
		for who in list.members.iter().filter_map( super::text::Member::who ) {
			let can_have = match who {
				Who::Account( id ) => {
					known.get( &id ).is_some_and( Option::is_some ) && guest( tx , id )?.shares
				}
				Who::Group( id ) => find( tx , id )?.is_some_and( |( head , _ )| head.gone.is_none() ) ,
			};
			let is_on = list.what_can( who , Timestamp::now() ).is_some();
			if can_have
				&& is_on && tx.get::<SealedSecret>( LIST_KEYS , &pair( id , who.id() ) )?.is_none()
			{
				waiting.push( who.id() );
			}
		}
		if head.due.is_some() || !gone.is_empty() || !waiting.is_empty() {
			items.push( Json::object( [
				( "id" , id.into() ) ,
				( "due" , head.due.into() ) ,
				( "gone" , shown( gone ) ) ,
				( "waiting" , shown( waiting ) ) ,
			]));
		}
	}
	let mut lost = Vec::new();
	if is_owner {
		for ( place , _ ) in tx.all::<Head>( LIST_HEADS )? {
			let id = Uuid::from_slice( &place )?;
			if find( tx , id )?.is_some_and( |( head , list )| {
				head.gone.is_none() && !head.is_hosts && is_lost( &list , known )
			}) {
				lost.push( id );
			}
		}
	}
	let mut parts = vec![ ( "items" , Json::List( items ) ) , ( "lost" , shown( lost ) ) ];
	if let Some( Everyone { id , accounts } ) = wanted {
		let list = find( tx , *id )?.map( |( _ , list )| list );
		let merged: BTreeSet<_> = all_stands( tx )?
			.into_iter()
			.filter( |( _ , one )| !one.is_over )
			.map( |( id , _ )| id )
			.collect();
		let is_right = list.is_some_and( |list| {
			// One that was merged can go on being in it.
			let merged = list.accounts().filter( |id| merged.contains( id ) ).count();
			list.members.len() - merged == accounts.len()
				&& accounts.iter().all( |( id , can_change , manages )| {
					let can = list.what_can( Who::Account( *id ) , Timestamp::now() );
					can == Some( if *can_change { Can::Change } else { Can::Read } )
						&& list.is_managed_by( *id ) == *manages
				})
		});
		if !is_right {
			let accounts = accounts.iter().map( |( id , can_change , manages )| {
				Json::object( [
					( "account" , ( *id ).into() ) ,
					( "can" , ( if *can_change { "change" } else { "read" } ).into() ) ,
					( "manages" , ( *manages ).into() ) ,
				])
			});
			let shown = [ ( "id" , ( *id ).into() ) , ( "accounts" , Json::List( accounts.collect() ) ) ];
			parts.push( ( "everyone" , Json::object( shown ) ) );
		}
	}
	Ok( Json::object( parts ) )
}

/// Whether nobody is left who manages a list, but somebody who could.
pub( crate ) fn is_lost( list: &List , known: &Known ) -> bool {
	let mut there = list.accounts().filter( |id| known.contains_key( id ) ).peekable();
	there.peek().is_some() && !there.any( |id| list.is_managed_by( id ) )
}

/// Who gets the docs under a list whose owner is gone, of those who are still here.
pub( crate ) fn heir_of( tx: &Tx , list: Uuid , here: &BTreeSet<Uuid> ) -> Result<Option<Uuid>> {
	let mut best = None;
	for account in accounts_in( tx , list )?.intersection( here ) {
		if let Some( own ) = Sight::new( tx , *account ).in_list( list )? {
			let rank = ( own.manages , own.can );
			if best.is_none_or( |( most , _ )| rank > most ) {
				best = Some( ( rank , *account ) );
			}
		}
	}
	Ok( best.map( |( _ , account )| account ) )
}

/// Whether an account is in one of these groups. Each is a UUID, or the name that an admin gave
/// a group.
pub( crate ) fn is_in_any( sight: &Sight , names: &[ String ] ) -> Result<bool> {
	for id in own_groups( sight )? {
		if let Some( ( head , list ) ) = find( sight.tx , id )?
			&& list.kind == Kind::Group
			&& head.gone.is_none()
		{
			let own = id.to_string();
			let name = head.name.filter( |_| head.is_admins );
			if names.iter().any( |one| *one == own || Some( one ) == name.as_ref() ) {
				return Ok( true );
			}
		}
	}
	Ok( false )
}

/// Everything that an account is on, and the group of everyone.
fn own_groups( sight: &Sight ) -> Result<Vec<Uuid>> {
	let mut ids: Vec<_> =
		of_account( sight.tx , sight.account )?.into_iter().map( |( _ , id )| id ).collect();
	ids.extend( everyone_for( sight )? );
	Ok( ids )
}

/// The group of everybody, if the account is in it. A guest only is if the link says so.
fn everyone_for( sight: &Sight ) -> Result<Option<Uuid>> {
	let guest = guest( sight.tx , sight.account )?;
	Ok( everyone( sight.tx )?.filter( |_| guest.shares && guest.counts ) )
}

/// The docs that everybody in the instance gets to, each once.
pub( crate ) fn docs_of_everyone( tx: &Tx ) -> Result<BTreeSet<( Uuid , Uuid )>> {
	let mut found = BTreeSet::new();
	let Some( everyone ) = everyone( tx )? else { return Ok( found ) };
	for list in super::save::lists_with( tx , everyone )?.into_iter().chain( [ everyone ] ) {
		found.extend( super::docs_under( tx , list )? );
	}
	Ok( found )
}

/// What the versions of lists take that an account signed, or one that was merged into it.
pub( crate ) fn size_of( tx: &Tx , account: Uuid ) -> Result<u64> {
	let ( own , mut sum ) = ( super::with_behind( tx , account )? , 0 );
	for ( _ , version ) in tx.all::<Version>( LISTS )? {
		if own.contains( &version.by ) {
			sum += ( version.text.len() + version.signature.len() ) as u64;
		}
	}
	Ok( sum )
}
