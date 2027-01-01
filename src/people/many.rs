//! One change for many people at once. A preview says who will change, and who will not and why.
//! Saving names the hash of that preview, so nobody is changed who was not on it.

use std::collections::{ BTreeMap , BTreeSet };

use anyhow::Result;
use jiff::Timestamp;
use jiff::civil::Date;
use serde::{ Deserialize , Serialize };

use super::app_rights::Allowed;
use super::everyone::{ Filter , Opens };
use super::leaving::rank_of;
use super::limits::OwnLimits;
use super::roles::Role;
use super::sessions::still_signed_in;
use super::{ Account , People , read_person };
use crate::encryption::{ Uuid , hash_text };
use crate::json::Json;
use crate::lists;
use crate::store::{ ACCOUNTS , PEOPLE , PEOPLE_CHANGES , Tx , WriteTx };
use crate::wire::{ Call , Failure , Input };

/// How many can be changed at once.
const MOST: usize = 500;
/// For how long a change can be taken back, and how many of them are kept.
const KEPT_FOR: jiff::SignedDuration = jiff::SignedDuration::from_hours( 30 * 24 );
const KEPT: usize = 200;

/// What happens to each of them.
enum What {
	Role( Role ) ,
	End( Option<Date> ) ,
	Limits( OwnLimits ) ,
	App {
		app: Uuid ,
		open: bool ,
	} ,
	/// Out of one group, into another, or both. A browser signs it.
	Groups {
		out: Option<Uuid> ,
		into: Option<Uuid> ,
	} ,
	Remove ,
}

/// The parts of an account that can go back.
#[ derive( Clone , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
struct State {
	name: String ,
	role: String ,
	ends: Option<Date> ,
	ends_in: Option<String> ,
	paused: bool ,
	limits: OwnLimits ,
	/// Whether they are chosen for an app or switched off for it, by the app.
	#[ serde( default ) ]
	apps: BTreeMap<Uuid , Allowed> ,
}

/// A change that can be taken back.
#[ derive( Clone , Debug , Serialize , Deserialize ) ]
struct Done {
	person: Uuid ,
	at: Timestamp ,
	browser: String ,
	what: String ,
	/// By the account, before and after.
	states: BTreeMap<Uuid , ( State , State )> ,
	is_undone: bool ,
}

/// What a change would do now.
struct Outcome {
	will: Vec<( Uuid , Account )> ,
	/// With the reason.
	not: Vec<( Uuid , Option<Account> , &'static str )> ,
	hash: String ,
}

fn id_of( input: &Input , name: &str ) -> Result<Uuid , Failure> {
	let wrong = |_| Failure::bad_input( name , "This must be a UUID in lowercase." );
	input.text( name )?.parse().map_err( wrong )
}

fn maybe_id( input: &Input , name: &str ) -> Result<Option<Uuid> , Failure> {
	let is_there = input.optional_text( name )?.is_some_and( |text| !text.is_empty() );
	is_there.then( || id_of( input , name ) ).transpose()
}

impl What {
	fn read( input: &Input ) -> Result<Self , Failure> {
		let change = Input::from( input.object( "change" )?.clone() );
		Ok( match change.text( "what" )? {
			"role" => Self::Role( super::invites::read_role( Some( change.text( "role" )? ) )? ) ,
			"end" => {
				let wrong = |_| Failure::bad_input( "ends" , "A date is written as 2027-01-31." );
				let ends = change.optional_text( "ends" )?.filter( |text| !text.is_empty() );
				Self::End( ends.map( str::parse ).transpose().map_err( wrong )? )
			}
			"limits" => Self::Limits( OwnLimits::from_input( &change )? ) ,
			"app" => Self::App { app: id_of( &change , "app" )? , open: change.flag( "open" )? } ,
			"groups" => {
				let ( out , into ) = ( maybe_id( &change , "out" )? , maybe_id( &change , "into" )? );
				if out == into {
					return Err( Failure::bad_input(
						"into" ,
						"Pick a group, or two different ones." ,
					));
				}
				Self::Groups { out , into }
			}
			"remove" => Self::Remove ,
			_ => return Err( Failure::bad_input( "what" , "There is no such change." ) ) ,
		})
	}
}

impl State {
	fn of( tx: &Tx , id: Uuid , account: &Account , app: Option<Uuid> ) -> Result<Self> {
		let mut apps = BTreeMap::new();
		if let Some( app ) = app {
			apps.insert( app , Allowed::read( tx , app , account.instance , id )? );
		}
		Ok( Self {
			name: account.name.clone() ,
			role: account.role.clone() ,
			ends: account.ends ,
			ends_in: account.ends_in.clone() ,
			paused: account.paused ,
			limits: account.limits.clone() ,
			apps ,
		})
	}

	/// Changes in an account what differs between two states, if it still is as in the first.
	fn put( tx: &WriteTx , id: Uuid , account: &mut Account , from: &Self , to: &Self ) -> Result<bool> {
		let ends = |state: &Self| ( state.ends , state.ends_in.clone() );
		let is_same = ( from.name == to.name || account.name == from.name )
			&& ( from.role == to.role || account.role == from.role )
			&& ( ends( from ) == ends( to ) || ( account.ends , account.ends_in.clone() ) == ends( from ) )
			&& ( from.limits == to.limits || account.limits == from.limits );
		if !is_same {
			return Ok( false );
		}
		for ( app , allowed ) in &from.apps {
			if Allowed::read( tx , *app , account.instance , id )? != *allowed {
				return Ok( false );
			}
		}
		if from.name != to.name {
			account.name.clone_from( &to.name );
		}
		if from.role != to.role {
			account.role.clone_from( &to.role );
		}
		if ends( from ) != ends( to ) {
			( account.ends , account.ends_in , account.paused ) =
				( to.ends , to.ends_in.clone() , to.paused );
		}
		if from.limits != to.limits {
			account.limits = to.limits.clone();
		}
		for ( app , allowed ) in &to.apps {
			allowed.save( tx , *app , account.instance , id )?;
		}
		tx.put( ACCOUNTS , id.as_bytes() , account )?;
		Ok( true )
	}
}

impl People {
	/// The accounts that an input means: a list of them, or all that a filter finds.
	fn meant( &self , from: Uuid , input: &Input , opens: Opens<'_> ) -> Result<BTreeSet<Uuid>> {
		let found: BTreeSet<Uuid> = if input.value( "filter" ).is_some() {
			let filter = Filter::read( &Input::from( input.object( "filter" )?.clone() ) )?;
			self.places( from , &filter , opens )?.into_iter().collect()
		} else {
			let wrong = |_| Failure::bad_input( "accounts" , "Every account must be a UUID." );
			let all = input.optional_texts( "accounts" )?.unwrap_or_default();
			all.iter().map( |text| text.parse().map_err( wrong ) ).collect::<Result<_ , _>>()?
		};
		if found.is_empty() || found.len() > MOST {
			let problem = format!( "Pick from 1 to {MOST} people." );
			return Err( Failure::bad_input( "accounts" , &problem ).into() );
		}
		Ok( found )
	}

	/// Why somebody will not change, if so.
	fn keeps(
		&self ,
		tx: &Tx ,
		from: Uuid ,
		( id , account ): ( Uuid , &Account ) ,
		what: &What ,
	) -> Result<Option<&'static str>> {
		let Some( own ) = self.role_in( tx , from , account.instance )? else {
			return Ok( Some( "gone" ) );
		};
		let person = read_person( tx , account.person )?;
		let rank = rank_of( tx , account )?;
		if account.person == from {
			return Ok( Some( "self" ) );
		}
		if person.service {
			return Ok( Some( "service" ) );
		}
		if !own.may_manage( rank ) {
			return Ok( Some( "role_too_low" ) );
		}
		if account.is_guest() && !matches!( what , What::App { .. } | What::Groups { .. } ) {
			return Ok( Some( "guest" ) );
		}
		let same = |is_same: bool| Ok( is_same.then_some( "same" ) );
		match what {
			What::Role( role ) if !own.may_give( *role ) => Ok( Some( "role_too_low" ) ) ,
			What::Role( role ) => same( account.role == role.as_str() ) ,
			What::End( ends ) => same( account.ends == *ends && !account.paused ) ,
			What::Limits( _ ) if own < Role::InstanceAdmin => Ok( Some( "role_too_low" ) ) ,
			What::Limits( limits ) => {
				let is_above =
					own < Role::Owner && self.is_above_usual( limits , account.instance );
				if is_above { Ok( Some( "above" ) ) } else { same( account.limits == *limits ) }
			}
			// Admins can open everything.
			What::App { .. } if rank >= Role::Admin => Ok( Some( "is_admin" ) ) ,
			What::App { app , open } => {
				let now = Allowed::read( tx , *app , account.instance , id )?;
				same( now == now.changed( *open ) )
			}
			What::Groups { out , into } => {
				self.keeps_groups( tx , from , ( id , account ) , *out , *into )
			}
			What::Remove => Ok( None ) ,
		}
	}

	fn keeps_groups(
		&self ,
		tx: &Tx ,
		from: Uuid ,
		( id , account ): ( Uuid , &Account ) ,
		out: Option<Uuid> ,
		into: Option<Uuid> ,
	) -> Result<Option<&'static str>> {
		let Some( instance ) = self.instance( account.instance ) else { return Ok( Some( "gone" ) ) };
		let all = tx.all::<Account>( ACCOUNTS )?;
		let own = all.iter().filter( |( _ , one )| one.person == from && one.instance == instance.id );
		let own: Vec<_> =
			own.map( |( place , _ )| Uuid::from_slice( place ) ).collect::<Result<_ , _>>()?;
		instance.database.view( |tx| {
			let there = lists::groups_with_members( tx )?;
			let members = |group: Uuid| {
				let found = there.iter().find( |( one , .. )| *one == group );
				found.map( |( .. , members )| members.contains( &id ) )
			};
			for group in out.iter().chain( &into ) {
				if members( *group ).is_none() {
					return Ok( Some( "other_instance" ) );
				}
				let is_managed = lists::find( tx , *group )?
					.is_some_and( |( _ , list )| own.iter().any( |own| list.is_managed_by( *own ) ) );
				if !is_managed {
					return Ok( Some( "not_managed" ) );
				}
			}
			let is_out = out.is_none_or( |group| members( group ) == Some( false ) );
			let is_in = into.is_none_or( |group| members( group ) == Some( true ) );
			Ok( match ( out , is_out && is_in ) {
				( _ , true ) => Some( "same" ) ,
				// Moving is for whoever is in the first one.
				( Some( _ ) , _ ) if is_out => Some( "not_in_group" ) ,
				_ => None ,
			})
		})
	}

	fn outcome(
		&self ,
		tx: &Tx ,
		from: Uuid ,
		accounts: &BTreeSet<Uuid> ,
		what: &What ,
		input: &Input ,
		has_app: &dyn Fn( Uuid , Uuid ) -> bool ,
	) -> Result<Outcome> {
		let ( mut will , mut not ) = ( Vec::new() , Vec::new() );
		let mut said = crate::json::write_object( input.object( "change" )? );
		let mut refused = None;
		for id in accounts {
			let mut account: Option<Account> = tx.get( ACCOUNTS , id.as_bytes() )?;
			// Whoever is in an instance of somebody else is as good as not there.
			if let Some( one ) = &account
				&& let Err( error ) = self.managing( tx , from , one.instance )
			{
				let is_low = error
					.downcast_ref::<Failure>()
					.is_some_and( |one| one.code == "role_too_low" );
				if is_low || refused.is_none() {
					refused = Some( error );
				}
				account = None;
			}
			let why = match &account {
				None => Some( "gone" ) ,
				Some( account ) => match what {
					What::App { app , .. } if !has_app( *app , account.instance ) => {
						Some( "no_app" )
					}
					_ => self.keeps( tx , from , ( *id , account ) , what )? ,
				} ,
			};
			said += &format!( "\n{id} {}" , why.unwrap_or( "will" ) );
			match ( why , account ) {
				( None , Some( account ) ) => will.push( ( *id , account ) ) ,
				( why , account ) => not.push( ( *id , account , why.unwrap_or( "gone" ) ) ) ,
			}
		}
		if not.len() == accounts.len() && not.iter().all( |( _ , one , _ )| one.is_none() ) {
			let nobody = || Failure::not_found( "There is no such person here." ).into();
			return Err( refused.unwrap_or_else( nobody ) );
		}
		Ok( Outcome { will , not , hash: hash_text( &said ) } )
	}

	/// Says who a change would reach, and changes nothing.
	pub( crate ) fn preview_many(
		&self ,
		call: &Call ,
		input: &Input ,
		opens: Opens<'_> ,
		has_app: &dyn Fn( Uuid , Uuid ) -> bool ,
	) -> Result<Json> {
		let ( from , what ) = ( call.signed_in()?.person , What::read( input )? );
		let accounts = self.meant( from , input , opens )?;
		let found =
			self.database.view( |tx| self.outcome( tx , from , &accounts , &what , input , has_app ) )?;
		let show = |id: Uuid , account: Option<&Account>| {
			let instance = account.and_then( |one| self.instance( one.instance ) );
			vec![
				( "account" , id.into() ) ,
				( "name" , account.map( |one| one.name.clone() ).into() ) ,
				( "instance" , instance.map_or( Json::Null , |one| one.to_json() ) ) ,
			]
		};
		let will = found.will.iter().map( |( id , one )| Json::object( show( *id , Some( one ) ) ) );
		let not = found.not.iter().map( |( id , one , why )| {
			let mut shown = show( *id , one.as_ref() );
			shown.push( ( "why" , ( *why ).into() ) );
			Json::object( shown )
		});
		Ok( Json::object( [
			( "will" , Json::List( will.collect() ) ) ,
			( "not" , Json::List( not.collect() ) ) ,
			( "hash" , found.hash.into() ) ,
		]))
	}

	/// Does what was previewed, all of it or nothing. It gives the accounts that are gone, by their
	/// instance, and those whose groups a browser has to sign.
	pub( crate ) fn do_many(
		&self ,
		call: &Call ,
		input: &Input ,
		opens: Opens<'_> ,
		has_app: &dyn Fn( Uuid , Uuid ) -> bool ,
	) -> Result<( Vec<( Uuid , Uuid )> , Json )> {
		let ( from , what ) = ( call.signed_in()? , What::read( input )? );
		let seen = input.text( "hash" )?;
		let accounts = self.meant( from.person , input , opens )?;
		let ( gone , count , signs ) = self.database.update( |tx| {
			still_signed_in( tx , from.session )?;
			let found = self.outcome( tx , from.person , &accounts , &what , input , has_app )?;
			if found.hash != seen {
				return Err( Failure::other_outcome().into() );
			}
			let count = found.will.len() as u64;
			let ids: Vec<_> = found.will.iter().map( |( id , one )| ( one.instance , *id ) ).collect();
			match what {
				What::Remove => {
					let gone = self.take_away_all( tx , found.will )?;
					return Ok( ( gone , count , Vec::new() ) );
				}
				What::Groups { .. } => return Ok( ( Vec::new() , count , ids ) ) ,
				_ => {}
			}
			let mut states = BTreeMap::new();
			for ( id , mut account ) in found.will {
				let app = if let What::App { app , .. } = what { Some( app ) } else { None };
				let before = State::of( tx , id , &account , app )?;
				let mut after = before.clone();
				match &what {
					What::Role( role ) => role.as_str().clone_into( &mut after.role ) ,
					What::End( ends ) => {
						let zone = read_person( tx , account.person )?.time_zone;
						( after.ends , after.paused ) = ( *ends , false );
						after.ends_in =
							Some( zone ).filter( |zone| ends.is_some() && !zone.is_empty() );
						// The same day can be set again for somebody who is paused.
						account.paused = false;
						tx.put( ACCOUNTS , id.as_bytes() , &account )?;
					}
					What::Limits( limits ) => after.limits = limits.clone() ,
					What::App { open , .. } => {
						after.apps.values_mut().for_each( |one| *one = one.changed( *open ) );
					}
					What::Groups { .. } | What::Remove => {}
				}
				State::put( tx , id , &mut account , &before , &after )?;
				states.insert( id , ( before , after ) );
			}
			let word = Input::from( input.object( "change" )?.clone() ).text( "what" )?.to_owned();
			self.keep_done( tx , call , word , states )?;
			Ok( ( Vec::new() , count , Vec::new() ) )
		})?;
		self.after_many( &gone )?;
		let signs = signs.into_iter().map( |( instance , id )| {
			Json::object( [ ( "instance" , instance.into() ) , ( "account" , id.into() ) ] )
		});
		let answer = [ ( "count" , count.into() ) , ( "signs" , Json::List( signs.collect() ) ) ];
		Ok( ( gone , Json::object( answer ) ) )
	}

	/// Ends what somebody has open and may not have any more.
	fn after_many( &self , gone: &[ ( Uuid , Uuid ) ] ) -> Result<()> {
		if !gone.is_empty() {
			self.end_page_keys()?;
			self.end_those( &|_ , account , _ , _| gone.iter().any( |( _ , id )| *id == account ) )?;
			return self.settle_links();
		}
		self.pause_those_over()?;
		for instance in self.instances() {
			self.end_lost( instance.id )?;
		}
		Ok( () )
	}

	/// Keeps a change so that it can go back.
	fn keep_done(
		&self ,
		tx: &WriteTx ,
		call: &Call ,
		what: String ,
		states: BTreeMap<Uuid , ( State , State )> ,
	) -> Result<()> {
		if states.is_empty() {
			return Ok( () );
		}
		let ( person , at ) = ( call.signed_in()?.person , ( self.now )() );
		let all = tx.all::<Done>( PEOPLE_CHANGES )?;
		let last = all
			.last()
			.map_or( Ok( 0 ) , |( place , _ )| place.as_slice().try_into().map( u64::from_be_bytes ) )?;
		let too_many = ( all.len() + 1 ).saturating_sub( KEPT );
		for ( n , ( place , one ) ) in all.iter().enumerate() {
			// What was undone cannot be done again on top of something new.
			if n < too_many || one.at < at - KEPT_FOR || one.is_undone && one.person == person {
				tx.delete( PEOPLE_CHANGES , place )?;
			}
		}
		let browser = call.about.browser.clone();
		let done = Done { person , at , browser , what , states , is_undone: false };
		tx.put( PEOPLE_CHANGES , &( last + 1 ).to_be_bytes() , &done )
	}

	/// Takes back the caller's last change of people, or makes it again. Whoever was changed since
	/// stays as they are.
	pub( crate ) fn undo_many( &self , call: &Call , input: &Input ) -> Result<Json> {
		let from = call.signed_in()?;
		let is_undo = match input.text( "direction" )? {
			"undo" => true ,
			"redo" => false ,
			_ => {
				return Err(
					Failure::bad_input( "direction" , "direction must be undo or redo." ).into()
				);
			}
		};
		let ( what , count , passed ) = self.database.update( |tx| {
			still_signed_in( tx , from.session )?;
			let mut all = tx.all::<Done>( PEOPLE_CHANGES )?;
			all.retain( |( _ , one )| one.person == from.person && one.is_undone != is_undo );
			let next = if is_undo { all.pop() } else { all.into_iter().next() };
			let ( place , mut done ) = next.ok_or_else( Failure::nothing_to_undo )?;
			let ( mut count , mut passed ) = ( 0_u64 , 0_u64 );
			for ( id , ( before , after ) ) in &done.states {
				let ( now , then ) = if is_undo { ( after , before ) } else { ( before , after ) };
				let account: Option<Account> = tx.get( ACCOUNTS , id.as_bytes() )?;
				let is_done = match account {
					Some( mut account ) => {
						self.may_put( tx , from.person , &account , now , then )?
							&& State::put( tx , *id , &mut account , now , then )?
							&& self.rename_along( tx , from.person , &account , now , then )?
					}
					None => false ,
				};
				if is_done { count += 1 } else { passed += 1 }
			}
			if count == 0 {
				return Err( Failure::cannot_undo().into() );
			}
			done.is_undone = is_undo;
			tx.put( PEOPLE_CHANGES , &place , &done )?;
			Ok( ( done.what , count , passed ) )
		})?;
		self.after_many( &[] )?;
		Ok( Json::object( [
			( "what" , what.into() ) ,
			( "count" , count.into() ) ,
			( "passed" , passed.into() ) ,
		]))
	}

	/// Whether somebody still has the right to a change that they made.
	fn may_put(
		&self ,
		tx: &Tx ,
		from: Uuid ,
		account: &Account ,
		now: &State ,
		then: &State ,
	) -> Result<bool> {
		let Some( own ) = self.role_in( tx , from , account.instance )? else { return Ok( false ) };
		let may_limit = own >= Role::InstanceAdmin
			&& ( own == Role::Owner || !self.is_above_usual( &then.limits , account.instance ) );
		Ok( account.person != from
			&& own.may_manage( rank_of( tx , account )? )
			&& ( now.role == then.role || own.may_give( Role::read( &then.role ) ) )
			&& ( now.limits == then.limits || may_limit ) )
	}

	/// The name of a person goes back with that of their account.
	fn rename_along(
		&self ,
		tx: &WriteTx ,
		from: Uuid ,
		account: &Account ,
		now: &State ,
		then: &State ,
	) -> Result<bool> {
		if now.name != then.name {
			let mut person = read_person( tx , account.person )?;
			if person.name == now.name && self.may_help( tx , from , account.person )? {
				person.name.clone_from( &then.name );
				tx.put( PEOPLE , account.person.as_bytes() , &person )?;
			}
			self.tell_help( tx , account.person , from , "renamed" )?;
		}
		Ok( true )
	}

	/// Gives somebody another name, in every instance where the caller manages them. The name that
	/// they sign in with is another one.
	pub( crate ) fn rename_person( &self , call: &Call , input: &Input ) -> Result<Json> {
		let from = call.signed_in()?;
		let name = super::verbs::read_name( input , "name" )?;
		self.database.update( |tx| {
			still_signed_in( tx , from.session )?;
			let found = self.member_to_change( tx , from.person , input )?;
			let person = found.account.person;
			let mut states = BTreeMap::new();
			for ( place , mut account ) in tx.all::<Account>( ACCOUNTS )? {
				let is_theirs =
					account.person == person && account.name != name && !account.is_guest();
				let own = if is_theirs {
					self.role_in( tx , from.person , account.instance )?
				} else {
					None
				};
				let Some( own ) = own else { continue };
				if own.may_manage( rank_of( tx , &account )? ) {
					let id = Uuid::from_slice( &place )?;
					let before = State::of( tx , id , &account , None )?;
					let after = State { name: name.clone() , ..before.clone() };
					State::put( tx , id , &mut account , &before , &after )?;
					states.insert( id , ( before , after ) );
				}
			}
			if states.is_empty() {
				return Ok( () );
			}
			// Somebody who is elsewhere too keeps their name there.
			if self.may_help( tx , from.person , person )? {
				tx.change( PEOPLE , person.as_bytes() , |one: &mut super::Person| {
					one.name.clone_from( &name )
				})?;
			}
			self.tell_help( tx , person , from.person , "renamed" )?;
			self.keep_done( tx , call , "rename".to_owned() , states )
		})?;
		self.settle_links()?;
		Ok( Json::Null )
	}
}
