use std::collections::{ BTreeMap , BTreeSet , HashMap };
use std::fs;
use std::mem;
use std::path::{ Path , PathBuf };
use std::sync::{ Arc , PoisonError , RwLock , RwLockReadGuard };
use std::time::Duration;

use anyhow::{ Context as _ , Result , bail };
use jiff::Timestamp;
use serde::{ Deserialize , Serialize };

use super::app_rights::purge_rights;
use super::leaving::purge_gone;
use super::limits::OwnLimits;
use super::linked::purge_links;
use super::{ Account , People , Secrets , looks , read_person };
use crate::collections::{ Collections , Offline };
use crate::config::edit::{ self , New };
use crate::config::reader::{ Reader , Section };
use crate::config::units::{ DAY , GB , HOUR , MB };
use crate::disk::{ write_new , write_over };
use crate::encryption::{ HostKeys , InstanceKeys , Uuid };
use crate::hooks::{ self , Hook , Webhook };
use crate::json::Json;
use crate::locks::Locks;
use crate::owner;
use crate::pick::Follows;
use crate::reports;
use crate::store::{
	ACCOUNTS , Database , INSTANCES , LAST_OPENED , PEOPLE , Tx , instance_dir , private_folder ,
};
use crate::usage;
use crate::wire::Failure;
use crate::yaml::{ self , Value };
use crate::{ log , names };

/// One set of people with data of their own.
#[ derive( Debug ) ]
pub struct Instance {
	pub id: Uuid ,
	names: RwLock<Names> ,
	pub database: Database ,
	pub keys: InstanceKeys ,
	pub collections: Collections ,
	pub locks: Locks ,
	pub secrets: Secrets ,
	limits: RwLock<OwnLimits> ,
	webhooks: RwLock<Arc<BTreeMap<String , Webhook>>> ,
	hooks: RwLock<Arc<BTreeMap<String , Hook>>> ,
	/// What the owner's pick means for those who are in it.
	follows: RwLock<Arc<Follows>> ,
	offline: WhileAway ,
	/// Whether it is the one in which new versions are checked. People do not see it.
	pub is_test: bool ,
}

/// What the owner can change of an instance while it is open.
#[ derive( Clone , Debug , Default ) ]
struct Names {
	name: String ,
	short_name: String ,
	former: Vec<String> ,
	removed: Option<Timestamp> ,
}

impl Names {
	fn new( name: String , short_name: String ) -> Self {
		Self { name , short_name , ..Self::default() }
	}
}

impl Instance {
	fn names( &self ) -> RwLockReadGuard<'_ , Names> {
		// Each change is one step, so a panic leaves nothing half done.
		self.names.read().unwrap_or_else( PoisonError::into_inner )
	}

	fn rename( &self , change: impl FnOnce( &mut Names ) ) {
		change( &mut self.names.write().unwrap_or_else( PoisonError::into_inner ) );
	}

	#[ must_use ]
	pub fn name( &self ) -> String {
		self.names().name.clone()
	}

	/// What it is called in an address and in the file of an app.
	#[ must_use ]
	pub fn short_name( &self ) -> String {
		self.names().short_name.clone()
	}

	/// Whether an address means it, also with a short name from before a rename.
	#[ must_use ]
	pub fn answers_to( &self , short_name: &str ) -> bool {
		let names = self.names();
		names.short_name == short_name || names.former.iter().any( |one| one == short_name )
	}

	/// What everybody in it has, where it differs from the host.
	pub( super ) fn limits( &self ) -> OwnLimits {
		self.limits.read().unwrap_or_else( PoisonError::into_inner ).clone()
	}

	pub( super ) fn set_limits( &self , limits: OwnLimits ) {
		*self.limits.write().unwrap_or_else( PoisonError::into_inner ) = limits;
	}

	/// Its outgoing webhooks, by the name.
	pub( crate ) fn webhooks( &self ) -> Arc<BTreeMap<String , Webhook>> {
		Arc::clone( &self.webhooks.read().unwrap_or_else( PoisonError::into_inner ) )
	}

	pub( crate ) fn set_webhooks( &self , webhooks: BTreeMap<String , Webhook> ) {
		*self.webhooks.write().unwrap_or_else( PoisonError::into_inner ) = Arc::new( webhooks );
	}

	/// Its incoming ones, by the name.
	pub( crate ) fn hooks( &self ) -> Arc<BTreeMap<String , Hook>> {
		Arc::clone( &self.hooks.read().unwrap_or_else( PoisonError::into_inner ) )
	}

	pub( crate ) fn set_hooks( &self , hooks: BTreeMap<String , Hook> ) {
		*self.hooks.write().unwrap_or_else( PoisonError::into_inner ) = Arc::new( hooks );
	}

	pub( crate ) fn follows( &self ) -> Arc<Follows> {
		Arc::clone( &self.follows.read().unwrap_or_else( PoisonError::into_inner ) )
	}

	pub( crate ) fn set_follows( &self , follows: Follows ) {
		*self.follows.write().unwrap_or_else( PoisonError::into_inner ) = Arc::new( follows );
	}

	/// What its devices may do while the host is away.
	pub( crate ) fn offline( &self ) -> WhileAway {
		self.offline
	}

	/// When it was removed. Until it comes back, or goes for good, nobody gets to it.
	#[ must_use ]
	pub fn removed( &self ) -> Option<Timestamp> {
		self.names().removed
	}

	/// One that is in a folder of its own and that no host has, such as that of an export.
	pub( crate ) fn at( folder: &Path , ( id , name ): ( Uuid , &str ) , keys: &HostKeys ) -> Result<Self> {
		let keys = keys.instance( id );
		let database = Database::open_instance( folder , id , &keys )?;
		let collections =
			Collections::open( instance_dir( folder , id ).join( "collections" ) , &database )?;
		Ok( Self {
			id ,
			names: RwLock::new( Names::new( name.to_owned() , short_of( name ) ) ) ,
			database ,
			keys ,
			collections ,
			locks: Locks::default() ,
			secrets: Secrets::default() ,
			limits: RwLock::default() ,
			webhooks: RwLock::default() ,
			hooks: RwLock::default() ,
			follows: RwLock::default() ,
			offline: WhileAway::default() ,
			is_test: false ,
		})
	}

	/// How every caller sees it.
	pub( crate ) fn to_json( &self ) -> Json {
		Json::object( [
			( "id" , self.id.into() ) ,
			( "name" , self.name().into() ) ,
			( "short_name" , self.short_name().into() ) ,
		])
	}
}

/// What `host.db` has of an instance. The rest is in the instance's own
/// `config.yaml`.
#[ derive( Clone , Debug , Default , PartialEq , Eq , Serialize , Deserialize ) ]
pub( super ) struct Record {
	pub short_name: String ,
	#[ serde( default ) ]
	pub is_test: bool ,
	/// The short names that it had before. They still lead to it, and nothing else gets them.
	#[ serde( default ) ]
	pub former: Vec<String> ,
	/// When it was removed, if it can still come back.
	#[ serde( default ) ]
	pub removed: Option<Timestamp> ,
}

impl Record {
	pub fn new( short_name: String ) -> Self {
		Self { short_name , ..Self::default() }
	}
}

/// What the devices of an instance may do while the host is away.
#[ derive( Clone , Copy , Debug , PartialEq , Eq ) ]
pub( crate ) struct WhileAway {
	pub mode: Offline ,
	/// How much one device keeps, in bytes.
	pub max_size: u64 ,
	/// For how long that opens after the host answered last.
	pub keep_for: Duration ,
}

impl Default for WhileAway {
	fn default() -> Self {
		Self { mode: Offline::default() , max_size: 500 * MB , keep_for: 7 * DAY }
	}
}

impl WhileAway {
	fn read( section: &Section<'_> ) -> Self {
		let usual = Self::default();
		let found = Self {
			mode: Offline::read( section , "mode" , usual.mode ) ,
			max_size: section.size( "max_size" , usual.max_size , MB , 10 * GB ) ,
			keep_for: section.duration( "keep_for" , usual.keep_for , HOUR , 400 * DAY ) ,
		};
		section.finish();
		found
	}

	pub fn to_json( self ) -> Json {
		Json::object( [
			( "mode" , self.mode.as_str().into() ) ,
			( "max_size" , self.max_size.into() ) ,
			// In seconds.
			( "keep_for" , self.keep_for.as_secs().into() ) ,
		])
	}
}

/// Reads the limits and what goes on while the host is away from the text of a `config.yaml`.
fn read_settings( text: &str ) -> Result<( OwnLimits , WhileAway )> {
	let node = yaml::parse( text )?;
	let reader = Reader::default();
	let top = reader.open( "" , Some( &node ) );
	let limits = OwnLimits::read( &top.child( "limits" ) );
	let offline = WhileAway::read( &top.child( "offline" ) );
	let ( _ , problems ) = reader.finish();
	if problems.is_empty() {
		return Ok( ( limits , offline ) );
	}
	let lines: Vec<_> = problems.iter().map( ToString::to_string ).collect();
	bail!( "{}" , lines.join( "; " ) )
}

/// Every instance that the host knows.
pub( crate ) fn instance_ids( tx: &Tx ) -> Result<Vec<Uuid>> {
	let places = tx.places( INSTANCES , &[] , None , usize::MAX )?;
	places.iter().map( |place| Ok( Uuid::from_slice( place )? ) ).collect()
}

/// The same, with when each was removed that can still come back.
pub( crate ) fn instances_there( tx: &Tx ) -> Result<BTreeMap<Uuid , Option<Timestamp>>> {
	let all = tx.all::<Record>( INSTANCES )?.into_iter();
	all.map( |( place , record )| Ok( ( Uuid::from_slice( &place )? , record.removed ) ) ).collect()
}

impl People {
	/// Finds an instance. One that was removed is not there.
	///
	/// # Panics
	///
	/// If another thread panicked while it changed the list.
	#[ must_use ]
	pub fn instance( &self , id: Uuid ) -> Option<Arc<Instance>> {
		self.instances
			.read()
			.expect( "nothing panics with this lock" )
			.get( &id )
			.cloned()
			.filter( |one| one.removed().is_none() )
	}

	/// Every instance, with the one for tests and those that were removed and can come back.
	pub( crate ) fn instances( &self ) -> Vec<Arc<Instance>> {
		let instances = self.instances.read().expect( "nothing panics with this lock" );
		instances.values().cloned().collect()
	}

	/// Every instance that people can be in, by its short name.
	///
	/// # Panics
	///
	/// As `instance`.
	#[ must_use ]
	pub fn instance_names( &self ) -> BTreeMap<String , Uuid> {
		let instances = self.instances.read().expect( "nothing panics with this lock" );
		let real = instances.values().filter( |one| !one.is_test && one.removed().is_none() );
		real.map( |one| ( one.short_name() , one.id ) ).collect()
	}

	/// What the file of an app can call an instance: also the short names from before, and those
	/// of the instances that can come back.
	pub( crate ) fn known_names( &self ) -> BTreeMap<String , Uuid> {
		let mut known = BTreeMap::new();
		for one in self.instances().iter().filter( |one| !one.is_test ) {
			let names = one.names();
			known.extend( names.former.iter().map( |name| ( name.clone() , one.id ) ) );
			known.insert( names.short_name.clone() , one.id );
		}
		known
	}

	pub( super ) fn add_instance( &self , instance: Instance ) {
		let mut instances = self.instances.write().expect( "nothing panics with this lock" );
		instances.insert( instance.id , Arc::new( instance ) );
	}

	/// Opens every instance in `host.db`, and copies the short names from their
	/// files.
	pub( super ) fn open_instances( &self ) -> Result<()> {
		let mut taken = HashMap::new();
		for ( place , record ) in self.database.view( |tx| tx.all::<Record>( INSTANCES ) )? {
			let id = Uuid::from_slice( &place )?;
			let mut instance = self.open_instance( id )?;
			if record.is_test {
				instance.is_test = true;
				self.add_instance( instance );
				continue;
			}
			let short_name = instance.short_name();
			let mut new = Record { short_name , ..record.clone() };
			if record.short_name != new.short_name {
				new.former.push( record.short_name.clone() );
				new.former.retain( |name| *name != new.short_name );
			}
			for name in new.former.iter().chain( [ &new.short_name ] ) {
				if let Some( other ) = taken.insert( name.clone() , id ) {
					bail!( "the instances {other} and {id} both have the short name {name}" );
				}
			}
			if new != record {
				// Nobody else can have changed it, because the host only starts now.
				self.database.update( |tx| tx.replace( INSTANCES , &place , &new ) )?;
			}
			instance.rename( |names| ( names.former , names.removed ) = ( new.former , new.removed ) );
			self.add_instance( instance );
		}
		Ok( () )
	}

	pub( crate ) fn instance_file( &self , id: Uuid ) -> PathBuf {
		instance_dir( &self.settings.data_dir , id ).join( "config.yaml" )
	}

	fn open_instance( &self , id: Uuid ) -> Result<Instance> {
		let path = self.instance_file( id );
		let ( ( name , short_name ) , mut secrets , ( limits , offline ) , ( webhooks , hooks ) ) =
			fs::read_to_string( &path )
				.map_err( anyhow::Error::from )
				.and_then( |text| {
					let ( names , secrets ) = ( read_names( &text )? , Secrets::read( &text )? );
					Ok( ( names , secrets , read_settings( &text )? , hooks::read( &text )? ) )
				})
				.with_context( || path.display().to_string() )?;
		// With one app and one instance, the owner has one file.
		if let Some( pack ) = &self.settings.pack {
			let path = pack.config_file();
			secrets = fs::read_to_string( path )
				.map_err( anyhow::Error::from )
				.and_then( |text| Secrets::read( &text ) )
				.with_context( || path.display().to_string() )?;
		}
		let keys = self.keys.instance( id );
		let database = Database::open_instance( &self.settings.data_dir , id , &keys )?;
		let folder = instance_dir( &self.settings.data_dir , id ).join( "collections" );
		let collections = Collections::open( folder , &database )?;
		let locks = Locks::default();
		Ok( Instance {
			id ,
			names: RwLock::new( Names::new( name , short_name ) ) ,
			database ,
			keys ,
			collections ,
			locks ,
			secrets ,
			limits: RwLock::new( limits ) ,
			webhooks: RwLock::new( Arc::new( webhooks ) ) ,
			hooks: RwLock::new( Arc::new( hooks ) ) ,
			follows: RwLock::default() ,
			offline ,
			is_test: false ,
		})
	}

	/// Makes the folder and the database of a new instance. Nobody is in it, and
	/// `host.db` does not know it yet.
	pub( super ) fn make_instance( &self , name: &str ) -> Result<Instance> {
		self.make_instance_as( Uuid::random() , name )
	}

	/// A short name for a name, that no instance but `own` has or had.
	fn free_short_name( &self , name: &str , own: Option<Uuid> ) -> String {
		let known = self.known_names();
		let is_free = |short: &String| known.get( short ).is_none_or( |id| Some( *id ) == own );
		let short = short_of( name );
		let mut more = ( 2.. ).map( |number| format!( "{short}-{number}" ) );
		if is_free( &short ) { short } else { more.find( is_free ).unwrap_or_default() }
	}

	/// The same with the UUID that it had on another host.
	pub( super ) fn make_instance_as( &self , id: Uuid , name: &str ) -> Result<Instance> {
		let make = || {
			private_folder( &instance_dir( &self.settings.data_dir , id ) )?;
			// A text in JSON is one in YAML too.
			let mut text = format!( "name: {}\n" , Json::from( name ) );
			let short_name = self.free_short_name( name , None );
			if short_name != short_of( name ) {
				text += &format!( "short_name: {short_name}\n" );
			}
			write_new( &self.instance_file( id ) , text.as_bytes() )?;
			self.open_instance( id )
		};
		make().inspect_err( |_| self.remove_instance( id ) )
	}

	/// Makes another instance. Nobody is in it yet.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn new_instance( &self , name: &str ) -> Result<Arc<Instance>> {
		let _one_at_a_time = self.setup.lock().unwrap_or_else( PoisonError::into_inner );
		let made = self.make_instance( name )?;
		let id = made.id;
		let record = Record::new( made.short_name() );
		if let Err( error ) = self.database.update( |tx| tx.put( INSTANCES , id.as_bytes() , &record ) ) {
			drop( made );
			self.remove_instance( id );
			return Err( error );
		}
		self.add_instance( made );
		self.instance( id ).context( "it was just made" )
	}

	/// How many people have an account in an instance.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn people_in( &self , instance: Uuid ) -> Result<usize> {
		let all = self.database.view( |tx| tx.all::<Account>( ACCOUNTS ) )?.into_iter();
		let own = all.filter( |( _ , one )| one.instance == instance && !one.is_guest() );
		Ok( own.map( |( _ , account )| account.person ).collect::<BTreeSet<_>>().len() )
	}

	/// Finds an instance by its short name, or by its name if only one is called that.
	pub( super ) fn find_instance( &self , name: &str ) -> Option<Arc<Instance>> {
		let all = self.instances();
		if let Some( found ) = all.iter().find( |one| one.short_name() == name ) {
			return Some( Arc::clone( found ) );
		}
		let mut named = all.into_iter().filter( |one| one.name().eq_ignore_ascii_case( name ) );
		named.next().filter( |_| named.next().is_none() )
	}

	/// Gives an instance another name, and the short name that goes with it. The one before
	/// keeps leading to it.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn rename_instance( &self , instance: &Instance , name: &str ) -> Result<()> {
		let _one_at_a_time = self.setup.lock().unwrap_or_else( PoisonError::into_inner );
		let short_name = self.free_short_name( name , Some( instance.id ) );
		let path = self.instance_file( instance.id );
		let text = fs::read_to_string( &path )?;
		let text = edit::change( &text , &[ "name" ] , Some( &New::Text( name.to_owned() ) ) )?;
		let given = ( short_name != short_of( name ) ).then( || New::Text( short_name.clone() ) );
		let text = edit::change( &text , &[ "short_name" ] , given.as_ref() )?;
		// A start after this one alone finds the short name in the file, and keeps the old one.
		write_over( &path , text.as_bytes() )?;
		let new = self.database.update( |tx| {
			let place = instance.id.as_bytes();
			let mut record: Record = tx.get( INSTANCES , place )?.context( "an instance is gone" )?;
			record.former.push( mem::replace( &mut record.short_name , short_name ) );
			record.former.retain( |one| *one != record.short_name );
			tx.put( INSTANCES , place , &record )?;
			Ok( record )
		})?;
		instance.rename( |names| {
			name.clone_into( &mut names.name );
			( names.short_name , names.former ) = ( new.short_name , new.former );
		});
		Ok( () )
	}

	/// Puts an instance out of reach, with everyone and everything in it.
	///
	/// # Errors
	///
	/// Those of the disk, and `not_possible` for the last one.
	pub fn put_away( &self , instance: &Instance , now: Timestamp ) -> Result<()> {
		let _one_at_a_time = self.setup.lock().unwrap_or_else( PoisonError::into_inner );
		if self.instance_names().into_values().all( |id| id == instance.id ) {
			return Err( Failure::not_possible( "The host needs at least one instance." ).into() );
		}
		self.mark_removed( instance , Some( now ) )?;
		self.page_keys.keep( |_ , reach| reach.instance != instance.id );
		Ok( () )
	}

	/// Brings one back that was put away.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn bring_back( &self , instance: &Instance ) -> Result<()> {
		self.mark_removed( instance , None )
	}

	/// Leaves it as it was at another time: put away since then, or not.
	pub( crate ) fn mark_removed(
		&self ,
		instance: &Instance ,
		removed: Option<Timestamp> ,
	) -> Result<()> {
		self.database.update( |tx| {
			let place = instance.id.as_bytes();
			let record: Record = tx.get( INSTANCES , place )?.context( "an instance is gone" )?;
			tx.put( INSTANCES , place , &Record { removed , ..record } )
		})?;
		instance.rename( |names| names.removed = removed );
		self.settle_links()
	}

	/// Deletes an instance for good that was put away, with its accounts and their keys.
	///
	/// # Errors
	///
	/// Those of the disk.
	///
	/// # Panics
	///
	/// As `instance`.
	pub fn purge_instance( &self , instance: &Instance ) -> Result<()> {
		let id = instance.id;
		self.database.update( |tx| {
			for ( place , account ) in tx.all::<Account>( ACCOUNTS )? {
				if account.instance != id {
					continue;
				}
				looks::hand_on( tx , account.person , Uuid::from_slice( &place )? )?;
				tx.delete( ACCOUNTS , &place )?;
				let whose = read_person( tx , account.person )?.whose( account.person );
				owner::forget_account( tx , whose , Uuid::from_slice( &place )? )?;
				tx.delete_all( LAST_OPENED , &place )?;
			}
			purge_gone( tx , id )?;
			purge_rights( tx , id )?;
			usage::purge( tx , id )?;
			reports::purge( tx , id )?;
			purge_links( tx , id )?;
			tx.delete( INSTANCES , id.as_bytes() )
		})?;
		self.instances.write().expect( "nothing panics with this lock" ).remove( &id );
		self.remove_instance( id );
		self.settle_links()
	}

	/// Gives the instance in which new versions are checked, and the account of its only user, who
	/// nobody can sign in as. The first time it makes both.
	///
	/// # Errors
	///
	/// Those of the disk.
	///
	/// # Panics
	///
	/// As `instance`.
	pub fn test_user( &self ) -> Result<( Arc<Instance> , Uuid )> {
		let there = {
			let instances = self.instances.read().expect( "nothing panics with this lock" );
			instances.values().find( |one| one.is_test ).cloned()
		};
		if let Some( instance ) = there {
			let accounts = self.database.view( |tx| tx.all::<Account>( ACCOUNTS ) )?;
			let ( place , _ ) = accounts
				.iter()
				.find( |( _ , account )| account.instance == instance.id )
				.context( "the test instance has no user" )?;
			return Ok( ( instance , Uuid::from_slice( place )? ) );
		}
		let mut made = self.make_instance( "Test" )?;
		made.is_test = true;
		let ( id , person , account ) = ( made.id , Uuid::random() , Uuid::random() );
		let name = "Test".to_owned();
		let record = Record { is_test: true , ..Record::new( made.short_name() ) };
		let user =
			super::Person { name: name.clone() , setup_done: true , ..super::Person::default() };
		let role = "user".to_owned();
		let own = Account::new( person , id , name , role );
		self.database.update( |tx| {
			tx.put( INSTANCES , id.as_bytes() , &record )?;
			tx.put( PEOPLE , person.as_bytes() , &user )?;
			tx.put( ACCOUNTS , account.as_bytes() , &own )
		})?;
		self.add_instance( made );
		Ok( ( self.instance( id ).context( "it was just made" )? , account ) )
	}

	/// Makes an instance for a test, with nobody in it.
	#[ cfg( test ) ]
	pub( crate ) fn add_test_instance( &self ) -> Arc<Instance> {
		let made = self.make_instance( "Test" ).unwrap();
		let id = made.id;
		let record = Record::new( made.short_name() );
		self.database.update( |tx| tx.put( INSTANCES , id.as_bytes() , &record ) ).unwrap();
		self.add_instance( made );
		self.instance( id ).unwrap()
	}

	/// Saves an API key of an account, or deletes it.
	#[ cfg( test ) ]
	pub( crate ) fn set_test_key( &self , id: Uuid , account: Option<Uuid> ) {
		self.database
			.update( |tx| match account {
				Some( account ) => crate::api_keys::put_test_key( tx , id , account ) ,
				None => tx.delete( crate::store::API_KEYS , id.as_bytes() ).map( |_| () ) ,
			})
			.unwrap();
	}

	/// Saves an account with these keys, as if its owner had signed them.
	#[ cfg( test ) ]
	pub( crate ) fn add_test_account(
		&self ,
		id: Uuid ,
		instance: Uuid ,
		number: u64 ,
		sign: &crate::encryption::SignPublicKey ,
	) {
		use base64::Engine as _;
		let text = |raw: &[ u8 ]| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode( raw );
		let seal = crate::encryption::BoxKey::random().public();
		let public = serde_json::json!( {
			"account": id.to_string() ,
			"number": number ,
			"box": text( seal.as_bytes() ) ,
			"sign": text( sign.as_bytes() ) ,
		});
		let public = super::SignedText { text: public.to_string() , signature: String::new() };
		let account = Account {
			public: Some( public ) ,
			..Account::new( id , instance , "Test".to_owned() , super::ROLE_OWNER.to_owned() )
		};
		self.save_test_account( id , &account );
	}

	/// Gives an account a key to sign with.
	#[ cfg( test ) ]
	pub( crate ) fn set_test_signer(
		&self ,
		id: Uuid ,
		number: u64 ,
		sign: &crate::encryption::SignPublicKey ,
	) {
		use base64::Engine as _;
		let text = |raw: &[ u8 ]| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode( raw );
		let public = serde_json::json!( {
			"account": id.to_string() ,
			"number": number ,
			"box": text( crate::encryption::BoxKey::random().public().as_bytes() ) ,
			"sign": text( sign.as_bytes() ) ,
		});
		let public = super::SignedText { text: public.to_string() , signature: String::new() };
		let place = crate::owner::place_of( id , number );
		self.database
			.update( |tx| tx.replace( crate::store::ACCOUNT_PUBLIC , &place , &public ) )
			.unwrap();
	}

	/// Makes an account that is not the owner's, and has no keys.
	#[ cfg( test ) ]
	pub( crate ) fn add_test_member( &self , id: Uuid , instance: Uuid ) {
		let account = Account::new( id , instance , "Other".to_owned() , "user".to_owned() );
		self.save_test_account( id , &account );
	}

	/// Takes an account away, as if its person was removed.
	#[ cfg( test ) ]
	pub( crate ) fn remove_test_account( &self , id: Uuid ) {
		self.database.update( |tx| tx.delete( crate::store::ACCOUNTS , id.as_bytes() ) ).unwrap();
	}

	/// Makes the person of an account the owner of the host.
	#[ cfg( test ) ]
	pub( crate ) fn set_test_owner( &self , id: Uuid ) {
		let person =
			super::Person { name: "Owner".to_owned() , owner: true , ..super::Person::default() };
		self.database
			.update( |tx| tx.replace( crate::store::PEOPLE , id.as_bytes() , &person ) )
			.unwrap();
	}

	/// Saves an account and its person, who have the same ID.
	#[ cfg( test ) ]
	fn save_test_account( &self , id: Uuid , account: &Account ) {
		let person = super::Person { name: account.name.clone() , ..super::Person::default() };
		let save = |tx: &crate::store::WriteTx| {
			tx.replace( crate::store::PEOPLE , id.as_bytes() , &person )?;
			tx.replace( crate::store::ACCOUNTS , id.as_bytes() , account )
		};
		self.database.update( save ).unwrap();
	}

	/// Makes a second person with an account in an instance, which no verb can do yet.
	/// Gives a link that signs them in.
	#[ cfg( test ) ]
	pub( crate ) fn add_test_person( &self , instance: Uuid , name: &str ) -> super::links::Link {
		let id = Uuid::random();
		let person = super::Person {
			name: name.to_owned() ,
			setup_done: true ,
			..super::Person::default()
		};
		let account = Account::new( id , instance , name.to_owned() , "user".to_owned() );
		let save = |tx: &crate::store::WriteTx| {
			tx.put( crate::store::PEOPLE , id.as_bytes() , &person )?;
			tx.put( crate::store::ACCOUNTS , Uuid::random().as_bytes() , &account )
		};
		self.database.update( save ).unwrap();
		self.link_for( id )
	}

	/// Makes many people at once, with an account each and no way to sign in.
	#[ cfg( test ) ]
	pub( crate ) fn add_test_people( &self , instance: Uuid , names: &[ String ] ) {
		let save = |tx: &crate::store::WriteTx| {
			for name in names {
				let person = super::Person {
					name: name.clone() ,
					setup_done: true ,
					..super::Person::default()
				};
				let id = Uuid::random();
				let account = Account::new( id , instance , name.clone() , "user".to_owned() );
				tx.put( crate::store::PEOPLE , id.as_bytes() , &person )?;
				tx.put( crate::store::ACCOUNTS , Uuid::random().as_bytes() , &account )?;
			}
			Ok( () )
		};
		self.database.update( save ).unwrap();
	}

	/// Removes the files of an instance that could not be finished, or that goes for good.
	pub( super ) fn remove_instance( &self , id: Uuid ) {
		if let Err( error ) = fs::remove_dir_all( instance_dir( &self.settings.data_dir , id ) ) {
			log!( "[error] the folder of the instance {id} is still there: {error}" );
		}
	}
}

/// The short name that goes with a name.
fn short_of( name: &str ) -> String {
	names::short( name ).unwrap_or_else( || "instance".to_owned() )
}

/// Reads the name and the short name from an instance's `config.yaml`.
fn read_names( text: &str ) -> Result<( String , String )> {
	let top = yaml::parse( text )?;
	let entries = match &top.value {
		Value::Map( entries ) => entries.as_slice() ,
		_ => &[] ,
	};
	let find = |key: &str| {
		entries.iter().find( |entry| entry.key == key ).and_then( |entry| match &entry.node.value {
			Value::Text( text ) => Some( text.as_str() ) ,
			_ => None ,
		})
	};
	let name = find( "name" ).and_then( names::clean ).context( "name must be a name" )?;
	let short_name = match find( "short_name" ) {
		None => short_of( &name ) ,
		Some( given ) => names::short( given )
			.filter( |short| short == given )
			.context( "short_name can have only lowercase letters, digits and dashes" )? ,
	};
	Ok( ( name , short_name ) )
}
