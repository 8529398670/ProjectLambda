//! How much each person can use. A number is their own, or else that of their instance, or else
//! that of the host. The owner has no limits.

use std::collections::{ BTreeMap , HashMap };
use std::fs;
use std::sync::{ Mutex , PoisonError };
use std::time::{ Duration , Instant };

use anyhow::Result;
use serde::{ Deserialize , Serialize };

use super::leaving::rank_of;
use super::members::Found;
use super::roles::Role;
use super::sessions::still_signed_in;
use super::{ Account , Instance , People , ROLE_OWNER };
use crate::actions::size_of as size_of_actions;
use crate::attached::size_of_files;
use crate::collections::Collection;
use crate::config::PeopleLimits;
use crate::config::edit::{ self , New };
use crate::config::reader::Section;
use crate::config::units::{ self , GB , MB };
use crate::disk::write_over;
use crate::docs::{ size_of_copies , size_of_docs };
use crate::encryption::Uuid;
use crate::hooks::{ Hook , Webhook };
use crate::jobs::size_of as size_of_jobs;
use crate::json::Json;
use crate::links;
use crate::lists;
use crate::schedules::size_of as size_of_schedules;
use crate::store::{ ACCOUNTS , Tx };
use crate::wire::{ Call , Failure , Input };

/// One of the limits: its name, the least and the most that it can be, and whether it is a size.
struct Kind {
	name: &'static str ,
	least: u64 ,
	most: u64 ,
	is_size: bool ,
}

const KINDS: [ Kind; 6 ] = [
	Kind { name: "storage" , least: MB , most: 100_000 * GB , is_size: true } ,
	Kind { name: "requests" , least: 30 , most: 1_000_000 , is_size: false } ,
	Kind { name: "running" , least: 1 , most: 1000 , is_size: false } ,
	Kind { name: "queue" , least: 1 , most: 1000 , is_size: false } ,
	Kind { name: "memory" , least: 128 * MB , most: 1000 * GB , is_size: true } ,
	Kind { name: "cpu" , least: 1 , most: 1024 , is_size: false } ,
];

/// The limits that somebody has set, by their names. The rest come from further up.
#[ derive( Clone , Debug , Default , PartialEq , Eq , Serialize , Deserialize ) ]
#[ serde( transparent ) ]
pub( crate ) struct OwnLimits( BTreeMap<String , u64> );

impl OwnLimits {
	/// Reads the section of a `config.yaml`.
	pub fn read( section: &Section<'_> ) -> Self {
		let mut found = BTreeMap::new();
		for Kind { name , least , most , is_size } in KINDS {
			if section.has( name ) {
				let value = if is_size {
					section.size( name , least , least , most )
				} else {
					section.number( name , least , least , most )
				};
				found.insert( name.to_owned() , value );
			}
		}
		section.finish();
		Self( found )
	}

	/// Reads those of an input. One that is null or missing comes from further up.
	pub fn from_input( input: &Input ) -> Result<Self , Failure> {
		let sent = Input::from( input.object( "limits" )?.clone() );
		let mut found = BTreeMap::new();
		for Kind { name , least , most , .. } in KINDS {
			let value = match sent.value( name ) {
				None | Some( Json::Null ) => continue ,
				Some( _ ) => sent.optional_number( name )?.unwrap_or_default() ,
			};
			if !( least..=most ).contains( &value ) {
				let problem = format!( "It can be from {least} to {most}." );
				return Err( Failure::bad_input( name , &problem ) );
			}
			found.insert( name.to_owned() , value );
		}
		Ok( Self( found ) )
	}

	/// The first that is more than what somebody can give.
	fn above( &self , most: &PeopleLimits ) -> Option<&'static str> {
		let is_above = |name| self.0.get( name ).is_some_and( |value| *value > value_of( most , name ) );
		KINDS.iter().map( |kind| kind.name ).find( |name| is_above( name ) )
	}

	fn over( &self , usual: &PeopleLimits ) -> PeopleLimits {
		let of = |name| self.0.get( name ).copied().unwrap_or_else( || value_of( usual , name ) );
		let number = |name| usize::try_from( of( name ) ).unwrap_or( usize::MAX );
		PeopleLimits {
			memory: of( "memory" ) ,
			cpu: of( "cpu" ) ,
			running: number( "running" ) ,
			queue: number( "queue" ) ,
			storage: of( "storage" ) ,
			requests: of( "requests" ) ,
		}
	}

	fn to_json( &self ) -> Json {
		Json::object( KINDS.map( |kind| ( kind.name , self.0.get( kind.name ).copied().into() ) ) )
	}
}

fn value_of( limits: &PeopleLimits , name: &str ) -> u64 {
	match name {
		"memory" => limits.memory ,
		"cpu" => limits.cpu ,
		"running" => limits.running as u64 ,
		"queue" => limits.queue as u64 ,
		"requests" => limits.requests ,
		_ => limits.storage ,
	}
}

fn show( limits: &PeopleLimits ) -> Json {
	Json::object( KINDS.map( |kind| ( kind.name , value_of( limits , kind.name ).into() ) ) )
}

/// What an account takes in its instance, in bytes.
#[ derive( Clone , Copy , Debug , Default ) ]
struct Stored {
	docs: u64 ,
	trash: u64 ,
	copies: u64 ,
	files: u64 ,
	jobs: u64 ,
}

impl Stored {
	fn read( tx: &Tx , account: Uuid ) -> Result<Self> {
		let ( docs , trash ) = size_of_docs( tx , account )?;
		Ok( Self {
			docs ,
			trash ,
			// What can be undone is an earlier state too.
			copies: size_of_copies( tx , account )?
				+ size_of_actions( tx , account )?
				+ lists::size_of( tx , account )?
				+ links::size_of( tx , account )? ,
			files: size_of_files( tx , account )? ,
			jobs: size_of_jobs( tx , account )? + size_of_schedules( tx , account )? ,
		})
	}

	fn sum( self ) -> u64 {
		self.docs + self.trash + self.copies + self.files + self.jobs
	}
}

/// What each account takes at most. All that is added counts at once. What goes is only noticed
/// when it is counted anew, which happens before anyone is told that nothing is left.
#[ derive( Debug , Default ) ]
pub( super ) struct Sizes( Mutex<HashMap<Uuid , Size>> );

#[ derive( Clone , Copy , Debug ) ]
struct Size {
	used: u64 ,
	counted: Instant ,
	took: Duration ,
}

/// Counting that takes longer than this is not done again at once.
const QUICK: Duration = Duration::from_millis( 5 );
/// It then waits this many times as long as it took. So whoever is at their limit and keeps trying
/// takes a small part of the time that the others in the instance have to save something.
const REST: u32 = 20;

impl Size {
	fn is_fresh( &self ) -> bool {
		self.took > QUICK && self.counted.elapsed() < self.took * REST
	}
}

impl Sizes {
	fn with<T>( &self , work: impl FnOnce( &mut HashMap<Uuid , Size> ) -> T ) -> T {
		// A panic cannot leave a number half written.
		work( &mut self.0.lock().unwrap_or_else( PoisonError::into_inner ) )
	}
}

impl People {
	/// The limits of an account, or none if it is the owner's.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn limits_of( &self , account: Uuid ) -> Result<Option<PeopleLimits>> {
		let found: Option<Account> =
			self.database.view( |tx| tx.get( ACCOUNTS , account.as_bytes() ) )?;
		let Some( found ) = found else { return Ok( Some( self.settings.limits.clone() ) ) };
		if found.role == ROLE_OWNER {
			return Ok( None );
		}
		Ok( Some( found.limits.over( &self.usual_limits( found.instance ) ) ) )
	}

	/// Whether something in these limits is more than everybody in an instance has.
	pub( super ) fn is_above_usual( &self , limits: &OwnLimits , instance: Uuid ) -> bool {
		limits.above( &self.usual_limits( instance ) ).is_some()
	}

	/// Those that everybody in an instance has who has no own.
	fn usual_limits( &self , instance: Uuid ) -> PeopleLimits {
		let found = self.instance( instance ).map( |one| one.limits() ).unwrap_or_default();
		found.over( &self.settings.limits )
	}

	/// Checks that an account can store this much more, and counts it.
	pub( crate ) fn take_storage( &self , tx: &Tx , account: Uuid , more: u64 ) -> Result<()> {
		let Some( limits ) = self.limits_of( account )? else { return Ok( () ) };
		let known = self.sizes.with( |sizes| sizes.get( &account ).copied() );
		let mut used = known.map_or( u64::MAX , |known| known.used );
		if used.saturating_add( more ) > limits.storage {
			used = self.count( tx , account )?;
		}
		if used.saturating_add( more ) > limits.storage {
			return Err( Failure::storage_full( limits.storage )
				.with( "left" , limits.storage.saturating_sub( used ) )
				.into() );
		}
		self.add_storage( account , more );
		Ok( () )
	}

	/// The same for a collection that only lambdas write. All of it counts as the collection's, which
	/// can have as much as one person if its settings say nothing else.
	pub( crate ) fn take_storage_in(
		&self ,
		tx: &Tx ,
		collection: &Collection ,
		more: u64 ,
	) -> Result<()> {
		let most = self.storage_of( collection );
		let known = self.sizes.with( |sizes| sizes.get( &collection.id ).copied() );
		let mut used = known.map_or( u64::MAX , |known| known.used );
		if used.saturating_add( more ) > most {
			used = self.count( tx , collection.id )?;
		}
		if used.saturating_add( more ) > most {
			let left = most.saturating_sub( used );
			return Err( Failure::collection_full( most ).with( "left" , left ).into() );
		}
		self.add_storage( collection.id , more );
		Ok( () )
	}

	/// How much one person can store if nobody said anything else.
	pub( crate ) fn usual_storage( &self ) -> u64 {
		self.settings.limits.storage
	}

	/// How much a collection that only lambdas write can store.
	pub( crate ) fn storage_of( &self , collection: &Collection ) -> u64 {
		collection.storage.unwrap_or( self.settings.limits.storage )
	}

	/// How much is left of that.
	pub( crate ) fn storage_left_in(
		&self ,
		tx: &Tx ,
		collection: &Collection ,
		but: u64 ,
	) -> Result<u64> {
		let used = self.count( tx , collection.id )?;
		Ok( self.storage_of( collection ).saturating_sub( used.saturating_sub( but ) ) )
	}

	#[ cfg( test ) ]
	pub( crate ) fn limit_test_storage( &self , account: Uuid , most: u64 ) {
		let save = |tx: &crate::store::WriteTx| {
			let mut found: Account = tx.get( ACCOUNTS , account.as_bytes() )?.unwrap();
			found.limits.0.insert( "storage".to_owned() , most );
			tx.put( ACCOUNTS , account.as_bytes() , &found )
		};
		self.database.update( save ).unwrap();
	}

	/// Counts what an account has, unless that was just done and takes long.
	fn count( &self , tx: &Tx , account: Uuid ) -> Result<u64> {
		let known = self.sizes.with( |sizes| sizes.get( &account ).copied() );
		if let Some( known ) = known.filter( Size::is_fresh ) {
			return Ok( known.used );
		}
		let counted = Instant::now();
		let used = Stored::read( tx , account )?.sum();
		let size = Size { used , took: counted.elapsed() , counted: Instant::now() };
		self.sizes.with( |sizes| sizes.insert( account , size ) );
		Ok( used )
	}

	/// Counts what an account stored more and that is never refused.
	pub( crate ) fn add_storage( &self , account: Uuid , more: u64 ) {
		self.sizes.with( |sizes| {
			if let Some( size ) = sizes.get_mut( &account ) {
				size.used = size.used.saturating_add( more );
			}
		});
	}

	/// How much an account can still store, or nothing for the owner, whose only limit is the disk.
	pub( crate ) fn storage_left( &self , tx: &Tx , account: Uuid , but: u64 ) -> Result<Option<u64>> {
		let Some( limits ) = self.limits_of( account )? else { return Ok( None ) };
		let used = self.count( tx , account )?;
		Ok( Some( limits.storage.saturating_sub( used.saturating_sub( but ) ) ) )
	}

	/// Counts a request that came through a link, and says how long to wait after too many.
	pub( crate ) fn take_visit( &self , link: Uuid , visitor: &str ) -> Option<Duration> {
		let most = u32::try_from( self.settings.links.requests ).unwrap_or( u32::MAX );
		self.requests.take( "link" , &format!( "{link} {visitor}" ) , most , Instant::now() )
	}

	/// The same for a call of a lambda.
	pub( crate ) fn take_call_of( &self , link: Uuid ) -> Option<Duration> {
		self.link_calls.take( link , self.settings.links.calls , Instant::now() )
	}

	/// Has everything counted anew, which is done each night.
	pub fn count_anew( &self ) {
		self.sizes.with( HashMap::clear );
	}

	/// Sets the limits of somebody. The owner can set their own too.
	pub( super ) fn set_limits( &self , call: &Call , input: &Input ) -> Result<Json> {
		let ( from , limits ) = ( call.signed_in()? , OwnLimits::from_input( input )? );
		self.database.update( |tx| {
			still_signed_in( tx , from.session )?;
			let Found { id , mut account , own } = self.member_to_see( tx , from.person , input )?;
			let is_own = account.person == from.person && own == Role::Owner;
			if !is_own && !own.may_manage( rank_of( tx , &account )? ) || own < Role::InstanceAdmin {
				return Err( Failure::role_too_low().into() );
			}
			let most = self.usual_limits( account.instance );
			if own < Role::Owner
				&& let Some( name ) = limits.above( &most )
			{
				let problem = "Only the owner can give more than everybody here has.";
				return Err( Failure::bad_input( name , problem ).into() );
			}
			account.limits = limits;
			tx.put( ACCOUNTS , id.as_bytes() , &account )
		})?;
		Ok( Json::Null )
	}

	/// Shows the limits of an instance, and those of the host.
	pub( super ) fn show_limits( &self , call: &Call , input: &Input ) -> Result<Json> {
		let instance = super::joining::read_uuid( input , "instance" )?;
		let from = call.signed_in()?.person;
		self.database.view( |tx| self.managing( tx , from , instance ) )?;
		let own = self.instance( instance ).map( |one| one.limits() ).unwrap_or_default();
		Ok( Json::object( [ ( "limits" , own.to_json() ) , ( "usual" , show( &self.settings.limits ) ) ] ) )
	}

	/// Sets the limits that everybody in an instance has.
	pub( super ) fn save_limits( &self , call: &Call , input: &Input ) -> Result<Json> {
		let id = super::joining::read_uuid( input , "instance" )?;
		let limits = OwnLimits::from_input( input )?;
		let from = call.signed_in()?.person;
		let role = self.database.view( |tx| self.managing( tx , from , id ) )?;
		if role < Role::InstanceAdmin {
			return Err( Failure::role_too_low().into() );
		}
		if role < Role::Owner
			&& let Some( name ) = limits.above( &self.settings.limits )
		{
			let problem = "Only the owner can give more than the host does.";
			return Err( Failure::bad_input( name , problem ).into() );
		}
		let instance = self.instance( id );
		let instance =
			instance.ok_or_else( || Failure::not_found( "There is no such instance." ) )?;
		self.write_limits( &instance , limits )?;
		Ok( Json::Null )
	}

	fn write_limits( &self , instance: &Instance , limits: OwnLimits ) -> Result<()> {
		let _one_at_a_time = self.setup.lock().unwrap_or_else( PoisonError::into_inner );
		let path = self.instance_file( instance.id );
		let mut text = fs::read_to_string( &path )?;
		for Kind { name , is_size , .. } in KINDS {
			let new = limits.0.get( name ).map( |value| {
				New::Plain( if is_size { units::size_text( *value ) } else { value.to_string() } )
			});
			text = edit::change( &text , &[ "limits" , name ] , new.as_ref() )?;
		}
		write_over( &path , text.as_bytes() )?;
		instance.set_limits( limits );
		Ok( () )
	}

	/// Saves an outgoing webhook of an instance in its `config.yaml`, or removes it.
	pub( crate ) fn write_webhook(
		&self ,
		instance: &Instance ,
		name: &str ,
		webhook: Option<Webhook> ,
	) -> Result<()> {
		let _one_at_a_time = self.setup.lock().unwrap_or_else( PoisonError::into_inner );
		let path = self.instance_file( instance.id );
		let text = fs::read_to_string( &path )?;
		let new = webhook.as_ref().map( |webhook| {
			let settings = webhook.settings().into_iter();
			New::Map( settings.map( |( key , value )| ( key.to_owned() , New::Text( value ) ) ).collect() )
		});
		let text = edit::change( &text , &[ "webhooks" , name ] , new.as_ref() )?;
		write_over( &path , text.as_bytes() )?;
		let mut all = BTreeMap::clone( &instance.webhooks() );
		match webhook {
			Some( webhook ) => all.insert( name.to_owned() , webhook ) ,
			None => all.remove( name ) ,
		};
		instance.set_webhooks( all );
		Ok( () )
	}

	/// The same for an incoming one.
	pub( crate ) fn write_hook(
		&self ,
		instance: &Instance ,
		name: &str ,
		hook: Option<Hook> ,
	) -> Result<()> {
		let _one_at_a_time = self.setup.lock().unwrap_or_else( PoisonError::into_inner );
		let path = self.instance_file( instance.id );
		let text = fs::read_to_string( &path )?;
		let new = hook.as_ref().map( Hook::settings );
		let text = edit::change( &text , &[ "hooks" , name ] , new.as_ref() )?;
		write_over( &path , text.as_bytes() )?;
		let mut all = BTreeMap::clone( &instance.hooks() );
		match hook {
			Some( hook ) => all.insert( name.to_owned() , hook ) ,
			None => all.remove( name ) ,
		};
		instance.set_hooks( all );
		Ok( () )
	}

	/// What the page of one person shows of what they use.
	pub( crate ) fn show_use( &self , instance: &Instance , account: Uuid ) -> Result<Json> {
		let found: Option<Account> =
			self.database.view( |tx| tx.get( ACCOUNTS , account.as_bytes() ) )?;
		let own = found.map( |account| account.limits ).unwrap_or_default();
		let stored = instance.database.view( |tx| Stored::read( tx , account ) )?;
		Ok( Json::object( [
			( "limits" , own.to_json() ) ,
			( "usual" , show( &self.usual_limits( instance.id ) ) ) ,
			( "used" , stored.sum().into() ) ,
			( "docs" , stored.docs.into() ) ,
			( "trash" , stored.trash.into() ) ,
			( "copies" , stored.copies.into() ) ,
			( "files" , stored.files.into() ) ,
			( "jobs" , stored.jobs.into() ) ,
		]))
	}

	/// How full the storage of an account is, in percent.
	pub( crate ) fn fullness( &self , instance: &Instance , account: Uuid ) -> Result<u64> {
		let Some( limits ) = self.limits_of( account )? else { return Ok( 0 ) };
		let known = self.sizes.with( |sizes| sizes.get( &account ).copied() );
		let used = match known {
			// It can be less by now, so it is counted anew before anybody is told.
			Some( Size { used , .. } ) if used < limits.storage / 10 * 9 => used ,
			_ => instance.database.view( |tx| self.count( tx , account ) )? ,
		};
		Ok( used.saturating_mul( 100 ) / limits.storage.max( 1 ) )
	}
}
