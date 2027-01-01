//! Saving a new version of a list, and what follows for everybody who was on it or is now.

use std::collections::{ BTreeMap , BTreeSet , HashMap };

use anyhow::{ Context as _ , Result };
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use jiff::Timestamp;

use super::feed::{ Lost , lose };
use super::guests::{ forget_guest , guest };
use super::stands::{ acts_as , with_behind };
use super::store::{
	EVERYONE , Head , JOINED , Reaches , SealedSecret , Version , everyone , find , newest , opens , pair ,
	version_place ,
};
use super::text::{ Kind , List , Who , Wrong };
use crate::encryption::{ Statement , Uuid };
use crate::json::Json;
use crate::owner::{ AccountKeys , LONGEST_KEY , read_sealed };
use crate::store::{
	COLLECTIONS , LIST_CHANGES , LIST_HEADS , LIST_KEYS , LIST_NUMBERS , LIST_OLDER , LISTS , LISTS_OF ,
	Tx , WriteTx ,
};
use crate::wire::{ Failure , Input };

/// A new version, as a browser sends it.
#[ derive( Debug ) ]
pub( crate ) struct Change {
	list: List ,
	text: String ,
	signature: Vec<u8> ,
	key_number: u64 ,
	/// The secret for the members, or for those who do not have it yet.
	keys: BTreeMap<Uuid , SealedSecret> ,
	/// The secret before, sealed with the new one.
	older: Option<String> ,
	name: Option<String> ,
}

/// Who asks for a new version.
pub( crate ) struct Signer {
	pub account: Uuid ,
	/// The newest ones.
	pub keys: Option<AccountKeys> ,
	pub is_owner: bool ,
	/// Whether they manage people here, and with it the group of everybody.
	pub is_admin: bool ,
	/// Whether they can only take themselves off.
	pub is_viewer: bool ,
	/// The UUID that the group of everybody has.
	pub everyone: Uuid ,
}

impl From<Wrong> for Failure {
	fn from( wrong: Wrong ) -> Self {
		match wrong {
			Wrong::TooLate => Self::sharing_changed() ,
			Wrong::NotAllowed => Self::not_allowed( "You cannot change who is on this list." ) ,
			Wrong::NoManager => Self::last_manager() ,
			Wrong::Text( problem ) => Self::bad_list( problem ) ,
		}
	}
}

/// What is known of the account of a member: none if it is not in this instance, and the number of
/// its newest key if it has one.
pub( super ) type Known = HashMap<Uuid , Option<u64>>;

impl Change {
	/// The UUID of the group that it is about, if it is one, and who is in it then.
	pub fn group( &self ) -> Option<( Uuid , BTreeSet<Uuid> )> {
		( self.list.kind == Kind::Group ).then( || ( self.list.id , self.list.accounts().collect() ) )
	}

	/// The UUID of the list.
	pub fn id( &self ) -> Uuid {
		self.list.id
	}

	/// The accounts that it puts on the list and that were not on it.
	pub fn comes( &self , tx: &Tx ) -> Result<BTreeSet<Uuid>> {
		let old = find( tx , self.list.id )?.map( |( _ , old )| old );
		let is_new = |id: &Uuid| !old.as_ref().is_some_and( |old| old.has( *id ) );
		Ok( self.list.accounts().filter( is_new ).collect() )
	}

	/// What it takes on the disk.
	pub fn size( &self ) -> u64 {
		let keys: usize = self.keys.values().map( |one| one.key.len() ).sum();
		( self.text.len() + keys + self.older.as_ref().map_or( 0 , String::len ) ) as u64
	}

	/// Whether there has to be room for it. Taking somebody off always works, and so does the new
	/// secret after that. Neither can go on without an end, as both add nobody.
	pub fn needs_room( &self , tx: &Tx ) -> Result<bool> {
		let old = find( tx , self.list.id )?;
		Ok( old.is_none_or( |( head , old )| {
			let adds = self.list.members.iter().any( |member| !old.members.contains( member ) );
			let is_fewer = self.list.members.len() < old.members.len();
			let is_due = head.due.is_some() && self.list.secret != old.secret;
			adds || !is_fewer && !is_due
		}))
	}

	pub fn read( input: &Input ) -> Result<Self , Failure> {
		let text = input.text( "text" )?.to_owned();
		let list = List::read( &text )?;
		let signature = URL_SAFE_NO_PAD
			.decode( input.text( "signature" )? )
			.map_err( |_| Failure::bad_signature() )?;
		let missing = || Failure::bad_input( "key_number" , "key_number is missing." );
		let key_number = input.optional_number( "key_number" )?.ok_or_else( missing )?;
		let mut keys = BTreeMap::new();
		for one in input.objects( "keys" )? {
			let wrong = || Failure::bad_input( "keys" , "A key is for a member of the list." );
			let member: Uuid = one.text( "member" )?.parse().map_err( |_| wrong() )?;
			if !list.members.iter().any( |on| on.who().is_some_and( |who| who.id() == member ) ) {
				return Err( wrong() );
			}
			let number = one.optional_number( "number" )?.ok_or_else( wrong )?;
			let key = read_sealed( &one , "key" , LONGEST_KEY )?;
			keys.insert( member , SealedSecret { secret: list.secret.number , number , key } );
		}
		let older = input.value( "older" ).is_some();
		let older = older.then( || read_sealed( input , "older" , LONGEST_KEY ) ).transpose()?;
		let name = input.optional_text( "name" )?.map( str::to_owned );
		let is_right = match ( list.kind , &name ) {
			( Kind::Group , Some( name ) ) => ( 1..=100 ).contains( &name.trim().chars().count() ) ,
			( Kind::Group , None ) => list.number > 1 ,
			( Kind::List , name ) => name.is_none() ,
		};
		if !is_right {
			let problem = "A group has a name of 1 to 100 letters, and nothing else has one.";
			return Err( Failure::bad_input( "name" , problem ) );
		}
		let name = name.map( |name| name.trim().to_owned() );
		Ok( Self { list , text , signature , key_number , keys , older , name } )
	}

	/// Saves it, if everything about it holds. `known` has the accounts on it.
	pub fn save( self , tx: &WriteTx , from: &Signer , known: &Known , now: Timestamp ) -> Result<Json> {
		let Self { list , text , signature , key_number , mut keys , older , name } = self;
		let signer = from.account;
		let signer_keys = from.keys.as_ref().ok_or_else( Failure::bad_signature )?;
		if signer_keys.number != key_number {
			return Err( Failure::other_account_key( signer_keys.number ).into() );
		}
		signer_keys
			.sign
			.check( &Statement::list_text( &text ) , &signature )
			.map_err( |_| Failure::bad_signature() )?;
		let before = newest( tx , list.id )?;
		let old = before.as_ref().map( |( _ , old , version )| ( old , version.text.as_str() ) );
		// The list can name an account that was merged into this one.
		let as_whom = old.map( |( old , _ )| acts_as( tx , old , signer , false ) ).transpose()?;
		let as_whom = as_whom.unwrap_or( signer );
		if !guest( tx , signer )?.shares {
			let problem = "The link between the instances does not let you share anything.";
			return Err( Failure::not_allowed( problem ).into() );
		}
		list.follows( old , as_whom , from.is_owner ).map_err( Failure::from )?;
		let old = old.map( |( old , _ )| old );
		let is_leaving = old.is_some_and( |old| list.is_leaving( old , as_whom ) );
		let is_everyone = list.id == from.everyone;
		if from.is_viewer && !is_leaving {
			return Err( Failure::read_only().into() );
		}
		// Whoever only takes themself off brings nothing for the ones who stay.
		if is_leaving
			&& !old.is_some_and( |old| old.is_managed_by( as_whom ) )
			&& ( !keys.is_empty() || name.is_some() )
		{
			return Err( Failure::from( Wrong::NotAllowed ).into() );
		}
		if is_everyone && ( list.kind != Kind::Group || !from.is_admin ) {
			return Err( Failure::not_allowed( "Only an admin changes that group." ).into() );
		}
		if before.as_ref().is_some_and( |( head , .. )| {
			head.is_hosts || head.gone.is_some() || head.heirs.is_some()
		}) {
			return Err( Failure::bad_list( "Nobody can change this list." ).into() );
		}
		// The owner gives a list to somebody only when all who managed it are gone.
		if let Some( old ) = old.filter( |old| !old.is_managed_by( as_whom ) && !is_leaving )
			&& old.accounts().any( |id| old.is_managed_by( id ) && known.contains_key( &id ) )
		{
			return Err( Failure::from( Wrong::NotAllowed ).into() );
		}
		let is_new_secret = old.is_none_or( |old| old.secret != list.secret );

		let was_on = |who: Who| {
			old.is_some_and( |old| old.members.iter().any( |one| one.who() == Some( who ) ) )
		};
		let own = with_behind( tx , signer )?;
		for member in &list.members {
			let Some( who ) = member.who() else { continue };
			let newest_key = match who {
				Who::Account( id ) => {
					let found = known.get( &id ).copied();
					if found.is_none() && !was_on( who ) {
						return Err( Failure::bad_list(
							"Somebody on the list is not in this instance." ,
						)
						.into() );
					}
					if !guest( tx , id )?.shares {
						if !was_on( who ) {
							let problem = "Nothing can be shared with somebody on the list.";
							return Err( Failure::bad_list( problem ).into() );
						}
						// The list keeps them, for when the link lets them have it again.
						keys.remove( &id );
						continue;
					}
					found.flatten()
				}
				Who::Group( id ) => {
					let group = find( tx , id )?.filter( |( _ , group )| group.kind == Kind::Group );
					let missing = || Failure::bad_list( "A group on the list is not there." );
					let ( head , group ) = group.ok_or_else( missing )?;
					// Nobody learns of a group that they are not in.
					let is_near = head.gone.is_none()
						&& ( own.iter().any( |one| group.has( *one ) ) || id == from.everyone );
					if !was_on( who ) && !is_near {
						return Err( missing().into() );
					}
					Some( group.secret.number )
				}
			};
			// Whoever's time is over gets nothing of what comes after.
			if member.is_over( now ) {
				keys.remove( &who.id() );
				continue;
			}
			let needs_key = is_new_secret || !was_on( who );
			// A key that somebody has already stays, so that nobody can put one there that opens
			// nothing.
			if !needs_key
				&& let Some( kept ) =
					tx.get::<SealedSecret>( LIST_KEYS , &pair( list.id , who.id() ) )?
				&& kept.secret == list.secret.number
				&& Some( kept.number ) == newest_key
			{
				keys.remove( &who.id() );
				continue;
			}
			match keys.get( &who.id() ) {
				Some( key ) if Some( key.number ) != newest_key => {
					return Err( Failure::other_member_key( who.id() ).into() );
				}
				None if needs_key && newest_key.is_some() => {
					let problem = "The secret is missing for somebody on the list.";
					return Err( Failure::bad_input( "keys" , problem ).into() );
				}
				_ => {}
			}
		}
		if older.is_some() != ( is_new_secret && old.is_some() ) {
			let problem = "A new secret comes with the one before, and nothing else does.";
			return Err( Failure::bad_input( "older" , problem ).into() );
		}

		if let ( Some( older ) , Some( old ) ) = ( &older , old ) {
			tx.put( LIST_OLDER , &version_place( list.id , old.secret.number ) , older )?;
		}
		if is_new_secret {
			tx.delete_all( LIST_KEYS , list.id.as_bytes() )?;
		}
		for ( member , key ) in &keys {
			tx.put( LIST_KEYS , &pair( list.id , *member ) , key )?;
		}
		let version = Version {
			text ,
			signature: URL_SAFE_NO_PAD.encode( &signature ) ,
			by: signer ,
			key_number ,
		};
		tx.put( LISTS , &version_place( list.id , list.number ) , &version )?;
		let was_due = before.as_ref().and_then( |( head , .. )| head.due ).filter( |_| !is_new_secret );
		let is_due = old.is_some_and( |old| list.needs_new_secret( old ) );
		let was_admins = before.as_ref().is_some_and( |( head , .. )| head.is_admins );
		let was_named_by = before.as_ref().and_then( |( head , .. )| head.named_by );
		let head = Head {
			number: list.number ,
			is_admins: if name.is_some() { from.is_admin } else { was_admins } ,
			named_by: if name.is_some() { Some( signer ) } else { was_named_by } ,
			name: name.or_else( || before.as_ref().and_then( |( head , .. )| head.name.clone() ) ) ,
			due: was_due.or_else( || is_due.then_some( now ) ) ,
			next_end: list.next_end( now ) ,
			is_hosts: false ,
			gone: None ,
			no_keys: before.as_ref().is_some_and( |( head , .. )| head.no_keys ) ,
			heirs: None ,
		};
		tx.put( LIST_HEADS , list.id.as_bytes() , &head )?;
		if is_everyone {
			tx.put( LIST_NUMBERS , EVERYONE , &list.id )?;
		}

		let gone = old.into_iter().flat_map( |old| old.members.iter() );
		let gone = gone.filter_map( super::text::Member::who ).filter( |who| !list.is_on( *who ) );
		for who in gone {
			tx.delete( LIST_KEYS , &pair( list.id , who.id() ) )?;
			if let Who::Group( group ) = who {
				tx.delete( LISTS_OF , &pair( group , list.id ) )?;
			}
		}
		for group in list.groups() {
			put_group( tx , group , list.id )?;
		}
		follow( tx , &list , old , now )?;
		if list.kind == Kind::Group && is_new_secret && old.is_some() {
			// Whoever left the group had their secrets too.
			for id in lists_with( tx , list.id )? {
				mark_due( tx , id , now )?;
			}
		}
		Ok( Json::object( [ ( "number" , list.number.into() ) , ( "due" , head.due.into() ) ] ) )
	}
}

/// Notes that a group is on a list.
pub( super ) fn put_group( tx: &WriteTx , group: Uuid , list: Uuid ) -> Result<()> {
	tx.replace( LISTS_OF , &pair( group , list ) , &Reaches { at: 0 , opens: true } )
}

/// The lists that a group is on.
pub( super ) fn lists_with( tx: &Tx , group: Uuid ) -> Result<Vec<Uuid>> {
	let places = tx.places( LISTS_OF , group.as_bytes() , None , usize::MAX )?;
	places.iter().map( |place| Ok( Uuid::from_slice( &place[ 16.. ] )? ) ).collect()
}

/// Says that a list needs a new secret.
pub( crate ) fn mark_due( tx: &WriteTx , id: Uuid , now: Timestamp ) -> Result<()> {
	let head: Option<Head> = tx.get( LIST_HEADS , id.as_bytes() )?;
	let head = head.context( "a list is not there" )?;
	let due = head.due.or( Some( now ) );
	tx.put( LIST_HEADS , id.as_bytes() , &Head { due , ..head } )
}

/// Puts down who gets to a list and to those that it is on, after somebody came or went.
pub( super ) fn follow( tx: &WriteTx , list: &List , old: Option<&List> , now: Timestamp ) -> Result<()> {
	let accounts_of = |list: &List| -> Result<BTreeSet<Uuid>> {
		let mut found: BTreeSet<_> = list.accounts().collect();
		for group in list.groups() {
			if let Some( ( _ , group ) ) = find( tx , group )? {
				found.extend( group.accounts() );
			}
		}
		Ok( found )
	};
	let mut accounts = accounts_of( list )?;
	if let Some( old ) = old {
		accounts.extend( accounts_of( old )? );
	}
	settle( tx , list , &accounts , now )?;
	if list.kind == Kind::Group {
		for id in lists_with( tx , list.id )? {
			let ( _ , above ) = find( tx , id )?.context( "a group is on a list that is not there" )?;
			settle( tx , &above , &accounts , now )?;
		}
	}
	Ok( () )
}

/// The same for one account and one list, after something else changed what it can have.
pub( super ) fn settle_account(
	tx: &WriteTx ,
	list: &List ,
	account: Uuid ,
	now: Timestamp ,
) -> Result<()> {
	settle( tx , list , &BTreeSet::from( [ account ] ) , now )
}

/// The same for some accounts and one list.
fn settle( tx: &WriteTx , list: &List , accounts: &BTreeSet<Uuid> , now: Timestamp ) -> Result<()> {
	let mut groups = HashMap::new();
	for id in list.groups() {
		groups.extend( find( tx , id )?.map( |( _ , group )| ( id , group ) ) );
	}
	let everyone = everyone( tx )?;
	for account in accounts {
		let place = pair( *account , list.id );
		let before: Option<Reaches> = tx.get( LISTS_OF , &place )?;
		let guest = guest( tx , *account )?;
		if guest.rights( list , *account , everyone , now , |id| groups.get( &id ) ).is_none() {
			if before.is_some() {
				tx.delete( LISTS_OF , &place )?;
				lose_list( tx , *account , list.id , now )?;
			}
			continue;
		}
		let opens = opens( tx , list , *account )?;
		// With the secret comes everything that was closed until then.
		if before.is_none_or( |before| before.opens != opens ) {
			let at = tx.get::<u64>( LIST_NUMBERS , JOINED )?.unwrap_or( 0 ) + 1;
			tx.put( LIST_NUMBERS , JOINED , &at )?;
			tx.put( LISTS_OF , &place , &Reaches { at , opens } )?;
		}
	}
	Ok( () )
}

/// Tells the browsers of an account that everything under a list is out of reach.
fn lose_list( tx: &WriteTx , account: Uuid , list: Uuid , at: Timestamp ) -> Result<()> {
	for place in tx.places( COLLECTIONS , &[] , None , usize::MAX )? {
		let collection = Uuid::from_slice( &place )?;
		if !tx.places( LIST_CHANGES , &pair( list , collection ) , None , 1 )?.is_empty() {
			lose( tx , account , collection , Lost { at , doc: None , list: Some( list ) } )?;
		}
	}
	Ok( () )
}

/// Takes the secrets from everybody whose right on a list is over by now.
///
/// # Errors
///
/// Those of the disk.
pub( crate ) fn end_over( tx: &WriteTx , now: Timestamp ) -> Result<()> {
	for ( place , head ) in tx.all::<Head>( LIST_HEADS )? {
		if head.next_end.is_none_or( |end| end > now ) {
			continue;
		}
		let id = Uuid::from_slice( &place )?;
		let ( _ , list ) = find( tx , id )?.context( "it was just there" )?;
		for member in list.members.iter().filter( |member| member.is_over( now ) ) {
			if let Some( who ) = member.who() {
				tx.delete( LIST_KEYS , &pair( id , who.id() ) )?;
			}
		}
		let due = head.due.or( Some( now ) );
		tx.put( LIST_HEADS , &place , &Head { due , next_end: list.next_end( now ) , ..head } )?;
		follow( tx , &list , None , now )?;
	}
	Ok( () )
}

/// Whether any right is over that `end_over` has not seen.
pub( crate ) fn has_over( tx: &Tx , now: Timestamp ) -> Result<bool> {
	let mut all = tx.all::<Head>( LIST_HEADS )?.into_iter();
	Ok( all.any( |( _ , head )| head.next_end.is_some_and( |end| end <= now ) ) )
}

/// Notes that the lists with an account on them need a new secret, because it has newer keys. A
/// device that was removed has the older ones, and those open the secrets from before. A list that
/// it gets to through a group follows once the group has a new secret.
///
/// # Errors
///
/// Those of the disk.
pub( crate ) fn mark_renewed( tx: &WriteTx , account: Uuid , now: Timestamp ) -> Result<()> {
	for ( _ , id ) in super::feed::alone( tx , account )? {
		let Some( ( head , list ) ) = find( tx , id )? else { continue };
		if !head.is_hosts && head.gone.is_none() && list.accounts().any( |one| one == account ) {
			mark_due( tx , id , now )?;
		}
	}
	Ok( () )
}

/// Takes the secrets from an account that was removed. The lists still name it until a browser that
/// manages them makes new ones.
///
/// # Errors
///
/// Those of the disk.
pub( crate ) fn forget_account( tx: &WriteTx , account: Uuid , now: Timestamp ) -> Result<()> {
	// Nobody is left for those that it stood for either.
	for id in with_behind( tx , account )?.into_iter().skip( 1 ) {
		super::stands::end( tx , id , account )?;
		forget_account( tx , id , now )?;
	}
	for ( _ , id ) in super::feed::alone( tx , account )? {
		tx.delete( LIST_KEYS , &pair( id , account ) )?;
		tx.delete( LISTS_OF , &pair( account , id ) )?;
		mark_due( tx , id , now )?;
	}
	forget_guest( tx , account )
}
