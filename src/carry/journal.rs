//! Everything that is on its way from one place to another. Two instances are two databases, so no
//! write covers both. Each move has a record that says how far it is, and goes on after a restart
//! from there. Until the switch the old place is as it was, and after it the new one is whole.

use std::collections::{ BTreeMap , BTreeSet , HashSet };
use std::path::PathBuf;
use std::sync::{ Arc , Mutex , PoisonError };
use std::time::{ Duration , Instant };
use std::{ fs , io , thread };

use anyhow::{ Context as _ , Result };
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use jiff::Timestamp;
use serde::{ Deserialize , Serialize };

use super::went::{ Kind , Signature , Text , Went , place_of };
use crate::attached;
use crate::disk::{ Space , Stage as Left };
use crate::docs::carrying::{ Left as DocsLeft , Proofs , Resigned , Route };
use crate::docs::{ Docs , size_of_copies , size_of_docs };
use crate::encryption::{ Statement , Uuid , hash_text };
use crate::json::Json;
use crate::log;
use crate::log::caught;
use crate::owner;
use crate::people::{ Instance , Mover , NewAccount , People , SignedText };
use crate::store::{ CARRIES , Tx , WENT , WriteTx , private_folder };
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
}

impl Carry {
	/// Whether the owner and whoever moves both signed where the account goes. Without that, nobody
	/// could check what they signed before.
	pub fn is_signed( &self ) -> bool {
		let has = |account: Option<Uuid>| {
			self.went.iter().all( |went| went.signatures.iter().any( |one| one.account == account ) )
		};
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

/// What would go, and what would not.
pub( crate ) struct Preview {
	pub mover: Mover ,
	pub into: Uuid ,
	/// By the collection: its name, how many docs the host carries and how many a browser does.
	pub docs: BTreeMap<Uuid , ( String , DocsLeft )> ,
	/// The names of the collections that are made there.
	pub missing: Vec<String> ,
	/// Docs under a list, which stay with the others on it.
	pub stay: u64 ,
	pub hash: String ,
}

/// Moves docs, and goes on with that after a restart.
pub struct Carrying {
	pub( super ) people: Arc<People> ,
	docs: Arc<Docs> ,
	data_dir: PathBuf ,
	space: Space ,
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

/// Saves where something went. The text has to come right after the newest one.
fn save_went( tx: &WriteTx , went: &Went ) -> Result<()> {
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
		data_dir: PathBuf ,
		space: Space ,
	) -> Result<Arc<Self>> {
		let carrying = Arc::new( Self {
			people ,
			docs ,
			data_dir ,
			space ,
			busy: Mutex::default() ,
			#[ cfg( test ) ]
			stops_at: Mutex::default() ,
		});
		for ( id , carry ) in carrying.people.database().view( all )? {
			if !carry.state.is_past_switch() {
				// Nobody waits for something that is not going on.
				if let Some( from ) = carrying.people.instance( carry.from ) {
					Self::route( id , &carry , &from , &from ).let_go()?;
				}
			}
		}
		carrying.go_on()?;
		Ok( carrying )
	}

	fn route<'a>( id: Uuid , carry: &Carry , from: &'a Instance , to: &'a Instance ) -> Route<'a> {
		Route {
			id ,
			from ,
			to ,
			collections: carry.collections.clone() ,
			accounts: BTreeMap::from( [ ( carry.account , carry.into ) ] ) ,
			lists: BTreeSet::new() ,
			is_hidden: carry.new.is_none() ,
		}
	}

	fn both( &self , carry: &Carry ) -> Result<( Arc<Instance> , Arc<Instance> )> {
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
		let ( mut docs , mut missing , mut stay ) = ( BTreeMap::new() , Vec::new() , 0 );
		for collection in from.collections.all() {
			if collection.keep.is_throwaway {
				continue;
			}
			let ( mut left , mut shared ) = ( DocsLeft::default() , 0 );
			self.docs.count_own( &from , &collection , mover.account , &mut left , &mut shared )?;
			stay += shared;
			if left == DocsLeft::default() {
				continue;
			}
			if to.collections.find( &collection.name ).is_none() {
				missing.push( collection.name.clone() );
			}
			docs.insert( collection.id , ( collection.name.clone() , left ) );
		}
		// What is counted can change until it starts, and that is carried too. Who goes where, and
		// what becomes of it, cannot.
		let names: Vec<_> = docs.values().map( |( name , _ )| name ).collect();
		let said = format!(
			"{}\n{}\n{}\n{}\n{}\n{names:?}\n{missing:?}\n{}" ,
			mover.account ,
			mover.from ,
			mover.to ,
			into ,
			mover.role ,
			stay > 0 ,
		);
		Ok( Preview { mover , into , docs , missing , stay , hash: hash_text( &said ) } )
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
		let Preview { mover , into , docs , .. } = preview;
		let find = |id| self.people.instance( id ).context( "an instance is gone" );
		let ( from , to ) = ( find( mover.from )? , find( mover.to )? );
		// Files have a second name only, but docs and old copies are there twice for a while.
		let size = from.database.view( |tx| {
			let ( there , gone ) = size_of_docs( tx , mover.account )?;
			Ok( there + gone + size_of_copies( tx , mover.account )? )
		})?;
		if size > self.space.left_in( Left::Low )? {
			return Err( Failure::out_of_space().into() );
		}
		let went = self.read_went( input , mover.account , into )?;
		let mut collections = BTreeMap::new();
		for ( id , ( name , _ ) ) in docs {
			let there = match to.collections.find( &name ) {
				Some( there ) => there.id ,
				None => to.collections.add( &from.collections.text( id )? , &to.database )?.id ,
			};
			collections.insert( id , there );
		}
		let id = Uuid::random();
		let by = call.signed_in()?.person;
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
				} ,
			)
		})?;
		self.go_on()?;
		Ok( ( id , mover.name ) )
	}

	/// Reads and checks the signed texts that a browser sends along: one for the account.
	fn read_went( &self , input: &Input , from: Uuid , to: Uuid ) -> Result<Vec<Went>> {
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
			if text.kind != Kind::Account || leads != ( from , to ) && leads != ( to , to ) {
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
		let route = Self::route( id , &carry , &from , &to );
		route.let_go()?;
		self.docs.give_up( &route )?;
		self.people.database().update( |tx| {
			if let Some( new ) = &carry.new {
				People::drop_keys( tx , new )?;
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
		drop( taken );
		self.go_on()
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
				let route = Self::route( id , &carry , &from , &to );
				( route.count_left()? , !carry.is_signed() && route.has_signed()? )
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
		let most = BATCH + without.len();
		let mut due = Self::route( id , &carry , &from , &to ).left( true , most )?;
		due.retain( |( _ , doc )| !without.contains( doc ) );
		due.truncate( BATCH );
		Ok( ( carry , due ) )
	}

	/// Takes what the browser of whoever moves adds: the keys of their new account, and their
	/// signature under where the old one went.
	pub( crate ) fn sign( self: &Arc<Self> , id: Uuid , input: &Input ) -> Result<()> {
		let taken = self.claim( id , Duration::from_secs( 10 ) )?;
		let carry = self.find( id )?;
		let went = self.read_went( input , carry.account , carry.into )?;
		self.people.database().update( |tx| {
			let mut carry: Carry =
				tx.get( CARRIES , id.as_bytes() )?.ok_or_else( Failure::other_outcome )?;
			if carry.state.is_past_switch() {
				return Err( Failure::other_outcome().into() );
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
		self.docs.show_due( &self.both( carry )?.0 , doc , proofs )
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
		self.docs.id_there( &Self::route( id , carry , &from , &to ) , doc )
	}

	/// Takes docs that a browser signed for the new place.
	pub( crate ) fn put( self: &Arc<Self> , id: Uuid , signed: &[ Resigned ] ) -> Result<()> {
		let taken = self.claim( id , Duration::from_secs( 10 ) )?;
		let carry = self.find( id )?;
		if carry.state.is_past_switch() {
			return Err( Failure::other_outcome().into() );
		}
		let ( from , to ) = self.both( &carry )?;
		let route = Self::route( id , &carry , &from , &to );
		for some in signed.chunk_by( |one , other| {
			( one.account , one.key_number ) == ( other.account , other.key_number )
		}) {
			let ( account , number ) = ( some[ 0 ].account , some[ 0 ].key_number );
			if account != carry.into {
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
		let route = Self::route( id , &carry , &from , &to );
		if !carry.state.is_past_switch() {
			self.reach( id , State::Copying )?;
			let link = self.linker( &carry )?;
			loop {
				self.docs.carry( &route , &link )?;
				let left = route.count_left()?;
				if left.browser > 0 && !carry.leaves_rest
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
		self.people.end_account( carry.account )?;
		self.reach( id , State::Clearing )?;
		self.docs.clear( &route )?;
		self.docs.pass_on_shared( &from , carry.account )?;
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
			if left.host > 0
				|| left.browser > 0 && !carry.leaves_rest
				|| begun.elapsed() > LONGEST_HOLD
				|| !carry.is_signed() && route.has_signed()?
			{
				return Ok( false );
			}
			self.docs.carry_once( route )?;
			self.people.database().update( |tx| {
				let now = Timestamp::now();
				self.people.switch_account(
					tx ,
					carry.account ,
					carry.new.as_ref() ,
					( carry.to , carry.by , now ) ,
				)?;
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
fn check_went( tx: &Tx , went: &Went ) -> Result<()> {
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
