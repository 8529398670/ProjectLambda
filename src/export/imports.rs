//! Takes an export in. The file arrives in parts, is opened and checked beside everything else, and
//! only then the owner decides. Each step only adds and can be done again, so an import that was
//! stopped goes on. What clashes with something here waits for the owner's browser.

use std::collections::{ BTreeMap , BTreeSet };
use std::fs::{ self , File , OpenOptions };
use std::io::{ self , Read , Write as _ };
use std::os::unix::fs::OpenOptionsExt as _;
use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{ Context as _ , Result };
use jiff::Timestamp;
use serde::{ Deserialize , Serialize };

use super::code;
use super::moving::{ Moving , RECORDS , lock , still_working };
use super::{ About , OfCollection , Stage , remove_folder , unpack };
use crate::apps::Goal;
use crate::attached;
use crate::collections::{ Collection , Collections };
use crate::config::edit::{ self , New };
use crate::disk::Stage as Left;
use crate::docs::{ Counts , Docs , Into , Taking , forget_import , take_actions };
use crate::encryption::Uuid;
use crate::json::Json;
use crate::log;
use crate::people::Instance;
use crate::store::{ ACCOUNT_PUBLIC , Tx , private_folder };
use crate::wire::Failure;

/// How many docs a browser gets at once, and how large they are together, in bytes.
const AT_ONCE: usize = 100;
const MOST: u64 = 4_000_000;

#[ derive( Clone , Copy , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
enum State {
	/// Not all of it is here, or nobody has opened it yet.
	Arriving ,
	Opening ,
	/// It was opened, and nothing of it was taken.
	Ready ,
	Taking ,
	Taken ,
	/// It was taken and then undone.
	Undone ,
}

/// What to do with the app of an import.
#[ derive( Clone , Debug , Default , PartialEq , Eq , Serialize , Deserialize ) ]
pub enum ForApp {
	/// Only its data comes in.
	#[ default ]
	Skip ,
	/// Under the slug that it has, or under this one.
	Add( Option<String> ) ,
	/// The app here with the same slug gets the settings of this one.
	Replace ,
}

/// What an import has made, so that it can be taken back.
#[ derive( Clone , Debug , Default , Serialize , Deserialize ) ]
struct Added {
	app: Option<Uuid> ,
	/// The settings that the app had before, if it was replaced.
	before: Option<String> ,
	/// Those that the import gave it.
	#[ serde( default ) ]
	after: Option<String> ,
	/// Whether the app was about to be saved. The host can stop right after that.
	#[ serde( default ) ]
	has_begun: bool ,
	collections: Vec<Uuid> ,
	docs: u64 ,
}

#[ derive( Clone , Debug , Serialize , Deserialize ) ]
pub struct Import {
	/// That of the file.
	name: String ,
	size: u64 ,
	pub( super ) at: Timestamp ,
	state: State ,
	problem: Option<String> ,
	about: Option<About> ,
	for_app: ForApp ,
	/// The account that gets the docs, if they are those of one person.
	#[ serde( default ) ]
	into: Option<Uuid> ,
	added: Added ,
}

impl Import {
	pub( super ) fn is_being_taken( &self ) -> bool {
		self.state == State::Taking
	}
}

fn no_import() -> Failure {
	Failure::not_found( "There is no such import." )
}

fn not_now() -> Failure {
	Failure::not_possible( "This import is not at that point." )
}

impl Moving {
	fn import_folder( &self , id: Uuid ) -> PathBuf {
		self.data_dir.join( "imports" ).join( id.to_string() )
	}

	fn upload( &self , id: Uuid ) -> PathBuf {
		self.import_folder( id ).join( "upload" )
	}

	/// Where the code goes that imports bring along.
	fn code_folder( &self ) -> PathBuf {
		self.data_dir.join( "imported" )
	}

	pub( super ) fn all_imports( &self ) -> Result<Vec<( Uuid , Import )>> {
		let all = self.engine.host().people.database().view( |tx| tx.all::<Import>( RECORDS ) )?;
		all.into_iter().map( |( place , one )| Ok( ( Uuid::from_slice( &place )? , one ) ) ).collect()
	}

	pub( super ) fn find_import( &self , id: Uuid ) -> Result<Option<Import>> {
		self.engine.host().people.database().view( |tx| tx.get( RECORDS , id.as_bytes() ) )
	}

	fn import( &self , id: Uuid ) -> Result<Import> {
		Ok( self.find_import( id )?.ok_or_else( no_import )? )
	}

	/// Only for whoever has a claim to it, or has just made it.
	fn save_import( &self , id: Uuid , import: &Import ) -> Result<()> {
		self.engine
			.host()
			.people
			.database()
			.update( |tx| tx.replace( RECORDS , id.as_bytes() , import ) )
	}

	/// Goes on after a restart.
	pub( super ) fn go_on( self: &Arc<Self> ) -> Result<()> {
		for ( id , mut import ) in self.all_imports()? {
			match import.state {
				// The passphrase is not kept.
				State::Opening => {
					import.state = State::Arriving;
					self.save_import( id , &import )?;
				}
				State::Taking => {
					self.work( id , || Ok( () ) , move |moving , ()| moving.take_and_say( id ) )?;
				}
				_ => {}
			}
		}
		Ok( () )
	}

	/// Begins one that arrives in parts.
	///
	/// # Errors
	///
	/// Those of the disk, and if there is no room for it.
	pub fn begin( &self , name: &str , size: u64 ) -> Result<Uuid> {
		// It is there twice for a while: sealed, and opened.
		if size.saturating_mul( 2 ) > self.space.left_in( Left::Low )? {
			return Err( Failure::out_of_space().into() );
		}
		let id = Uuid::random();
		let import = Import {
			name: name.chars().take( 200 ).collect() ,
			size ,
			at: Timestamp::now() ,
			state: State::Arriving ,
			problem: None ,
			about: None ,
			for_app: ForApp::Skip ,
			into: None ,
			added: Added::default() ,
		};
		self.save_import( id , &import )?;
		private_folder( &self.import_folder( id ) )?;
		OpenOptions::new()
			.write( true )
			.create( true )
			.truncate( true )
			.mode( 0o600 )
			.open( self.upload( id ) )?;
		Ok( id )
	}

	/// Adds a part, and says how much is there. One that does not begin where the last one ended
	/// adds nothing.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn add_part( self: &Arc<Self> , id: Uuid , at: u64 , bytes: &[ u8 ] ) -> Result<u64> {
		// Two parts at once would get mixed up.
		let _busy = self
			.claim( id )
			.ok_or_else( || Failure::too_busy( std::time::Duration::from_secs( 1 ) ) )?;
		let import = self.import( id )?;
		if import.state != State::Arriving {
			return Err( not_now().into() );
		}
		let mut file = OpenOptions::new().append( true ).open( self.upload( id ) )?;
		let there = file.metadata()?.len();
		if there != at || there + bytes.len() as u64 > import.size {
			return Ok( there );
		}
		if let Err( error ) = file.write_all( bytes ).and_then( |()| file.sync_data() ) {
			// A half part would be in the way of the next try.
			file.set_len( there )?;
			return Err( error.into() );
		}
		Ok( there + bytes.len() as u64 )
	}

	/// Takes one from a command until `from` ends. Whether it is whole shows when it is opened.
	///
	/// # Errors
	///
	/// Those of the disk and of `from`, and if there is no room for it.
	pub fn add_all( &self , from: &mut dyn Read ) -> Result<Uuid> {
		let id = self.begin( "export" , 0 )?;
		let mut add = || -> Result<()> {
			let most = self.space.left_in( Left::Low )? / 2;
			let mut file = OpenOptions::new().append( true ).open( self.upload( id ) )?;
			let size = io::copy( &mut from.take( most + 1 ) , &mut file )?;
			if size > most {
				return Err( Failure::out_of_space().into() );
			}
			file.sync_all()?;
			self.save_import( id , &Import { size , ..self.import( id )? } )
		};
		if let Err( error ) = add() {
			self.drop_import( id )?;
			return Err( error );
		}
		Ok( id )
	}

	/// Opens one that is there. How that went is in what `show_import` gives.
	///
	/// # Errors
	///
	/// Those of the disk, and if it is not there whole.
	pub fn open_import( self: &Arc<Self> , id: Uuid , phrase: &str ) -> Result<()> {
		let begin = || {
			let mut import = self.import( id )?;
			if import.state != State::Arriving
				|| fs::metadata( self.upload( id ) )?.len() != import.size
			{
				return Err( not_now().into() );
			}
			( import.state , import.problem ) = ( State::Opening , None );
			self.save_import( id , &import )?;
			Ok( import )
		};
		let phrase = zeroize::Zeroizing::new( phrase.to_owned() );
		self.work( id , begin , move |moving , mut import| {
			let opened = moving.open_now( id , &phrase );
			match opened {
				Ok( stage ) => {
					( import.state , import.about ) = ( State::Ready , Some( stage.about.clone() ) );
					lock( &moving.stages ).insert( id , Arc::new( stage ) );
				}
				Err( error ) => {
					( import.state , import.problem ) =
						( State::Arriving , Some( format!( "{error:#}" ) ) );
				}
			}
			let is_open = import.state == State::Ready;
			if let Err( error ) = moving.save_import( id , &import ) {
				log!( "[error] an import: {error:#}" );
			} else if is_open {
				// The sealed one is not needed any more.
				drop( fs::remove_file( moving.upload( id ) ) );
			}
		})
	}

	fn open_now( &self , id: Uuid , phrase: &str ) -> Result<Stage> {
		let left = self.space.left_in( Left::Low )?;
		let file = io::BufReader::new( File::open( self.upload( id ) )? );
		unpack( file , phrase , &self.import_folder( id ).join( "stage" ) , left )
	}

	/// What is in an import that was opened.
	pub( super ) fn stage( &self , id: Uuid ) -> Result<Arc<Stage>> {
		let mut stages = lock( &self.stages );
		if let Some( stage ) = stages.get( &id ) {
			return Ok( Arc::clone( stage ) );
		}
		let about = self.import( id )?.about.ok_or_else( not_now )?;
		let stage = Arc::new( Stage::open( &self.import_folder( id ).join( "stage" ) , about )? );
		stages.insert( id , Arc::clone( &stage ) );
		Ok( stage )
	}

	/// Leaves nothing of an import but what was taken from it.
	pub( super ) fn drop_import( &self , id: Uuid ) -> Result<()> {
		lock( &self.stages ).remove( &id );
		for instance in self.engine.host().people.instances() {
			instance.database.update( |tx| forget_import( tx , id ) )?;
		}
		self.engine.host().people.database().update( |tx| tx.delete( RECORDS , id.as_bytes() ) )?;
		Ok( remove_folder( &self.import_folder( id ) )? )
	}

	/// The same for the owner, who may do it while nothing is going on.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn remove_import( self: &Arc<Self> , id: Uuid ) -> Result<()> {
		let busy = ( !self.stays_busy( id ) ).then( || self.claim( id ) ).flatten();
		if busy.is_none() || self.import( id )?.is_being_taken() {
			return Err( still_working().into() );
		}
		self.drop_import( id )
	}

	/// The instance that an import goes to, and the account if it has the docs of one person: what
	/// was asked for, where they are from, or else the first one.
	fn goal( &self , stage: &Stage , asked: Option<Uuid> ) -> Result<( Arc<Instance> , Option<Uuid> )> {
		let Some( of ) = &stage.about.account else { return Ok( ( self.instance_for( stage )? , None ) ) };
		let all = self.engine.host().people.all_places()?;
		let find = |id: Uuid| all.iter().find( |one| one.0 == id );
		let found = match asked {
			Some( id ) => {
				Some( find( id ).ok_or_else( || Failure::not_found( "There is no such account." ) )? )
			}
			None => find( of.id ).or( all.first() ) ,
		};
		let ( id , _ , instance ) = found.context( "the host has no account yet" )?;
		Ok( ( Arc::clone( instance ) , Some( *id ) ) )
	}

	fn instance_for( &self , stage: &Stage ) -> Result<Arc<Instance>> {
		let people = &self.engine.host().people;
		let same = people.instance( stage.about.instance.id ).filter( |instance| !instance.is_test );
		let first = || people.instance( *people.instance_names().values().next()? );
		same.or_else( first ).context( "the host has no instance yet" )
	}

	/// The accounts that an export and an instance have both, and those of their keys that are the
	/// same.
	fn common( &self , stage: &Stage , to: &Instance ) -> Result<( BTreeSet<Uuid> , SameKeys )> {
		self.engine.host().people.database().view( |tx| {
			let accounts = crate::people::accounts_in( tx , to.id )?;
			let accounts: BTreeSet<_> =
				stage.about.owner.accounts().filter( |id| accounts.contains( id ) ).collect();
			let keys = stage.host.view( |there| same_keys( tx , there , &accounts ) )?;
			Ok( ( accounts , keys ) )
		})
	}

	fn taking<'a>(
		&self ,
		id: Uuid ,
		stage: &'a Stage ,
		( to , into ): ( &'a Instance , Option<Uuid> ) ,
		one: &OfCollection ,
	) -> Result<Taking<'a>> {
		let is_same_instance = to.id == stage.about.instance.id;
		let own = to.collections.by_id( one.id ).filter( |_| is_same_instance );
		let named = to.collections.find( &one.name );
		let is_free = own.is_none() && named.is_none();
		let here = own.as_ref().or( named.as_ref() ).map( |found| found.id );
		let ( mut accounts , keys ) = self.common( stage , to )?;
		// What only lambdas write belongs to the collection itself.
		accounts.extend( own.iter().filter( |one| one.is_written() ).map( |one| one.id ) );
		Ok( Taking {
			import: id ,
			from: &stage.instance ,
			to ,
			collection: one.id ,
			here ,
			is_same: is_same_instance && ( own.is_some() || is_free ) ,
			accounts ,
			keys ,
			own: self.engine.host().people.first_of_owner( to.id )? ,
			into: into
				.map( |account| Into { account , was: stage.about.owner.accounts().collect() } ) ,
			lists: Default::default() ,
		})
	}

	/// The imports there are, the newest first.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn show_imports( &self ) -> Result<Json> {
		let mut all = self.all_imports()?;
		all.sort_by_key( |( _ , one )| std::cmp::Reverse( one.at ) );
		let shown = all.into_iter().map( |( id , one )| Ok( Json::object( self.outline( id , &one )? ) ) );
		Ok( Json::List( shown.collect::<Result<_>>()? ) )
	}

	fn outline( &self , id: Uuid , one: &Import ) -> Result<Vec<( &'static str , Json )>> {
		let arrived = match one.state {
			State::Arriving => fs::metadata( self.upload( id ) ).map_or( 0 , |found| found.len() ) ,
			_ => one.size ,
		};
		let state = match one.state {
			State::Arriving => "arriving" ,
			State::Opening => "opening" ,
			State::Ready => "ready" ,
			State::Taking => "taking" ,
			State::Taken => "taken" ,
			State::Undone => "undone" ,
		};
		Ok( vec![
			( "id" , id.into() ) ,
			( "name" , one.name.as_str().into() ) ,
			( "size" , one.size.into() ) ,
			( "arrived" , arrived.into() ) ,
			( "at" , one.at.into() ) ,
			( "until" , ( one.at + self.keep ).into() ) ,
			( "state" , state.into() ) ,
			( "problem" , one.problem.clone().into() ) ,
			( "added" , one.added.docs.into() ) ,
		])
	}

	/// How far one is, and what taking it would do, for this account if it has the docs of one person.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn show_import( &self , id: Uuid , account: Option<Uuid> ) -> Result<Json> {
		let import = self.import( id )?;
		let mut shown = self.outline( id , &import )?;
		let Some( about ) = &import.about else { return Ok( Json::object( shown ) ) };
		shown.push( ( "made_at" , about.at.into() ) );
		shown.push( ( "from" , about.instance.name.as_str().into() ) );
		shown.push( ( "instance" , about.instance.id.into() ) );
		let people = &self.engine.host().people;
		if let Some( of ) = &about.account {
			shown.push( ( "account" , Json::object( [ ( "name" , of.name.as_str().into() ) ] ) ) );
		}
		if people.instance_names().is_empty() {
			// It can become the one of this host.
			let app = about.app.as_ref().map( |app| app.name.clone() );
			shown.push( ( "app" , Json::object( [ ( "name" , app.into() ) ] ) ) );
			return Ok( Json::object( shown ) );
		}
		let stage = self.stage( id )?;
		let ( to , into ) = self.goal( &stage , import.into.or( account ) )?;
		if let Some( into ) = into {
			let places = people.all_places()?.into_iter().map( |( id , name , instance )| {
				Json::object( [
					( "id" , id.into() ) ,
					( "name" , name.into() ) ,
					( "instance" , instance.to_json() ) ,
				])
			});
			shown.push( ( "into" , into.into() ) );
			shown.push( ( "places" , Json::List( places.collect() ) ) );
		}
		// A packed app has its settings and its code already.
		if let Some( app ) = about.app.as_ref().filter( |_| people.pack().is_none() ) {
			let ( missing , problem ) =
				code::missing( &self.engine , &self.code_folder() , &about.pieces );
			let all = self.engine.host().apps.shown()?;
			let here = all.iter().find( |one| one.slug == app.slug );
			// An export says nothing of public sites, so they make no difference.
			let no_sites = |text: &str| edit::change( text , &[ "sites" ] , None );
			let is_same = match ( here , &stage.app ) {
				( Some( here ) , Some( text ) ) => no_sites( &here.text )? == no_sites( text )? ,
				_ => false ,
			};
			shown.push( (
				"app" ,
				Json::object( [
					( "name" , app.name.as_str().into() ) ,
					( "slug" , app.slug.as_str().into() ) ,
					( "is_here" , here.is_some().into() ) ,
					( "is_same" , is_same.into() ) ,
					(
						"missing" ,
						missing.iter().map( |one| one.name() ).collect::<Vec<_>>().into() ,
					) ,
					( "problem" , problem.into() ) ,
				]) ,
			));
		}
		let secrets = about.secrets.iter().filter( |name| !to.secrets.has( name ) ).cloned();
		shown.push( ( "secrets" , secrets.collect::<Vec<_>>().into() ) );
		let ( mut collections , mut lists ) = ( Vec::new() , BTreeSet::new() );
		for one in &about.collections {
			let taking = self.taking( id , &stage , ( &to , into ) , one )?;
			let counts = if one.has_docs { taking.count()? } else { Counts::default() };
			let is_blocked = taking.here.is_none() && in_trash( &to , one.id )?;
			collections.push( Json::object( [
				( "id" , one.id.into() ) ,
				( "name" , one.name.as_str().into() ) ,
				( "is_new" , taking.here.is_none().into() ) ,
				( "is_blocked" , is_blocked.into() ) ,
				( "has_docs" , one.has_docs.into() ) ,
				( "new" , counts.new.into() ) ,
				( "same" , counts.same.into() ) ,
				( "waiting" , counts.waiting.into() ) ,
				( "clashes" , counts.clashes.into() ) ,
				( "closed" , counts.closed.into() ) ,
			]));
			lists.extend( counts.lists );
		}
		shown.push( ( "collections" , Json::List( collections ) ) );
		let on = stage.instance.database.view( |tx| crate::lists::everybody_on( tx , &lists ) )?;
		let here: BTreeSet<_> = people
			.database()
			.view( |tx| crate::people::accounts_in( tx , to.id ) )?
			.into_iter()
			.collect();
		let named = about.owner.names().into_iter().filter( |( account , _ )| on.contains( account ) );
		let named = named.map( |( account , name )| {
			Json::object( [
				( "account" , account.into() ) ,
				( "name" , name.into() ) ,
				( "is_here" , here.contains( &account ).into() ) ,
			])
		});
		shown.push( ( "people" , Json::List( named.collect() ) ) );
		Ok( Json::object( shown ) )
	}

	/// Takes in everything that nothing is in the way of.
	///
	/// # Errors
	///
	/// Those of the disk, and if it was not opened.
	pub fn take( self: &Arc<Self> , id: Uuid , for_app: ForApp ) -> Result<()> {
		self.take_for( id , for_app , None )
	}

	/// The same for an account, if it has the docs of one person.
	///
	/// # Errors
	///
	/// Those of `take`, and if there is no such account.
	pub fn take_for(
		self: &Arc<Self> ,
		id: Uuid ,
		for_app: ForApp ,
		account: Option<Uuid> ,
	) -> Result<()> {
		let begin = || {
			let mut import = self.import( id )?;
			if !matches!( import.state , State::Ready | State::Undone | State::Taken ) {
				return Err( not_now().into() );
			}
			// What was taken already stays with whoever got it.
			let asked = import
				.into
				.filter( |_| import.state == State::Taken )
				.or( account )
				.or( import.into );
			import.into = self.goal( &*self.stage( id )? , asked )?.1;
			// The app is only made once.
			if import.added.app.is_none() {
				let is_packed = self.engine.host().people.pack().is_some();
				import.for_app = if is_packed { ForApp::Skip } else { for_app };
			}
			( import.state , import.problem ) = ( State::Taking , None );
			self.save_import( id , &import )
		};
		self.work( id , begin , move |moving , ()| moving.take_and_say( id ) )
	}

	/// The same as the last time, after it was undone.
	///
	/// # Errors
	///
	/// Those of `take`.
	pub fn take_again( self: &Arc<Self> , id: Uuid ) -> Result<()> {
		let for_app = self.import( id )?.for_app;
		self.take( id , for_app )
	}

	fn take_and_say( &self , id: Uuid ) {
		let take = || -> Result<()> {
			let mut import = self.import( id )?;
			let taken = self.take_now( id , &mut import );
			match taken.unwrap_or_else( |error| Err( format!( "{error:#}" ) ) ) {
				Ok( () ) => import.state = State::Taken ,
				Err( problem ) => {
					let has_begun = import.added.docs > 0
						|| !import.added.collections.is_empty()
						|| import.added.app.is_some();
					import.state = if has_begun { State::Taken } else { State::Ready };
					import.problem = Some( problem );
				}
			}
			self.save_import( id , &import )
		};
		if let Err( error ) = take() {
			log!( "[error] an import: {error:#}" );
		}
	}

	fn take_now( &self , id: Uuid , import: &mut Import ) -> Result<Result<() , String>> {
		let ( stage , host ) = ( self.stage( id )? , self.engine.host() );
		let ( to , into ) = self.goal( &stage , import.into )?;
		if import.for_app != ForApp::Skip
			&& let Err( problem ) = code::install( &self.engine , &self.code_folder() , &stage )?
		{
			return Ok( Err( problem ) );
		}
		for one in &stage.about.collections {
			if self.taking( id , &stage , ( &to , into ) , one )?.here.is_none()
				&& in_trash( &to , one.id )?
			{
				let name = &one.name;
				return Ok( Err( format!(
					"The collection {name} is in the trash here. Bring it back first."
				)));
			}
		}
		for one in &stage.about.collections {
			let mut taking = self.taking( id , &stage , ( &to , into ) , one )?;
			let collection = match taking.here {
				Some( here ) => to.collections.by_id( here ).context( "a collection is gone" )? ,
				None => {
					// The host can stop right after it is made. One of another import can have the UUID.
					if to.collections.by_id( one.id ).is_none() {
						import.added.collections.push( one.id );
						self.save_import( id , import )?;
					}
					make( &stage , &to , one , taking.is_same )?
				}
			};
			taking.here = Some( collection.id );
			if !one.has_docs {
				continue;
			}
			let folder = attached::folder_of( &self.data_dir , to.id );
			private_folder( &folder )?;
			import.added.docs += host.docs.take_in( &taking , &collection , |file| {
				let ( from , own ) = ( stage.file( file ) , folder.join( file.to_string() ) );
				match fs::hard_link( &from , &own ) {
					// One without a record is left of a start that did not end.
					Err( error ) if error.kind() == io::ErrorKind::AlreadyExists => {
						fs::remove_file( &own )?;
						Ok( fs::hard_link( &from , &own )? )
					}
					linked => Ok( linked? ) ,
				}
			})?;
			self.save_import( id , import )?;
		}
		self.take_app( id , import , &stage , &to )
	}

	/// Notes that the app could not be saved, and says why.
	fn not_taken<P: ToString>(
		&self ,
		id: Uuid ,
		import: &mut Import ,
		problems: &[ P ] ,
	) -> Result<String> {
		let lines: Vec<_> = problems.iter().map( ToString::to_string ).collect();
		import.added.has_begun = false;
		( import.added.app , import.added.before , import.added.after ) = ( None , None , None );
		self.save_import( id , import )?;
		Ok( lines.join( "; " ) )
	}

	fn take_app(
		&self ,
		id: Uuid ,
		import: &mut Import ,
		stage: &Stage ,
		to: &Instance ,
	) -> Result<Result<() , String>> {
		let ( Some( app ) , Some( text ) ) = ( &stage.about.app , &stage.app ) else { return Ok( Ok( () ) ) };
		if let Some( pack ) = self.engine.host().people.pack()
			&& ( pack.id() , to.id ) == ( app.id , stage.about.instance.id )
		{
			take_actions( &stage.instance , to , &self.common( stage , to )?.1 )?;
		}
		if import.for_app == ForApp::Skip {
			return Ok( Ok( () ) );
		}
		let take_history = |saved: Option<Uuid>| {
			if to.id == stage.about.instance.id && saved == Some( app.id ) {
				take_actions( &stage.instance , to , &self.common( stage , to )?.1 )?;
			}
			Ok::<_ , anyhow::Error>( () )
		};
		let apps = &self.engine.host().apps;
		if let Some( done ) = import.added.app {
			// A stop can have come right before the app was replaced.
			let ( before , after ) = ( &import.added.before , &import.added.after );
			let here = apps.shown()?.into_iter().find( |one| one.id == done );
			let here = here.filter( |here| before.as_ref() == Some( &here.text ) );
			let ( Some( after ) , Some( here ) ) = ( after , here ) else {
				take_history( Some( done ) )?;
				return Ok( Ok( () ) );
			};
			let was = Goal::Change { id: done , was: &here.text };
			let saved = apps.save( after , was )?.map( drop );
			if let Err( problems ) = saved {
				return self.not_taken( id , import , &problems ).map( Err );
			}
			take_history( Some( done ) )?;
			return Ok( Ok( () ) );
		}
		let mut text = text.clone();
		if let ForApp::Add( Some( slug ) ) = &import.for_app {
			text = edit::change( &text , &[ "slug" ] , Some( &New::Text( slug.clone() ) ) )?;
		}
		let names = New::List( vec![ New::Text( to.short_name() ) ] );
		text = edit::change( &text , &[ "instances" ] , Some( &names ) )?;
		let here = apps.shown()?.into_iter().find( |one| one.slug == app.slug );
		let was_begun = std::mem::replace( &mut import.added.has_begun , true );
		if let ( ForApp::Replace , Some( here ) ) = ( &import.for_app , &here ) {
			import.added.before.get_or_insert_with( || here.text.clone() );
		}
		self.save_import( id , import )?;
		let saved = match ( &import.for_app , here ) {
			( ForApp::Replace , Some( here ) ) => {
				import.added.app = Some( here.id );
				// An export says nothing of public sites, so those that are here stay.
				let sites = edit::read( &here.text , "sites" )?;
				text = edit::change( &text , &[ "sites" ] , sites.as_ref() )?;
				import.added.after = Some( text.clone() );
				self.save_import( id , import )?;
				apps.save( &text , Goal::Change { id: here.id , was: &here.text } )?.map( drop )
			}
			_ if was_begun && apps.shown()?.iter().any( |one| one.text == text ) => Ok( () ) ,
			// It keeps its UUID, so that what was done in it can still be undone.
			_ => apps.save( &text , Goal::As( app.id ) )?.map( drop ) ,
		};
		if let Err( problems ) = saved {
			return self.not_taken( id , import , &problems ).map( Err );
		}
		if import.added.app.is_none() {
			let slug = match &import.for_app {
				ForApp::Add( Some( slug ) ) => slug ,
				_ => &app.slug ,
			};
			import.added.app =
				apps.shown()?.into_iter().find( |one| one.slug == *slug ).map( |one| one.id );
		}
		self.save_import( id , import )?;
		take_history( import.added.app )?;
		Ok( Ok( () ) )
	}

	/// Whether it was taken, for undo.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn is_taken( &self , id: Uuid ) -> Result<Option<( String , bool )>> {
		let found: Option<Import> =
			self.engine.host().people.database().view( |tx| tx.get( RECORDS , id.as_bytes() ) )?;
		Ok( found.map( |one| {
			let app = one.about.and_then( |about| about.app );
			let name = app.map_or( one.name , |app| app.name );
			( name , matches!( one.state , State::Taking | State::Taken ) )
		}))
	}

	/// Takes back what an import has added, as far as nobody has changed it since. It gives how
	/// many docs stay.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn undo_import( self: &Arc<Self> , id: Uuid ) -> Result<u64> {
		let _busy = self.claim( id ).ok_or_else( Failure::cannot_undo )?;
		let mut import = self.import( id )?;
		if import.state != State::Taken {
			return Err( Failure::cannot_undo().into() );
		}
		let ( stage , host ) = ( self.stage( id )? , self.engine.host() );
		let ( to , now ) = ( self.goal( &stage , import.into )?.0 , Timestamp::now() );
		if let Some( app ) = import.added.app.take() {
			let here = host.apps.shown()?.into_iter().find( |one| one.id == app );
			let after = import.added.after.take();
			match ( here , import.added.before.take() ) {
				( Some( here ) , Some( _ ) ) if after.is_some_and( |after| after != here.text ) => {
					import.problem =
						Some( "The settings of the app were changed since, so they stay."
							.to_owned() );
				}
				( Some( here ) , Some( before ) ) => {
					drop( host
						.apps
						.save( &before , Goal::Change { id: app , was: &here.text } )? );
				}
				( Some( _ ) , None ) => host.apps.remove( app , now )? ,
				_ => {}
			}
		}
		let ( _ , stayed ) = host.docs.take_out( &to , id )?;
		for one in std::mem::take( &mut import.added.collections ) {
			let Some( found ) = to.collections.by_id( one ) else { continue };
			if Docs::size_of( &to , found.id )?.docs == 0 {
				to.collections.remove( &found , &to.database , now )?;
			}
		}
		( import.state , import.added ) = ( State::Undone , Added::default() );
		self.save_import( id , &import )?;
		Ok( stayed )
	}

	fn one( stage: &Stage , collection: Uuid ) -> Result<&OfCollection> {
		let found =
			stage.about.collections.iter().find( |one| one.id == collection && one.has_docs );
		Ok( found.ok_or_else( no_import )? )
	}

	/// The docs of a collection that wait for the owner's browser, after one of them.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn waiting( &self , id: Uuid , collection: Uuid , after: Option<Uuid> ) -> Result<Json> {
		let stage = self.stage( id )?;
		let ( to , into ) = self.goal( &stage , self.import( id )?.into )?;
		let taking = self.taking( id , &stage , ( &to , into ) , Self::one( &stage , collection )? )?;
		taking.waiting( after , AT_ONCE , MOST )
	}

	/// Remembers that the browser is done with some of them.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn done( &self , id: Uuid , collection: Uuid , docs: &[ Uuid ] ) -> Result<()> {
		let stage = self.stage( id )?;
		let ( to , into ) = self.goal( &stage , self.import( id )?.into )?;
		let taking = self.taking( id , &stage , ( &to , into ) , Self::one( &stage , collection )? )?;
		docs.iter().try_for_each( |doc| taking.done( *doc ) )
	}

	/// The app of an import, the instance that it goes to, and the names of its collections there.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn names( &self , id: Uuid ) -> Result<( Option<Uuid> , Uuid , BTreeSet<String> )> {
		let stage = self.stage( id )?;
		let ( to , into ) = self.goal( &stage , self.import( id )?.into )?;
		let mut names = BTreeSet::new();
		for one in stage.about.collections.iter().filter( |one| one.has_docs ) {
			let here = self.taking( id , &stage , ( &to , into ) , one )?.here;
			let here = here.and_then( |here| to.collections.by_id( here ) );
			names.extend( here.map( |here| here.name.clone() ) );
		}
		let added = self.import( id )?.added.app;
		let app = added.or( self.app_of( stage.about.app.as_ref().map( |app| &*app.slug ) , &names )? );
		Ok( ( app , to.id , names ) )
	}

	/// The app here where the docs of an import belong, so that what is saved of them can be undone
	/// there: the one with the same slug, or else the first that uses such a collection.
	fn app_of( &self , slug: Option<&str> , names: &BTreeSet<String> ) -> Result<Option<Uuid>> {
		let apps = &self.engine.host().apps;
		let mut first = None;
		for app in apps.shown()? {
			// One with a problem has nothing to say here.
			let Ok( Some( found ) ) = apps.contents( &app.slug , None ) else { continue };
			if slug == Some( &found.slug ) {
				return Ok( Some( found.id ) );
			}
			if first.is_none() && !found.collections.is_disjoint( names ) {
				first = Some( found.id );
			}
		}
		Ok( first )
	}

	/// Gives a host that is not set up yet the owner and the instance of an import. Whoever began
	/// the setup is signed out, and signs in again with what the owner has.
	///
	/// # Errors
	///
	/// Those of the disk, and if the host is set up already.
	pub fn take_over( &self , id: Uuid ) -> Result<()> {
		if self.import( id )?.state != State::Ready {
			return Err( not_now().into() );
		}
		let stage = self.stage( id )?;
		if stage.about.account.is_some() {
			let message = "This file has the docs of one person. Set up the host first.";
			return Err( Failure::not_possible( message ).into() );
		}
		let ( of , owner ) = ( &stage.about.instance , &stage.about.owner );
		let people = &self.engine.host().people;
		stage.host.view( |tx| people.take_over( tx , owner , ( of.id , &of.name ) ) )?;
		let Some( pack ) = people.pack() else { return Ok( () ) };
		// They come with what the owner signed about them.
		let to = self.instance_for( &stage )?;
		for one in stage.about.collections.iter().filter( |one| pack.has_collection( one.id ) ) {
			make( &stage , &to , one , true )?;
		}
		pack.add_app( people , &self.engine.host().apps )
	}

	/// One sealed piece of an attached file of an import.
	///
	/// # Errors
	///
	/// Those of the disk, and if there is none.
	pub fn piece( &self , id: Uuid , file: Uuid , number: u64 ) -> Result<Vec<u8>> {
		let stage = self.stage( id )?;
		stage.instance.database.view( |tx| attached::piece_of( tx , &stage.file( file ) , file , number ) )
	}
}

fn in_trash( to: &Instance , id: Uuid ) -> Result<bool> {
	Ok( Collections::removed( &to.database )?.iter().any( |one| one.id == id ) )
}

/// Makes a collection as the import has it. What was signed for it counts only if it is the same.
fn make(
	stage: &Stage ,
	to: &Instance ,
	one: &OfCollection ,
	is_same: bool ,
) -> Result<Arc<Collection>> {
	let text = stage.collections.get( &one.id ).context( "a collection has no settings" )?;
	let modes = if is_same && one.has_docs {
		stage.instance.database.view( |tx| Ok( Collection::state( tx , one.id )?.modes ) )?
	} else {
		BTreeMap::new()
	};
	to.collections.add_as( one.id , text , modes , &to.database )
}

/// Keys of accounts, each with its number.
type SameKeys = BTreeSet<( Uuid , u64 )>;

/// The keys of these accounts that are the same in both.
fn same_keys( here: &Tx , there: &Tx , accounts: &BTreeSet<Uuid> ) -> Result<SameKeys> {
	let mut same = BTreeSet::new();
	for ( place , own ) in there.all::<serde_json::Value>( ACCOUNT_PUBLIC )? {
		let ( account , number ) = crate::owner::read_place( &place )?;
		if accounts.contains( &account ) && here.get( ACCOUNT_PUBLIC , &place )? == Some( own ) {
			same.insert( ( account , number ) );
		}
	}
	Ok( same )
}
