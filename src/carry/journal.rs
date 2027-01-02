//! Everything that is on its way from one place to another. Two instances are two databases, so no
//! write covers both. Each move has a record that says how far it is, and goes on after a restart
//! from there. Until the switch the old place is as it was, and after it the new one is whole.

use std::collections::{ BTreeMap , BTreeSet , HashSet };
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{ Arc , Mutex , PoisonError };
use std::time::{ Duration , Instant };
use std::{ fs , io , thread };

use anyhow::{ Context as _ , Result };
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use jiff::Timestamp;
use serde::{ Deserialize , Serialize };

use super::groups::Group;
use super::went::{ Kind , Signature , Text , Went , place_of };
use crate::apps::Apps;
use crate::attached;
use crate::disk::{ Space , Stage as Left };
use crate::docs::carrying::{ Left as DocsLeft , Proofs , Resigned , Route , Shared };
use crate::docs::{ Docs , size_of_copies , size_of_docs };
use crate::encryption::{ Statement , Uuid , hash_text };
use crate::json::Json;
use crate::lists;
use crate::log;
use crate::log::caught;
use crate::owner;
use crate::people::{ Instance , Mover , NewAccount , People , SignedText };
use crate::schedules;
use crate::store::{ CARRIES , OFFERS , Tx , WENT , WriteTx , private_folder };
use crate::wire::{ Call , Failure , Input };

/// From this many changes on, saves wait until the last ones are carried.
const FEW: u64 = 100;
/// For how long they wait at most.
const LONGEST_HOLD: Duration = Duration::from_secs( 5 );
/// How many docs a browser gets and gives at once.
pub( super ) const BATCH: usize = 200;
/// How long after a problem it is tried again.
const AGAIN: Duration = Duration::from_secs( 60 );

#[ derive( Clone , Copy , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
#[ serde( rename_all = "snake_case" ) ]
pub( crate ) enum State {
	/// Another one from or to the same instance comes first.
	InLine ,
	Copying ,
	/// What is left needs a browser.
	Waiting ,
	CatchingUp ,
	/// From here on the new place counts.
	Switched ,
	Clearing ,
}

impl State {
	pub fn name( self ) -> &'static str {
		match self {
			Self::InLine => "in_line" ,
			Self::Copying => "copying" ,
			Self::Waiting => "waiting" ,
			Self::CatchingUp => "catching_up" ,
			Self::Switched => "switched" ,
			Self::Clearing => "clearing" ,
		}
	}

	pub fn is_past_switch( self ) -> bool {
		matches!( self , Self::Switched | Self::Clearing )
	}
}

/// One move.
#[ derive( Clone , Debug , Serialize , Deserialize ) ]
pub( crate ) struct Carry {
	pub by: Uuid ,
	pub at: Timestamp ,
	pub state: State ,
	pub from: Uuid ,
	pub to: Uuid ,
	/// The account that goes, and its name for the list.
	pub account: Uuid ,
	pub name: String ,
	/// The one that has its docs afterwards.
	pub into: Uuid ,
	/// Who that is, if it does not count before the switch.
	pub new: Option<NewAccount> ,
	pub collections: BTreeMap<Uuid , Uuid> ,
	pub went: Vec<Went> ,
	#[ serde( default ) ]
	pub problem: Option<String> ,
	/// Whether docs that no browser carried stay, as those of somebody who left.
	#[ serde( default ) ]
	pub leaves_rest: bool ,
	/// What else there is to know if `account` is no account but a group.
	#[ serde( default , skip_serializing_if = "Option::is_none" ) ]
	pub group: Option<Group> ,
	/// The lists of which the docs go along that whoever moves has shared. Nobody else has them then.
	#[ serde( default , skip_serializing_if = "BTreeSet::is_empty" ) ]
	pub goes: BTreeSet<Uuid> ,
	/// The offer with which whoever moves gets a copy of docs that stay. It has to be taken first.
	#[ serde( default , skip_serializing_if = "Option::is_none" ) ]
	pub copies: Option<Uuid> ,
	/// The accounts for which those that go stand, each with the one that has its docs afterwards.
	#[ serde( default , skip_serializing_if = "BTreeMap::is_empty" ) ]
	pub behind: BTreeMap<Uuid , Uuid> ,
}

/// The accounts that were merged into some that go, each with where that one goes.
pub( super ) fn all_behind(
	from: &Instance ,
	accounts: &BTreeMap<Uuid , Uuid> ,
) -> Result<BTreeMap<Uuid , Uuid>> {
	from.database.view( |tx| {
		let mut found = BTreeMap::new();
		for ( old , new ) in accounts {
			let behind = lists::with_behind( tx , *old )?.into_iter().skip( 1 );
			found.extend( behind.map( |id| ( id , *new ) ) );
		}
		Ok( found )
	})
}

impl Carry {
	/// Whether the owner and whoever moves both signed where the account goes. Without that, nobody
	/// could check what they signed before.
	pub fn is_signed( &self ) -> bool {
		let has = |account: Option<Uuid>| {
			self.went.iter().all( |went| went.signatures.iter().any( |one| one.account == account ) )
		};
		if self.group.is_some() {
			// Who that may be was looked at when it came.
			let is_by = |went: &Went| went.signatures.iter().any( |one| one.account.is_some() );
			return !self.went.is_empty() && has( None ) && self.went.iter().all( is_by );
		}
		!self.went.is_empty() && has( None ) && has( Some( self.account ) )
	}
}

/// Where an account went.
pub( super ) struct Moved {
	pub account: Uuid ,
	pub instance: Uuid ,
	pub collections: BTreeMap<Uuid , Uuid> ,
	/// The new collection, the ID that a doc had, and the one that it has.
	pub renamed: Vec<( Uuid , String , Uuid )> ,
}

/// What somebody who moves shares with others in one collection.
pub( crate ) struct SharedUnder {
	pub list: Uuid ,
	pub collection: String ,
	pub docs: u64 ,
	/// What some of them are called, if the host knows.
	pub names: Vec<String> ,
	/// The name of the group, if it is one. Its docs go only with all of it.
	pub group: Option<String> ,
	/// Who else has them otherwise.
	pub with: Vec<String> ,
}

/// What would go, and what would not.
pub( crate ) struct Preview {
	pub mover: Mover ,
	pub into: Uuid ,
	/// By the collection: its name, how many docs the host carries and how many a browser does.
	pub docs: BTreeMap<Uuid , ( String , DocsLeft )> ,
	/// The names of the collections that are made there.
	pub missing: Vec<String> ,
	/// How many schedules and triggers go along.
	pub schedules: u64 ,
	/// Docs under a list, which stay with the others on it if nobody picks anything else.
	pub shared: Vec<SharedUnder> ,
	pub goes: BTreeSet<Uuid> ,
	pub copies: BTreeSet<Uuid> ,
	/// The texts about where the account was until now.
	pub went: Json ,
	pub hash: String ,
}

/// Moves docs, and goes on with that after a restart.
pub struct Carrying {
	pub( super ) people: Arc<People> ,
	pub( super ) docs: Arc<Docs> ,
	pub( super ) apps: Arc<Apps> ,
	pub( super ) data_dir: PathBuf ,
	space: Space ,
	/// For how long a merge can be taken apart.
	pub( super ) removed: Duration ,
	/// Whether the mirrors were looked at since the start.
	pub( super ) has_looked: AtomicBool ,
	/// The moves that a thread works on.
	busy: Mutex<HashSet<Uuid>> ,
	#[ cfg( test ) ]
	stops_at: Mutex<Option<State>> ,
}

fn all( tx: &Tx ) -> Result<Vec<( Uuid , Carry )>> {
	let found = tx.all::<Carry>( CARRIES )?.into_iter();
	let mut found: Vec<_> = found
		.map( |( place , carry )| Ok( ( Uuid::from_slice( &place )? , carry ) ) )
		.collect::<Result<_>>()?;
	found.sort_by_key( |( id , carry )| ( carry.at , *id ) );
	Ok( found )
}

/// Whether one of these accounts is on its way to another place, or gets what is.
pub( super ) fn is_any_moving( tx: &Tx , accounts: &[ Uuid ] ) -> Result<bool> {
	let is_one =
		|carry: &Carry| accounts.contains( &carry.account ) || accounts.contains( &carry.into );
	Ok( all( tx )?.iter().any( |( _ , carry )| is_one( carry ) ) )
}

/// Saves where something went. The text has to come right after the newest one.
pub( super ) fn save_went( tx: &WriteTx , went: &Went ) -> Result<()> {
	let text = check_follows( tx , went )?;
	tx.put( WENT , &place_of( text.from , text.number ) , went )
}

impl Carrying {
	/// Goes on with everything that a stop has left.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn open(
		people: Arc<People> ,
		docs: Arc<Docs> ,
		apps: Arc<Apps> ,
		data_dir: PathBuf ,
		space: Space ,
		removed: Duration ,
	) -> Result<Arc<Self>> {
		let carrying = Arc::new( Self {
			people ,
			docs ,
			apps ,
			data_dir ,
			space ,
			removed ,
			has_looked: AtomicBool::new( false ) ,
			busy: Mutex::default() ,
			#[ cfg( test ) ]
			stops_at: Mutex::default() ,
		});
		for ( id , carry ) in carrying.people.database().view( all )? {
			if !carry.state.is_past_switch() {
				// Nobody waits for something that is not going on.
				if let Some( from ) = carrying.people.instance( carry.from ) {
					Self::route( id , &carry , &from , &from )?.let_go()?;
				}
			}
		}
		carrying.tidy_merges( Timestamp::now() )?;
		carrying.go_on()?;
		Ok( carrying )
	}

	fn route<'a>(
		id: Uuid ,
		carry: &Carry ,
		from: &'a Instance ,
		to: &'a Instance ,
	) -> Result<Route<'a>> {
		let itself = BTreeSet::from( [ carry.account ] );
		let ( accounts , owners , lists ) = match &carry.group {
			Some( group ) => ( group.members.clone() , BTreeSet::new() , itself ) ,
			None => ( BTreeMap::from( [ ( carry.account , carry.into ) ] ) , itself , carry.goes.clone() ) ,
		};
		let ( mut accounts , mut owners ) = ( accounts , owners );
		if carry.group.is_none() {
			owners.extend( carry.behind.keys() );
		}
		accounts.extend( &carry.behind );
		Ok( Route {
			id ,
			from ,
			to ,
			collections: carry.collections.clone() ,
			accounts ,
			owners ,
			lists ,
			group: Self::group_route( carry , from , to )? ,
			is_hidden: carry.new.is_none() ,
			is_copy: false ,
		})
	}

	pub( super ) fn both( &self , carry: &Carry ) -> Result<( Arc<Instance> , Arc<Instance> )> {
		let find = |id| self.people.instance( id ).context( "an instance of a move is gone" );
		Ok( ( find( carry.from )? , find( carry.to )? ) )
	}

	pub( super ) fn find( &self , id: Uuid ) -> Result<Carry> {
		let found = self.people.database().view( |tx| tx.get( CARRIES , id.as_bytes() ) )?;
		Ok( found.ok_or_else( || Failure::not_found( "There is no such move." ) )? )
	}

	/// The state of every move and whose it is, for the terminal.
	///
	/// # Errors
	///
	/// If the database cannot be read.
	pub fn lines( &self ) -> Result<Vec<String>> {
		let all = self.people.database().view( all )?;
		let lines = all.iter().map( |( _ , one )| format!( "{} {}" , one.state.name() , one.name ) );
		Ok( lines.collect() )
	}

	/// Where an account of a person went, for a browser that has changes for it: the account there,
	/// its collections by the old ones, and the docs that have another ID now.
	pub( super ) fn went( &self , person: Uuid , account: Uuid ) -> Result<Option<Moved>> {
		let found = self.people.database().view( |tx| {
			let Some( to ) = newest_of( tx , account )? else { return Ok( None ) };
			let old = People::instance_of( tx , account )?;
			Ok( old.zip( People::instance_of( tx , to )? ).map( |( old , new )| ( to , old , new ) ) )
		})?;
		let Some( ( to , old , new ) ) = found else { return Ok( None ) };
		if !self.people.has_account( person , &[ to ] )? {
			return Ok( None );
		}
		let ( Some( from ) , Some( into ) ) = ( self.people.instance( old ) , self.people.instance( new ) )
		else {
			return Ok( None );
		};
		let pairs = from
			.collections
			.all()
			.into_iter()
			.filter_map( |one| Some( ( one.id , into.collections.find( &one.name )?.id ) ) );
		let collections: BTreeMap<_ , _> = pairs.collect();
		let renamed = self.docs.renamed( &into , account )?;
		Ok( Some( Moved { account: to , instance: new , collections , renamed } ) )
	}

	/// Who moves, for the activity log. A small one can be over already.
	pub( super ) fn name_of( &self , id: Uuid ) -> Result<String> {
		let found = self.people.database().view( |tx| tx.get::<Carry>( CARRIES , id.as_bytes() ) )?;
		Ok( found.map( |carry| carry.name ).unwrap_or_default() )
	}

	/// Changes the record, if it is still there.
	fn note( &self , id: Uuid , change: impl FnOnce( &mut Carry ) ) -> Result<()> {
		self.people.database().update( |tx| {
			let Some( mut carry ) = tx.get::<Carry>( CARRIES , id.as_bytes() )? else {
				return Ok( () );
			};
			change( &mut carry );
			tx.replace( CARRIES , id.as_bytes() , &carry )
		})
	}

	/// Says what a move would do. `into` is the UUID that a new account gets.
	pub( crate ) fn preview( &self , call: &Call , input: &Input ) -> Result<Preview> {
		let mover = self.people.database().view( |tx| self.people.read_mover( tx , call , input ) )?;
		let into = match mover.there {
			Some( there ) => there ,
			None => match input.optional_text( "into" )? {
				Some( _ ) => owner::read_id_of( input , "into" )? ,
				None => Uuid::random() ,
			} ,
		};
		let find = |id| self.people.instance( id ).context( "an instance is gone" );
		let ( from , to ) = ( find( mover.from )? , find( mover.to )? );
		let ( goes , copies ) = Self::read_picks( input )?;
		let ( mut docs , mut missing , mut shared ) = ( BTreeMap::new() , Vec::new() , BTreeMap::new() );
		let own = from.database.view( |tx| lists::with_behind( tx , mover.account ) )?;
		for collection in from.collections.all() {
			if collection.keep.is_throwaway {
				continue;
			}
			let mut left = DocsLeft::default();
			self.docs.count_own( &from , &collection , &own , &goes , &mut left , &mut shared )?;
			if left == DocsLeft::default() {
				continue;
			}
			match to.collections.find( &collection.name ) {
				None => missing.push( collection.name.clone() ) ,
				Some( there ) if there.is_written() => {
					return Err( Failure::only_lambdas( &there.name ).into() );
				}
				Some( _ ) => {}
			}
			docs.insert( collection.id , ( collection.name.clone() , left ) );
		}
		let shared = self.describe_shared( &from , mover.account , shared )?;
		let can_go = |id: &Uuid| shared.iter().any( |one| one.list == *id && one.group.is_none() );
		let is_there = |id: &Uuid| shared.iter().any( |one| one.list == *id );
		if !goes.iter().all( can_go ) || !copies.iter().all( is_there ) {
			return Err( Failure::other_outcome().into() );
		}
		let schedules = from.database.view( |tx| {
			// Those that are missing are made first.
			let mut collections: BTreeMap<_ , _> = docs.keys().map( |id| ( *id , *id ) ).collect();
			collections.extend( Self::collections_there( &from , &to ) );
			schedules::count_moving( tx , mover.account , &self.apps_in( mover.to ) , &collections )
		})?;
		// What is counted can change until it starts, and that is carried too. Who goes where, and
		// what becomes of it, cannot.
		let names: Vec<_> = docs.values().map( |( name , _ )| name ).collect();
		let said = format!(
			"{}\n{}\n{}\n{}\n{}\n{names:?}\n{missing:?}\n{}\n{goes:?}\n{copies:?}" ,
			mover.account ,
			mover.from ,
			mover.to ,
			into ,
			mover.role ,
			!shared.is_empty() ,
		);
		let went = self.people.database().view( |tx| super::merge::texts_of( tx , mover.account ) )?;
		Ok( Preview {
			went ,
			mover ,
			into ,
			docs ,
			missing ,
			schedules ,
			shared ,
			goes ,
			copies ,
			hash: hash_text( &said ) ,
		})
	}

	/// What the owner picked for docs that others use too: the lists of which the docs go along, and
	/// those of which they stay, but whoever moves gets a copy.
	fn read_picks( input: &Input ) -> Result<( BTreeSet<Uuid> , BTreeSet<Uuid> )> {
		let ( mut goes , mut copies ) = ( BTreeSet::new() , BTreeSet::new() );
		if input.value( "picks" ).is_none() {
			return Ok( ( goes , copies ) );
		}
		for one in input.objects( "picks" )? {
			let list = owner::read_id_of( &one , "list" )?;
			match one.text( "what" )? {
				"stay" => {}
				"go" => drop( goes.insert( list ) ) ,
				"copy" => drop( copies.insert( list ) ) ,
				_ => {
					return Err(
						Failure::bad_input( "what" , "what must be stay, go or copy." ).into()
					);
				}
			}
		}
		Ok( ( goes , copies ) )
	}

	fn apps_in( &self , instance: Uuid ) -> BTreeSet<Uuid> {
		self.apps.in_instance( instance ).into_iter().map( |( id , .. )| id ).collect()
	}

	/// The collections of one place that are in the other one too, by their names.
	fn collections_there( from: &Instance , to: &Instance ) -> BTreeMap<Uuid , Uuid> {
		let all = from.collections.all().into_iter();
		all.filter_map( |one| Some( ( one.id , to.collections.find( &one.name )?.id ) ) ).collect()
	}

	/// Says with whom somebody shares docs, by list and collection.
	fn describe_shared(
		&self ,
		from: &Instance ,
		account: Uuid ,
		shared: BTreeMap<( Uuid , Uuid ) , Shared> ,
	) -> Result<Vec<SharedUnder>> {
		let names: BTreeMap<_ , _> = self
			.people
			.others_in( from.id , true )?
			.into_iter()
			.map( |one| ( one.id , one.name ) )
			.collect();
		let mut found = Vec::new();
		for ( ( list , collection ) , Shared { docs , names: called } ) in shared {
			let known = from.database.view( |tx| {
				let Some( ( head , text ) ) = lists::find( tx , list )? else { return Ok( None ) };
				Ok( Some( ( head.name , text.kind , lists::accounts_in( tx , list )? ) ) )
			})?;
			let Some( ( name , kind , accounts ) ) = known else { continue };
			let Some( collection ) = from.collections.by_id( collection ) else { continue };
			let others = accounts.iter().filter( |id| **id != account );
			found.push( SharedUnder {
				list ,
				collection: collection.name.clone() ,
				docs ,
				names: called ,
				group: ( kind == lists::text::Kind::Group ).then( || name.unwrap_or_default() ) ,
				with: others.filter_map( |id| names.get( id ).cloned() ).collect() ,
			});
		}
		Ok( found )
	}

	/// Begins what a preview said.
	pub( crate ) fn start( self: &Arc<Self> , call: &Call , input: &Input ) -> Result<( Uuid , String )> {
		let account = owner::read_id_of( input , "account" )?;
		let is_moving = |tx: &Tx| {
			Ok( all( tx )?.iter().any( |( _ , one )| [ one.account , one.into ].contains( &account ) ) )
		};
		// What a preview says is different once it has begun.
		if self.people.database().view( is_moving )? {
			return Err( Failure::is_moving().into() );
		}
		let preview = self.preview( call , input )?;
		if input.text( "preview" )? != preview.hash {
			return Err( Failure::other_outcome().into() );
		}
		let Preview { mover , into , docs , goes , copies , .. } = preview;
		let ( from , to ) = self.two( mover.from , mover.to )?;
		// Files have a second name only, but docs and old copies are there twice for a while.
		let size = from.database.view( |tx| {
			let ( there , gone ) = size_of_docs( tx , mover.account )?;
			Ok( there + gone + size_of_copies( tx , mover.account )? )
		})?;
		if size > self.space.left_in( Left::Low )? {
			return Err( Failure::out_of_space().into() );
		}
		let went = self.read_went( input , Kind::Account , mover.account , into )?;
		let collections = Self::collections_for( &from , &to , docs )?;
		let behind = all_behind( &from , &BTreeMap::from( [ ( mover.account , into ) ] ) )?;
		let id = Uuid::random();
		let by = call.signed_in()?.person;
		let offer = ( !copies.is_empty() ).then( Uuid::random );
		self.people.database().update( |tx| {
			let is_same = |one: &Carry| one.account == mover.account || one.into == into;
			if all( tx )?.iter().any( |( _ , one )| is_same( one ) ) {
				return Err( Failure::is_moving().into() );
			}
			// It can have ended, or begun to, since the preview.
			self.people.read_mover( tx , call , input )?;
			let mut new = mover.there.is_none().then( || NewAccount::of( &mover , into ) );
			if let ( Some( new ) , Some( keys ) ) = ( &mut new , input.optional_object( "keys" )? ) {
				People::take_keys( tx , new , &Input::from( keys.clone() ) )?;
			}
			if let Some( offer ) = offer {
				super::offers::offer_own(
					tx ,
					( offer , by ) ,
					( mover.account , mover.from ) ,
					&copies ,
				)?;
			}
			tx.put(
				CARRIES ,
				id.as_bytes() ,
				&Carry {
					by ,
					at: Timestamp::now() ,
					state: State::InLine ,
					from: mover.from ,
					to: mover.to ,
					account: mover.account ,
					name: mover.name.clone() ,
					into ,
					new ,
					collections: collections.clone() ,
					went: went.clone() ,
					problem: None ,
					leaves_rest: false ,
					group: None ,
					goes: goes.clone() ,
					copies: offer ,
					behind: behind.clone() ,
				} ,
			)
		})?;
		self.go_on()?;
		Ok( ( id , mover.name ) )
	}

	fn two( &self , from: Uuid , to: Uuid ) -> Result<( Arc<Instance> , Arc<Instance> )> {
		let find = |id| self.people.instance( id ).context( "an instance is gone" );
		Ok( ( find( from )? , find( to )? ) )
	}

	/// The collections that docs go to. Those that are missing are made.
	fn collections_for(
		from: &Instance ,
		to: &Instance ,
		docs: BTreeMap<Uuid , ( String , DocsLeft )> ,
	) -> Result<BTreeMap<Uuid , Uuid>> {
		let mut collections = BTreeMap::new();
		for ( id , ( name , _ ) ) in docs {
			let there = match to.collections.find( &name ) {
				Some( there ) => there.id ,
				None => {
					let own = from.collections.by_id( id ).context( "a collection is gone" )?;
					to.collections
						.add( &from.collections.text_for_others( &own )? , &to.database )?
						.id
				}
			};
			collections.insert( id , there );
		}
		Ok( collections )
	}

	/// Begins to move a group as a preview said. Its members get their accounts there at once.
	pub( crate ) fn start_group(
		self: &Arc<Self> ,
		call: &Call ,
		input: &Input ,
	) -> Result<( Uuid , String )> {
		let preview = self.preview_group( call , input )?;
		if input.text( "preview" )? != preview.hash {
			return Err( Failure::other_outcome().into() );
		}
		let ( from , to ) = self.two( preview.from , preview.to )?;
		let size = self.docs.size_under( &from , preview.group )?;
		if size > self.space.left_in( Left::Low )? {
			return Err( Failure::out_of_space().into() );
		}
		let went = self.read_went( input , Kind::List , preview.group , preview.into )?;
		let collections = Self::collections_for( &from , &to , preview.docs )?;
		let ( id , by ) = ( Uuid::random() , call.signed_in()?.person );
		self.people.database().update( |tx| {
			if all( tx )?.iter().any( |( _ , one )| one.account == preview.group ) {
				return Err( Failure::is_moving().into() );
			}
			let members = self.people.put_in_place( tx , call , &to , &preview.members )?;
			let behind = all_behind( &from , &members )?;
			tx.put(
				CARRIES ,
				id.as_bytes() ,
				&Carry {
					by ,
					at: Timestamp::now() ,
					state: State::InLine ,
					from: preview.from ,
					to: preview.to ,
					account: preview.group ,
					name: preview.name.clone() ,
					into: preview.into ,
					new: None ,
					collections: collections.clone() ,
					went: went.clone() ,
					problem: None ,
					leaves_rest: false ,
					group: Some( Group { members , ready: None } ) ,
					goes: BTreeSet::new() ,
					copies: None ,
					behind ,
				} ,
			)
		})?;
		self.people.follow_pick()?;
		self.go_on()?;
		Ok( ( id , preview.name ) )
	}

	/// Reads and checks the signed texts that a browser sends along, about what goes.
	pub( super ) fn read_went(
		&self ,
		input: &Input ,
		kind: Kind ,
		from: Uuid ,
		to: Uuid ,
	) -> Result<Vec<Went>> {
		let Some( sent ) = input.optional_list( "went" )? else { return Ok( Vec::new() ) };
		let mut all = Vec::new();
		for one in sent {
			let Json::Object( one ) = one else {
				return Err( Failure::bad_input( "went" , "Each one is an object." ).into() );
			};
			let one = Input::from( one.clone() );
			let wrong = |_| Failure::bad_input( "went" , "This is not such a text." );
			let text: Text = serde_json::from_str( one.text( "text" )? ).map_err( wrong )?;
			let leads = ( text.from , text.to );
			if text.kind != kind || leads != ( from , to ) && leads != ( to , to ) {
				return Err( Failure::bad_input( "went" , "It is about something else." ).into() );
			}
			let mut signatures = Vec::new();
			for by in one.list( "signatures" )? {
				let Json::Object( by ) = by else { return Err( Failure::bad_signature().into() ) };
				let by = Input::from( by.clone() );
				let account =
					by.optional_text( "account" )?.map( |_| owner::read_id_of( &by , "account" ) );
				signatures.push( Signature {
					account: account.transpose()? ,
					key_number: by.optional_number( "key_number" )?.unwrap_or( 1 ) ,
					signature: by.text( "signature" )?.to_owned() ,
				});
			}
			all.push( Went { text: one.text( "text" )?.to_owned() , signatures } );
		}
		self.people.database().view( |tx| all.iter().try_for_each( |went| check_went( tx , went ) ) )?;
		Ok( all )
	}

	/// Gives up one that is before its switch. The old place has everything.
	pub( crate ) fn stop( self: &Arc<Self> , id: Uuid ) -> Result<()> {
		let taken = self.claim( id , Duration::from_secs( 10 ) )?;
		let carry = self.find( id )?;
		if carry.state.is_past_switch() {
			return Err( Failure::not_possible( "It is in the new place already." ).into() );
		}
		let ( from , to ) = self.both( &carry )?;
		let route = Self::route( id , &carry , &from , &to )?;
		route.let_go()?;
		self.docs.give_up( &route )?;
		if carry.group.is_some() {
			to.database.update( |tx| lists::end_group( tx , carry.into , Timestamp::now() ) )?;
		}
		self.people.database().update( |tx| {
			if let Some( new ) = &carry.new {
				People::drop_keys( tx , new )?;
			}
			if let Some( offer ) = carry.copies {
				tx.delete( OFFERS , offer.as_bytes() )?;
			}
			tx.delete( CARRIES , id.as_bytes() )
		})?;
		drop( taken );
		self.go_on()
	}

	/// Has one go on without the docs that still wait for a browser.
	pub( super ) fn leave_rest( self: &Arc<Self> , id: Uuid ) -> Result<()> {
		let taken = self.claim( id , Duration::from_secs( 10 ) )?;
		if self.find( id )?.state.is_past_switch() {
			return Err( Failure::other_outcome().into() );
		}
		self.note( id , |carry| carry.leaves_rest = true )?;
		if let Some( offer ) = self.find( id )?.copies {
			self.people.database().update( |tx| tx.delete( OFFERS , offer.as_bytes() ) )?;
		}
		drop( taken );
		self.go_on()
	}

	/// Whether whoever moves still has to get a copy of something that stays.
	pub( super ) fn awaits_copies( &self , carry: &Carry ) -> Result<bool> {
		let Some( offer ) = carry.copies else { return Ok( false ) };
		self.people
			.database()
			.view( |tx| Ok( !tx.places( OFFERS , offer.as_bytes() , None , 1 )?.is_empty() ) )
	}

	/// The collections with docs that go along and have no new place yet, because there was none in them
	/// when the move began.
	fn grown( carry: &Carry , from: &Instance , to: &Instance ) -> Result<BTreeSet<Uuid>> {
		let others = from.collections.all().into_iter();
		let others = others
			.filter( |one| !one.keep.is_throwaway && !carry.collections.contains_key( &one.id ) );
		let others = others.map( |one| ( one.id , one.id ) ).collect();
		let other = Carry { collections: others , ..carry.clone() };
		Self::route( Uuid::random() , &other , from , to )?.used()
	}

	/// Gives them one.
	fn add_grown(
		&self ,
		id: Uuid ,
		carry: &mut Carry ,
		from: &Instance ,
		to: &Instance ,
	) -> Result<()> {
		let mut docs = BTreeMap::new();
		for one in Self::grown( carry , from , to )? {
			let Some( found ) = from.collections.by_id( one ) else { continue };
			docs.insert( one , ( found.name.clone() , DocsLeft::default() ) );
		}
		if docs.is_empty() {
			return Ok( () );
		}
		carry.collections.extend( Self::collections_for( from , to , docs )? );
		let all = carry.collections.clone();
		self.note( id , |carry| carry.collections = all )
	}

	/// All of them, the first one first, each with what is left, and whether it cannot go on without
	/// the signature of whoever moves.
	pub( crate ) fn list( &self ) -> Result<Vec<( Uuid , Carry , DocsLeft , bool )>> {
		let found = self.people.database().view( all )?.into_iter();
		found.map( |( id , carry )| {
			let ( left , needs_signature ) = if carry.state.is_past_switch() {
				( DocsLeft::default() , false )
			} else {
				let ( from , to ) = self.both( &carry )?;
				let route = Self::route( id , &carry , &from , &to )?;
				let needs = match &carry.group {
					Some( _ ) => !carry.is_signed() || route.group.is_none() ,
					None => !carry.is_signed() && route.has_signed()? ,
				};
				( route.count_left()? , needs )
			};
			Ok( ( id , carry , left , needs_signature ) )
		})
		.collect()
	}

	/// Docs that wait for a browser, as their collection and UUID.
	/// `without` are those that the browser cannot carry.
	pub( crate ) fn due(
		&self ,
		id: Uuid ,
		without: &HashSet<Uuid> ,
	) -> Result<( Carry , Vec<( Uuid , Uuid )> )> {
		let carry = self.find( id )?;
		if carry.state.is_past_switch() {
			return Ok( ( carry , Vec::new() ) );
		}
		let ( from , to ) = self.both( &carry )?;
		let route = Self::route( id , &carry , &from , &to )?;
		if carry.group.is_some() && route.group.is_none() {
			return Ok( ( carry , Vec::new() ) );
		}
		let mut due = route.left( true , BATCH + without.len() )?;
		due.retain( |( _ , doc )| !without.contains( doc ) );
		due.truncate( BATCH );
		Ok( ( carry , due ) )
	}

	/// Takes what the browser of whoever moves adds: the keys of their new account, and their
	/// signature under where the old one went.
	pub( crate ) fn sign( self: &Arc<Self> , id: Uuid , person: Uuid , input: &Input ) -> Result<()> {
		let taken = self.claim( id , Duration::from_secs( 10 ) )?;
		let carry = self.find( id )?;
		let kind = if carry.group.is_some() { Kind::List } else { Kind::Account };
		let went = self.read_went( input , kind , carry.account , carry.into )?;
		let manager = self.manager_of( &carry , person )?;
		let signs =
			|by: &Signature| by.account.is_none() || by.account == manager.map( |( old , _ )| old );
		if carry.group.is_some() && !went.iter().flat_map( |one| &one.signatures ).all( signs ) {
			return Err( Failure::bad_signature().into() );
		}
		let made = input.optional_object( "group" )?;
		let made = made.map( |one| self.read_ready( &carry , person , &Input::from( one.clone() ) ) );
		let made = made.transpose()?;
		self.people.database().update( |tx| {
			let mut carry: Carry =
				tx.get( CARRIES , id.as_bytes() )?.ok_or_else( Failure::other_outcome )?;
			if carry.state.is_past_switch() {
				return Err( Failure::other_outcome().into() );
			}
			if let ( Some( group ) , Some( made ) ) = ( &mut carry.group , made ) {
				group.ready = Some( made );
			}
			for one in went {
				let same = carry.went.iter_mut().find( |own| own.text == one.text );
				let Some( own ) = same else { return Err( Failure::other_outcome().into() ) };
				for by in one.signatures {
					own.signatures.retain( |there| there.account != by.account );
					own.signatures.push( by );
				}
			}
			if let ( Some( new ) , Some( keys ) ) = ( &mut carry.new , input.optional_object( "keys" )? ) {
				People::take_keys( tx , new , &Input::from( keys.clone() ) )?;
			}
			tx.replace( CARRIES , id.as_bytes() , &carry )
		})?;
		drop( taken );
		self.go_on()
	}

	/// One of those, as the browser checks it, and its size.
	pub( crate ) fn show_due(
		&self ,
		carry: &Carry ,
		doc: ( Uuid , Uuid ) ,
		proofs: &mut Proofs ,
	) -> Result<Option<( Json , usize )>> {
		let viewer = carry.group.is_none().then_some( carry.account );
		self.docs.show_due( &self.both( carry )?.0 , doc , viewer , proofs )
	}

	pub( crate ) fn show_proofs(
		&self ,
		carry: &Carry ,
		proofs: &Proofs ,
	) -> Result<Vec<( &'static str , Json )>> {
		self.docs.show_proofs( &self.both( carry )?.0 , proofs )
	}

	/// The ID that a doc gets in the new place.
	pub( crate ) fn id_there(
		&self ,
		id: Uuid ,
		carry: &Carry ,
		doc: ( Uuid , Uuid ) ,
	) -> Result<Option<String>> {
		let ( from , to ) = self.both( carry )?;
		self.docs.id_there( &Self::route( id , carry , &from , &to )? , doc )
	}

	/// Takes docs that a browser signed for the new place.
	pub( crate ) fn put( self: &Arc<Self> , id: Uuid , signed: &[ Resigned ] ) -> Result<()> {
		let taken = self.claim( id , Duration::from_secs( 10 ) )?;
		let carry = self.find( id )?;
		if carry.state.is_past_switch() {
			return Err( Failure::other_outcome().into() );
		}
		let ( from , to ) = self.both( &carry )?;
		let route = Self::route( id , &carry , &from , &to )?;
		for some in signed.chunk_by( |one , other| {
			( one.account , one.key_number ) == ( other.account , other.key_number )
		}) {
			let ( account , number ) = ( some[ 0 ].account , some[ 0 ].key_number );
			let expected = match &carry.group {
				Some( _ ) => route.group.as_ref().map( |group| group.heir ) ,
				None => Some( carry.into ) ,
			};
			if expected.is_some_and( |expected| account != expected ) {
				return Err( Failure::bad_signature().into() );
			}
			let signer =
				self.people.database().view( |tx| People::signer_of( tx , account , number ) )?;
			let signer = signer.ok_or_else( Failure::bad_signature )?;
			self.docs.carry_signed( &route , some , &signer , &self.linker( &carry )? )?;
		}
		drop( taken );
		self.go_on()
	}

	/// Gives the bytes of a file a second name in the new place.
	fn linker( &self , carry: &Carry ) -> Result<impl Fn( Uuid ) -> Result<()> + use<>> {
		let folder = |id| attached::folder_of( &self.data_dir , id );
		let ( from , to ) = ( folder( carry.from ) , folder( carry.to ) );
		private_folder( &to )?;
		Ok( move |file: Uuid| {
			let ( from , to ) = ( from.join( file.to_string() ) , to.join( file.to_string() ) );
			match fs::hard_link( &from , &to ) {
				// One without a record is left of a start that did not end.
				Err( error ) if error.kind() == io::ErrorKind::AlreadyExists => {
					fs::remove_file( &to )?;
					Ok( fs::hard_link( &from , &to )? )
				}
				linked => linked.with_context( || from.display().to_string() ) ,
			}
		})
	}

	/// Waits until nobody else works on one, and keeps others from it.
	fn claim( self: &Arc<Self> , id: Uuid , wait: Duration ) -> Result<Taken> {
		let until = Instant::now() + wait;
		loop {
			if let Some( taken ) = self.try_claim( id ) {
				return Ok( taken );
			}
			if Instant::now() >= until {
				return Err( Failure::moving().into() );
			}
			thread::sleep( Duration::from_millis( 20 ) );
		}
	}

	fn try_claim( self: &Arc<Self> , id: Uuid ) -> Option<Taken> {
		let mut busy = self.busy.lock().unwrap_or_else( PoisonError::into_inner );
		busy.insert( id ).then( || Taken { carrying: Arc::clone( self ) , id } )
	}

	/// Works on everything that can go on, each on a thread of its own. Of those with the same
	/// instance, only the first does.
	pub( crate ) fn go_on( self: &Arc<Self> ) -> Result<()> {
		let mut instances = HashSet::new();
		for ( id , carry ) in self.people.database().view( all )? {
			let is_first = !instances.contains( &carry.from ) && !instances.contains( &carry.to );
			instances.extend( [ carry.from , carry.to ] );
			if !is_first {
				continue;
			}
			let Some( taken ) = self.try_claim( id ) else { continue };
			thread::Builder::new().name( "carrying".to_owned() ).spawn( move || {
				let carrying = Arc::clone( &taken.carrying );
				let done = caught( || carrying.work( id ) );
				drop( taken );
				match done {
					Ok( true ) => {
						if let Err( error ) = carrying.go_on() {
							log!( "[error] the next move: {error:#}" );
						}
					}
					Ok( false ) => {}
					Err( error ) => carrying.tell( id , &error ) ,
				}
			})?;
		}
		Ok( () )
	}

	/// Notes what went wrong, and tries again after a while.
	fn tell( self: &Arc<Self> , id: Uuid , error: &anyhow::Error ) {
		log!( "[error] a move: {error:#}" );
		let problem = error.to_string();
		if let Err( error ) = self.note( id , |carry| carry.problem = Some( problem ) ) {
			log!( "[error] a move: {error:#}" );
		}
		let weak = Arc::downgrade( self );
		let again = move || {
			thread::sleep( AGAIN );
			let Some( carrying ) = weak.upgrade() else { return };
			if let Err( error ) = carrying.go_on() {
				log!( "[error] a move: {error:#}" );
			}
		};
		if let Err( error ) = thread::Builder::new().name( "carrying".to_owned() ).spawn( again ) {
			log!( "[error] a move: {error:#}" );
		}
	}

	/// Has every move stop right after it reached a state, as if the host was killed there.
	#[ cfg( test ) ]
	pub( crate ) fn stop_at( &self , state: Option<State> ) {
		*self.stops_at.lock().unwrap_or_else( PoisonError::into_inner ) = state;
	}

	/// Notes how far a move is.
	fn reach( &self , id: Uuid , state: State ) -> Result<()> {
		self.note( id , |carry| ( carry.state , carry.problem ) = ( state , None ) )?;
		#[ cfg( test ) ]
		if *self.stops_at.lock().unwrap_or_else( PoisonError::into_inner ) == Some( state ) {
			anyhow::bail!( "stopped for a test" );
		}
		Ok( () )
	}

	/// Goes as far as it can, and says whether the move is over. If not, a browser is next.
	fn work( &self , id: Uuid ) -> Result<bool> {
		let Some( mut carry ) =
			self.people.database().view( |tx| tx.get::<Carry>( CARRIES , id.as_bytes() ) )?
		else {
			return Ok( false );
		};
		// What went wrong before is over, or comes again.
		self.note( id , |carry| carry.problem = None )?;
		let ( from , to ) = self.both( &carry )?;
		let mut route = Self::route( id , &carry , &from , &to )?;
		if !carry.state.is_past_switch() {
			self.reach( id , State::Copying )?;
			let link = self.linker( &carry )?;
			loop {
				self.add_grown( id , &mut carry , &from , &to )?;
				// The group can have changed since.
				route = Self::route( id , &carry , &from , &to )?;
				if carry.group.is_some() && ( route.group.is_none() || !carry.is_signed() ) {
					self.note( id , |carry| carry.state = State::Waiting )?;
					return Ok( false );
				}
				self.docs.carry( &route , &link )?;
				let left = route.count_left()?;
				if left.browser > 0 && !carry.leaves_rest
					|| self.awaits_copies( &carry )?
					|| !carry.is_signed() && route.has_signed()?
				{
					self.note( id , |carry| carry.state = State::Waiting )?;
					return Ok( false );
				}
				if left.host < FEW {
					self.reach( id , State::CatchingUp )?;
					if self.switch( id , &carry , &route , &link )? {
						break;
					}
				}
			}
			carry.state = State::Switched;
			self.reach( id , State::Switched )?;
		}
		route.count()?;
		if carry.group.is_some() {
			self.reach( id , State::Clearing )?;
			self.docs.clear( &route )?;
			// Single docs that were shared with the group stay, and then it does too.
			from.database.update( |tx| lists::end_unused( tx , carry.account , Timestamp::now() ) )?;
		} else {
			schedules::move_all(
				( &from.database , &to.database ) ,
				( carry.account , carry.into ) ,
				&self.apps_in( carry.to ) ,
				&Self::collections_there( &from , &to ) ,
			)?;
			self.people.end_account( carry.account )?;
			// The links of the old place do not cover them any more, and those of the new one do.
			self.people.settle_links()?;
			self.reach( id , State::Clearing )?;
			self.docs.clear( &route )?;
			for account in std::iter::once( &carry.account ).chain( carry.behind.keys() ) {
				self.docs.pass_on_shared( &from , *account )?;
			}
		}
		route.let_go()?;
		self.people.database().update( |tx| tx.delete( CARRIES , id.as_bytes() ) )?;
		Ok( true )
	}

	/// Has saves wait, carries the last changes, and has the new place count with one write. It
	/// says no if that took too long, or if a browser is needed after all.
	fn switch(
		&self ,
		id: Uuid ,
		carry: &Carry ,
		route: &Route<'_> ,
		link: &dyn Fn( Uuid ) -> Result<()> ,
	) -> Result<bool> {
		let begun = Instant::now();
		route.hold()?;
		let done = ( || {
			self.docs.carry( route , link )?;
			let left = route.count_left()?;
			if carry.group.is_some() {
				// Somebody can have come or gone until the saves waited.
				let now = Self::group_route( carry , route.from , route.to )?;
				let is_same = now
					.zip( route.group.as_ref() )
					.is_some_and( |( now , was )| now.under == was.under );
				if !is_same {
					return Ok( false );
				}
			}
			if left.host > 0
				|| !Self::grown( carry , route.from , route.to )?.is_empty()
				|| left.browser > 0 && !carry.leaves_rest
				|| begun.elapsed() > LONGEST_HOLD
				|| !carry.is_signed() && route.has_signed()?
			{
				return Ok( false );
			}
			self.docs.carry_once( route )?;
			let limited = match &carry.group {
				Some( _ ) => self.apps_of( carry.to , ( carry.from , carry.account ) )? ,
				None => Vec::new() ,
			};
			let limited: Vec<_> = limited.into_iter().map( |( id , _ )| id ).collect();
			self.people.database().update( |tx| {
				let now = Timestamp::now();
				if carry.group.is_some() {
					let ( old , new ) = ( ( carry.from , carry.account ) , ( carry.to , carry.into ) );
					People::limit_to_group( tx , old , new , &limited )?;
				} else {
					self.people.switch_account(
						tx ,
						carry.account ,
						carry.new.as_ref() ,
						( carry.to , carry.by , now ) ,
					)?;
				}
				carry.went.iter().try_for_each( |went| save_went( tx , went ) )?;
				tx.replace(
					CARRIES ,
					id.as_bytes() ,
					&Carry { state: State::Switched , ..carry.clone() } ,
				)
			})?;
			Ok( true )
		})();
		if !matches!( done , Ok( true ) ) {
			route.let_go()?;
		}
		done
	}
}

/// Checks the signatures of a text before anything begins: the owner's, and that of each account.
pub( super ) fn check_went( tx: &Tx , went: &Went ) -> Result<()> {
	let statement = Statement::merged_into( &went.text );
	if went.signatures.is_empty() {
		return Err( Failure::bad_signature().into() );
	}
	for one in &went.signatures {
		let is_right = match one.account {
			None => owner::is_by_owner( tx , &statement , &one.signature )? ,
			Some( account ) => {
				let raw = URL_SAFE_NO_PAD
					.decode( &one.signature )
					.map_err( |_| Failure::bad_signature() )?;
				let signer = People::signer_of( tx , account , one.key_number )?;
				signer.is_some_and( |key| key.check( &statement , &raw ).is_ok() )
			}
		};
		if !is_right {
			return Err( Failure::bad_signature().into() );
		}
	}
	check_follows( tx , went ).map( drop )
}

/// Checks that a text comes right after the newest one of the same UUID.
fn check_follows( tx: &Tx , went: &Went ) -> Result<Text> {
	let text: Text = serde_json::from_str( &went.text )?;
	let before = tx.list_back::<Went>( WENT , text.from.as_bytes() , None , 1 )?.pop();
	let before = before.map( |( _ , went )| went.text );
	let read: Option<Text> = before.as_deref().map( serde_json::from_str ).transpose()?;
	if text.follows( read.as_ref().zip( before.as_deref() ) ) {
		return Ok( text );
	}
	Err( Failure::other_outcome().into() )
}

/// Keeps others from a move for as long as it is there.
struct Taken {
	carrying: Arc<Carrying> ,
	id: Uuid ,
}

impl Drop for Taken {
	fn drop( &mut self ) {
		self.carrying.busy.lock().unwrap_or_else( PoisonError::into_inner ).remove( &self.id );
	}
}

/// The account that one leads to now, if it went anywhere.
pub( crate ) fn newest_of( tx: &Tx , account: Uuid ) -> Result<Option<Uuid>> {
	let mut at = account;
	// A chain of chains has an end, but a text that leads back could be in it.
	for _ in 0..100 {
		let newest = tx.list_back::<Went>( WENT , at.as_bytes() , None , 1 )?.pop();
		let Some( ( _ , newest ) ) = newest else { break };
		let text: Text = serde_json::from_str( &newest.text )?;
		if text.to == at {
			break;
		}
		at = text.to;
	}
	Ok( ( at != account ).then_some( at ) )
}

/// Takes newer keys of an account that somebody gets once their move is done. It says whether there
/// is such a move.
pub( crate ) fn renew_keys(
	tx: &WriteTx ,
	( account , person ): ( Uuid , Uuid ) ,
	number: u64 ,
	public: &SignedText ,
) -> Result<bool> {
	for ( id , mut carry ) in all( tx )? {
		let new = carry.new.as_mut().filter( |new| ( new.id , new.person ) == ( account , person ) );
		if let Some( new ) = new {
			new.renew( number , public.clone() );
			tx.replace( CARRIES , id.as_bytes() , &carry )?;
			return Ok( true );
		}
	}
	Ok( false )
}

/// Who gets an account once their move is done.
pub( crate ) fn whose_new( tx: &Tx , account: Uuid ) -> Result<Option<Uuid>> {
	let found = all( tx )?.into_iter().filter_map( |( _ , carry )| carry.new );
	Ok( found.into_iter().find( |new| new.id == account ).map( |new| new.person ) )
}
