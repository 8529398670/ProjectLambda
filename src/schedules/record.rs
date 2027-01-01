//! What the host saves of each schedule and trigger, in the database of its instance.

use std::collections::{ BTreeMap , BTreeSet };

use anyhow::{ Context as _ , Result };
use jiff::tz::TimeZone;
use jiff::{ SignedDuration , Timestamp };
use serde::{ Deserialize , Serialize };

use super::Cron;
use crate::docs::{ Allowed , Wanted , closed_among };
use crate::encryption::{ Uuid , short_hash };
use crate::json::Json;
use crate::people::Instance;
use crate::store::{ Database , SCHEDULES , SCHEDULES_DUE , Tx , WriteTx };
use crate::wire::Access;

/// What it may do in a collection that was chosen for it.
#[ derive( Clone , Copy , Debug , PartialEq , Eq , PartialOrd , Ord , Serialize , Deserialize ) ]
#[ serde( rename_all = "lowercase" ) ]
pub enum Does {
	/// Only new docs, also where it could open none.
	Add ,
	Read ,
	Change ,
}

impl Does {
	pub fn name( self ) -> &'static str {
		match self {
			Self::Add => "add" ,
			Self::Read => "read" ,
			Self::Change => "change" ,
		}
	}

	pub fn read( text: &str ) -> Option<Self> {
		[ Self::Add , Self::Read , Self::Change ].into_iter().find( |one| one.name() == text )
	}
}

impl From<Access> for Does {
	fn from( access: Access ) -> Self {
		match access {
			Access::Add => Self::Add ,
			Access::Read => Self::Read ,
			Access::Write => Self::Change ,
		}
	}
}

impl From<Does> for Access {
	fn from( does: Does ) -> Self {
		match does {
			Does::Add => Self::Add ,
			Does::Read => Self::Read ,
			Does::Change => Self::Write ,
		}
	}
}

impl Does {
	/// Whether somebody who has this access can give this. Reading alone lets nobody add.
	pub fn is_within( self , most: Access ) -> bool {
		match self {
			Self::Add => most != Access::Read ,
			Self::Read => most >= Access::Read ,
			Self::Change => most == Access::Write ,
		}
	}
}

/// What sets it off.
#[ derive( Clone , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
pub enum When {
	/// The five fields of cron.
	Repeats( String ) ,
	Once( Timestamp ) ,
	/// Each change in this collection.
	Changes( Uuid ) ,
}

/// Who made it, which says who can change it.
#[ derive( Clone , Copy , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
pub enum Maker {
	/// Somebody on the host's own screen.
	Person ,
	Page ,
	Lambda( Uuid ) ,
}

/// Why it does not run.
#[ derive( Clone , Copy , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
pub enum Paused {
	/// Somebody wanted that.
	ByHand ,
	/// It failed too often in a row.
	Failed ,
	/// Too much changed at once.
	Flood ,
	/// Its person has no place there now, or cannot open its app.
	Closed ,
	/// The API key that made it was stopped, or has ended.
	Key ,
}

impl Paused {
	pub fn name( self ) -> &'static str {
		match self {
			Self::ByHand => "by_hand" ,
			Self::Failed => "failed" ,
			Self::Flood => "flood" ,
			Self::Closed => "closed" ,
			Self::Key => "key" ,
		}
	}
}

#[ derive( Clone , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
pub struct Schedule {
	pub account: Uuid ,
	pub app: Uuid ,
	/// Its maker knows it by this.
	pub name: String ,
	/// What a person sees in place of the name.
	pub label: Option<String> ,
	pub maker: Maker ,
	/// The page that it began with, which can see its jobs.
	pub page: Uuid ,
	/// The repo of its maker.
	pub repo: String ,
	/// The full name.
	pub lambda: String ,
	/// As JSON.
	pub input: String ,
	pub when: When ,
	pub zone: String ,
	pub collections: BTreeMap<String , Does> ,
	pub made: Timestamp ,
	pub paused: Option<Paused> ,
	/// How often it failed in a row.
	pub failed: u32 ,
	/// When it runs next, if it is for a time.
	pub next: Option<Timestamp> ,
	/// How far a trigger is in the changes of its collection, and since when.
	pub position: String ,
	pub looked: Timestamp ,
	/// The time of the last entry in a drop box that it knows.
	pub entries: Timestamp ,
	/// Its last run.
	pub job: Option<Uuid> ,
	pub ran: Option<Timestamp> ,
	/// When a run was left out last, because the one before still went on.
	pub skipped: Option<Timestamp> ,
	/// What its person signed, so that its lambda can add to end-to-end collections.
	#[ serde( default , skip_serializing_if = "Option::is_none" ) ]
	pub right: Option<Allowed> ,
	/// The API key that made it, or that a lambda was called with which made it. It runs for as long
	/// as the key is good.
	#[ serde( default , skip_serializing_if = "Option::is_none" ) ]
	pub key: Option<Uuid> ,
}

/// The ID follows from who can use the name, so that saving it again replaces it.
pub fn id_of( account: Uuid , app: Uuid , maker: Maker , name: &str ) -> Uuid {
	let whose = if maker == Maker::Person { "person" } else { "app" };
	short_hash( &format!( "schedule {account} {app} {whose} {name}" ) )
}

fn place_of( account: Uuid , id: Uuid ) -> Vec<u8> {
	[ account.as_bytes() , id.as_bytes() ].concat()
}

/// In the list of what is due, triggers come after every time.
const TRIGGERS: [ u8; 8 ] = [ 0xff; 8 ];

impl Schedule {
	/// What a person calls it.
	pub fn shown_name( &self ) -> &str {
		self.label.as_deref().unwrap_or( &self.name )
	}

	pub fn is_trigger( &self ) -> bool {
		matches!( self.when , When::Changes( _ ) )
	}

	pub fn zone( &self ) -> TimeZone {
		TimeZone::get( &self.zone ).unwrap_or( TimeZone::UTC )
	}

	/// When it runs next after a moment. One for a single time does only if that is still to come.
	pub fn next_after( &self , now: Timestamp ) -> Option<Timestamp> {
		match &self.when {
			When::Repeats( cron ) => Cron::read( cron ).ok()?.next( now , &self.zone() ) ,
			When::Once( at ) => Some( *at ).filter( |at| *at > now ) ,
			When::Changes( _ ) => None ,
		}
	}

	/// Whether somebody wants the same of both. How far each is does not count.
	pub fn is_as( &self , other: &Self ) -> bool {
		self.lambda == other.lambda
			&& self.input == other.input
			&& self.when == other.when
			&& self.zone == other.zone
			&& self.label == other.label
			&& self.collections == other.collections
	}

	/// Where it is among all that wait for something.
	fn due_place( &self , id: Uuid ) -> Option<Vec<u8>> {
		if self.paused.is_some() {
			return None;
		}
		let at = match self.next {
			_ if self.is_trigger() => TRIGGERS ,
			Some( next ) => u64::try_from( next.as_millisecond() ).unwrap_or( 0 ).to_be_bytes() ,
			None => return None ,
		};
		Some( [ &at[ .. ] , &place_of( self.account , id ) ].concat() )
	}
}

pub fn find( tx: &Tx , account: Uuid , id: Uuid ) -> Result<Option<Schedule>> {
	tx.get( SCHEDULES , &place_of( account , id ) )
}

/// Saves it, or removes it if there is no new one.
pub fn put(
	tx: &WriteTx ,
	id: Uuid ,
	before: Option<&Schedule> ,
	after: Option<&Schedule> ,
) -> Result<()> {
	if let Some( before ) = before {
		if let Some( place ) = before.due_place( id ) {
			tx.delete( SCHEDULES_DUE , &place )?;
		}
		if after.is_none() {
			tx.delete( SCHEDULES , &place_of( before.account , id ) )?;
		}
	}
	if let Some( after ) = after {
		if let Some( place ) = after.due_place( id ) {
			tx.put( SCHEDULES_DUE , &place , &() )?;
		}
		tx.put( SCHEDULES , &place_of( after.account , id ) , after )?;
	}
	Ok( () )
}

/// Those of one account, or of all.
pub fn all( tx: &Tx , account: Option<Uuid> ) -> Result<Vec<( Uuid , Schedule )>> {
	let prefix = account.map( |account| account.as_bytes().to_vec() ).unwrap_or_default();
	let found = tx.list::<Schedule>( SCHEDULES , &prefix , None , usize::MAX )?;
	found.into_iter().map( |( place , one )| Ok( ( id_in( &place )? , one ) ) ).collect()
}

/// The schedules and triggers of an account, for the page of its person.
pub fn show_for( tx: &Tx , account: Uuid ) -> Result<Json> {
	let shown = all( tx , Some( account ) )?.into_iter().map( |( _ , one )| {
		Json::object( [
			( "name" , one.shown_name().into() ) ,
			( "is_trigger" , one.is_trigger().into() ) ,
			( "is_paused" , one.paused.is_some().into() ) ,
			( "ran_at" , one.ran.into() ) ,
		])
	});
	Ok( Json::List( shown.collect() ) )
}

fn id_in( place: &[ u8 ] ) -> Result<Uuid> {
	let id = place.len().checked_sub( 16 ).context( "the place of a schedule" )?;
	Ok( Uuid::from_slice( &place[ id.. ] )? )
}

/// The account and the ID at a place among all that wait.
fn read_due( place: &[ u8 ] ) -> Result<( Uuid , Uuid )> {
	let account = place.get( 8..24 ).context( "the place of what is due" )?;
	Ok( ( Uuid::from_slice( account )? , id_in( place )? ) )
}

/// The account and the ID of each that is due, and when the next one is after them.
pub type Due = ( Vec<( Uuid , Uuid )> , Option<Timestamp> );

/// What is due until a moment, the first one first.
pub fn due( tx: &Tx , until: Timestamp , most: usize ) -> Result<Due> {
	let mut found = Vec::new();
	for place in tx.places( SCHEDULES_DUE , &[] , None , most.saturating_add( 1 ) )? {
		if place.starts_with( &TRIGGERS ) {
			break;
		}
		let at = u64::from_be_bytes( *place.first_chunk().context( "a time" )? );
		let at = Timestamp::from_millisecond( i64::try_from( at )? )?;
		if at > until || found.len() == most {
			return Ok( ( found , Some( at ) ) );
		}
		found.push( read_due( &place )? );
	}
	Ok( ( found , None ) )
}

/// The triggers that are not paused.
pub fn triggers( tx: &Tx ) -> Result<Vec<( Uuid , Schedule )>> {
	let mut found = Vec::new();
	for place in tx.places( SCHEDULES_DUE , &TRIGGERS , None , usize::MAX )? {
		let ( account , id ) = read_due( &place )?;
		found.extend( find( tx , account , id )?.map( |one| ( id , one ) ) );
	}
	Ok( found )
}

/// The time of the last entry of a drop box that a trigger of a collection has seen.
pub fn entries_seen( tx: &Tx , collection: Uuid ) -> Result<Option<Timestamp>> {
	let all = triggers( tx )?.into_iter().map( |( _ , one )| one );
	let of_this = all.filter( |one| matches!( one.when , When::Changes( id ) if id == collection ) );
	Ok( of_this.map( |one| one.entries ).max() )
}

/// The name, if somebody gives it to another account, and what it is there. It waits until its
/// person has it run again. One that an API key made ends with that key, and does not go along.
fn moved( one: &Schedule , into: Uuid , collections: &BTreeMap<Uuid , Uuid> ) -> Option<Schedule> {
	let when = match &one.when {
		When::Changes( collection ) => When::Changes( *collections.get( collection )? ) ,
		other => other.clone() ,
	};
	one.key.is_none().then( || Schedule {
		account: into ,
		when ,
		paused: Some( Paused::ByHand ) ,
		failed: 0 ,
		position: String::new() ,
		job: None ,
		right: None ,
		..one.clone()
	})
}

/// How many of an account go along to an instance with these apps and collections.
pub fn count_moving(
	tx: &Tx ,
	account: Uuid ,
	apps: &BTreeSet<Uuid> ,
	collections: &BTreeMap<Uuid , Uuid> ,
) -> Result<u64> {
	let all = all( tx , Some( account ) )?.into_iter();
	let goes =
		|one: &Schedule| apps.contains( &one.app ) && moved( one , account , collections ).is_some();
	Ok( u64::try_from( all.filter( |( _ , one )| goes( one ) ).count() )? )
}

/// Gives those of an account to another one in another instance. What has the same name there stays.
pub fn move_all(
	( from , to ): ( &Database , &Database ) ,
	( account , into ): ( Uuid , Uuid ) ,
	apps: &BTreeSet<Uuid> ,
	collections: &BTreeMap<Uuid , Uuid> ,
) -> Result<()> {
	let found = from.view( |tx| all( tx , Some( account ) ) )?;
	to.update( |tx| {
		for ( _ , one ) in &found {
			let id = id_of( into , one.app , one.maker , &one.name );
			if let Some( one ) = moved( one , into , collections )
				&& apps.contains( &one.app )
				&& find( tx , into , id )?.is_none()
			{
				put( tx , id , None , Some( &one ) )?;
			}
		}
		Ok( () )
	})?;
	from.update( |tx| forget_account( tx , account ) )
}

/// Gives those of an account to the one that stands for it. What has the same name there stays.
pub fn hand_on( tx: &WriteTx , account: Uuid , into: Uuid ) -> Result<()> {
	for ( _ , one ) in all( tx , Some( account ) )? {
		let id = id_of( into , one.app , one.maker , &one.name );
		let same = match one.when {
			When::Changes( collection ) => BTreeMap::from( [ ( collection , collection ) ] ) ,
			_ => BTreeMap::new() ,
		};
		if let Some( one ) = moved( &one , into , &same )
			&& find( tx , into , id )?.is_none()
		{
			put( tx , id , None , Some( &one ) )?;
		}
	}
	forget_account( tx , account )
}

/// Gives an account back what ran for it. It waits until its person has it run again.
pub fn bring_back( tx: &WriteTx , account: Uuid , was: &[ ( Uuid , Schedule ) ] ) -> Result<()> {
	for ( id , one ) in was {
		if one.key.is_none() && find( tx , account , *id )?.is_none() {
			let one = Schedule {
				paused: Some( Paused::ByHand ) ,
				job: None ,
				right: None ,
				..one.clone()
			};
			put( tx , *id , None , Some( &one ) )?;
		}
	}
	Ok( () )
}

pub fn count( tx: &Tx , account: Uuid ) -> Result<usize> {
	Ok( tx.places( SCHEDULES , account.as_bytes() , None , usize::MAX )?.len() )
}

/// Takes away those of an account that is gone.
pub fn forget_account( tx: &WriteTx , account: Uuid ) -> Result<()> {
	for ( id , one ) in all( tx , Some( account ) )? {
		put( tx , id , Some( &one ) , None )?;
	}
	Ok( () )
}

/// Brings back the next times that a clock far ahead has led to. If it was set back by less than
/// this, nothing changes, so that nothing runs twice.
pub fn mend( tx: &WriteTx , now: Timestamp , ahead: SignedDuration ) -> Result<()> {
	for ( id , before ) in all( tx , None )? {
		let latest = before.next_after( now + ahead );
		if before.next.zip( latest ).is_some_and( |( next , latest )| next > latest ) {
			let after = Schedule { next: before.next_after( now ) , ..before.clone() };
			put( tx , id , Some( &before ) , Some( &after ) )?;
		}
	}
	Ok( () )
}

/// Leaves out every run that was due before a host came back from a backup, because it can have
/// happened then. It says how many schedules that is about.
pub fn after_restore( database: &Database , now: Timestamp ) -> Result<usize> {
	database.update( |tx| {
		let mut count = 0;
		for ( id , before ) in all( tx , None )? {
			if before.paused.is_some() || before.next.is_none_or( |next| next > now ) {
				continue;
			}
			let after = Schedule { next: before.next_after( now ) , ..before.clone() };
			let after = Some( after ).filter( |after| after.next.is_some() );
			put( tx , id , Some( &before ) , after.as_ref() )?;
			count += 1;
		}
		Ok( count )
	})
}

/// What the schedules of an account take of what it can store, in bytes.
pub fn size_of( tx: &Tx , account: Uuid ) -> Result<u64> {
	Ok( all( tx , Some( account ) )?.iter().map( |( _ , one )| one.input.len() as u64 ).sum() )
}

/// The rights that those of an account ask for.
pub fn rights_of( tx: &Tx , instance: &Instance , account: Uuid ) -> Result<Vec<Wanted>> {
	let all = all( tx , Some( account ) )?.into_iter();
	Ok( all.filter_map( |( _ , one )| one.wanted( instance ) ).collect() )
}

impl Schedule {
	/// What its person has to sign, if anything.
	pub fn wanted( &self , instance: &Instance ) -> Option<Wanted> {
		let right = self.right?;
		let collections = closed_among( instance , self.account , &self.collections );
		Some( Wanted { right , name: self.lambda.clone() , collections } )
	}
}
