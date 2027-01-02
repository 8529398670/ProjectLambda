//! Mirrors: docs of two accounts that stay in step. Each change of a side goes to the other one, as
//! `turns.rs` says. Nothing is queued: for each collection there is how far a mirror has looked, and
//! what could not go on is kept until it can. So a restart goes on from there.

use std::collections::{ BTreeMap , BTreeSet , HashMap };
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use anyhow::{ Context as _ , Result };
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use jiff::{ SignedDuration , Timestamp };
use serde::{ Deserialize , Serialize };

use super::journal::Carrying;
use super::turns::{ Content , Now , Turn , Word , of_copy , of_original };
use crate::actions::{ self , About , Maker , Origin };
use crate::attached::{ self , Brought , folder_of , piece_of };
use crate::collections::Collection;
use crate::docs::mirrored::{ self , Mirrored , Sealed , State as Doc , Write };
use crate::docs::{ doc_of , is_closed };
use crate::encryption::{ FileKey , Statement , Uuid , list_id_for };
use crate::json::{ Json , Object };
use crate::lists::{ self , Sight };
use crate::log;
use crate::log::caught;
use crate::notices::{ Notice , Way , leave };
use crate::owner::read_id_of;
use crate::people::roles::Role;
use crate::people::{ Instance , Member , People };
use crate::room::{ Held , HeldBytes , Share };
use crate::store::{ MIRROR_WAITING , MIRRORS , Tx , WriteTx };
use crate::wire::{ Beside , Call , Failure , Input , Reach };

/// How often it looks whether something changed.
const EVERY: Duration = Duration::from_secs( 2 );
/// How long after something went wrong it is tried again.
const AGAIN: SignedDuration = SignedDuration::from_secs( 30 );
/// For how long a mirror can be out of step before both hear of it.
const LATE: SignedDuration = SignedDuration::from_hours( 1 );
/// How many an account can be in at once.
const MOST: usize = 100;
const LONGEST: usize = 20_000;
const LONGEST_NAME: usize = 200;
/// How many docs a device gets at once.
const AT_ONCE: usize = 50;
/// How many UUIDs it can ask about at once.
const MOST_IDS: usize = 2000;
/// More turns than one look needs for a doc.
const TURNS: usize = 8;

#[ derive( Clone , Copy , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
#[ serde( rename_all = "snake_case" ) ]
enum State {
	/// Somebody still has to say yes.
	Offered ,
	Going ,
	/// The host was put back to an earlier time. Somebody has to say that it goes on.
	Paused ,
}

impl State {
	fn name( self ) -> &'static str {
		match self {
			Self::Offered => "offered" ,
			Self::Going => "going" ,
			Self::Paused => "paused" ,
		}
	}
}

/// What a mirror covers, as the side names it that it was offered from.
#[ derive( Clone , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
#[ serde( tag = "kind" , rename_all = "snake_case" , deny_unknown_fields ) ]
enum What {
	All ,
	Collection { collection: Uuid } ,
	Group { group: Uuid } ,
	Doc { collection: Uuid , doc: Uuid } ,
}

/// That the person of an account said yes to the text of a mirror.
#[ derive( Clone , Debug , Serialize , Deserialize ) ]
struct Yes {
	at: Timestamp ,
	/// What their device signed, for the devices of both. The host could say anything by itself.
	key_number: Option<u64> ,
	signature: Option<String> ,
}

#[ derive( Clone , Debug , Serialize , Deserialize ) ]
struct End {
	account: Uuid ,
	instance: Uuid ,
	yes: Option<Yes> ,
	/// How far the mirror has looked in each collection.
	#[ serde( default ) ]
	looked: BTreeMap<Uuid , u64> ,
}

#[ derive( Clone , Debug , Serialize , Deserialize ) ]
pub( crate ) struct Mirror {
	at: Timestamp ,
	by: Uuid ,
	/// The first one is that whose docs go to the other one, and in a two-way mirror they come back.
	ends: [ End; 2 ] ,
	what: What ,
	name: String ,
	two_way: bool ,
	/// The exact text that both say yes to.
	text: String ,
	/// The group that the docs of a group go into.
	#[ serde( default , skip_serializing_if = "Option::is_none" ) ]
	group: Option<Uuid> ,
	state: State ,
	/// When both sides last had the same.
	#[ serde( default ) ]
	in_step: Option<Timestamp> ,
	/// Since when something does not arrive that the host should bring, and whether both know.
	#[ serde( default ) ]
	behind: Option<Timestamp> ,
	#[ serde( default ) ]
	is_told: bool ,
}

/// A doc that could not go on, at the place of the mirror and the doc that it is from.
#[ derive( Clone , Debug , PartialEq , Serialize , Deserialize ) ]
struct Waiting {
	/// The side that the doc is from.
	side: u8 ,
	collection: Uuid ,
	/// The side whose device has to go on. Without one it is the host itself.
	device: Option<u8> ,
	problem: Option<String> ,
	again: Timestamp ,
}

/// Why a doc waits.
enum Wait {
	Device( usize ) ,
	Problem( String ) ,
}

/// One side of a doc in a mirror.
struct Half {
	instance: Arc<Instance> ,
	account: Uuid ,
	collection: Arc<Collection> ,
	doc: Uuid ,
	state: Option<Doc> ,
	known: Option<Mirrored> ,
}

fn all( tx: &Tx ) -> Result<Vec<( Uuid , Mirror )>> {
	let found = tx.all::<Mirror>( MIRRORS )?.into_iter();
	found.map( |( place , mirror )| Ok( ( Uuid::from_slice( &place )? , mirror ) ) ).collect()
}

fn gone() -> Failure {
	Failure::not_found( "There is no such mirror any more." )
}

fn place_of( mirror: Uuid , doc: Uuid ) -> Vec<u8> {
	[ mirror.as_bytes() , doc.as_bytes() ].concat()
}

fn tell( tx: &WriteTx , person: Uuid , kind: &str , name: &str , what: &str ) -> Result<()> {
	let names = [ ( "name" , name ) , ( "what" , what ) ];
	let notice = Notice::of_host( kind , &names , "/_host/mirrors" , Timestamp::now() );
	leave( tx , person , &notice , Way::default() ).map( drop )
}

/// Ends the mirrors of an account that goes.
pub( crate ) fn forget_account( tx: &WriteTx , account: Uuid ) -> Result<()> {
	for ( id , mirror ) in all( tx )? {
		if mirror.ends.iter().any( |end| end.account == account ) {
			tx.delete( MIRRORS , id.as_bytes() )?;
		}
	}
	Ok( () )
}

/// Has every mirror wait after the host was put back to an earlier time.
pub( crate ) fn pause_all( tx: &WriteTx ) -> Result<()> {
	for ( id , mirror ) in all( tx )? {
		if mirror.state == State::Going {
			// Both say yes again, as the other side can be further than this one by now.
			let ends = mirror.ends.clone().map( |end| End { yes: None , ..end } );
			tx.replace(
				MIRRORS ,
				id.as_bytes() ,
				&Mirror { state: State::Paused , is_told: false , ends , ..mirror } ,
			)?;
		}
	}
	Ok( () )
}

/// The UUID of the copy that a mirror makes of a doc. It is the same each time.
fn copy_id( mirror: Uuid , doc: Uuid ) -> Uuid {
	list_id_for( "mirror.copy" , &[ mirror.as_bytes() , doc.as_bytes() ] )
}

fn origin( account: Uuid , app: Option<Uuid> , about: About , depth: u32 ) -> Origin {
	Origin {
		account ,
		app: app.unwrap_or( Uuid( [ 0; 16 ] ) ) ,
		maker: Maker::Page ,
		group: Uuid::random() ,
		about ,
		undoes: None ,
		is_closed: false ,
		back_to: None ,
		depth ,
	}
}

/// Whether an ID was made and not chosen by somebody. One that an app was given for a new doc looks
/// like a UUID, but it is not that of the doc.
fn is_made( id: &str ) -> bool {
	id.len() == 36 && id.parse::<Uuid>().is_ok()
}

/// Puts other IDs where a field holds exactly one of a doc or file that is in the mirror.
fn relink( value: &mut Json , other: &mut dyn FnMut( &str ) -> Result<Option<String>> ) -> Result<()> {
	match value {
		Json::Text( text ) => {
			if is_made( text )
				&& let Some( id ) = other( text )?
			{
				*text = id;
			}
			Ok( () )
		}
		Json::List( list ) => list.iter_mut().try_for_each( |one| relink( one , other ) ) ,
		Json::Object( fields ) => fields.values_mut().try_for_each( |one| relink( one , other ) ) ,
		_ => Ok( () ) ,
	}
}

fn relinked(
	data: &Object ,
	other: &mut dyn FnMut( &str ) -> Result<Option<String>> ,
) -> Result<Object> {
	let mut data = Json::Object( data.clone() );
	relink( &mut data , other )?;
	match data {
		Json::Object( data ) => Ok( data ) ,
		_ => unreachable!( "an object stays one" ) ,
	}
}

/// What one side of a mirror says of a file: its key and UUID there, and on which side that is.
struct Entry {
	is_of_copy: bool ,
	id: Uuid ,
	key: FileKey ,
	info: String ,
	size: u64 ,
	piece: u64 ,
}

impl Entry {
	fn read( value: &Json ) -> Result<Self> {
		let Json::Object( all ) = value else { anyhow::bail!( "a file of a mirror cannot be read" ) };
		let all = Input::from( all.clone() );
		let key = URL_SAFE_NO_PAD.decode( all.text( "key" )? )?;
		Ok( Self {
			is_of_copy: all.flag( "is_of_copy" )? ,
			id: read_id_of( &all , "id" )? ,
			key: FileKey::read( key ).context( "the key of a file" )? ,
			info: all.text( "info" )?.to_owned() ,
			size: all.optional_number( "size" )?.unwrap_or_default() ,
			piece: all.optional_number( "piece" )?.filter( |piece| *piece > 0 ).unwrap_or( 1 ) ,
		})
	}

	fn write( &self ) -> Json {
		Json::object( [
			( "is_of_copy" , self.is_of_copy.into() ) ,
			( "id" , self.id.into() ) ,
			( "key" , self.key.reveal().into() ) ,
			( "info" , self.info.as_str().into() ) ,
			( "size" , self.size.into() ) ,
			( "piece" , self.piece.into() ) ,
		])
	}

	/// Its key on a side. What was not attached there has one that follows from the other.
	fn key_on( &self , is_of_copy: bool , mirror: Uuid ) -> FileKey {
		if self.is_of_copy == is_of_copy { self.key.clone() } else { self.key.for_mirror( mirror ) }
	}
}

impl Mirrored {
	/// What the side said, if the host can read it.
	fn word( &self ) -> Result<Word> {
		let text = match &self.sent {
			Some( sent ) if !sent.is_sealed => &sent.text ,
			Some( _ ) => anyhow::bail!( "what a device said is not for the host" ) ,
			None => &self.own ,
		};
		let ( content , lost ) = Content::read( text )?;
		Ok( Word { content , lost , number: self.number , at: self.at , is_same: self.is_same } )
	}
}

impl Mirror {
	fn is_between( &self , one: Uuid , other: Uuid ) -> bool {
		let [ from , to ] = [ self.ends[ 0 ].account , self.ends[ 1 ].account ];
		( from , to ) == ( one , other ) || ( from , to ) == ( other , one )
	}

	/// Whether two can have a doc in common.
	fn overlaps( &self , other: &Self ) -> bool {
		let collection = |what: &What| match what {
			What::Collection { collection } | What::Doc { collection , .. } => Some( *collection ) ,
			_ => None ,
		};
		if self.what == other.what
			|| matches!( self.what , What::All )
			|| matches!( other.what , What::All )
		{
			return true;
		}
		match ( &self.what , &other.what ) {
			( What::Group { .. } , What::Group { .. } ) | ( What::Doc { .. } , What::Doc { .. } ) => {
				false
			}
			// Somebody's own docs can be in a group of theirs.
			( What::Group { .. } , _ ) | ( _ , What::Group { .. } ) => true ,
			( one , two ) => collection( one ) == collection( two ) ,
		}
	}

	/// Whether a collection of a side is in it.
	fn has_collection( &self , side: usize , one: &Collection , from: &Instance ) -> bool {
		if one.keep.is_throwaway {
			return false;
		}
		match &self.what {
			// What has no place on the first side goes nowhere.
			What::All | What::Group { .. } => {
				side == 0 || from.collections.find( &one.name ).is_some()
			}
			What::Collection { collection } | What::Doc { collection , .. } => {
				if side == 0 {
					return one.id == *collection;
				}
				from.collections.by_id( *collection ).is_some_and( |from| from.name == one.name )
			}
		}
	}
}

impl Carrying {
	fn mirror( &self , id: Uuid ) -> Result<Option<Mirror>> {
		self.people.database().view( |tx| tx.get( MIRRORS , id.as_bytes() ) )
	}

	fn sides( people: &People , mirror: &Mirror ) -> Result<[ Arc<Instance>; 2 ]> {
		let find = |at: usize| people.instance( mirror.ends[ at ].instance ).ok_or_else( gone );
		Ok( [ find( 0 )? , find( 1 )? ] )
	}

	fn change_mirror(
		&self ,
		id: Uuid ,
		change: impl FnOnce( &mut Mirror ) -> Result<()> ,
	) -> Result<()> {
		self.people.database().update( |tx| {
			let mut mirror: Mirror = tx.get( MIRRORS , id.as_bytes() )?.ok_or_else( gone )?;
			change( &mut mirror )?;
			tx.put( MIRRORS , id.as_bytes() , &mirror )
		})
	}

	/// Checks that two accounts can have a mirror. It gives both with their people.
	fn check_ends(
		&self ,
		from: Uuid ,
		to: Uuid ,
		two_way: bool ,
	) -> Result<[ ( Uuid , Member , Arc<Instance> ); 2 ]> {
		let ends = [ self.place_for_copies( from )? , self.place_for_copies( to )? ];
		if from == to {
			return Err( Failure::bad_input( "to" , "These docs are there already." ).into() );
		}
		let is_viewer = |at: usize| ends[ at ].1.role == Role::Viewer.as_str();
		if is_viewer( 0 ) || two_way && is_viewer( 1 ) {
			let message = "Somebody who can only look can only receive a one-way mirror.";
			return Err( Failure::not_allowed( message ).into() );
		}
		// Between the accounts of one person nothing has to be switched on.
		if ends[ 0 ].0 != ends[ 1 ].0
			&& !( self.people.may_mirror( ends[ 0 ].0 )? && self.people.may_mirror( ends[ 1 ].0 )? )
		{
			return Err( Failure::mirrors_off().into() );
		}
		Ok( ends )
	}

	/// The collections of both sides that are in a mirror.
	fn covered( mirror: &Mirror , sides: &[ Arc<Instance>; 2 ] , side: usize ) -> Vec<Arc<Collection>> {
		let all = sides[ side ].collections.all().into_iter();
		all.filter( |one| mirror.has_collection( side , one , &sides[ 0 ] ) ).collect()
	}

	/// Everybody with whom the caller can have a mirror from one of their accounts.
	pub( super ) fn who_mirrors( &self , call: &Call , input: &Input ) -> Result<Json> {
		let ( from , person ) = ( read_id_of( input , "from" )? , call.signed_in()?.person );
		let mut items = Vec::new();
		let is_own = self.people.has_account( person , &[ from ] )?;
		if !is_own && !self.people.is_owner( person )? {
			return Err(
				Failure::not_allowed( "You cannot mirror the docs of somebody else." ).into()
			);
		}
		for instance in self.people.instances() {
			for other in self.people.others_in( instance.id , false )? {
				let Ok( ends ) = self.check_ends( from , other.id , false ) else { continue };
				items.push( Json::object( [
					( "id" , other.id.into() ) ,
					( "name" , other.name.into() ) ,
					( "instance" , instance.to_json() ) ,
					( "can_two_way" , self.check_ends( from , other.id , true ).is_ok().into() ) ,
					( "is_same_person" , ( ends[ 0 ].0 == ends[ 1 ].0 ).into() ) ,
				]));
			}
		}
		Ok( Json::object( [ ( "items" , Json::List( items ) ) ] ) )
	}

	/// Offers a mirror. Nothing happens before the people of both accounts said yes.
	pub( super ) fn offer_mirror( &self , call: &Call , input: &Input ) -> Result<( Json , String )> {
		let caller = call.signed_in()?.person;
		let ( from , to ) = ( read_id_of( input , "from" )? , read_id_of( input , "to" )? );
		let two_way = input.flag( "two_way" )?;
		let ends = self.check_ends( from , to , two_way )?;
		if caller != ends[ 0 ].0 && !self.people.is_owner( caller )? {
			return Err(
				Failure::not_allowed( "You cannot mirror the docs of somebody else." ).into()
			);
		}
		let ( text , name ) = ( input.text( "what" )? , input.text( "name" )?.trim() );
		let wrong = || Failure::bad_input( "what" , "This does not say what the mirror is of." );
		if text.len() > LONGEST || name.chars().count() > LONGEST_NAME {
			return Err( wrong().into() );
		}
		let what: What = serde_json::from_str( text ).map_err( |_| wrong() )?;
		let sides = [ Arc::clone( &ends[ 0 ].2 ) , Arc::clone( &ends[ 1 ].2 ) ];
		self.check_what( &what , from , &sides[ 0 ] )?;
		// What names one collection can be refused at once. The others say so doc by doc.
		if let What::Collection { collection } | What::Doc { collection , .. } = &what
			&& let Some( own ) = sides[ 0 ].collections.by_id( *collection )
		{
			let there = sides[ 1 ].collections.find( &own.name );
			if two_way && own.is_written() || there.is_some_and( |there| there.is_written() ) {
				return Err( Failure::only_lambdas( &own.name ).into() );
			}
		}
		let end = |at: usize| End {
			account: ends[ at ].1.id ,
			instance: ends[ at ].1.instance ,
			yes: None ,
			looked: BTreeMap::new() ,
		};
		let mut mirror = Mirror {
			at: Timestamp::now() ,
			by: caller ,
			ends: [ end( 0 ) , end( 1 ) ] ,
			what ,
			name: name.to_owned() ,
			two_way ,
			text: String::new() ,
			group: None ,
			state: State::Offered ,
			in_step: None ,
			behind: None ,
			is_told: false ,
		};
		// What a host can read is a part of what both say yes to, so it cannot change behind them.
		let opens = |side: usize| {
			let account = mirror.ends[ side ].account;
			let here = Self::covered( &mirror , &sides , 0 ).into_iter();
			let open = here.filter_map( |one| {
				let there = sides[ side ].collections.find( &one.name );
				// One that is missing is made like the first one.
				let found = there.unwrap_or( Arc::clone( &one ) );
				( !is_closed( &sides[ side ] , account , &found ) ).then( || one.name.as_str().into() )
			});
			Json::List( open.collect() )
		};
		let named = match &mirror.what {
			What::Collection { collection } | What::Doc { collection , .. } => {
				sides[ 0 ].collections.by_id( *collection ).map( |one| one.name.clone() )
			}
			_ => None ,
		};
		let text = Json::object( [
			( "what" , text.into() ) ,
			( "name" , name.into() ) ,
			( "collection" , named.into() ) ,
			( "two_way" , two_way.into() ) ,
			( "from_opens" , opens( 0 ) ) ,
			( "to_opens" , opens( 1 ) ) ,
		]);
		mirror.text = text.to_string();
		let id = Uuid::random();
		let by = self.people.name_of( caller )?;
		self.people.database().update( |tx| {
			let others = all( tx )?;
			let near = others.iter().filter( |( _ , one )| one.is_between( from , to ) );
			if near.into_iter().any( |( _ , one )| one.overlaps( &mirror ) ) {
				let message = "Some of these docs are in a mirror between the two already.";
				return Err( Failure::not_possible( message ).into() );
			}
			if others.iter().filter( |( _ , one )| one.ends[ 0 ].account == from ).count() >= MOST {
				return Err( Failure::not_allowed( "Too many mirrors." ).into() );
			}
			tx.put( MIRRORS , id.as_bytes() , &mirror )?;
			let people: BTreeSet<_> = ends.iter().map( |end| end.0 ).collect();
			for person in people.into_iter().filter( |person| *person != caller ) {
				tell( tx , person , "told.mirror_offered" , &by , name )?;
			}
			Ok( () )
		})?;
		let answer = [ ( "id" , id.into() ) , ( "text" , mirror.text.into() ) ];
		Ok( ( Json::object( answer ) , format!( "{} → {}" , ends[ 0 ].1.name , ends[ 1 ].1.name ) ) )
	}

	/// Checks that an account can send what a mirror is of.
	fn check_what( &self , what: &What , account: Uuid , instance: &Instance ) -> Result<()> {
		let missing = || Failure::bad_input( "what" , "That is not there, or it is not yours." );
		let is_there = instance.database.view( |tx| {
			let collection = |id: Uuid| {
				instance.collections.by_id( id ).is_some_and( |one| !one.keep.is_throwaway )
			};
			Ok( match what {
				What::All => true ,
				What::Collection { collection: id } => collection( *id ) ,
				What::Group { group } => {
					let rights = Sight::new( tx , account ).in_list( *group )?;
					rights.is_some_and( |rights| rights.manages )
				}
				What::Doc { collection: id , doc } => {
					let found = mirrored::read( tx , *id , *doc )?.filter( |doc| !doc.is_gone );
					let own = lists::with_behind( tx , account )?;
					collection( *id ) && found.is_some_and( |doc| own.contains( &doc.owner ) )
				}
			})
		})?;
		if is_there { Ok( () ) } else { Err( missing().into() ) }
	}

	/// Whoever has one of the accounts says yes, also after a pause. Once both did, it goes on.
	pub( super ) fn accept_mirror( &self , call: &Call , input: &Input ) -> Result<( Json , String )> {
		let ( id , account ) = ( read_id_of( input , "id" )? , read_id_of( input , "account" )? );
		let person = call.signed_in()?.person;
		let mirror = self.mirror( id )?.ok_or_else( gone )?;
		let side = mirror.ends.iter().position( |end| end.account == account );
		let side = side.filter( |_| self.people.has_account( person , &[ account ] ).unwrap_or( false ) );
		let side = side.ok_or_else( gone )?;
		self.check_ends( mirror.ends[ 0 ].account , mirror.ends[ 1 ].account , mirror.two_way )?;
		let ( key_number , signature ) =
			( input.optional_number( "key_number" )? , input.optional_text( "signature" )? );
		if let Some( signature ) = signature {
			let statement = Statement::mirror_agree(
				id ,
				mirror.ends[ 0 ].account ,
				mirror.ends[ 1 ].account ,
				&mirror.text ,
			);
			let number = key_number.unwrap_or_default();
			let signer =
				self.people.database().view( |tx| People::signer_of( tx , account , number ) )?;
			let bytes =
				URL_SAFE_NO_PAD.decode( signature ).map_err( |_| Failure::bad_signature() )?;
			if signer.is_none_or( |signer| signer.check( &statement , &bytes ).is_err() ) {
				return Err( Failure::bad_signature().into() );
			}
		}
		let group = input.optional_text( "group" )?.map( str::parse::<Uuid> ).transpose();
		let group = group.map_err( |_| Failure::bad_input( "group" , "group must be a UUID." ) )?;
		let sides = Self::sides( &self.people , &mirror )?;
		if side == 1 {
			if matches!( mirror.what , What::Group { .. } ) {
				let group = group.or( mirror.group ).unwrap_or( id );
				let rights =
					sides[ 1 ].database.view( |tx| Sight::new( tx , account ).in_list( group ) )?;
				if rights.is_none_or( |rights| !rights.manages ) {
					let message = "The docs need a group of yours to go into.";
					return Err( Failure::bad_input( "group" , message ).into() );
				}
			}
			self.make_missing( call , &mirror , &sides )?;
		}
		let now = Timestamp::now();
		let yes = Yes { at: now , key_number , signature: signature.map( str::to_owned ) };
		self.change_mirror( id , |mirror| {
			mirror.ends[ side ].yes = Some( yes );
			if side == 1 {
				mirror.group = group.or( mirror.group );
			}
			if mirror.ends.iter().all( |end| end.yes.is_some() ) {
				if mirror.state == State::Paused {
					// Nobody knows what was seen already, so it looks at all of it again.
					mirror.ends.iter_mut().for_each( |end| end.looked.clear() );
				}
				( mirror.state , mirror.behind , mirror.is_told ) = ( State::Going , None , false );
			}
			Ok( () )
		})?;
		let other = mirror.ends[ 1 - side ].account;
		let by = self.people.member_in( account )?.name;
		self.people.database().update( |tx| match self.people.who_hears( tx , other )? {
			Some( other ) if other != person => {
				tell( tx , other , "told.mirror_accepted" , &by , &mirror.name )
			}
			_ => Ok( () ) ,
		})?;
		Ok( ( Json::Null , mirror.name ) )
	}

	/// Makes the collections that the second side needs for what is there, if the caller may do that.
	fn make_missing(
		&self ,
		call: &Call ,
		mirror: &Mirror ,
		sides: &[ Arc<Instance>; 2 ] ,
	) -> Result<()> {
		let missing = self.missing( mirror , sides )?;
		let is_admin = || -> Result<bool> {
			let managed = self.people.managed_by( call )?;
			let id = sides[ 1 ].id;
			Ok( managed.iter().any( |( one , rank )| *one == id && *rank >= Role::InstanceAdmin ) )
		};
		if !missing.is_empty() && !is_admin()? {
			let names =
				missing.iter().map( |one| one.name.as_str() ).collect::<Vec<_>>().join( ", " );
			let message = format!( "An admin has to make these collections there first: {names}" );
			return Err( Failure::not_possible( &message ).into() );
		}
		for one in missing {
			sides[ 1 ]
				.collections
				.add( &sides[ 0 ].collections.text_for_others( &one )? , &sides[ 1 ].database )?;
		}
		Ok( () )
	}

	fn missing(
		&self ,
		mirror: &Mirror ,
		sides: &[ Arc<Instance>; 2 ] ,
	) -> Result<Vec<Arc<Collection>>> {
		let mut missing = Vec::new();
		for one in Self::covered( mirror , sides , 0 ) {
			if sides[ 1 ].collections.find( &one.name ).is_none()
				&& self.count( mirror , sides , 0 , &one )? > 0
			{
				missing.push( one );
			}
		}
		Ok( missing )
	}

	/// How many docs a side has in one collection that go to the other one.
	fn count(
		&self ,
		mirror: &Mirror ,
		sides: &[ Arc<Instance>; 2 ] ,
		side: usize ,
		collection: &Collection ,
	) -> Result<u64> {
		sides[ side ].database.view( |tx| {
			let mut count = 0;
			for doc in mirrored::changed_since( tx , mirror.ends[ side ].account , collection.id , 0 )?
			{
				let state = mirrored::read( tx , collection.id , doc )?;
				let is_one = match state.filter( |state| !state.is_gone ) {
					Some( state ) => {
						Self::covers( tx , mirror , side , ( collection , doc ) , &state )?
							&& !mirrored::of_doc( tx , doc )?.iter().any( |( _ , one )| one.is_copy )
					}
					None => false ,
				};
				count += u64::from( is_one );
			}
			Ok( count )
		})
	}

	/// Whether a doc of a side is one that a mirror is of.
	fn covers(
		tx: &Tx ,
		mirror: &Mirror ,
		side: usize ,
		( collection , doc ): ( &Collection , Uuid ) ,
		state: &Doc ,
	) -> Result<bool> {
		if side == 1 && !mirror.two_way || state.is_arriving || state.is_for_good {
			return Ok( false );
		}
		let is_own = || {
			Ok::<_ , anyhow::Error>(
				lists::with_behind( tx , mirror.ends[ side ].account )?.contains( &state.owner ) ,
			)
		};
		match &mirror.what {
			What::All | What::Collection { .. } => is_own() ,
			What::Group { group } => {
				let group = if side == 0 { Some( *group ) } else { mirror.group };
				Ok( group.is_some() && state.list == group )
			}
			What::Doc { collection: own , doc: one } => {
				Ok( side == 0 && collection.id == *own && doc == *one && is_own()? )
			}
		}
	}

	/// Ends a mirror. What both sides have stays as docs of their own. It gives the copies that only a
	/// device can put into the trash.
	pub( super ) fn end_mirror( &self , call: &Call , input: &Input ) -> Result<( Json , String )> {
		let id = read_id_of( input , "id" )?;
		let person = call.signed_in()?.person;
		let mirror = self.mirror( id )?.ok_or_else( gone )?;
		let accounts = mirror.ends.each_ref().map( |end| end.account );
		if !self.people.has_account( person , &accounts )? && !self.people.is_owner( person )? {
			return Err( gone().into() );
		}
		// Whoever ends it can put their own copies into the trash. They are ordinary docs by then.
		let mut trash = Vec::new();
		if input.flag( "trash" )? {
			for end in &mirror.ends {
				if !self.people.has_account( person , &[ end.account ] )? {
					continue;
				}
				let Some( instance ) = self.people.instance( end.instance ) else { continue };
				let docs = instance.database.view( |tx| mirrored::docs_in( tx , id ) )?;
				let copies = docs.into_iter().filter( |( _ , one )| one.is_copy );
				trash.push( ( instance , end.account , copies.collect::<Vec<_>>() ) );
			}
		}
		self.drop_mirror( id , &mirror , Some( person ) )?;
		let mut sealed = Vec::new();
		for ( instance , account , copies ) in trash {
			for ( doc , one ) in copies {
				let Some( state ) = self.trash( &instance , account , ( one.collection , doc ) )? else {
					continue;
				};
				let name =
					instance.collections.by_id( one.collection ).map( |one| one.name.clone() );
				sealed.push( Json::object( [
					( "account" , account.into() ) ,
					( "collection" , name.into() ) ,
					( "id" , state.id.into() ) ,
				]));
			}
		}
		Ok( ( Json::object( [ ( "sealed" , Json::List( sealed ) ) ] ) , mirror.name ) )
	}

	/// Puts a copy into the trash. One that the host cannot read it gives back.
	fn trash(
		&self ,
		instance: &Instance ,
		account: Uuid ,
		( collection , doc ): ( Uuid , Uuid ) ,
	) -> Result<Option<Doc>> {
		let state = instance.database.view( |tx| mirrored::read( tx , collection , doc ) )?;
		let Some( state ) = state.filter( |state| !state.is_gone ) else { return Ok( None ) };
		if state.is_sealed {
			return Ok( Some( state ) );
		}
		let Some( collection ) = instance.collections.by_id( collection ) else { return Ok( None ) };
		let write = Write {
			collection: &collection ,
			doc ,
			account ,
			id: &state.id ,
			list: None ,
			revision: state.revision ,
			files: state.files ,
			delete_at: None ,
			lost: None ,
			data: None ,
			is_same: false ,
			brings: Vec::new() ,
			drops: Vec::new() ,
			origin: origin( account , None , About::default() , 0 ) ,
		};
		self.docs.write_mirrored( instance , write , |_ , _ , _| Ok( () ) )?;
		Ok( None )
	}

	fn drop_mirror( &self , id: Uuid , mirror: &Mirror , by: Option<Uuid> ) -> Result<()> {
		let _turn = self.docs.mirroring();
		// First the record, so that nothing goes on without it.
		self.people.database().update( |tx| {
			tx.delete( MIRRORS , id.as_bytes() )?;
			let mut told = BTreeSet::new();
			for end in &mirror.ends {
				let hears = self.people.who_hears( tx , end.account )?;
				if let Some( person ) = hears.filter( |one| Some( *one ) != by && told.insert( *one ) )
				{
					let kind = if mirror.state == State::Offered {
						"told.mirror_refused"
					} else {
						"told.mirror_ended"
					};
					tell( tx , person , kind , "" , &mirror.name )?;
				}
			}
			Ok( () )
		})?;
		self.tidy_mirrors()
	}

	/// Leaves nothing in any instance of mirrors that are gone.
	pub( crate ) fn tidy_mirrors( &self ) -> Result<()> {
		for instance in self.people.instances() {
			let known: BTreeSet<Uuid> =
				self.people.database().view( all )?.into_iter().map( |( id , _ )| id ).collect();
			instance.database.update( |tx| {
				mirrored::forget_others( tx , |id| known.contains( &id ) )?;
				for place in tx.places( MIRROR_WAITING , &[] , None , usize::MAX )? {
					if !known.contains( &Uuid::from_slice( &place[ ..16 ] )? ) {
						tx.delete( MIRROR_WAITING , &place )?;
					}
				}
				Ok( () )
			})?;
		}
		Ok( () )
	}

	/// The mirrors that the caller has something to do with. The owner sees all of them.
	pub( super ) fn mirrors( &self , call: &Call ) -> Result<Json> {
		let person = call.signed_in()?.person;
		let is_owner = self.people.is_owner( person )?;
		let mut items = Vec::new();
		for ( id , mirror ) in self.people.database().view( all )? {
			let accounts = mirror.ends.each_ref().map( |end| end.account );
			let own =
				accounts.map( |one| self.people.has_account( person , &[ one ] ).unwrap_or( false ) );
			if !is_owner && !own.contains( &true ) {
				continue;
			}
			// One that is about to end has no sides to show.
			let Ok( sides ) = Self::sides( &self.people , &mirror ) else { continue };
			let end = |at: usize| {
				let end = &mirror.ends[ at ];
				let name = self.people.member_in( end.account ).map( |one| one.name );
				let yes = end.yes.as_ref();
				Json::object( [
					( "id" , end.account.into() ) ,
					( "name" , name.unwrap_or_default().into() ) ,
					( "instance" , sides[ at ].to_json() ) ,
					( "is_mine" , own[ at ].into() ) ,
					( "said_yes" , yes.is_some().into() ) ,
					( "key_number" , yes.and_then( |yes| yes.key_number ).into() ) ,
					( "signature" , yes.and_then( |yes| yes.signature.clone() ).into() ) ,
				])
			};
			let ( mut covers , mut waiting ) = ( Vec::new() , [ 0_u64; 3 ] );
			// Both see what it would be before they say yes. Counting it takes a look at every doc.
			if mirror.state == State::Offered && own.contains( &true ) {
				for one in Self::covered( &mirror , &sides , 0 ) {
					let there = sides[ 1 ].collections.find( &one.name );
					let back = match &there {
						Some( there ) => self.count( &mirror , &sides , 1 , there )? ,
						None => 0 ,
					};
					let goes = self.count( &mirror , &sides , 0 , &one )?;
					if goes + back > 0 {
						covers.push( Json::object( [
							( "collection" , one.name.as_str().into() ) ,
							( "goes" , goes.into() ) ,
							( "comes" , back.into() ) ,
							( "is_missing" , there.is_none().into() ) ,
						]));
					}
				}
			}
			for one in Self::waiting_in( &sides , id )? {
				waiting[ one.1.device.map_or( 2 , usize::from ) ] += 1;
			}
			items.push( Json::object( [
				( "id" , id.into() ) ,
				( "at" , mirror.at.into() ) ,
				( "state" , mirror.state.name().into() ) ,
				( "name" , mirror.name.as_str().into() ) ,
				( "text" , mirror.text.as_str().into() ) ,
				( "two_way" , mirror.two_way.into() ) ,
				( "is_by_me" , ( mirror.by == person ).into() ) ,
				( "from" , end( 0 ) ) ,
				( "to" , end( 1 ) ) ,
				( "covers" , Json::List( covers ) ) ,
				( "group" , mirror.group.into() ) ,
				( "in_step" , mirror.in_step.into() ) ,
				( "is_behind" , mirror.behind.is_some().into() ) ,
				( "waits_for_from" , waiting[ 0 ].into() ) ,
				( "waits_for_to" , waiting[ 1 ].into() ) ,
				( "waits_for_host" , waiting[ 2 ].into() ) ,
			]));
		}
		Ok( Json::object( [ ( "items" , Json::List( items ) ) ] ) )
	}

	/// Every doc of a mirror that waits, with the one that it is from.
	fn waiting_in( sides: &[ Arc<Instance>; 2 ] , id: Uuid ) -> Result<Vec<( Uuid , Waiting )>> {
		let mut found = Vec::new();
		let is_one = sides[ 0 ].id == sides[ 1 ].id;
		for instance in if is_one { &sides[ ..1 ] } else { &sides[ .. ] } {
			let all: Vec<( Vec<u8> , Waiting )> = instance
				.database
				.view( |tx| tx.list( MIRROR_WAITING , id.as_bytes() , None , usize::MAX ) )?;
			for ( place , one ) in all {
				found.push( ( Uuid::from_slice( &place[ 16.. ] )? , one ) );
			}
		}
		Ok( found )
	}

	/// What the devices of the caller have to go on with, or only one doc of it.
	pub( super ) fn mirrors_due( &self , call: &Call , input: &Input ) -> Result<Json> {
		let person = call.signed_in()?.person;
		let wanted = |name: &str| input.optional_text( name ).map( |one| one.map( str::to_owned ) );
		let ( only , only_doc ) = ( wanted( "id" )? , wanted( "doc" )? );
		let mut items = Vec::new();
		let mut has_any = false;
		for ( id , mirror ) in self.people.database().view( all )? {
			if mirror.state != State::Going {
				continue;
			}
			for side in 0..2 {
				if !self.people.has_account( person , &[ mirror.ends[ side ].account ] )? {
					continue;
				}
				has_any = true;
				if only.as_ref().is_some_and( |one| *one != id.to_string() ) {
					continue;
				}
				let sides = Self::sides( &self.people , &mirror )?;
				let waiting = Self::waiting_in( &sides , id )?;
				let own = waiting
					.into_iter()
					.filter( |( _ , one )| one.device.map( usize::from ) == Some( side ) );
				let own = own.filter( |( doc , _ )| {
					only_doc.as_ref().is_none_or( |one| *one == doc.to_string() )
				});
				let mut docs = Vec::new();
				for ( doc , one ) in own.take( AT_ONCE ) {
					let of = ( usize::from( one.side ) , one.collection , doc );
					docs.extend( Self::due_of( ( id , &mirror ) , &sides , of , side )? );
				}
				if docs.is_empty() {
					continue;
				}
				let yes = |at: usize| {
					let yes = mirror.ends[ at ].yes.as_ref();
					Json::object( [
						( "account" , mirror.ends[ at ].account.into() ) ,
						( "key_number" , yes.and_then( |yes| yes.key_number ).into() ) ,
						( "signature" , yes.and_then( |yes| yes.signature.clone() ).into() ) ,
					])
				};
				items.push( Json::object( [
					( "id" , id.into() ) ,
					( "side" , ( side as u64 ).into() ) ,
					( "two_way" , mirror.two_way.into() ) ,
					( "text" , mirror.text.as_str().into() ) ,
					( "ends" , Json::List( vec![ yes( 0 ) , yes( 1 ) ] ) ) ,
					( "docs" , Json::List( docs ) ) ,
				]));
			}
		}
		Ok( Json::object( [ ( "items" , Json::List( items ) ) , ( "has_any" , has_any.into() ) ] ) )
	}

	/// What a device has to know of one doc, if it is its turn.
	fn due_of(
		( id , mirror ): ( Uuid , &Mirror ) ,
		sides: &[ Arc<Instance>; 2 ] ,
		of: ( usize , Uuid , Uuid ) ,
		side: usize ,
	) -> Result<Option<Json>> {
		let Some( ( original , Ok( copy ) ) ) = Self::halves( ( id , mirror ) , sides , of )? else {
			return Ok( None );
		};
		let is_copy = side != of.0;
		if next( &original , &copy , !mirror.two_way )
			!= if is_copy { Next::Copy } else { Next::Original }
		{
			return Ok( None );
		}
		let ( own , other ) = if is_copy { ( copy , original ) } else { ( original , copy ) };
		if !own.is_for_device() {
			return Ok( None );
		}
		let known = |known: &Mirrored| {
			vec![
				( "number" , known.number.into() ) ,
				( "stamp" , known.stamp.into() ) ,
				( "at" , known.at.into() ) ,
				( "is_same" , known.is_same.into() ) ,
			]
		};
		let mine = own.known.as_ref().map( |one| {
			let more = [
				( "revision" , one.revision.into() ) ,
				( "text" , one.own.as_str().into() ) ,
				( "is_gone" , one.is_gone.into() ) ,
				( "is_as_it_was" , ( !own.has_changed() ).into() ) ,
			];
			Json::object( known( one ).into_iter().chain( more ) )
		});
		let theirs = other.known.as_ref().map( |one| {
			let sent = one.sent.as_ref();
			let more = [
				( "text" , sent.map_or( one.own.as_str() , |sent| &sent.text ).into() ) ,
				( "is_sealed" , sent.is_some_and( |sent| sent.is_sealed ).into() ) ,
				( "key_number" , sent.and_then( |sent| sent.key_number ).into() ) ,
				( "signature" , sent.and_then( |sent| sent.signature.clone() ).into() ) ,
			];
			Json::object( known( one ).into_iter().chain( more ) )
		});
		let state = own.state.as_ref();
		let now = state.map( |state| {
			Json::object( [
				( "id" , state.id.as_str().into() ) ,
				( "revision" , state.revision.into() ) ,
				( "files" , state.files.as_str().into() ) ,
				( "changed_at" , state.changed_at.into() ) ,
				( "is_gone" , state.is_gone.into() ) ,
			])
		});
		let chosen = other.state.as_ref().map( |state| state.id.as_str() );
		let list = match &mirror.what {
			What::Group { group } => {
				if side == 0 {
					Some( *group )
				} else {
					mirror.group
				}
			}
			_ => None ,
		};
		Ok( Some( Json::object( [
			( "doc" , of.2.into() ) ,
			( "collection" , of.1.into() ) ,
			( "is_copy" , is_copy.into() ) ,
			( "own_collection" , own.collection.id.into() ) ,
			( "uuid" , own.doc.into() ) ,
			( "other" , other.doc.into() ) ,
			( "other_id" , chosen.into() ) ,
			( "other_is_sealed" , other.is_for_device().into() ) ,
			( "list" , list.into() ) ,
			( "own" , mine.unwrap_or( Json::Null ) ) ,
			( "theirs" , theirs.unwrap_or( Json::Null ) ) ,
			( "now" , now.unwrap_or( Json::Null ) ) ,
		])))
	}

	/// The IDs that docs have on the other side, for a device that puts them into what it says. With
	/// `back`, it asks with those of the other side.
	pub( super ) fn mirror_ids( &self , call: &Call , input: &Input ) -> Result<Json> {
		let ( id , mirror , side ) = self.own_side( call , input )?;
		let sides = Self::sides( &self.people , &mirror )?;
		let asked = if input.flag( "back" )? { 1 - side } else { side };
		let mut found = Vec::new();
		for one in input.list( "ids" )?.iter().take( MOST_IDS ) {
			let Json::Text( text ) = one else { continue };
			if !is_made( text ) {
				continue;
			}
			if let Some( there ) = Self::there( ( id , &mirror ) , &sides , asked , text )? {
				found.push( Json::List( vec![ text.as_str().into() , there.into() ] ) );
			}
		}
		Ok( Json::object( [ ( "ids" , Json::List( found ) ) ] ) )
	}

	/// The going mirror that a call names, and the side of the account that it names.
	fn own_side( &self , call: &Call , input: &Input ) -> Result<( Uuid , Mirror , usize )> {
		let ( id , account ) = ( read_id_of( input , "id" )? , read_id_of( input , "account" )? );
		let mirror = self.mirror( id )?.filter( |one| one.state == State::Going ).ok_or_else( gone )?;
		let side = mirror.ends.iter().position( |end| end.account == account ).ok_or_else( gone )?;
		if !self.people.has_account( call.signed_in()?.person , &[ account ] )? {
			return Err( gone().into() );
		}
		Ok( ( id , mirror , side ) )
	}

	/// One sealed piece of a file of the other side.
	pub( super ) fn read_mirrored_file( &self , call: &mut Call , input: &Input ) -> Result<Json> {
		if call.came_beside.is_none() {
			let message = "The contents of a file do not come with this kind of request.";
			return Err( Failure::not_supported( message ).into() );
		}
		let ( id , mirror , side ) = self.own_side( call , input )?;
		let sides = Self::sides( &self.people , &mirror )?;
		let ( file , number ) =
			( read_id_of( input , "file" )? , input.optional_number( "piece" )?.unwrap_or_default() );
		let other = &sides[ 1 - side ];
		let path = folder_of( &self.data_dir , other.id ).join( file.to_string() );
		let bytes = other.database.view( |tx| {
			// Only those of docs that the mirror has.
			let is_in = match attached::find_record( tx , file )?.filter( |one| one.is_done ) {
				Some( record ) => mirrored::find( tx , record.doc , id )?.is_some() ,
				None => false ,
			};
			if is_in {
				piece_of( tx , &path , file , number )
			} else {
				Err( Failure::no_file().into() )
			}
		})?;
		let mut held = Held::of( Share::Answers );
		if !held.grow( bytes.len() ) {
			return Err( Failure::no_room().into() );
		}
		call.gives_beside = Some( Beside::Piece( HeldBytes { bytes , held: Some( held ) } ) );
		Ok( Json::Null )
	}

	/// The two sides of a doc as they are now. The first one is that which the doc is from.
	fn halves(
		( id , mirror ): ( Uuid , &Mirror ) ,
		sides: &[ Arc<Instance>; 2 ] ,
		( side , collection , doc ): ( usize , Uuid , Uuid ) ,
	) -> Result<Option<( Half , Result<Half , Wait> )>> {
		let own = Arc::clone( &sides[ side ] );
		let Some( from ) = own.collections.by_id( collection ) else { return Ok( None ) };
		let ( state , known ) = own.database.view( |tx| {
			Ok( ( mirrored::read( tx , collection , doc )? , mirrored::find( tx , doc , id )? ) )
		})?;
		let other = Arc::clone( &sides[ 1 - side ] );
		let there =
			known.as_ref().and_then( |known| other.collections.by_id( known.other_collection ) );
		let there = there.or_else( || other.collections.find( &from.name ) );
		let copy = known.as_ref().map_or_else( || copy_id( id , doc ) , |known| known.other );
		let first = Half {
			instance: own ,
			account: mirror.ends[ side ].account ,
			collection: from ,
			doc ,
			state ,
			known ,
		};
		let Some( there ) = there.filter( |one| !one.keep.is_throwaway ) else {
			let problem = format!( "There is no collection {} there." , first.collection.name );
			return Ok( Some( ( first , Err( Wait::Problem( problem ) ) ) ) );
		};
		// The side that is written is the second one, or both are if it goes both ways.
		let takes =
			|side: usize , one: &Collection| ( side == 1 || mirror.two_way ) && one.is_written();
		if takes( side , &first.collection ) || takes( 1 - side , &there ) {
			let problem = format!( "Only lambdas write in {} there." , there.name );
			return Ok( Some( ( first , Err( Wait::Problem( problem ) ) ) ) );
		}
		let ( state , known ) = other.database.view( |tx| {
			Ok( ( mirrored::read( tx , there.id , copy )? , mirrored::find( tx , copy , id )? ) )
		})?;
		let second = Half {
			instance: other ,
			account: mirror.ends[ 1 - side ].account ,
			collection: there ,
			doc: copy ,
			state ,
			known ,
		};
		Ok( Some( ( first , Ok( second ) ) ) )
	}

	/// Does all turns for one doc that the host can do. It says what it waits for after that.
	fn step(
		&self ,
		( id , mirror ): ( Uuid , &Mirror ) ,
		sides: &[ Arc<Instance>; 2 ] ,
		of: ( usize , Uuid , Uuid ) ,
	) -> Result<Option<Wait>> {
		for _ in 0..TURNS {
			let _turn = self.docs.mirroring();
			let Some( ( first , second ) ) = Self::halves( ( id , mirror ) , sides , of )? else {
				return Ok( None );
			};
			let second = match second {
				Ok( second ) => second ,
				Err( wait ) => return Ok( Some( wait ) ) ,
			};
			match next( &first , &second , !mirror.two_way ) {
				Next::Nothing => return Ok( None ) ,
				Next::Original if first.is_for_device() => return Ok( Some( Wait::Device( of.0 ) ) ) ,
				// A device cannot save anything new then, and nobody would hear of it.
				Next::Copy if second.is_for_device() && self.is_full( &second )? => {
					return Ok( Some( Wait::Problem( "There is no room for it.".to_owned() ) ) );
				}
				Next::Copy if second.is_for_device() => {
					return Ok( Some( Wait::Device( 1 - of.0 ) ) );
				}
				Next::Original => {
					self.take_turn( ( id , mirror ) , ( &first , &second ) , ( of.0 , false ) )?
				}
				Next::Copy => {
					self.take_turn( ( id , mirror ) , ( &second , &first ) , ( 1 - of.0 , true ) )?
				}
			}
		}
		// Somebody changes it faster than it goes over.
		Ok( Some( Wait::Problem( "It changes all the time.".to_owned() ) ) )
	}

	/// Whether a side has no room for a doc that it does not have yet.
	fn is_full( &self , half: &Half ) -> Result<bool> {
		if half.state.is_some() {
			return Ok( false );
		}
		let left = |tx: &Tx| self.people.storage_left( tx , half.account , 0 );
		Ok( half.instance.database.view( left )? == Some( 0 ) )
	}

	/// The ID that a doc of a side has on the other one, if it is in the mirror. Links hold the ID,
	/// because that is what an app asks for.
	fn there(
		( id , mirror ): ( Uuid , &Mirror ) ,
		sides: &[ Arc<Instance>; 2 ] ,
		side: usize ,
		one: &str ,
	) -> Result<Option<String>> {
		let mut found = None;
		for collection in Self::covered( mirror , sides , side ) {
			found = doc_of( &sides[ side ] , collection.id , one )?.map( |doc| ( collection , doc ) );
			if found.is_some() {
				break;
			}
		}
		let Some( ( collection , one ) ) = found else { return Ok( None ) };
		let known = sides[ side ].database.view( |tx| mirrored::find( tx , one , id ) )?;
		if let Some( known ) = known {
			let state = sides[ 1 - side ]
				.database
				.view( |tx| mirrored::read( tx , known.other_collection , known.other ) )?;
			return Ok( Some( state.map_or_else( || known.other.to_string() , |state| state.id ) ) );
		}
		sides[ side ].database.view( |tx| {
			let Some( state ) = mirrored::read( tx , collection.id , one )? else { return Ok( None ) };
			let is_in = Self::covers( tx , mirror , side , ( &collection , one ) , &state )?
				&& !mirrored::of_doc( tx , one )?.iter().any( |( _ , one )| one.is_copy );
			Ok( is_in.then( || copy_id( id , one ).to_string() ) )
		})
	}

	/// One turn of a side that the host can read and write.
	fn take_turn(
		&self ,
		( id , mirror ): ( Uuid , &Mirror ) ,
		( own , other ): ( &Half , &Half ) ,
		( side , is_copy ): ( usize , bool ) ,
	) -> Result<()> {
		let sides = Self::sides( &self.people , mirror )?;
		let is_one_way = !mirror.two_way;
		let said = own.known.as_ref().map( |known| Content::read( &known.own ) ).transpose()?;
		let word = said.map( |( content , lost )| {
			let known = own.known.as_ref().expect( "it said something" );
			Word { content , lost , number: known.number , at: known.at , is_same: known.is_same }
		});
		let theirs = other.known.as_ref().map( Mirrored::word ).transpose()?;
		// What is known of each file here, by its UUID here.
		let mut files = HashMap::new();
		let words = [ theirs.as_ref() , word.as_ref() ].into_iter().flatten();
		for ( name , entry ) in words.flat_map( |word| &word.content.files ) {
			let entry = Entry::read( entry )?;
			files.insert( entry.key_on( is_copy , id ).id() , ( name.clone() , entry ) );
		}
		let read = own
			.instance
			.database
			.view( |tx| mirrored::contents( tx , &own.instance , own.collection.id , own.doc ) )?;
		let ( mut live , mut shown ) = ( HashMap::new() , Object::new() );
		let data = match read {
			None => None ,
			Some( ( data , found ) ) => {
				for file in found {
					let ( name , entry ) = match files.remove( &file.id ) {
						// The same can be written in another way there, and that changes nothing.
						Some( ( name , entry ) )
							if attached::is_same_info( &entry.info , &file.info ) =>
						{
							( name , entry )
						}
						Some( ( name , entry ) ) => {
							( name , Entry { info: file.info.clone() , ..entry } )
						}
						None => {
							let entry = Entry {
								is_of_copy: is_copy ,
								id: file.id ,
								key: file.key.clone() ,
								info: file.info.clone() ,
								size: file.size ,
								piece: file.piece ,
							};
							( entry.key_on( false , id ).id().to_string() , entry )
						}
					};
					live.insert( file.id , ( name.clone() , entry.info.clone() ) );
					shown.insert( name , entry.write() );
				}
				Some( if is_copy {
					relinked( &data , &mut |one| match one
						.parse()
						.ok()
						.and_then( |one| live.get( &one ) )
					{
						Some( ( name , _ ) ) => Ok( Some( name.clone() ) ) ,
						None => Self::there( ( id , mirror ) , &sides , side , one ) ,
					})?
				} else {
					data
				})
			}
		};
		let state = own.state.as_ref();
		// What only a mirror did is as old as what it brought.
		let at = match ( state , &own.known ) {
			( Some( state ) , Some( known ) )
				if state.revision == known.revision && state.files == known.files =>
			{
				known.at
			}
			// Nothing says when a file came, but it was after the last turn.
			( Some( state ) , Some( known ) ) if state.revision == known.revision => Timestamp::now() ,
			( Some( state ) , _ ) => state.changed_at ,
			( None , _ ) => Timestamp::now() ,
		};
		let now = state.filter( |state| !state.is_for_good ).map( |state| Now {
			content: Content {
				files: if data.is_some() { shown } else { Object::new() } ,
				delete_at: state.delete_at.filter( |_| data.is_some() ).map( |at| at.to_string() ) ,
				data ,
			} ,
			at ,
			is_gone: own.known.as_ref().is_some_and( |known| known.is_gone ) ,
		});
		let turn = if is_copy {
			let theirs = theirs.context( "the original said nothing" )?;
			of_copy( now.as_ref() , word.as_ref() , &theirs , is_one_way )
		} else {
			let now = now.as_ref().context( "the original is gone" )?;
			of_original( now , word.as_ref() , theirs.as_ref() , is_one_way )
		};
		let Some( turn ) = turn else {
			// It was changed and changed back, or only what nobody else sees of it did.
			if let ( Some( known ) , Some( state ) ) = ( own.known.clone() , state ) {
				let known =
					Mirrored { revision: state.revision , files: state.files.clone() , ..known };
				own.instance.database.update( |tx| mirrored::save( tx , own.doc , id , &known ) )?;
			}
			return Ok( () );
		};
		self.write_turn( ( id , mirror , &sides ) , ( own , other ) , ( side , is_copy ) , turn , &live )
	}

	fn write_turn(
		&self ,
		( id , mirror , sides ): ( Uuid , &Mirror , &[ Arc<Instance>; 2 ] ) ,
		( own , other ): ( &Half , &Half ) ,
		( side , is_copy ): ( usize , bool ) ,
		turn: Turn ,
		live: &HashMap<Uuid , ( String , String )> ,
	) -> Result<()> {
		let Turn { word , first , stays } = turn;
		let ( mut brings , mut wanted , mut names ) = ( Vec::new() , BTreeSet::new() , HashMap::new() );
		for ( name , entry ) in &word.content.files {
			let entry = Entry::read( entry )?;
			let key = entry.key_on( is_copy , id );
			let file = key.id();
			names.extend( name.parse::<Uuid>().ok().map( |name| ( name , file ) ) );
			wanted.insert( file );
			if stays || live.get( &file ).is_some_and( |( _ , info )| *info == entry.info ) {
				continue;
			}
			if !live.contains_key( &file )
				&& !self.bring_file( ( own , other ) , &entry , ( is_copy , &key , id ) )?
			{
				continue;
			}
			let brought = Brought { info: entry.info , size: entry.size , piece: entry.piece };
			brings.push( ( file , key , brought ) );
		}
		let is_deleted = word.content.data.is_none();
		let drops = if stays || is_deleted {
			Vec::new()
		} else {
			live.keys().filter( |file| !wanted.contains( file ) ).copied().collect()
		};
		let from_copy = |data: &Object| -> Result<Object> {
			if !is_copy {
				return Ok( data.clone() );
			}
			relinked( data , &mut |one| match one.parse().ok().and_then( |one| names.get( &one ) ) {
				Some( file ) => Ok( Some( file.to_string() ) ) ,
				None => Self::there( ( id , mirror ) , sides , 1 - side , one ) ,
			})
		};
		let data = word.content.data.as_ref().map( from_copy ).transpose()?;
		let lost = first.as_ref().map( from_copy ).transpose()?;
		let maker = Self::maker_of( &self.people , if stays { own } else { other } )?;
		let state = own.state.as_ref();
		let was_gone = state.is_none_or( |state| state.is_gone );
		let known = Mirrored {
			collection: own.collection.id ,
			other: other.doc ,
			other_collection: other.collection.id ,
			side ,
			is_copy ,
			is_locked: is_copy && !mirror.two_way ,
			number: word.number ,
			stamp: own.known.as_ref().map_or( 0 , |known| known.stamp ) + 1 ,
			revision: 0 ,
			files: String::new() ,
			at: word.at ,
			is_gone: is_deleted
				&& if stays {
					own.known.as_ref().is_some_and( |one| one.is_gone )
				} else {
					!was_gone
				} ,
			is_same: word.is_same ,
			own: word.content.write( word.lost.as_ref() ) ,
			sent: None ,
			by: maker.0.clone() ,
			depth: maker.1 ,
			app: maker.2 ,
		};
		// The ID that somebody chose is a word like any other, and one that was made is not.
		let id_there = other.state.as_ref().map( |state| state.id.as_str() ).unwrap_or_default();
		let chosen = if is_made( id_there ) { String::new() } else { id_there.to_owned() };
		let uuid = own.doc.to_string();
		let delete_at = word.content.delete_at.as_deref().and_then( |at| at.parse().ok() );
		let write = Write {
			collection: &own.collection ,
			doc: own.doc ,
			account: own.account ,
			id: if chosen.is_empty() { &uuid } else { &chosen } ,
			list: match &mirror.what {
				What::Group { group } => {
					if side == 0 {
						Some( *group )
					} else {
						mirror.group
					}
				}
				_ => None ,
			} ,
			revision: state.map_or( 0 , |state| state.revision ) ,
			files: state.map( |state| state.files.clone() ).unwrap_or_default() ,
			delete_at ,
			lost ,
			data ,
			is_same: stays ,
			brings ,
			drops ,
			origin: origin(
				own.account ,
				maker.2 ,
				About { through: Some( maker.0 ) , ..About::default() } ,
				maker.1 ,
			) ,
		};
		// If it changed since it was read, the next turn looks again.
		self.docs.write_mirrored( &own.instance , write , |tx , revision , files| {
			mirrored::save( tx , own.doc , id , &Mirrored { revision , files , ..known } )
		})?;
		Ok( () )
	}

	/// Has the bytes of a file of the other side here. It says whether they are.
	fn bring_file(
		&self ,
		( own , other ): ( &Half , &Half ) ,
		entry: &Entry ,
		( is_copy , key , _ ): ( bool , &FileKey , Uuid ) ,
	) -> Result<bool> {
		let here = own.instance.database.view( |tx| attached::find_record( tx , key.id() ) )?;
		if here.is_some_and( |record| record.is_done ) {
			return Ok( true );
		}
		if entry.is_of_copy == is_copy {
			// It was attached here, and is gone for good.
			return Ok( false );
		}
		let found = other.instance.database.view( |tx| attached::find_record( tx , entry.id ) )?;
		let Some( record ) = found.filter( |record| record.is_done ) else { return Ok( false ) };
		attached::bring_bytes(
			&self.data_dir ,
			( other.instance.id , ( entry.id , &record ) , &entry.key ) ,
			( own.instance.id , key ) ,
		)?;
		Ok( true )
	}

	/// The name of whoever changed a doc last, after how many triggers, and in which app.
	fn maker_of( people: &People , half: &Half ) -> Result<( String , u32 , Option<Uuid> )> {
		let Some( state ) = &half.state else { return Ok( ( String::new() , 0 , None ) ) };
		let action = half.instance.database.view( |tx| actions::find( tx , state.action ) )?;
		let name = match action.as_ref().and_then( |action| action.about.through.clone() ) {
			Some( name ) => name ,
			None => people.member_in( state.by ).map( |one| one.name ).unwrap_or_default() ,
		};
		Ok( ( name , action.as_ref().map_or( 0 , |one| one.depth ) , action.map( |one| one.app ) ) )
	}

	/// Looks at what changed on both sides of a mirror since the last time, and goes on with what
	/// waits.
	fn look(
		&self ,
		id: Uuid ,
		mirror: &Mirror ,
		now: Timestamp ,
		turned: &[ mirrored::Turned ] ,
		is_first: bool ,
	) -> Result<()> {
		let sides = Self::sides( &self.people , mirror )?;
		let accounts = mirror.ends.each_ref().map( |end| end.account );
		if self.check_ends( accounts[ 0 ] , accounts[ 1 ] , mirror.two_way ).is_err() {
			return self.drop_mirror( id , mirror , None );
		}
		let others: BTreeSet<Uuid> = self
			.people
			.database()
			.view( all )?
			.into_iter()
			.filter( |( other , one )| *other != id && one.is_between( accounts[ 0 ] , accounts[ 1 ] ) )
			.map( |( other , _ )| other )
			.collect();
		let mut looked = mirror.ends.each_ref().map( |end| end.looked.clone() );
		let mut due = BTreeMap::new();
		for side in 0..2 {
			for collection in Self::covered( mirror , &sides , side ) {
				let instance = &sides[ side ];
				let after = mirror.ends[ side ].looked.get( &collection.id ).copied().unwrap_or( 0 );
				let newest =
					instance.database.view( |tx| Collection::find_state( tx , collection.id ) )?;
				let newest = newest.map_or( 0 , |state| state.newest_change );
				if newest == after {
					continue;
				}
				// The place went back to an earlier time.
				if newest < after {
					let paused =
						Mirror { state: State::Paused , is_told: false , ..mirror.clone() };
					let database = self.people.database();
					return database.update( |tx| tx.replace( MIRRORS , id.as_bytes() , &paused ) );
				}
				instance.database.view( |tx| {
					for doc in
						mirrored::changed_since( tx , accounts[ side ] , collection.id , after )?
					{
						let of = mirrored::of_doc( tx , doc )?;
						if let Some( ( _ , known ) ) = of.iter().find( |( one , _ )| *one == id ) {
							if known.side != side {
								continue;
							}
							let of = if known.is_copy {
								( 1 - side , known.other_collection , known.other )
							} else {
								( side , collection.id , doc )
							};
							due.insert( ( of.0 , of.2 ) , of.1 );
							continue;
						}
						// What came through another mirror goes no further.
						if of.iter().any( |( one , known )| known.is_copy || others.contains( one ) )
						{
							continue;
						}
						let Some( state ) = mirrored::read( tx , collection.id , doc )? else {
							continue;
						};
						if Self::covers( tx , mirror , side , ( &collection , doc ) , &state )? {
							due.insert( ( side , doc ) , collection.id );
						}
					}
					Ok( () )
				})?;
				looked[ side ].insert( collection.id , newest );
			}
		}
		let waiting = Self::waiting_in( &sides , id )?;
		for ( doc , one ) in &waiting {
			// A doc that waits for a device comes again when that has saved something.
			if one.device.is_none() && one.again <= now {
				due.insert( ( usize::from( one.side ) , *doc ) , one.collection );
			}
		}
		if is_first {
			due.extend(
				waiting
					.iter()
					.map( |( doc , one )| ( ( usize::from( one.side ) , *doc ) , one.collection ) ) ,
			);
		}
		for ( _ , side , collection , doc ) in turned.iter().filter( |one| one.0 == id ) {
			due.insert( ( *side , *doc ) , *collection );
		}
		if due.is_empty()
			&& mirror.behind.is_none()
			&& mirror.in_step.is_some()
			&& looked == mirror.ends.each_ref().map( |end| end.looked.clone() )
		{
			return Ok( () );
		}
		for ( ( side , doc ) , collection ) in due {
			let of = ( side , collection , doc );
			let wait = match caught( || self.step( ( id , mirror ) , &sides , of ) ) {
				Ok( wait ) => wait ,
				Err( error ) => {
					log!( "[error] the mirror {id}: {error:#}" );
					Some( Wait::Problem( error.to_string() ) )
				}
			};
			let waiting = wait.map( |wait| Waiting {
				side: u8::from( side == 1 ) ,
				collection ,
				device: match wait {
					Wait::Device( at ) => Some( u8::from( at == 1 ) ) ,
					Wait::Problem( _ ) => None ,
				} ,
				problem: match wait {
					Wait::Device( _ ) => None ,
					Wait::Problem( problem ) => Some( problem ) ,
				} ,
				again: now + AGAIN ,
			});
			let place = place_of( id , doc );
			sides[ side ].database.update( |tx| match &waiting {
				Some( waiting ) => tx.replace( MIRROR_WAITING , &place , waiting ) ,
				None if tx.get::<Waiting>( MIRROR_WAITING , &place )?.is_some() => {
					tx.delete( MIRROR_WAITING , &place )
				}
				None => Ok( () ) ,
			})?;
		}
		let left = Self::waiting_in( &sides , id )?;
		let is_late = left.iter().any( |( _ , one )| one.device.is_none() );
		self.people.database().update( |tx| {
			let Some( mut mirror ) = tx.get::<Mirror>( MIRRORS , id.as_bytes() )? else {
				return Ok( () );
			};
			for ( end , looked ) in mirror.ends.iter_mut().zip( looked ) {
				end.looked = looked;
			}
			if left.is_empty() {
				mirror.in_step = Some( now );
			}
			if is_late {
				let since = *mirror.behind.get_or_insert( now );
				if now.duration_since( since ) > LATE && !mirror.is_told {
					mirror.is_told = true;
					self.tell_both( tx , &mirror , "told.mirror_behind" )?;
				}
			} else {
				( mirror.behind , mirror.is_told ) = ( None , false );
			}
			tx.put( MIRRORS , id.as_bytes() , &mirror )
		})
	}

	fn tell_both( &self , tx: &WriteTx , mirror: &Mirror , kind: &str ) -> Result<()> {
		let mut told = BTreeSet::new();
		for end in &mirror.ends {
			if let Some( person ) = self.people.who_hears( tx , end.account )?
				&& told.insert( person )
			{
				tell( tx , person , kind , "" , &mirror.name )?;
			}
		}
		Ok( () )
	}

	/// Goes on with every mirror.
	pub( crate ) fn mirror_round( &self , now: Timestamp ) -> Result<()> {
		if self.people.maintenance_now().is_some() {
			return Ok( () );
		}
		// What a device did right before a stop is not noted any more, so the first time looks at all.
		let ( turned , is_first ) =
			( self.docs.turned() , !self.has_looked.swap( true , Ordering::AcqRel ) );
		let mirrors = self.people.database().view( all )?;
		for ( id , mirror ) in &mirrors {
			if mirror.state == State::Paused && !mirror.is_told {
				self.people.database().update( |tx| {
					self.tell_both( tx , mirror , "told.mirror_paused" )?;
					tx.replace(
						MIRRORS ,
						id.as_bytes() ,
						&Mirror { is_told: true , ..mirror.clone() } ,
					)
				})?;
			}
		}
		let going = mirrors.into_iter().filter( |( _ , one )| one.state == State::Going );
		for ( id , mirror ) in going {
			if let Err( error ) = caught( || self.look( id , &mirror , now , &turned , is_first ) ) {
				log!( "[error] the mirror {id}: {error:#}" );
			}
		}
		Ok( () )
	}

	/// Goes on with the mirrors now and then, for as long as this is there.
	///
	/// # Errors
	///
	/// If there can be no thread.
	pub fn mirror_often( self: &Arc<Self> ) -> Result<()> {
		let weak = Arc::downgrade( self );
		std::thread::Builder::new().name( "mirrors".to_owned() ).spawn( move || {
			if let Some( carrying ) = weak.upgrade()
				&& let Err( error ) = caught( || carrying.tidy_mirrors() )
			{
				log!( "[error] mirrors: {error:#}" );
			}
			loop {
				let Some( carrying ) = weak.upgrade() else { return };
				if let Err( error ) = caught( || carrying.mirror_round( Timestamp::now() ) ) {
					log!( "[error] mirrors: {error:#}" );
				}
				drop( carrying );
				std::thread::sleep( EVERY );
			}
		})?;
		Ok( () )
	}
}

impl Half {
	/// Whether the host cannot open this side, so that a device of its account has to go on.
	fn is_for_device( &self ) -> bool {
		match &self.state {
			Some( state ) => state.is_sealed ,
			None => is_closed( &self.instance , self.account , &self.collection ) ,
		}
	}

	fn is_over( &self ) -> bool {
		self.state.as_ref().map_or( self.known.is_some() , |state| state.is_for_good )
	}

	fn has_changed( &self ) -> bool {
		let is_as = |known: &Mirrored| match &self.state {
			// A doc in the trash keeps its files there.
			Some( state ) => {
				known.revision == state.revision
					&& ( state.is_gone || known.files == state.files )
			}
			None => known.revision == 0 ,
		};
		!self.known.as_ref().is_some_and( is_as )
	}
}

/// What the device of a side said of a doc, and did with it.
pub( crate ) struct Told {
	pub doc: Uuid ,
	pub turned: mirrored::Turned ,
	mirror: Uuid ,
	revision: u64 ,
	files: String ,
	was_gone: bool ,
	record: Mirrored ,
}

/// Reads and checks that. Whoever calls it holds the turn, so the other side stays as it is.
pub( crate ) fn read_turn( people: &People , reach: &Reach , input: &Input ) -> Result<Told> {
	let ( id , first ) = ( read_id_of( input , "id" )? , read_id_of( input , "doc" )? );
	let found: Option<Mirror> = people.database().view( |tx| tx.get( MIRRORS , id.as_bytes() ) )?;
	let mirror = found.filter( |one| one.state == State::Going ).ok_or_else( gone )?;
	let side = mirror.ends.iter().position( |end| end.account == reach.account ).ok_or_else( gone )?;
	let is_copy = input.flag( "is_copy" )?;
	let from = if is_copy { 1 - side } else { side };
	let collection = read_id_of( input , "collection" )?;
	let sides = Carrying::sides( people , &mirror )?;
	let halves = Carrying::halves( ( id , &mirror ) , &sides , ( from , collection , first ) )?;
	let Some( ( original , Ok( copy ) ) ) = halves else { return Err( gone().into() ) };
	let whose = next( &original , &copy , !mirror.two_way );
	let ( own , other ) = if is_copy { ( copy , original ) } else { ( original , copy ) };
	let number =
		|name: &str| -> Result<u64> { Ok( input.optional_number( name )?.unwrap_or_default() ) };
	let changed = || Failure::changed( own.state.as_ref().map( |state| state.revision ) );
	// It has seen what both sides have now, or it has to look again.
	let has_seen = number( "seen" )? == other.known.as_ref().map_or( 0 , |known| known.stamp )
		&& number( "revision" )? == own.state.as_ref().map_or( 0 , |state| state.revision )
		&& input.text( "files" )? == own.state.as_ref().map_or( "" , |state| &state.files );
	if !has_seen
		|| whose != if is_copy { Next::Copy } else { Next::Original }
		|| !own.is_for_device()
	{
		return Err( changed().into() );
	}
	let before = own.known.as_ref();
	let last = before.map_or( 0 , |known| known.number );
	let said = number( "number" )?;
	let fits = if is_copy {
		// With its last number it has only the doc so far, and still gets the files.
		Some( said ) == other.known.as_ref().map( |known| known.number ) || said == last
	} else {
		// With its last number, one that comes back from the trash still gets its files.
		said == last && last > 0 || said == last + 1
	};
	if !fits {
		return Err( Failure::bad_input( "number" , "This is not the next turn." ).into() );
	}
	let text = input.text( "own" )?;
	let at = input.text( "at" )?.parse();
	let at = at.map_err( |_| Failure::bad_input( "at" , "at must be a time." ) )?;
	let stays = input.flag( "stays" )?;
	let sent = input.optional_object( "sent" )?.cloned().map( |sent| {
		let sent = Input::from( sent );
		let sent = Sealed {
			text: sent.text( "text" )?.to_owned() ,
			is_sealed: sent.flag( "is_sealed" )? ,
			key_number: sent.optional_number( "key_number" )? ,
			signature: sent.optional_text( "signature" )?.map( str::to_owned ) ,
		};
		if sent.is_sealed != other.is_for_device() {
			return Err( changed().into() );
		}
		if !sent.is_sealed {
			// The host goes on with it, so it has to be able to read it.
			let wrong = |_| Failure::bad_input( "sent" , "This cannot be read." );
			let ( content , _ ) = Content::read( &sent.text ).map_err( wrong )?;
			content
				.files
				.values()
				.try_for_each( |one| Entry::read( one ).map( drop ) )
				.map_err( wrong )?;
		}
		let to = mirror.ends[ 1 - side ].account;
		let statement = Statement::mirror_change( id , first , said , to , sent.text.as_bytes() );
		let signer = people.database().view( |tx| {
			People::signer_of( tx , reach.account , sent.key_number.unwrap_or_default() )
		})?;
		let signature = URL_SAFE_NO_PAD.decode( sent.signature.as_deref().unwrap_or_default() )?;
		if signer.is_none_or( |signer| signer.check( &statement , &signature ).is_err() ) {
			return Err( Failure::bad_signature().into() );
		}
		Ok::<_ , anyhow::Error>( sent )
	});
	let sent = match sent.transpose()? {
		Some( sent ) => Some( sent ) ,
		// It says nothing new.
		None if said == last => before.and_then( |one| one.sent.clone() ) ,
		None => return Err( Failure::bad_input( "sent" , "sent is missing." ).into() ) ,
	};
	let maker = Carrying::maker_of( people , if stays { &own } else { &other } )?;
	let was_gone = own.state.as_ref().is_none_or( |state| state.is_gone );
	let record = Mirrored {
		collection: own.collection.id ,
		other: other.doc ,
		other_collection: other.collection.id ,
		side ,
		is_copy ,
		is_locked: is_copy && !mirror.two_way ,
		number: said ,
		stamp: before.map_or( 0 , |known| known.stamp ) + 1 ,
		revision: 0 ,
		at ,
		files: String::new() ,
		is_gone: stays && before.is_some_and( |known| known.is_gone ) ,
		is_same: input.flag( "is_same" )? ,
		own: text.to_owned() ,
		sent ,
		by: maker.0 ,
		depth: maker.1 ,
		app: maker.2 ,
	};
	Ok( Told {
		doc: own.doc ,
		turned: ( id , from , collection , first ) ,
		mirror: id ,
		revision: own.state.as_ref().map_or( 0 , |state| state.revision ) ,
		files: own.state.map( |state| state.files ).unwrap_or_default() ,
		was_gone ,
		record ,
	})
}

impl Told {
	/// Says in the history who changed it on the other side.
	pub fn sign( &self , origin: &mut Origin ) {
		origin.about.through = Some( self.record.by.clone() );
		origin.depth = self.record.depth;
		origin.app = self.record.app.unwrap_or( origin.app );
	}

	/// Fails if the doc is another one than the device saw.
	pub fn check( &self , tx: &Tx ) -> Result<()> {
		let state = mirrored::read( tx , self.record.collection , self.doc )?;
		let now = state.as_ref().map_or( ( 0 , "" ) , |state| ( state.revision , &state.files ) );
		if now == ( self.revision , &self.files ) {
			return Ok( () );
		}
		Err( Failure::changed( Some( now.0 ) ).into() )
	}

	pub fn save( &self , tx: &WriteTx ) -> Result<()> {
		let missing = || Failure::bad_input( "changes" , "The doc itself is missing." );
		let state = mirrored::read( tx , self.record.collection , self.doc )?.ok_or_else( missing )?;
		let record = Mirrored {
			revision: state.revision ,
			files: state.files ,
			is_gone: state.is_gone && ( self.record.is_gone || !self.was_gone ) ,
			..self.record.clone()
		};
		mirrored::save( tx , self.doc , self.mirror , &record )
	}
}

/// Whose turn it is.
#[ derive( Debug , PartialEq , Eq ) ]
enum Next {
	Nothing ,
	Original ,
	Copy ,
}

fn next( original: &Half , copy: &Half , is_one_way: bool ) -> Next {
	// What is deleted for good on one side stays as it is on the other.
	if original.is_over() || copy.is_over() {
		return Next::Nothing;
	}
	let Some( said ) = &original.known else {
		let is_there = original.state.as_ref().is_some_and( |state| !state.is_gone );
		return if is_there { Next::Original } else { Next::Nothing };
	};
	// What was deleted before it ever got there stays away.
	if copy.state.is_none() && original.state.as_ref().is_none_or( |state| state.is_gone ) {
		return Next::Nothing;
	}
	let Some( followed ) = copy.known.as_ref().filter( |one| one.number == said.number ) else {
		return if original.has_changed() { Next::Original } else { Next::Copy };
	};
	if copy.has_changed() {
		return Next::Copy;
	}
	if original.has_changed() || !is_one_way && !followed.is_same {
		Next::Original
	} else {
		Next::Nothing
	}
}
