//! What follows from the owner's pick for everybody here, as far as the host has to do with it. The
//! devices read the pick themselves and hold the host to it.

use std::collections::{ BTreeSet , HashMap };
use std::sync::{ Arc , PoisonError };

use anyhow::Result;

use super::{ Account , Instance , People , Person , read_person };
use crate::encryption::Uuid;
use crate::json::Json;
use crate::owner::{ self , Whose };
use crate::pick::{ self , Counts , Follows , Level , Pick , Reaches , Recovery };
use crate::store::{ ACCOUNTS , PEOPLE , PERSON_RECOVERY , Tx , WriteTx };
use crate::wire::Input;
use crate::{ api_keys , docs };

/// How the pick names somebody: the owner by each account, and anybody else as a person.
fn named( account: Uuid , own: &Account , person: &Person ) -> Uuid {
	if person.owner { account } else { own.person }
}

/// Everybody in every instance, with how the pick names them.
fn everybody( tx: &Tx ) -> Result<Vec<( Uuid , Account , Uuid )>> {
	let mut people = HashMap::new();
	for ( place , person ) in tx.all::<Person>( PEOPLE )? {
		people.insert( Uuid::from_slice( &place )? , person );
	}
	let mut found = Vec::new();
	for ( place , account ) in tx.all::<Account>( ACCOUNTS )? {
		let id = Uuid::from_slice( &place )?;
		if let Some( person ) = people.get( &account.person ) {
			let name = named( id , &account , person );
			found.push( ( id , account , name ) );
		}
	}
	Ok( found )
}

/// What an instance follows with a pick. Nobody signed one for the test instance.
fn follows_of(
	pick: Option<&Pick> ,
	instance: &Instance ,
	everybody: &[ ( Uuid , Account , Uuid ) ] ,
) -> Follows {
	let Some( pick ) = pick.filter( |_| !instance.is_test ) else { return Follows::default() };
	let own = everybody.iter().filter( |( _ , account , _ )| account.instance == instance.id );
	let own = own.map( |( id , _ , name )| ( *id , pick.counts( instance.id , Some( *name ) ).into() ) );
	Follows::new( own.collect() , pick.counts( instance.id , None ).into() )
}

/// Somebody for whom another pick counts differently.
pub( crate ) struct Changed {
	/// How the pick names them.
	pub id: Uuid ,
	pub name: String ,
	pub from: Counts ,
	pub to: Counts ,
}

/// What another pick would change in one instance.
pub( crate ) struct Preview {
	pub instance: Arc<Instance> ,
	pub old: Follows ,
	pub new: Follows ,
	pub people: Vec<Changed> ,
	/// The names of the API keys that could open nothing any more.
	pub keys: Vec<String> ,
}

impl People {
	/// Saves a pick that the owner signed, and has everything follow it. Gives its level.
	pub( crate ) fn save_pick( &self , input: &Input ) -> Result<Level> {
		self.database.update( |tx| pick::save( tx , input ) )?;
		self.follow_pick()?;
		Ok( self.pick().and_then( |pick| pick.host().level ).unwrap_or_default() )
	}

	pub( crate ) fn preview_pick( &self , new: &Pick ) -> Result<Vec<Preview>> {
		let ( old , everybody ) = ( self.pick() , self.database.view( everybody )? );
		let ( keys , now ) = ( self.database.view( api_keys::all )? , self.time() );
		let shown = self.instances().into_iter().filter( |one| !one.is_test ).map( |instance| {
			let mut stops = Vec::new();
			for ( id , _ , name ) in
				everybody.iter().filter( |( _ , account , _ )| account.instance == instance.id )
			{
				let access = |pick: &Pick| pick.counts( instance.id , Some( *name ) ).key_access;
				let before = old.as_deref().map_or( Reaches::Chosen , access );
				if before != Reaches::None && access( new ) == Reaches::None {
					stops.extend( api_keys::names_for( &keys , *id , now ) );
				}
			}
			let here =
				everybody.iter().filter( |( _ , account , _ )| account.instance == instance.id );
			let people = here.map( |( _ , account , name )| {
				let count = |pick: &Pick| pick.counts( instance.id , Some( *name ) );
				Changed {
					id: *name ,
					name: account.name.clone() ,
					from: old.as_deref().map( count ).unwrap_or_default() ,
					to: count( new ) ,
				}
			});
			Preview {
				people: people.filter( |one| one.from != one.to ).collect() ,
				keys: stops ,
				old: follows_of( old.as_deref() , &instance , &everybody ) ,
				new: follows_of( Some( new ) , &instance , &everybody ) ,
				instance ,
			}
		});
		Ok( shown.collect() )
	}

	/// Everybody whom the owner can pick something for, by how the pick names them.
	pub( crate ) fn people_to_pick( &self ) -> Result<Json> {
		let mut found = HashMap::<Uuid , ( String , Vec<Json> )>::new();
		for ( _ , account , name ) in self.database.view( everybody )? {
			let instance = self.instance( account.instance ).filter( |one| !one.is_test );
			if let Some( instance ) = instance {
				let one =
					found.entry( name ).or_insert_with( || ( account.name.clone() , Vec::new() ) );
				one.1.push( instance.name().into() );
			}
		}
		let mut found: Vec<_> = found.into_iter().collect();
		found.sort_by( |( _ , ( one , _ ) ) , ( _ , ( other , _ ) )| one.cmp( other ) );
		let shown = found.into_iter().map( |( id , ( name , instances ) )| {
			Json::object( [
				( "id" , id.into() ) ,
				( "name" , name.into() ) ,
				( "instances" , Json::List( instances ) ) ,
			])
		});
		Ok( Json::List( shown.collect() ) )
	}

	/// What the owner picked, if anything.
	pub( crate ) fn pick( &self ) -> Option<Arc<Pick>> {
		self.pick.read().unwrap_or_else( PoisonError::into_inner ).clone()
	}

	/// What the pick says for a person in an instance, and whether that was picked for them alone.
	pub( super ) fn show_counts( &self , instance: Uuid , person: Uuid ) -> Json {
		let Some( pick ) = self.pick() else { return Json::Null };
		let ( own , usual ) = ( pick.counts( instance , Some( person ) ) , pick.counts( instance , None ) );
		Json::object( [
			( "host_access" , own.host_access.as_str().into() ) ,
			( "key_access" , own.key_access.as_str().into() ) ,
			( "owner_recovery" , own.owner_recovery.as_str().into() ) ,
			( "is_own" , ( own != usual ).into() ) ,
		])
	}

	/// Whether the owner can bring somebody back into their docs. One secret opens everything that
	/// a person has, so one instance that says no is enough.
	pub( super ) fn may_recover( &self , tx: &Tx , person: Uuid ) -> Result<bool> {
		let Some( pick ) = self.pick() else { return Ok( true ) };
		let accounts = tx.all::<Account>( ACCOUNTS )?;
		let mut own = accounts.iter().filter( |( _ , account )| account.person == person );
		Ok( own.all( |( _ , account )| {
			pick.counts( account.instance , Some( person ) ).owner_recovery == Recovery::On
		}))
	}

	/// Reads the pick again, and has everything follow it that is there: at the start, after a new
	/// pick, and after somebody came or went. What the host may no longer open, it forgets.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub( crate ) fn follow_pick( &self ) -> Result<()> {
		self.settle_guests()?;
		self.follow_the_pick()
	}

	/// The same where nobody came or went.
	pub( super ) fn follow_the_pick( &self ) -> Result<()> {
		let newest = self.database.view( pick::newest )?.map( |( pick , _ )| Arc::new( pick ) );
		let had_one = self.pick().is_some();
		self.pick.write().unwrap_or_else( PoisonError::into_inner ).clone_from( &newest );
		// Without one, nothing was ever different.
		if newest.is_none() && !had_one {
			return Ok( () );
		}
		let everybody = self.database.view( everybody )?;
		for instance in self.instances() {
			instance.set_follows( follows_of( newest.as_deref() , &instance , &everybody ) );
			self.close_escrow( &instance )?;
			self.close_keys( &instance )?;
		}
		self.forget_wraps( &everybody )
	}

	/// Has the host forget the keys that it may no longer have. Whoever they were of gets new ones.
	pub( crate ) fn close_escrow( &self , instance: &Instance ) -> Result<()> {
		let follows = instance.follows();
		let accounts = instance.database.view( |tx| docs::accounts_to_close( tx , &follows ) )?;
		// First, so that it is done again if the host stops before the keys are gone.
		self.database.update( |tx| {
			for account in accounts {
				if let Some( own ) = tx.get::<Account>( ACCOUNTS , account.as_bytes() )? {
					wants_new_key( tx , own.person )?;
				}
			}
			Ok( () )
		})?;
		if instance.database.view( |tx| docs::has_to_close( tx , &follows ) )? {
			let now = ( self.now )();
			instance.database.update( |tx| docs::close_escrow( tx , &follows , now ) )?;
		}
		Ok( () )
	}

	/// The API keys of an account that can open end-to-end docs, as far as the owner lets them.
	pub( crate ) fn api_keys_of( &self , account: Uuid ) -> Result<BTreeSet<Uuid>> {
		let now = self.time();
		self.database.view( |tx| api_keys::alive( tx , account , now ) )
	}

	/// Deletes what browsers sealed for API keys that are not there any more, or that the owner lets
	/// open nothing.
	pub( crate ) fn close_keys( &self , instance: &Instance ) -> Result<()> {
		if !instance.database.view( docs::has_subkeys )? {
			return Ok( () );
		}
		let ( follows , now ) = ( instance.follows() , self.time() );
		let mut good = BTreeSet::new();
		self.database.view( |tx| {
			for ( place , account ) in tx.all::<Account>( ACCOUNTS )? {
				let id = Uuid::from_slice( &place )?;
				if account.instance == instance.id && follows.keys_of( id ) != Reaches::None {
					let own = api_keys::alive( tx , id , now )?;
					good.extend( own.into_iter().map( |key| ( key , id ) ) );
				}
			}
			Ok( () )
		})?;
		instance
			.database
			.update( |tx| docs::forget_subkeys( tx , |key , account| good.contains( &( key , account ) ) ) )
	}

	/// Deletes what opens the docs of people for the owner, where the owner no longer wants that.
	fn forget_wraps( &self , everybody: &[ ( Uuid , Account , Uuid ) ] ) -> Result<()> {
		let people: BTreeSet<_> =
			everybody.iter().map( |( _ , account , _ )| account.person ).collect();
		let find = |tx: &Tx| {
			let mut ends = Vec::new();
			for person in &people {
				if owner::wrap_of( tx , *person )?.is_some() && !self.may_recover( tx , *person )? {
					ends.push( *person );
				}
			}
			Ok( ends )
		};
		if self.database.view( find )?.is_empty() {
			return Ok( () );
		}
		self.database.update( |tx| {
			// There can be another pick since.
			for person in find( tx )? {
				tx.delete( PERSON_RECOVERY , person.as_bytes() )?;
				wants_new_key( tx , person )?;
			}
			Ok( () )
		})
	}

	/// The newest number that a key of an account has.
	pub( crate ) fn number_of_key( &self , account: Uuid ) -> Result<Option<u64>> {
		Ok( self.account_keys( account )?.map( |keys| keys.number ) )
	}

	/// Every version of the pick as the devices get it, with what they know the owner's key by.
	pub( crate ) fn show_pick( &self ) -> Result<Json> {
		if self.pick().is_none() {
			return Ok( Json::Null );
		}
		self.database.view( |tx| {
			let versions = pick::all( tx )?.iter().map( pick::Signed::to_json ).collect();
			Ok( Json::object( [
				( "versions" , Json::List( versions ) ) ,
				( "owner_texts" , owner::owner_texts( tx )? ) ,
			]))
		})
	}
}

/// Has the next browser of somebody make a new secret, and with it new keys of their accounts.
fn wants_new_key( tx: &WriteTx , id: Uuid ) -> Result<()> {
	let person = read_person( tx , id )?;
	let whose: Whose = person.whose( id );
	let put_out = owner::key_number( tx , whose )?;
	tx.put( PEOPLE , id.as_bytes() , &Person { put_out , ..person } )
}
