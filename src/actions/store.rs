//! The actions on the disk. An action has parts, one for each new revision of a doc and each
//! change of a file, and each part has a note that says how it is taken back.

use std::cell::{ Cell , OnceCell , RefCell };
use std::collections::{ BTreeMap , BTreeSet , HashMap };
use std::time::Duration;

use anyhow::{ Context as _ , Result };
use jiff::Timestamp;
use serde::{ Deserialize , Serialize };

use super::Direction;
use crate::carry::SignedIn;
use crate::docs::release;
use crate::encryption::Uuid;
use crate::keeping;
use crate::lists::Under;
use crate::lists::text::Can;
use crate::room::{ Asker , Held , Share as Room };
use crate::schedules::Changed;
use crate::store::{
	ACTION_NOTES , ACTION_NUMBERS , ACTION_PARTS , ACTION_STACKS , ACTIONS , ACTIONS_BY ,
	ACTIONS_OF_DOC , Bucket , Database , Tx , WriteTx ,
};
use crate::wire::Failure;

/// How long after its last change an action of a page still takes another one.
const LONGEST_GROUP: Duration = Duration::from_secs( 10 * 60 );

/// How many characters are kept of what a page or a browser says about an action.
const LONGEST_TEXT: usize = 200;

/// How long an address in an app can be. The shell takes no longer one of a page.
const LONGEST_VIEW: usize = 4000;

/// How many parts are read at once.
const AT_ONCE: usize = 500;

/// How many parts an action has at most, and how much its notes take, in bytes. What comes after that is
/// another action, because one is read as a whole to take it back, and others wait for that. The changes
/// of one call stay together.
const MOST_PARTS: u64 = 10_000;
const MOST_NOTES: u64 = 50_000_000;

/// What the records of a part take on the disk besides its note, in bytes.
const PART_RECORDS: u64 = 1000;

/// The largest number that an action or a part can have. Nobody ever gets there by saving.
pub const LARGEST: u64 = ( 1 << 53 ) - 1;

/// How many changes of one doc or file are gone through at most.
const MOST_CHANGES: usize = 50_000;

/// How many parts one transaction forgets, as everybody else waits for it. The rest goes in others.
const FORGOTTEN_AT_ONCE: usize = 2000;

/// How long that waits for its turn.
const LONGEST_WAIT: Duration = Duration::from_secs( 10 );

/// What a part takes in memory, in bytes.
const PART_MEMORY: usize = 800;

/// Who made an action.
#[ derive( Clone , Copy , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
pub enum Maker {
	Page ,
	Lambda ,
	/// An API key, or a lambda that it called.
	Key( Uuid ) ,
}

impl Maker {
	/// The key that all of it was done with, if there was one.
	#[ must_use ]
	pub fn key( self ) -> Option<Uuid> {
		if let Self::Key( key ) = self { Some( key ) } else { None }
	}
}

impl Action {
	/// Whose steps it is one of: those in the app, or those with the key.
	#[ must_use ]
	pub fn steps_of( &self ) -> Uuid {
		self.maker.key().unwrap_or( self.app )
	}
}

/// What a request says about the action that it belongs to. A lambda has that of the request
/// that it runs for.
#[ derive( Clone , Debug , Default , PartialEq , Eq , Serialize , Deserialize ) ]
pub struct About {
	/// The action that its changes join. Without one that is the one of the request itself.
	pub part_of: Option<Uuid> ,
	/// The address in the app that it was done at.
	pub view: String ,
	/// What the page calls it, if the host may know.
	pub label: Option<String> ,
	/// What the browser calls itself.
	pub browser: String ,
	/// The action that all of it takes back or does again. Only the host says that.
	pub undoes: Option<( Uuid , Direction )> ,
	/// Who did it on the other side of a mirror. Only the host says that.
	#[ serde( default , skip_serializing_if = "Option::is_none" ) ]
	pub through: Option<String> ,
}

impl About {
	/// Without what is too long.
	#[ must_use ]
	pub fn cut( mut self ) -> Self {
		let cut = |text: &str| text.chars().take( LONGEST_TEXT ).collect::<String>();
		// Half an address would lead somewhere else.
		if self.view.len() > LONGEST_VIEW || !self.view.starts_with( '/' ) {
			self.view = String::new();
		}
		self.browser = cut( &self.browser );
		self.label = self.label.map( |label| cut( label.trim() ) ).filter( |label| !label.is_empty() );
		self
	}
}

/// Something that one person did in one app.
#[ derive( Clone , Debug , Serialize , Deserialize ) ]
pub struct Action {
	pub account: Uuid ,
	pub app: Uuid ,
	/// They count up, over all actions of an instance.
	pub number: u64 ,
	pub first: Timestamp ,
	pub last: Timestamp ,
	pub maker: Maker ,
	pub about: About ,
	/// The action that this one takes back, or does again.
	pub undoes: Option<( Uuid , Direction )> ,
	/// The action whose parts say what is now to be taken back: itself, or what undid or redid it
	/// last.
	pub standing: Uuid ,
	pub is_undone: bool ,
	/// What is taking it back right now, or broke off in the middle.
	pub taking: Option<Uuid> ,
	/// Where later changes go that say they belong to this one.
	pub goes_on_in: Option<Uuid> ,
	pub parts: u64 ,
	/// How many of the parts changed anything.
	pub steps: u64 ,
	/// Of all its notes and what else its parts take, in bytes.
	pub size: u64 ,
	/// Whether something was done that the host cannot take back, such as sending a mail.
	pub is_outside: bool ,
	/// Whether it was tried and cannot be taken back, so what came before is next.
	pub is_passed: bool ,
	/// The moment that it went back to, if it did that.
	pub back_to: Option<Timestamp> ,
	/// How many triggers in a row led to it.
	#[ serde( default , skip_serializing_if = "is_none" ) ]
	pub depth: u32 ,
}

fn is_none( depth: &u32 ) -> bool {
	*depth == 0
}

/// What a part is about.
#[ derive( Clone , Copy , Debug , PartialEq , Eq , Hash , Serialize , Deserialize ) ]
pub enum Subject {
	Doc( Uuid ) ,
	File( Uuid ) ,
	/// What a lambda did elsewhere.
	Call( Uuid ) ,
	/// A schedule or a trigger.
	Schedule( Uuid ) ,
}

impl Subject {
	pub fn id( self ) -> Uuid {
		match self {
			Self::Doc( id ) | Self::File( id ) | Self::Call( id ) | Self::Schedule( id ) => id ,
		}
	}
}

/// One part, without its note.
#[ derive( Clone , Debug , Serialize , Deserialize ) ]
pub struct Part {
	pub collection: Uuid ,
	pub subject: Subject ,
	/// The one that a doc had after it, or 0.
	pub revision: u64 ,
	/// The action that is signed with that revision.
	pub action: Uuid ,
	pub at: Timestamp ,
	/// When the doc would have deleted itself, before and after.
	pub delete_at: ( Option<Timestamp> , Option<Timestamp> ) ,
	/// What else was known of a doc before it.
	pub before: Option<Before> ,
	/// Whether nothing became different.
	pub is_same: bool ,
	/// Whether it was taken back already, by an action that is not finished.
	pub is_back: bool ,
	pub size: u64 ,
	/// The list that a doc was under after it.
	#[ serde( default , skip_serializing_if = "Option::is_none" ) ]
	pub list: Option<Uuid> ,
	/// Whether only lambdas write there. Then no undo of docs takes it back, and whoever started the
	/// lambda hears of it only if they could read the doc.
	#[ serde( default , skip_serializing_if = "std::ops::Not::not" ) ]
	pub is_lambdas: bool ,
}

/// What history needs of a state that is gone.
#[ derive( Clone , Copy , Debug , Serialize , Deserialize ) ]
pub struct Before {
	pub changed_at: Timestamp ,
	/// Whether someone had deleted it.
	pub is_deleted: bool ,
	/// When its time was over, if it was. Nobody did that, so there is no part about it.
	pub ended_at: Option<Timestamp> ,
	/// The account that had changed it last.
	#[ serde( default , skip_serializing_if = "Option::is_none" ) ]
	pub by: Option<Uuid> ,
	/// The list that it was under.
	#[ serde( default , skip_serializing_if = "Option::is_none" ) ]
	pub list: Option<Uuid> ,
}

impl Part {
	/// What a lambda did in one call.
	pub fn of_call( id: Uuid , action: Uuid , at: Timestamp ) -> Self {
		Self::nowhere( Subject::Call( id ) , action , at )
	}

	pub fn of_schedule( id: Uuid , action: Uuid , at: Timestamp ) -> Self {
		Self::nowhere( Subject::Schedule( id ) , action , at )
	}

	fn nowhere( subject: Subject , action: Uuid , at: Timestamp ) -> Self {
		Self {
			collection: NOWHERE ,
			subject ,
			revision: 0 ,
			action ,
			at ,
			delete_at: ( None , None ) ,
			before: None ,
			is_same: false ,
			is_back: false ,
			size: 0 ,
			list: None ,
			is_lambdas: false ,
		}
	}
}

/// The collection of what is in none.
const NOWHERE: Uuid = Uuid( [ 0; 16 ] );

/// What another lambda gets to take back a call, as JSON. A share is one without a lambda, as a
/// browser takes that back.
#[ derive( Clone , Debug , Default , Serialize , Deserialize ) ]
pub struct LambdaCall {
	/// The full name of that lambda.
	pub undo: String ,
	pub input: String ,
	pub result: String ,
	#[ serde( default , skip_serializing_if = "Option::is_none" ) ]
	pub share: Option<Share> ,
}

/// That somebody got more than they had before, of a doc or in a group.
#[ derive( Clone , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
pub struct Share {
	pub what: Shared ,
	pub gave: Vec<Given> ,
}

#[ derive( Clone , Copy , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
pub enum Shared {
	Doc { collection: Uuid , doc: Uuid } ,
	Group( Uuid ) ,
}

/// One person or group with what they could do before, as a list says it.
#[ derive( Clone , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
pub struct Given {
	pub id: Uuid ,
	pub is_group: bool ,
	pub before: Option<Had> ,
}

#[ derive( Clone , Copy , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
pub struct Had {
	pub can: Can ,
	pub manages: bool ,
	pub until: Option<Timestamp> ,
}

/// The note of a part.
#[ derive( Clone , Debug , Serialize , Deserialize ) ]
pub enum Kept {
	/// As [`super::Note`] writes it.
	Open( String ) ,
	Sealed( SealedNote ) ,
	File( FileChange ) ,
	Call( LambdaCall ) ,
	Schedule( Box<Changed> ) ,
}

/// The note about an end-to-end doc. Only those who can open the doc can open it.
#[ derive( Clone , Debug , Serialize , Deserialize ) ]
pub struct SealedNote {
	/// The doc's key after the change, wrapped as in the doc. All of these are in Base64url.
	pub key: String ,
	pub key_number: u64 ,
	pub note: String ,
	pub signature: String ,
	/// The permit of the call that made the change, if that was a lambda.
	pub permit: Option<Uuid> ,
	/// The public key of the lambda that made it without one, because the host can open the doc.
	#[ serde( default , skip_serializing_if = "Option::is_none" ) ]
	pub lambda: Option<String> ,
	/// The API key that made it.
	#[ serde( default , skip_serializing_if = "Option::is_none" ) ]
	pub right: Option<Uuid> ,
	/// The list that the doc was under then, and the account that made the change.
	#[ serde( default , skip_serializing_if = "Option::is_none" ) ]
	pub list: Option<( Under , Uuid )> ,
	/// Where it was signed, if the doc was carried since.
	#[ serde( default , skip_serializing_if = "Option::is_none" ) ]
	pub signed_in: Option<Box<SignedIn>> ,
}

#[ derive( Clone , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
pub enum FileChange {
	Added ,
	Deleted ,
	Restored ,
	/// What was known of the file before and after, sealed with its own key.
	Renamed {
		before: String ,
		after: String ,
	} ,
}

/// One part with its place in the order of all parts of an instance.
#[ derive( Clone , Debug ) ]
pub struct Numbered {
	pub number: u64 ,
	pub part: Part ,
}

fn part_place( action: Uuid , number: u64 ) -> Vec<u8> {
	[ action.as_bytes() , &number.to_be_bytes()[ .. ] ].concat()
}

fn by_prefix( account: Uuid , app: Uuid ) -> Vec<u8> {
	[ account.as_bytes() , app.as_bytes() ].concat()
}

fn by_place( action: &Action ) -> Vec<u8> {
	[ &by_prefix( action.account , action.app )[ .. ] , &action.number.to_be_bytes() ].concat()
}

fn subject_place( collection: Uuid , subject: Uuid , number: u64 ) -> Vec<u8> {
	[ collection.as_bytes() , subject.as_bytes() , &number.to_be_bytes()[ .. ] ].concat()
}

/// The last eight bytes of a place.
fn number_of( place: &[ u8 ] ) -> Result<u64> {
	let bytes = place.last_chunk().context( "a place has no number" )?;
	Ok( u64::from_be_bytes( *bytes ) )
}

fn next_number( tx: &WriteTx , kind: &[ u8 ] ) -> Result<u64> {
	let number = tx.get::<u64>( ACTION_NUMBERS , kind )?.unwrap_or( 0 ) + 1;
	tx.put( ACTION_NUMBERS , kind , &number )?;
	Ok( number )
}

pub fn find( tx: &Tx , id: Uuid ) -> Result<Option<Action>> {
	tx.get( ACTIONS , id.as_bytes() )
}

pub fn save( tx: &WriteTx , id: Uuid , action: &Action ) -> Result<()> {
	tx.put( ACTIONS , id.as_bytes() , action )
}

/// The parts of an action from after `after` on, in the order in which they were made, without those
/// of what is gone for good.
pub fn parts(
	tx: &Tx ,
	going: &Going ,
	action: Uuid ,
	after: Option<u64> ,
	most: usize ,
) -> Result<Vec<Numbered>> {
	let found = all_parts( tx , action , after , most )?.into_iter();
	let is_left = |one: Numbered| Ok( ( !going.has( tx , &one )? ).then_some( one ) );
	found.filter_map( |one| is_left( one ).transpose() ).collect()
}

/// Goes through the parts of an action with few of them in memory at a time, until `work` says that it
/// is enough.
pub fn each_part( tx: &Tx , action: Uuid , work: impl FnMut( Numbered ) -> Result<bool> ) -> Result<()> {
	each_part_but( tx , &Going::default() , action , work )
}

fn each_part_but(
	tx: &Tx ,
	going: &Going ,
	action: Uuid ,
	mut work: impl FnMut( Numbered ) -> Result<bool> ,
) -> Result<()> {
	let mut after = None;
	loop {
		let some = all_parts( tx , action , after , AT_ONCE )?;
		let Some( last ) = some.last() else { return Ok( () ) };
		after = Some( last.number );
		for one in some {
			if !going.has( tx , &one )? && work( one )? {
				return Ok( () );
			}
		}
	}
}

/// The parts of an action that were not taken back yet, with the memory for them.
pub fn left( tx: &Tx , action: Uuid ) -> Result<( Vec<Numbered> , Held )> {
	let ( mut all , mut held ) = ( Vec::new() , Held::of( Room::Answers ) );
	each_part( tx , action , |one| {
		if !one.part.is_back && !one.part.is_lambdas {
			if !held.grow_behind_others( PART_MEMORY ) {
				return Err( Failure::no_room().into() );
			}
			all.push( one );
		}
		Ok( false )
	})?;
	Ok( ( all , held ) )
}

/// Whether there are any.
pub fn is_left( tx: &Tx , action: Uuid ) -> Result<bool> {
	is_left_but( tx , &Going::default() , action )
}

fn is_left_but( tx: &Tx , going: &Going , action: Uuid ) -> Result<bool> {
	let mut is_left = false;
	each_part_but( tx , going , action , |one| {
		is_left = !one.part.is_back && !one.part.is_lambdas;
		Ok( is_left )
	})?;
	Ok( is_left )
}

fn all_parts( tx: &Tx , action: Uuid , after: Option<u64> , most: usize ) -> Result<Vec<Numbered>> {
	let after = after.map( |after| part_place( action , after ) );
	let found = tx.list::<Part>( ACTION_PARTS , action.as_bytes() , after.as_deref() , most )?;
	found.into_iter()
		.map( |( place , part )| Ok( Numbered { number: number_of( &place )? , part } ) )
		.collect()
}

/// The last change of each of the few things that an action changed last, without what was taken back.
pub fn newest( tx: &Tx , action: Uuid , most: usize ) -> Result<Vec<Numbered>> {
	let ( mut found , mut before ) = ( Vec::<Numbered>::new() , None::<Vec<u8>> );
	let going = Going::default();
	loop {
		let some =
			tx.list_back::<Part>( ACTION_PARTS , action.as_bytes() , before.as_deref() , AT_ONCE )?;
		let Some( ( last , _ ) ) = some.last() else { return Ok( found ) };
		before = Some( last.clone() );
		for ( place , part ) in some {
			let one = Numbered { number: number_of( &place )? , part };
			if one.part.is_back
				|| one.part.is_lambdas
				|| going.has( tx , &one )?
				|| found.iter().any( |other| other.part.subject == one.part.subject )
			{
				continue;
			}
			found.push( one );
			if found.len() == most {
				return Ok( found );
			}
		}
	}
}

/// Changes by their action and number, with the memory for them. Some can be gone by now.
pub fn read_changes( tx: &Tx , changes: &[ ( Uuid , u64 ) ] ) -> Result<( Vec<( Uuid , Numbered )> , Held )> {
	if changes.len() > MOST_CHANGES {
		return Err( Failure::cannot_undo().into() );
	}
	let held = hold_parts( changes.len() )?;
	let read = |&( action , number ): &( Uuid , u64 )| {
		let part = tx.get( ACTION_PARTS , &part_place( action , number ) )?;
		Ok( ( action , Numbered { number , part: part.ok_or_else( || Failure::changed( None ) )? } ) )
	};
	Ok( ( changes.iter().map( read ).collect::<Result<_>>()? , held ) )
}

/// Takes the memory for so many parts.
pub fn hold_parts( count: usize ) -> Result<Held , Failure> {
	let mut held = Held::of( Room::Answers );
	if held.grow_behind_others( PART_MEMORY.saturating_mul( count ) ) {
		Ok( held )
	} else {
		Err( Failure::no_room() )
	}
}

pub fn note( tx: &Tx , action: Uuid , number: u64 ) -> Result<Kept> {
	tx.get( ACTION_NOTES , &part_place( action , number ) )?.context( "a part has no note" )
}

/// Notes that a part was taken back.
pub fn mark_back( tx: &WriteTx , action: Uuid , number: u64 ) -> Result<()> {
	let mark = |part: &mut Part| part.is_back = true;
	tx.change( ACTION_PARTS , &part_place( action , number ) , mark ).map( drop )
}

/// What was undone and can be done again, the last one last. Each key has a stack of its own
/// beside those of the apps.
pub fn stack( tx: &Tx , account: Uuid , app: Uuid ) -> Result<Vec<Uuid>> {
	Ok( tx.get( ACTION_STACKS , &by_prefix( account , app ) )?.unwrap_or_default() )
}

pub fn save_stack( tx: &WriteTx , account: Uuid , app: Uuid , stack: &[ Uuid ] ) -> Result<()> {
	let place = by_prefix( account , app );
	if stack.is_empty() {
		tx.delete( ACTION_STACKS , &place )
	} else {
		tx.put( ACTION_STACKS , &place , &stack )
	}
}

/// The actions of an account in an app before a number, the newest first.
pub fn before(
	tx: &Tx ,
	account: Uuid ,
	app: Uuid ,
	number: Option<u64> ,
	most: usize ,
) -> Result<Vec<( Uuid , Action )>> {
	let prefix = by_prefix( account , app );
	let before = number.map( |number| [ &prefix[ .. ] , &number.to_be_bytes() ].concat() );
	let found = tx.list_back::<Uuid>( ACTIONS_BY , &prefix , before.as_deref() , most )?;
	let read = |( _ , id ): ( Vec<u8> , Uuid )| Ok( ( id , find( tx , id )?.context( "an action is missing" )? ) );
	found.into_iter().map( read ).collect()
}

/// An account, what was read of its actions, the newest last, and where to go on.
type OfAccount = ( Uuid , Vec<( Uuid , Action )> , Option<u64> );

/// The actions of everybody in an app, or those of some account, the newest first.
pub struct Everyones {
	app: Uuid ,
	accounts: Vec<OfAccount> ,
}

impl Everyones {
	/// Those before a number.
	pub fn new( tx: &Tx , app: Uuid , only: Option<&[ Uuid ]> , number: Option<u64> ) -> Result<Self> {
		let mut all = only.unwrap_or_default().to_vec();
		let mut after = None::<Vec<u8>>;
		while only.is_none() {
			let found = tx.places( ACTIONS_BY , &[] , after.as_deref() , 1 )?;
			let Some( place ) = found.first() else { break };
			all.push( Uuid::from_slice( &place[ ..16 ] )? );
			// The last place that one of the account can have.
			after = Some( [ &place[ ..16 ] , &[ 0xff; 24 ] ].concat() );
		}
		let accounts = all.into_iter().map( |account| ( account , Vec::new() , number ) ).collect();
		let mut own = Self { app , accounts };
		for at in 0..own.accounts.len() {
			own.read( tx , at )?;
		}
		own.accounts.retain( |( _ , found , _ )| !found.is_empty() );
		Ok( own )
	}

	fn read( &mut self , tx: &Tx , at: usize ) -> Result<()> {
		let ( account , found , number ) = &mut self.accounts[ at ];
		*found = before( tx , *account , self.app , *number , 100 )?;
		*number = found.last().map( |( _ , oldest )| oldest.number );
		found.reverse();
		Ok( () )
	}

	pub fn next( &mut self , tx: &Tx ) -> Result<Option<( Uuid , Action )>> {
		let newest = |found: &[ ( Uuid , Action ) ]| found.last().map( |( _ , action )| action.number );
		let at = ( 0..self.accounts.len() ).max_by_key( |at| newest( &self.accounts[ *at ].1 ) );
		let Some( at ) = at else { return Ok( None ) };
		let one = self.accounts[ at ].1.pop();
		if self.accounts[ at ].1.is_empty() {
			self.read( tx , at )?;
			if self.accounts[ at ].1.is_empty() {
				self.accounts.swap_remove( at );
			}
		}
		Ok( one )
	}
}

/// The actions of which nothing was left when somebody looked. Finding that out can mean to go
/// through very many parts, so whoever saves looks in a view first and does not do it again.
#[ derive( Default ) ]
pub struct Empty( RefCell<HashMap<Uuid , ( u64 , Timestamp )>> );

impl Empty {
	/// Whether something of an action is left, by whose parts say what is now to be taken back.
	fn is_left( &self , tx: &Tx , going: &Going , standing: Uuid ) -> Result<bool> {
		let Some( action ) = find( tx , standing )? else { return Ok( false ) };
		// Parts go, and that leaves nothing more. When one comes, the action has another time.
		let is_as_it_was =
			|( parts , last ): &( u64 , Timestamp )| action.parts <= *parts && action.last == *last;
		if self.0.borrow().get( &standing ).is_some_and( is_as_it_was ) {
			return Ok( false );
		}
		let is_left = is_left_but( tx , going , standing )?;
		if !is_left {
			self.0.borrow_mut().insert( standing , ( action.parts , action.last ) );
		}
		Ok( is_left )
	}
}

/// The action that is undone or redone next. A key goes through what was done with it, and
/// whoever is in the app itself through everything else.
pub fn next(
	tx: &Tx ,
	account: Uuid ,
	app: Uuid ,
	key: Option<Uuid> ,
	direction: Direction ,
	empty: &Empty ,
) -> Result<Option<( Uuid , Action )>> {
	// One can have nothing left but what is about to go.
	let going = Going::default();
	let is_none_going = !going.is_any( tx )?;
	let has_any = |action: &Action| {
		Ok::<_ , anyhow::Error>(
			is_none_going || action.is_outside || empty.is_left( tx , &going , action.standing )? ,
		)
	};
	if direction == Direction::Redo {
		for id in stack( tx , account , key.unwrap_or( app ) )?.into_iter().rev() {
			// Its time can be over.
			if let Some( action ) = find( tx , id )?.filter( |action| !action.is_passed )
				&& has_any( &action )?
			{
				return Ok( Some( ( id , action ) ) );
			}
		}
		return Ok( None );
	}
	let mut last = None;
	loop {
		let found = before( tx , account , app , last , 50 )?;
		let Some( ( _ , oldest ) ) = found.last() else { return Ok( None ) };
		last = Some( oldest.number );
		let is_next = |action: &Action| {
			action.undoes.is_none()
					// What came from the other side of a mirror is nothing that this person did.
					&& action.about.through.is_none()
					&& !action.is_undone && !action.is_passed
					&& action.steps > 0 && action.maker.key() == key
		};
		for ( id , action ) in found {
			if is_next( &action ) && has_any( &action )? {
				return Ok( Some( ( id , action ) ) );
			}
		}
	}
}

fn lost_place( collection: Uuid ) -> Vec<u8> {
	[ &b"lost"[ .. ] , collection.as_bytes() ].concat()
}

/// Notes that the changes of a collection up to a number are not all known any more.
fn lose( tx: &WriteTx , collection: Uuid , number: u64 ) -> Result<()> {
	if lost( tx , collection )? < number {
		tx.put( ACTION_NUMBERS , &lost_place( collection ) , &number )?;
	}
	Ok( () )
}

/// The last number that something about a collection is missing for.
fn lost( tx: &Tx , collection: Uuid ) -> Result<u64> {
	Ok( tx.get( ACTION_NUMBERS , &lost_place( collection ) )?.unwrap_or( 0 ) )
}

/// Notes that something changed in a collection for throwaway docs, which has no parts.
pub fn skip( tx: &WriteTx , collection: Uuid ) -> Result<()> {
	lose( tx , collection , tx.get( ACTION_NUMBERS , b"part" )?.unwrap_or( 0 ) )
}

/// Right after an action, in the order of all changes of an instance.
#[ derive( Clone , Copy , Debug ) ]
pub struct Moment {
	/// The number of its last part.
	pub number: u64 ,
	pub at: Timestamp ,
}

impl Moment {
	/// There is none if the host has nothing of the action any more.
	pub fn after( tx: &Tx , action: Uuid ) -> Result<Option<Self>> {
		let found = tx.list_back::<Part>( ACTION_PARTS , action.as_bytes() , None , 1 )?;
		let read = |( place , part ): ( Vec<u8> , Part )| {
			Ok( Self { number: number_of( &place )? , at: part.at } )
		};
		found.into_iter().next().map( read ).transpose()
	}

	/// The one right before its first part.
	pub fn before( tx: &Tx , action: Uuid ) -> Result<Option<Self>> {
		let first = all_parts( tx , action , None , 1 )?.into_iter().next();
		Ok( first.map( |one| Self { number: one.number.saturating_sub( 1 ) , at: one.part.at } ) )
	}

	/// Whether everything is known that changed in a collection since.
	pub fn is_known( &self , tx: &Tx , collection: Uuid ) -> Result<bool> {
		Ok( lost( tx , collection )? <= self.number )
	}

	/// The first change of a doc or a file since.
	pub fn first_since(
		&self ,
		tx: &Tx ,
		collection: Uuid ,
		subject: Uuid ,
	) -> Result<Option<Numbered>> {
		let found = self.places_since( tx , collection , subject , 1 )?;
		Ok( read_changes( tx , &found )?.0.pop().map( |( _ , one )| one ) )
	}

	/// What changed a doc or a file since, the last change first, by action and number. It fails if that is
	/// too much to go through.
	pub fn since( &self , tx: &Tx , collection: Uuid , subject: Uuid ) -> Result<Vec<( Uuid , u64 )>> {
		let mut found = self.places_since( tx , collection , subject , MOST_CHANGES + 1 )?;
		if found.len() > MOST_CHANGES {
			return Err( Failure::not_kept().into() );
		}
		found.reverse();
		Ok( found )
	}

	fn places_since(
		&self ,
		tx: &Tx ,
		collection: Uuid ,
		subject: Uuid ,
		most: usize ,
	) -> Result<Vec<( Uuid , u64 )>> {
		let number = Going::default().last( tx , collection , subject )?.max( self.number );
		let prefix = subject_place( collection , subject , number );
		let of_subject = &prefix[ ..32 ];
		let found = tx.list::<Uuid>( ACTIONS_OF_DOC , of_subject , Some( &prefix ) , most )?;
		found.into_iter().map( |( place , action )| Ok( ( action , number_of( &place )? ) ) ).collect()
	}
}

/// The number of the last change of all.
pub fn last_number( tx: &Tx ) -> Result<u64> {
	Ok( tx.get( ACTION_NUMBERS , b"part" )?.unwrap_or( 0 ) )
}

/// Whether a doc or a file was changed after a number, by an action for which `is_one` holds.
pub fn is_changed_after(
	tx: &Tx ,
	( collection , subject ): ( Uuid , Uuid ) ,
	number: u64 ,
	is_one: impl Fn( &Action ) -> bool ,
) -> Result<bool> {
	let place = subject_place( collection , subject , number );
	let found = tx.list::<Uuid>( ACTIONS_OF_DOC , &place[ ..32 ] , Some( &place ) , AT_ONCE )?;
	// So many are looked at by whoever begins anew.
	if found.len() == AT_ONCE {
		return Ok( true );
	}
	for ( _ , id ) in found {
		if find( tx , id )?.is_some_and( |action| is_one( &action ) ) {
			return Ok( true );
		}
	}
	Ok( false )
}

/// Makes an action one of another app, for tests.
#[ cfg( test ) ]
pub fn give_away( tx: &WriteTx , id: Uuid , app: Uuid ) -> Result<()> {
	let mut action = find( tx , id )?.context( "an action is missing" )?;
	tx.delete( ACTIONS_BY , &by_place( &action ) )?;
	action.app = app;
	tx.put( ACTIONS_BY , &by_place( &action ) , &id )?;
	save( tx , id , &action )
}

/// The actions that changed a doc, the last one first, each once.
pub fn of_doc( tx: &Tx , collection: Uuid , doc: Uuid ) -> Result<Vec<Uuid>> {
	let prefix = [ collection.as_bytes() , doc.as_bytes() ].concat();
	let ( mut seen , mut all ) = ( std::collections::HashSet::new() , Vec::new() );
	let mut before = None::<Vec<u8>>;
	loop {
		let found = tx.list_back::<Uuid>( ACTIONS_OF_DOC , &prefix , before.as_deref() , AT_ONCE )?;
		let Some( ( last , _ ) ) = found.last() else { return Ok( all ) };
		before = Some( last.clone() );
		all.extend( found.into_iter().map( |( _ , id )| id ).filter( |id| seen.insert( *id ) ) );
	}
}

/// Takes along what was done to a doc that is carried to another place, for its history there. None
/// of it can be taken back there by Ctrl+Z. It says whether any of it was signed.
pub fn carry(
	from: &Tx ,
	out: &WriteTx ,
	( collection , doc ): ( Uuid , Uuid ) ,
	( instance , to ): ( Uuid , Uuid ) ,
	account: &dyn Fn( Uuid ) -> Uuid ,
) -> Result<bool> {
	let mut has_signed = false;
	let prefix = [ collection.as_bytes() , doc.as_bytes() ].concat();
	for ( place , id ) in from.list::<Uuid>( ACTIONS_OF_DOC , &prefix , None , usize::MAX )? {
		let number = number_of( &place )?;
		let part: Option<Part> = from.get( ACTION_PARTS , &part_place( id , number ) )?;
		let ( Some( part ) , Some( was ) ) = ( part , find( from , id )? ) else { continue };
		let mut kept = note( from , id , number )?;
		if let Kept::Sealed( note ) = &mut kept {
			has_signed = true;
			let by = note.list.map_or( was.account , |( _ , by )| by );
			note.signed_in.get_or_insert_with( || {
				Box::new( SignedIn { instance , collection , account: by , id: None } )
			});
			note.list = note.list.map( |( under , by )| ( under , account( by ) ) );
			if let Some( permit ) = note.permit {
				crate::docs::take_permit( from , out , permit )?;
			}
		}
		let mut action = if let Some( there ) = find( out , id )? {
			there
		} else {
			let action = Action {
				account: account( was.account ) ,
				number: next_number( out , b"action" )? ,
				undoes: None ,
				standing: id ,
				taking: None ,
				goes_on_in: None ,
				parts: 0 ,
				steps: 0 ,
				size: 0 ,
				is_passed: true ,
				..was
			};
			out.put( ACTIONS_BY , &by_place( &action ) , &id )?;
			action
		};
		let number = next_number( out , b"part" )?;
		let size = serde_json::to_vec( &kept )?.len() as u64;
		action.parts += 1;
		action.steps += u64::from( !part.is_same );
		action.size += size + PART_RECORDS;
		let place = part_place( id , number );
		out.put( ACTION_NOTES , &place , &kept )?;
		out.put( ACTIONS_OF_DOC , &subject_place( to , doc , number ) , &id )?;
		out.put( ACTION_PARTS , &place , &Part { collection: to , size , ..part } )?;
		save( out , id , &action )?;
	}
	Ok( has_signed )
}

/// Whose changes are recorded, and as what.
#[ derive( Clone , Debug ) ]
pub struct Origin {
	pub account: Uuid ,
	pub app: Uuid ,
	pub maker: Maker ,
	/// The action that the changes join.
	pub group: Uuid ,
	pub about: About ,
	/// The action that they take back or do again.
	pub undoes: Option<( Uuid , Direction )> ,
	/// Whether a label can say something that only the account may know.
	pub is_closed: bool ,
	/// The moment that the changes go back to, if they do.
	pub back_to: Option<Timestamp> ,
	/// How many triggers in a row led to it.
	pub depth: u32 ,
}

/// Adds the changes of one call to their action.
pub struct Recorder {
	origin: Origin ,
	now: Timestamp ,
	action: Option<( Uuid , Action )> ,
	/// How many steps the action had before.
	had: u64 ,
}

impl Recorder {
	/// The action that the changes join.
	pub fn group( &self ) -> Uuid {
		self.origin.group
	}

	#[ must_use ]
	pub fn new( origin: Origin , now: Timestamp ) -> Self {
		Self { origin , now , action: None , had: 0 }
	}

	/// Whether the changes take something back.
	#[ must_use ]
	pub fn undoes( &self ) -> bool {
		self.origin.undoes.is_some()
	}

	/// What the page calls it, for a note that only the account can open.
	#[ must_use ]
	pub fn label( &self ) -> Option<&str> {
		self.origin.about.label.as_deref()
	}

	/// Finds the action, or makes it.
	fn open( &mut self , tx: &WriteTx ) -> Result<&mut ( Uuid , Action )> {
		if self.action.is_none() {
			let origin = &self.origin;
			let mut id = origin.group;
			let mut found = find( tx , id )?;
			let is_own = |action: &Action| {
				action.account == origin.account
					&& action.app == origin.app
					&& action.undoes == origin.undoes
			};
			while let Some( one ) = found.as_ref().filter( |one| is_own( one ) )
				&& let Some( next ) = one.goes_on_in
			{
				let after = find( tx , next )?;
				// What goes on is always newer. An import can say otherwise, and would lead in a circle.
				if after.as_ref().is_some_and( |after| after.number <= one.number ) {
					break;
				}
				( id , found ) = ( next , after );
			}
			let standing = match origin.undoes {
				Some( ( target , _ ) ) => find( tx , target )?.map( |target| target.standing ) ,
				None => None ,
			};
			let standing = standing.map( |id| find( tx , id ) ).transpose()?.flatten();
			// Whoever asks says what the ID is, so the same undo could go on forever.
			if origin.undoes.is_some()
				&& found.as_ref().is_some_and( |one| is_own( one ) && one.parts >= 2 * MOST_PARTS )
			{
				return Err( Failure::cannot_undo().into() );
			}
			let fits = |action: &Action| {
				let is_open = if origin.undoes.is_some() {
					// One is over once something else took the same back or did it again.
					standing.as_ref().is_none_or( |standing| action.number >= standing.number )
				} else {
					!action.is_undone
						&& !action.is_passed && action.taking.is_none()
						&& action.standing == id
				};
				let is_old = origin.maker != Maker::Lambda
					&& origin.undoes.is_none()
					&& keeping::after( action.last , LONGEST_GROUP ) < self.now;
				let is_full = origin.undoes.is_none()
					&& ( action.parts >= MOST_PARTS || action.size >= MOST_NOTES );
				is_own( action ) && is_open && !is_old && !is_full
			};
			let action = match found {
				Some( action ) if fits( &action ) => ( id , action ) ,
				None => ( id , self.make( tx , id )? ) ,
				Some( mut old ) => {
					// A save never fails because its action is over.
					let new = Uuid::random();
					if is_own( &old ) {
						old.goes_on_in = Some( new );
						save( tx , id , &old )?;
						// The next call finds it without going through all of them.
						if id != origin.group
							&& let Some( first ) = find( tx , origin.group )?
						{
							save(
								tx ,
								origin.group ,
								&Action { goes_on_in: Some( new ) , ..first } ,
							)?;
						}
					}
					( new , self.make( tx , new )? )
				}
			};
			self.had = action.1.steps;
			self.action = Some( action );
		}
		Ok( self.action.as_mut().expect( "it was just made" ) )
	}

	fn make( &self , tx: &WriteTx , id: Uuid ) -> Result<Action> {
		let origin = &self.origin;
		let action = Action {
			account: origin.account ,
			app: origin.app ,
			number: next_number( tx , b"action" )? ,
			first: self.now ,
			last: self.now ,
			maker: origin.maker ,
			about: About {
				part_of: None ,
				label: origin.about.label.clone().filter( |_| !origin.is_closed ) ,
				..origin.about.clone()
			} ,
			undoes: origin.undoes ,
			standing: id ,
			is_undone: false ,
			taking: None ,
			goes_on_in: None ,
			parts: 0 ,
			steps: 0 ,
			size: 0 ,
			is_outside: false ,
			is_passed: false ,
			back_to: origin.back_to ,
			depth: origin.depth ,
		};
		tx.put( ACTIONS_BY , &by_place( &action ) , &id )?;
		Ok( action )
	}

	/// Adds one part.
	pub fn add( &mut self , tx: &WriteTx , mut part: Part , kept: &Kept ) -> Result<()> {
		let number = next_number( tx , b"part" )?;
		part.size = serde_json::to_vec( kept )?.len() as u64;
		let now = self.now;
		let ( id , action ) = self.open( tx )?;
		action.last = now;
		action.parts += 1;
		action.steps += u64::from( !part.is_same );
		action.size += part.size + PART_RECORDS;
		// The shell keeps it to itself for such a doc. This is for one that does not.
		if matches!( kept , Kept::Sealed( _ ) ) {
			action.about.label = None;
		}
		let place = part_place( *id , number );
		tx.put( ACTION_NOTES , &place , kept )?;
		let own = subject_place( part.collection , part.subject.id() , number );
		tx.put( ACTIONS_OF_DOC , &own , id )?;
		tx.put( ACTION_PARTS , &place , &part )
	}

	/// Whether the changes became a step that can be taken back itself.
	#[ must_use ]
	pub fn has_steps( &self ) -> bool {
		self.action.as_ref().is_some_and( |( _ , action )| action.steps > 0 )
	}

	/// Notes that something of it cannot be taken back.
	pub fn mark_outside( &mut self , tx: &WriteTx ) -> Result<()> {
		let now = self.now;
		let ( _ , action ) = self.open( tx )?;
		( action.is_outside , action.last ) = ( true , now );
		action.steps = action.steps.max( 1 );
		Ok( () )
	}

	/// The action, also if nothing was added to it.
	pub fn id( &mut self , tx: &WriteTx ) -> Result<Uuid> {
		Ok( self.open( tx )?.0 )
	}

	/// Saves the action itself.
	pub fn finish( self , tx: &WriteTx ) -> Result<()> {
		let Some( ( id , action ) ) = self.action else { return Ok( () ) };
		// What was undone before cannot be done again on top of something new. What goes on by
		// itself is nothing new.
		let is_new = action.steps > self.had && ( self.had == 0 || action.maker != Maker::Lambda );
		if action.undoes.is_none() && is_new {
			save_stack( tx , action.account , action.steps_of() , &[] )?;
		}
		save( tx , id , &action )
	}
}

/// A doc or a file that is gone for good, or without one all of a collection.
type Gone = ( Uuid , Option<Uuid> );

fn remove_part(
	tx: &WriteTx ,
	action: Uuid ,
	Numbered { number , part }: &Numbered ,
	gone: Option<Gone> ,
) -> Result<()> {
	let place = part_place( action , *number );
	let is_gone = |( collection , subject ): Gone| {
		part.collection == collection
			&& subject.is_none_or( |subject| subject == part.subject.id() )
	};
	// Nobody asks what something was that is not there any more.
	if !gone.is_some_and( is_gone ) && part.collection != NOWHERE {
		lose( tx , part.collection , *number )?;
	}
	if let Kept::Sealed( SealedNote { permit: Some( permit ) , .. } ) = note( tx , action , *number )? {
		release( tx , permit )?;
	}
	tx.count_cleared();
	tx.delete( ACTION_NOTES , &place )?;
	tx.delete( ACTION_PARTS , &place )?;
	tx.delete( ACTIONS_OF_DOC , &subject_place( part.collection , part.subject.id() , *number ) )
}

/// Removes an action with all its parts, and what it took back, as that cannot be done again.
fn remove( tx: &WriteTx , id: Uuid , action: &Action , gone: Option<Gone> ) -> Result<()> {
	let mut going = vec![ ( id , action.clone() ) ];
	while let Some( ( id , action ) ) = going.pop() {
		for one in all_parts( tx , id , None , usize::MAX )? {
			remove_part( tx , id , &one , gone )?;
		}
		tx.count_cleared();
		tx.delete( ACTIONS , id.as_bytes() )?;
		tx.delete( ACTIONS_BY , &by_place( &action ) )?;
		let mut stack = stack( tx , action.account , action.steps_of() )?;
		if stack.contains( &id ) {
			stack.retain( |one| *one != id );
			save_stack( tx , action.account , action.steps_of() , &stack )?;
		}
		if let Some( ( target , _ ) ) = action.undoes
			&& let Some( found ) = find( tx , target )?
			&& found.standing == id
		{
			going.push( ( target , found ) );
		}
	}
	Ok( () )
}

/// Takes parts off an action. One without any goes.
fn lessen( tx: &WriteTx , id: Uuid , parts: &[ Numbered ] , gone: Option<Gone> ) -> Result<()> {
	let mut action = find( tx , id )?.context( "an action is missing" )?;
	for one in parts {
		remove_part( tx , id , one , gone )?;
		action.parts = action.parts.saturating_sub( 1 );
		action.steps = action.steps.saturating_sub( u64::from( !one.part.is_same ) );
		action.size = action.size.saturating_sub( one.part.size + PART_RECORDS );
	}
	action.steps = action.steps.max( u64::from( action.is_outside ) );
	if all_parts( tx , id , None , 1 )?.is_empty() {
		remove( tx , id , &action , gone )
	} else {
		save( tx , id , &action )
	}
}

/// What is gone for good and still has parts, because they are more than one transaction forgets:
/// a doc or a file with its collection, or all of a collection. With it is the number of the last part
/// that goes, as a doc can go on without what was before.
///
/// There can be thousands, so it asks for the few that it needs, and reads all of them once that is
/// less work.
#[ derive( Default ) ]
pub struct Going {
	is_any: Cell<Option<bool>> ,
	looks: Cell<usize> ,
	all: OnceCell<Marks> ,
}

/// The number of the last part that goes, by what it is of.
type Marks = HashMap<Gone , u64>;

const GOING: &[ u8 ] = b"gone";

/// How often it asks for single ones.
const LOOKS: usize = 200;

fn going_place( collection: Uuid , subject: Option<Uuid> ) -> Vec<u8> {
	let subject = subject.as_ref().map_or( &[][ .. ] , Uuid::as_bytes );
	[ GOING , collection.as_bytes() , subject ].concat()
}

impl Going {
	fn all( tx: &Tx ) -> Result<Marks> {
		Self::some( tx , usize::MAX )
	}

	fn some( tx: &Tx , most: usize ) -> Result<Marks> {
		let mut all = Marks::new();
		for ( place , last ) in tx.list::<u64>( ACTION_NUMBERS , GOING , None , most )? {
			let ( collection , subject ) = place[ GOING.len().. ].split_at( 16 );
			let subject =
				( !subject.is_empty() ).then( || Uuid::from_slice( subject ) ).transpose()?;
			all.insert( ( Uuid::from_slice( collection )? , subject ) , last );
		}
		Ok( all )
	}

	fn is_any( &self , tx: &Tx ) -> Result<bool> {
		if let Some( is_any ) = self.is_any.get() {
			return Ok( is_any );
		}
		let is_any = !tx.places( ACTION_NUMBERS , GOING , None , 1 )?.is_empty();
		self.is_any.set( Some( is_any ) );
		Ok( is_any )
	}

	/// The number up to which nothing counts any more.
	fn last( &self , tx: &Tx , collection: Uuid , subject: Uuid ) -> Result<u64> {
		if !self.is_any( tx )? {
			return Ok( 0 );
		}
		let both = [ ( collection , None ) , ( collection , Some( subject ) ) ];
		if self.all.get().is_none() && self.looks.get() < LOOKS {
			self.looks.set( self.looks.get() + 1 );
			let mut last = 0;
			for ( collection , subject ) in both {
				let found = tx.get::<u64>( ACTION_NUMBERS , &going_place( collection , subject ) )?;
				last = last.max( found.unwrap_or( 0 ) );
			}
			return Ok( last );
		}
		if self.all.get().is_none() {
			// Nothing else can have set it.
			drop( self.all.set( Self::all( tx )? ) );
		}
		let all = self.all.get().into_iter();
		Ok( all
			.flat_map( |all| both.iter().filter_map( |gone| all.get( gone ) ) )
			.copied()
			.max()
			.unwrap_or( 0 ) )
	}

	fn has( &self , tx: &Tx , Numbered { number , part }: &Numbered ) -> Result<bool> {
		Ok( *number <= self.last( tx , part.collection , part.subject.id() )? )
	}
}

/// Forgets how something is taken back that is gone for good: a doc, a file, or without `subject`
/// all of a collection. If that is a lot, it only does not count any more, and goes with
/// [`forget_rest`].
pub fn forget( tx: &WriteTx , collection: Uuid , subject: Option<Uuid> ) -> Result<()> {
	let last = last_number( tx )?;
	if !forget_some( tx , ( collection , subject ) , last )? {
		tx.put( ACTION_NUMBERS , &going_place( collection , subject ) , &last )?;
	}
	Ok( () )
}

/// Forgets as much of it as one transaction does, and says whether that was all.
fn forget_some( tx: &WriteTx , gone: Gone , last: u64 ) -> Result<bool> {
	let ( collection , subject ) = gone;
	let prefix =
		[ collection.as_bytes() , subject.as_ref().map_or( &[][ .. ] , Uuid::as_bytes ) ].concat();
	loop {
		let mut by_action: BTreeMap<Uuid , Vec<Numbered>> = BTreeMap::new();
		for ( place , action ) in tx.list::<Uuid>( ACTIONS_OF_DOC , &prefix , None , AT_ONCE )? {
			let number = number_of( &place )?;
			if subject.is_some() && number > last {
				break;
			}
			let part = tx.get( ACTION_PARTS , &part_place( action , number ) )?;
			let part = part.context( "a part is missing" )?;
			by_action.entry( action ).or_default().push( Numbered { number , part } );
		}
		if by_action.is_empty() {
			tx.delete( ACTION_NUMBERS , &going_place( collection , subject ) )?;
			return Ok( true );
		}
		for ( action , parts ) in by_action {
			if tx.cleared() >= FORGOTTEN_AT_ONCE {
				return Ok( false );
			}
			// Another one that went can have taken it along.
			if find( tx , action )?.is_some() {
				lessen( tx , action , &parts , Some( gone ) )?;
			} else if !all_parts( tx , action , None , 1 )?.is_empty() {
				// Its action is still being written, so this would find the same again without an end.
				let problem =
					"A doc cannot be changed and closed or deleted for good in one batch.";
				return Err( Failure::bad_input( "changes" , problem ).into() );
			}
		}
	}
}

/// Whether what was done in a whole collection is still being forgotten.
pub fn is_going( tx: &Tx , collection: Uuid ) -> Result<bool> {
	Ok( tx.get::<u64>( ACTION_NUMBERS , &going_place( collection , None ) )?.is_some() )
}

/// Goes on with what was too much for one transaction. Others save in between.
pub fn forget_rest( database: &Database ) -> Result<()> {
	while database.view( |tx| Going::default().is_any( tx ) )? {
		in_turn( database , |tx| {
			// There can be very many, and each step takes only a few off.
			for ( gone , last ) in Going::some( tx , AT_ONCE )? {
				if !forget_some( tx , gone , last )? {
					break;
				}
			}
			Ok( () )
		})?;
	}
	Ok( () )
}

fn in_turn( database: &Database , work: impl FnOnce( &WriteTx ) -> Result<()> ) -> Result<()> {
	let turn = database.turn( Asker::HOST , LONGEST_WAIT );
	let _turn = turn.ok_or_else( Failure::no_room )?;
	database.update( work )
}

/// Whether anything was ever done, also if nothing is known of it any more.
pub fn is_any( tx: &Tx ) -> Result<bool> {
	let has = |bucket| Ok::<_ , anyhow::Error>( !tx.places( bucket , &[] , None , 1 )?.is_empty() );
	Ok( has( ACTIONS )? || has( ACTION_NUMBERS )? )
}

/// Works out again what an import says of its actions: how many parts there are, what they take,
/// where each is found, and the numbers that the next ones go on from.
pub fn settle( tx: &WriteTx ) -> Result<()> {
	let mut last = [ ( &b"action"[ .. ] , 0 ) , ( &b"part"[ .. ] , 0 ) ];
	tx.delete_all( ACTIONS_BY , &[] )?;
	tx.delete_all( ACTIONS_OF_DOC , &[] )?;
	for ( place , mut stack ) in tx.all::<Vec<Uuid>>( ACTION_STACKS )? {
		let mut there = Vec::new();
		for id in stack.drain( .. ) {
			if find( tx , id )?.is_some() {
				there.push( id );
			}
		}
		tx.put( ACTION_STACKS , &place , &there )?;
	}
	for ( place , action ) in tx.all::<Action>( ACTIONS )? {
		let id = Uuid::from_slice( &place )?;
		last[ 0 ].1 = last[ 0 ].1.max( action.number );
		tx.put( ACTIONS_BY , &by_place( &action ) , &id )?;
		let ( mut parts , mut size ) = ( 0 , 0 );
		each_of_all( tx , id , |Numbered { number , mut part }| {
			let taken = serde_json::to_vec( &note( tx , id , number )? )?.len() as u64;
			if part.size != taken {
				part.size = taken;
				tx.put( ACTION_PARTS , &part_place( id , number ) , &part )?;
			}
			last[ 1 ].1 = last[ 1 ].1.max( number );
			tx.put(
				ACTIONS_OF_DOC ,
				&subject_place( part.collection , part.subject.id() , number ) ,
				&id ,
			)?;
			( parts , size ) = ( parts + 1 , size + taken + PART_RECORDS );
			Ok( () )
		})?;
		let steps = action.steps.min( parts.max( 1 ) );
		if ( action.parts , action.size , action.steps ) != ( parts , size , steps ) {
			save( tx , id , &Action { parts , size , steps , ..action } )?;
		}
	}
	for ( kind , last ) in last {
		let own = tx.get::<u64>( ACTION_NUMBERS , kind )?.filter( |own| *own <= LARGEST );
		tx.put( ACTION_NUMBERS , kind , &own.unwrap_or( 0 ).max( last ) )?;
	}
	let newest = tx.get::<u64>( ACTION_NUMBERS , b"part" )?.unwrap_or( 0 );
	for ( place , number ) in tx.all::<u64>( ACTION_NUMBERS )? {
		// What does not say of which collection it is, or of which doc there, is nothing.
		let is_right = match place.split_at_checked( GOING.len() ) {
			_ if [ &b"action"[ .. ] , b"part" ].contains( &&place[ .. ] ) => continue ,
			Some( ( b"lost" , of ) ) => of.len() == 16 ,
			Some( ( GOING , of ) ) => [ 16 , 32 ].contains( &of.len() ) ,
			_ => false ,
		};
		if !is_right {
			tx.delete( ACTION_NUMBERS , &place )?;
		} else if number > newest {
			tx.put( ACTION_NUMBERS , &place , &newest )?;
		}
	}
	Ok( () )
}

fn each_of_all( tx: &Tx , action: Uuid , mut work: impl FnMut( Numbered ) -> Result<()> ) -> Result<()> {
	let mut after = None;
	loop {
		let some = all_parts( tx , action , after , AT_ONCE )?;
		let Some( last ) = some.last() else { return Ok( () ) };
		after = Some( last.number );
		some.into_iter().try_for_each( &mut work )?;
	}
}

/// The permit of each note that has one.
pub fn permits_of( tx: &Tx ) -> Result<Vec<Uuid>> {
	let all = tx.all::<Kept>( ACTION_NOTES )?.into_iter();
	Ok( all
		.filter_map( |( _ , note )| match note {
			Kept::Sealed( note ) => note.permit ,
			_ => None ,
		})
		.collect() )
}

/// The API keys that made a change whose note is sealed.
pub fn keys_in( tx: &Tx ) -> Result<BTreeSet<Uuid>> {
	let all = tx.all::<Kept>( ACTION_NOTES )?.into_iter();
	Ok( all
		.filter_map( |( _ , note )| if let Kept::Sealed( note ) = note { note.right } else { None } )
		.collect() )
}

/// Leaves only what was done in one app, and of that only what is about the collections of `has`.
pub fn keep_only( tx: &WriteTx , app: Uuid , has: impl Fn( Uuid ) -> bool ) -> Result<()> {
	let going = Going::default();
	for ( place , action ) in tx.all::<Action>( ACTIONS )? {
		let id = Uuid::from_slice( &place )?;
		// Another one that went can have taken it along.
		if find( tx , id )?.is_none() {
			continue;
		}
		if action.app != app {
			remove( tx , id , &action , None )?;
			continue;
		}
		let mut gone = all_parts( tx , id , None , usize::MAX )?;
		let mut kept = BTreeSet::new();
		for one in &gone {
			let is_meant = one.part.collection == NOWHERE || has( one.part.collection );
			// What is gone for good stays behind.
			if is_meant && !going.has( tx , one )? {
				kept.insert( one.number );
			}
		}
		gone.retain( |one| !kept.contains( &one.number ) );
		if !gone.is_empty() {
			lessen( tx , id , &gone , None )?;
		}
	}
	Ok( () )
}

/// When the time is over of what was changed in each collection.
struct Ends {
	of: BTreeMap<Uuid , Timestamp> ,
	newest: Timestamp ,
}

impl Ends {
	fn is_over( &self , part: &Part ) -> bool {
		self.of.get( &part.collection ).is_none_or( |end| part.at <= *end )
	}

	/// An action in which there is nothing. What is there counts, and not the number that it has.
	fn is_empty( &self , tx: &Tx , id: Uuid , action: &Action ) -> Result<bool> {
		Ok( action.last <= self.newest && all_parts( tx , id , None , 1 )?.is_empty() )
	}

	/// The actions that have something to remove.
	fn due( &self , tx: &Tx ) -> Result<Vec<Uuid>> {
		let ( mut due , mut after ) = ( Vec::new() , None::<Vec<u8>> );
		loop {
			let some = tx.list::<Action>( ACTIONS , &[] , after.as_deref() , AT_ONCE )?;
			let Some( ( last , _ ) ) = some.last() else { return Ok( due ) };
			after = Some( last.clone() );
			for ( place , action ) in some {
				if action.first > self.newest {
					continue;
				}
				let id = Uuid::from_slice( &place )?;
				let mut is_due = self.is_empty( tx , id , &action )?;
				each_part( tx , id , |one| {
					is_due |= self.is_over( &one.part );
					Ok( is_due )
				})?;
				if is_due {
					due.push( id );
				}
			}
		}
	}

	/// Removes as much of one as a transaction does, and says whether that was all.
	fn sweep( &self , tx: &WriteTx , id: Uuid ) -> Result<bool> {
		// Another one that went can have taken it along.
		while let Some( action ) = find( tx , id )? {
			if tx.cleared() >= FORGOTTEN_AT_ONCE {
				return Ok( false );
			}
			let mut gone = Vec::new();
			each_part( tx , id , |one| {
				if self.is_over( &one.part ) {
					gone.push( one );
				}
				Ok( gone.len() == AT_ONCE )
			})?;
			if gone.is_empty() && !self.is_empty( tx , id , &action )? {
				break;
			}
			lessen( tx , id , &gone , None )?;
		}
		Ok( true )
	}
}

/// Removes the parts whose time is over. `ends` says for a collection what was made at the
/// latest then. Others save in between.
pub fn sweep( database: &Database , ends: &BTreeMap<Uuid , Timestamp> ) -> Result<()> {
	forget_rest( database )?;
	let ( Some( newest ) , Some( oldest ) ) =
		( ends.values().max().copied() , ends.values().min().copied() )
	else {
		return Ok( () );
	};
	let mut ends = Ends { of: ends.clone() , newest };
	// What a lambda did elsewhere is kept as long as anything.
	ends.of.insert( NOWHERE , oldest );
	let mut due = database.view( |tx| ends.due( tx ) )?;
	while !due.is_empty() {
		in_turn( database , |tx| {
			while let Some( id ) = due.last() {
				if !ends.sweep( tx , *id )? {
					break;
				}
				due.pop();
			}
			Ok( () )
		})?;
	}
	Ok( () )
}

/// What the changes of an account take, in bytes.
pub fn size_of( tx: &Tx , account: Uuid ) -> Result<u64> {
	let all = tx.all::<Action>( ACTIONS )?.into_iter();
	Ok( all.filter( |( _ , action )| action.account == account ).map( |( _ , action )| action.size ).sum() )
}

/// Every bucket of this module.
pub const BUCKETS: [ Bucket; 7 ] = [
	ACTIONS ,
	ACTION_PARTS ,
	ACTION_NOTES ,
	ACTIONS_BY ,
	ACTIONS_OF_DOC ,
	ACTION_STACKS ,
	ACTION_NUMBERS ,
];
