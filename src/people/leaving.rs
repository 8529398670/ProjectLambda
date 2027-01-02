//! How somebody's place in an instance ends: on a day that was set, or because they are removed.
//! Whatever ends it also ends the pages, the calls and the jobs that they have there.

use std::collections::BTreeSet;
use std::sync::PoisonError;

use anyhow::Result;
use jiff::Timestamp;
use jiff::civil::Date;
use jiff::tz::TimeZone;
use serde::{ Deserialize , Serialize };

use super::links::end_links_for;
use super::members::Help;
use super::passwords::forget_all_ways;
use super::restoring::end_all_of;
use super::roles::Role;
use super::sessions::{ Way , help_read_in , still_signed_in };
use super::{ Account , Instance , People , Person , looks , read_person };
use crate::api_keys;
use crate::encryption::Uuid;
use crate::json::Json;
use crate::keys::Ending;
use crate::notices::{ self , Notice , Thing };
use crate::owner;
use crate::services;
use crate::store::{ ACCOUNTS , APP_RIGHTS , GONE_ACCOUNTS , LAST_OPENED , PEOPLE , Tx , WriteTx };
use crate::usage;
use crate::wire::{ Call , Failure , Input , Reach };
use crate::{ asking , carry , lists , reports };

/// How many days before an end date it is told.
const SOON: i64 = 7;

/// An account that was removed. Docs can still be of it, and changes still have its signature.
#[ derive( Clone , Debug , Serialize , Deserialize ) ]
pub( super ) struct Gone {
	pub account: Account ,
	at: Timestamp ,
}

/// Whether something of an instance, an account and an app is meant, and which API key it began
/// with, if it did.
pub( crate ) type IsMeant<'a> = &'a dyn Fn( Uuid , Uuid , Uuid , Option<Uuid> ) -> bool;

/// What ends besides pages and calls, such as jobs.
pub( super ) type WhenEnded = Box<dyn Fn( IsMeant<'_> ) -> Result<()> + Send + Sync>;

fn day_in( zone: &str , now: Timestamp ) -> Date {
	now.to_zoned_datetime( TimeZone::get( zone ).unwrap_or( TimeZone::UTC ) ).date()
}

impl Account {
	/// Whether its end date has come, for a person in this time zone.
	pub( super ) fn is_over( &self , zone: &str , now: Timestamp ) -> bool {
		let zone = self.ends_in.as_deref().unwrap_or( zone );
		self.paused
			|| self.uncovered.is_some()
			|| self.ends.is_some_and( |day| day_in( zone , now ) >= day )
	}

	/// The end date, once it is near.
	pub( super ) fn ends_soon( &self , zone: &str , now: Timestamp ) -> Option<Date> {
		let zone = self.ends_in.as_deref().unwrap_or( zone );
		let left = |day: Date| ( day - day_in( zone , now ) ).get_days();
		self.ends.filter( |day| i64::from( left( *day ) ) <= SOON )
	}
}

/// What an account counts as for whoever wants to change it. The owner's own are the owner's,
/// also those that have another role.
pub( super ) fn rank_of( tx: &Tx , account: &Account ) -> Result<Role> {
	let is_owner = read_person( tx , account.person )?.owner;
	Ok( if is_owner { Role::Owner } else { Role::read( &account.role ) } )
}

/// Finds an account, also one that was removed.
pub( super ) fn any_account( tx: &Tx , id: Uuid ) -> Result<Option<Account>> {
	if let Some( account ) = tx.get( ACCOUNTS , id.as_bytes() )? {
		return Ok( Some( account ) );
	}
	Ok( tx.get::<Gone>( GONE_ACCOUNTS , id.as_bytes() )?.map( |gone| gone.account ) )
}

/// Whether a person has a place of their own anywhere. Nobody else can sign in.
pub( super ) fn has_place( tx: &Tx , id: Uuid , person: &Person ) -> Result<bool> {
	let is_theirs = |one: &Account| one.person == id && !one.is_guest();
	Ok( person.owner || tx.all::<Account>( ACCOUNTS )?.iter().any( |( _ , one )| is_theirs( one ) ) )
}

/// Forgets the accounts that were removed from an instance before it was.
pub( super ) fn purge_gone( tx: &WriteTx , instance: Uuid ) -> Result<()> {
	for ( place , gone ) in tx.all::<Gone>( GONE_ACCOUNTS )? {
		if gone.account.instance != instance {
			continue;
		}
		tx.delete( GONE_ACCOUNTS , &place )?;
		let person: Option<Person> = tx.get( PEOPLE , gone.account.person.as_bytes() )?;
		let whose = person.unwrap_or_default().whose( gone.account.person );
		owner::forget_account( tx , whose , Uuid::from_slice( &place )? )?;
	}
	Ok( () )
}

impl People {
	/// Says what else ends with somebody's place. Only the first counts.
	pub( crate ) fn when_ended(
		&self ,
		work: impl Fn( IsMeant<'_> ) -> Result<()> + Send + Sync + 'static ,
	) {
		let _ = self.when_ended.set( Box::new( work ) );
	}

	/// Goes along with what a request of an API key begins, and ends once the key does.
	pub( crate ) fn ending_of( &self , key: Uuid , reach: &Reach ) -> Ending {
		let mut calls = self.api_calls.lock().unwrap_or_else( PoisonError::into_inner );
		calls.entry( ( key , reach.instance , reach.account , reach.app ) ).or_default().below()
	}

	/// Ends the pages, calls and jobs that are meant. What is being saved is saved first, and
	/// nothing is after this.
	pub( super ) fn end_those( &self , is_meant: IsMeant<'_> ) -> Result<()> {
		let is_one = |reach: &Reach| {
			let by = reach.alone.and_then( |alone| alone.by );
			let is_one = |key| is_meant( reach.instance , reach.account , reach.app , key );
			is_one( reach.key ) || by.is_some() && is_one( by )
		};
		self.page_keys.keep( |_ , reach| !is_one( reach ) );
		self.call_keys.end( is_one );
		let ending: Vec<_> = {
			let mut calls = self.api_calls.lock().unwrap_or_else( PoisonError::into_inner );
			let is_one = |( key , instance , account , app ): &( Uuid , Uuid , Uuid , Uuid )| {
				is_meant( *instance , *account , *app , Some( *key ) )
			};
			calls.extract_if( |of , _| is_one( of ) ).map( |( _ , ending )| ending ).collect()
		};
		ending.iter().for_each( Ending::end );
		self.when_ended.get().map_or( Ok( () ) , |work| work( is_meant ) )
	}

	/// What a person is in an instance now. The owner is that everywhere, also with an account that
	/// has another role.
	pub( super ) fn role_in( &self , tx: &Tx , person: Uuid , instance: Uuid ) -> Result<Option<Role>> {
		let found = read_person( tx , person )?;
		if found.owner {
			return Ok( Some( Role::Owner ) );
		}
		let now = ( self.now )();
		let all = tx.all::<Account>( ACCOUNTS )?.into_iter().map( |( _ , account )| account );
		let own = all.filter( |one| one.person == person && one.instance == instance );
		Ok( own
			.filter( |one| !one.is_over( &found.time_zone , now ) )
			.map( |one| Role::read( &one.role ) )
			.max() )
	}

	/// The same for somebody who manages people there, and an error for everybody else.
	pub( super ) fn managing( &self , tx: &Tx , person: Uuid , instance: Uuid ) -> Result<Role> {
		let role = self.role_in( tx , person , instance )?;
		let role = role.filter( |_| self.instance( instance ).is_some_and( |one| !one.is_test ) );
		let role = role.ok_or_else( || Failure::not_found( "There is no such instance." ) )?;
		if role < Role::Admin { Err( Failure::role_too_low().into() ) } else { Ok( role ) }
	}

	/// Checks that somebody is an admin of an instance.
	pub( crate ) fn check_manages( &self , person: Uuid , instance: Uuid ) -> Result<()> {
		self.database.view( |tx| self.managing( tx , person , instance ) ).map( drop )
	}

	/// The same for an instance admin.
	pub( crate ) fn check_runs( &self , person: Uuid , instance: Uuid ) -> Result<()> {
		let role = self.database.view( |tx| self.managing( tx , person , instance ) )?;
		if role < Role::InstanceAdmin { Err( Failure::role_too_low().into() ) } else { Ok( () ) }
	}

	/// Checks that an account that a key acts for is still there and not paused.
	pub( crate ) fn check_place( &self , account: Uuid ) -> Result<() , Failure> {
		let found = self.database.view( |tx| {
			let found: Option<Account> = tx.get( ACCOUNTS , account.as_bytes() )?;
			let Some( found ) = found else { return Ok( Err( Failure::key_expired() ) ) };
			if !found.paused && found.uncovered.is_none() && found.ends.is_none() {
				return Ok( Ok( () ) );
			}
			let zone = read_person( tx , found.person )?.time_zone;
			let is_over = found.is_over( &zone , ( self.now )() );
			Ok( if is_over { Err( Failure::place_ended() ) } else { Ok( () ) } )
		});
		found.unwrap_or_else( |error| {
			crate::log!( "[error] the account of a key: {error:#}" );
			Err( Failure::host_failed() )
		})
	}

	/// Pauses every account whose end date has come.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub fn pause_those_over( &self ) -> Result<()> {
		let now = ( self.now )();
		let find = |tx: &Tx| {
			let mut found = Vec::new();
			for ( place , account ) in tx.all::<Account>( ACCOUNTS )? {
				if account.ends.is_some()
					&& !account.paused && account
					.is_over( &read_person( tx , account.person )?.time_zone , now )
				{
					found.push( ( place , account ) );
				}
			}
			anyhow::Ok( found )
		};
		if self.database.view( find )?.is_empty() {
			return Ok( () );
		}
		let paused = self.database.update( |tx| {
			let mut paused = BTreeSet::new();
			for ( place , account ) in find( tx )? {
				tx.put( ACCOUNTS , &place , &Account { paused: true , ..account } )?;
				paused.insert( Uuid::from_slice( &place )? );
			}
			Ok( paused )
		})?;
		self.end_those( &|_ , account , _ , _| paused.contains( &account ) )?;
		self.settle_links()
	}

	/// Sets the day on which somebody's place pauses, or takes it away.
	pub( super ) fn set_end( &self , call: &Call , input: &Input ) -> Result<Json> {
		let wrong = |_| Failure::bad_input( "ends" , "A date is written as 2027-01-31." );
		let ends = input.optional_text( "ends" )?.filter( |text| !text.is_empty() );
		let ends = ends.map( str::parse::<Date> ).transpose().map_err( wrong )?;
		self.change_member( call , input , |tx , _ , account| {
			( account.ends , account.paused ) = ( ends , false );
			// Whoever travels, or says so, does not get another day.
			let zone = read_person( tx , account.person )?.time_zone;
			account.ends_in = Some( zone ).filter( |zone| ends.is_some() && !zone.is_empty() );
			Ok( () )
		})?;
		// A day that has come already counts at once.
		self.pause_those_over()?;
		// Whoever can come back can be a guest elsewhere again.
		self.settle_links()?;
		Ok( Json::Null )
	}

	/// Removes somebody from an instance, or the owner removes them from everywhere. All that they
	/// could get to ends in one step. It gives the accounts that are gone, by their instance.
	pub( crate ) fn remove_member( &self , call: &Call , input: &Input ) -> Result<Vec<( Uuid , Uuid )>> {
		let from = call.signed_in()?;
		let everywhere = input.flag( "everywhere" )?;
		let ( gone , is_last ) = self.database.update( |tx| {
			still_signed_in( tx , from.session )?;
			let found = self.member_to_change( tx , from.person , input )?;
			let person = found.account.person;
			if everywhere && found.own < Role::Owner {
				return Err( Failure::role_too_low().into() );
			}
			let all = tx.all::<Account>( ACCOUNTS )?;
			let theirs = || all.iter().filter( |( _ , one )| one.person == person );
			// A guest place does not last longer than the last one of their own.
			let is_last = everywhere
				|| theirs().all( |( place , one )| one.is_guest() || place == found.id.as_bytes() );
			let mut gone = Vec::new();
			for ( place , account ) in theirs() {
				if is_last || place == found.id.as_bytes() {
					let id = Uuid::from_slice( place )?;
					gone.push( ( account.instance , id ) );
					self.take_away( tx , id , account.clone() )?;
				}
			}
			if is_last {
				end_all_of( tx , person , Way::Removed )?;
				end_links_for( tx , person )?;
				forget_all_ways( tx , person )?;
				notices::forget_person( tx , person )?;
				asking::forget_person( tx , person )?;
				reports::forget_person( tx , person )?;
			}
			Ok( ( gone , is_last ) )
		})?;
		if is_last {
			self.end_page_keys()?;
		}
		self.end_those( &|_ , account , _ , _| gone.iter().any( |( _ , id )| *id == account ) )?;
		self.settle_links()?;
		Ok( gone )
	}

	/// Takes accounts away, and all that somebody had whose last place it was. It gives those that are
	/// gone, by their instance.
	pub( super ) fn take_away_all(
		&self ,
		tx: &WriteTx ,
		accounts: Vec<( Uuid , Account )> ,
	) -> Result<Vec<( Uuid , Uuid )>> {
		let people: BTreeSet<_> = accounts.iter().map( |( _ , one )| one.person ).collect();
		let mut gone = Vec::new();
		for ( id , account ) in accounts {
			gone.push( ( account.instance , id ) );
			self.take_away( tx , id , account )?;
		}
		for person in people {
			if !has_place( tx , person , &read_person( tx , person )? )? {
				for ( id , guest ) in super::start_over::accounts_of( tx , person )? {
					gone.push( ( guest.instance , id ) );
					self.take_away( tx , id , guest )?;
				}
				end_all_of( tx , person , Way::Removed )?;
				end_links_for( tx , person )?;
				forget_all_ways( tx , person )?;
				notices::forget_person( tx , person )?;
				asking::forget_person( tx , person )?;
				reports::forget_person( tx , person )?;
			}
		}
		Ok( gone )
	}

	/// Moves an account to those that are gone. Its keys stay as long as something waits for them.
	pub( super ) fn take_away( &self , tx: &WriteTx , id: Uuid , account: Account ) -> Result<()> {
		looks::hand_on( tx , account.person , id )?;
		tx.delete( ACCOUNTS , id.as_bytes() )?;
		tx.delete_all( LAST_OPENED , id.as_bytes() )?;
		api_keys::forget_account( tx , id )?;
		usage::forget_account( tx , id )?;
		services::forget_account( tx , id )?;
		notices::forget_account( tx , account.person , id )?;
		carry::forget_offers( tx , id )?;
		carry::forget_mirrors( tx , id )?;
		for ( place , mut rights ) in tx.all::<super::app_rights::Rights>( APP_RIGHTS )? {
			if rights.forget( id ) {
				tx.put( APP_RIGHTS , &place , &rights )?;
			}
		}
		tx.put( GONE_ACCOUNTS , id.as_bytes() , &Gone { account , at: ( self.now )() } )
	}

	/// The same as `removed_from`, and the guests that no link covers any more. Those can come back.
	pub( crate ) fn gone_from( &self , instance: &Instance ) -> Result<Vec<( Uuid , String , Timestamp )>> {
		let guests = self.database.view( |tx| tx.all::<Account>( ACCOUNTS ) )?;
		let guests = guests.into_iter().filter( |( _ , one )| one.instance == instance.id );
		let guests = guests.filter_map( |( place , one )| Some( ( place , one.name , one.uncovered? ) ) );
		let guests = guests.map( |( place , name , at )| Ok( ( Uuid::from_slice( &place )? , name , at ) ) );
		let guests = guests.collect::<Result<Vec<_>>>()?;
		Ok( [ self.removed_from( instance )? , guests ].concat() )
	}

	/// The accounts of an instance that were removed, with their names and when that was. Those for
	/// which another one stands left nothing behind.
	pub( crate ) fn removed_from(
		&self ,
		instance: &Instance ,
	) -> Result<Vec<( Uuid , String , Timestamp )>> {
		let merged = instance.database.view( lists::merged )?;
		let all = self.database.view( |tx| tx.all::<Gone>( GONE_ACCOUNTS ) )?.into_iter();
		let all = all.filter( |( _ , gone )| gone.account.instance == instance.id );
		let all =
			all.map( |( place , gone )| Ok( ( Uuid::from_slice( &place )? , gone.account.name , gone.at ) ) );
		all.filter( |one| !matches!( one , Ok( ( id , .. ) ) if merged.contains_key( id ) ) )
			.collect()
	}

	/// Checks that an account was removed from an instance, and that the caller could have done it.
	pub( crate ) fn check_gone( &self , call: &Call , instance: Uuid , account: Uuid ) -> Result<()> {
		let from = call.signed_in()?.person;
		self.database.view( |tx| {
			let own = self.managing( tx , from , instance )?;
			let gone =
				tx.get::<Gone>( GONE_ACCOUNTS , account.as_bytes() )?.map( |gone| gone.account );
			let guest: Option<Account> = tx.get( ACCOUNTS , account.as_bytes() )?;
			let gone = gone.or( guest.filter( |one| one.uncovered.is_some() ) );
			let gone = gone.filter( |one| one.instance == instance );
			let gone =
				gone.ok_or_else( || Failure::not_found( "Nobody like that was removed." ) )?;
			let may = own.may_manage( rank_of( tx , &gone )? );
			if may { Ok( () ) } else { Err( Failure::role_too_low().into() ) }
		})
	}

	/// Checks that an account can get docs of somebody else.
	pub( crate ) fn check_heir( &self , instance: Uuid , account: Uuid ) -> Result<()> {
		let found = self.database.view( |tx| {
			let found: Option<Account> = tx.get( ACCOUNTS , account.as_bytes() )?;
			let Some( found ) = found.filter( |one| one.instance == instance ) else {
				return Ok( None );
			};
			let zone = read_person( tx , found.person )?.time_zone;
			Ok( Some( found ).filter( |one| !one.is_over( &zone , ( self.now )() ) ) )
		})?;
		let good = found.is_some_and( |one| Role::read( &one.role ) >= Role::User );
		let problem = "Pick somebody here who can change things.";
		if good { Ok( () ) } else { Err( Failure::bad_input( "to" , problem ).into() ) }
	}

	/// What concerns the caller themselves: who made sign-in links for them, and where their time is
	/// over soon or already.
	pub( crate ) fn own_notices( &self , call: &Call ) -> Result<( Json , Json )> {
		let ( signed_in , now ) = ( call.signed_in()? , ( self.now )() );
		let from = signed_in.person;
		self.database.view( |tx| {
			let person = read_person( tx , from )?;
			let read = help_read_in( tx , signed_in.session )?;
			let mut ending = Vec::new();
			for ( _ , account ) in tx.all::<Account>( ACCOUNTS )? {
				let is_over = account.is_over( &person.time_zone , now );
				let is_soon = account.ends_soon( &person.time_zone , now ).is_some();
				if account.person != from || account.is_guest() || !( is_over || is_soon ) {
					continue;
				}
				let Some( instance ) = self.instance( account.instance ) else { continue };
				ending.push( Json::object( [
					( "instance" , instance.name().into() ) ,
					( "ends" , account.ends.map( |day| day.to_string() ).into() ) ,
					( "is_over" , is_over.into() ) ,
				]));
			}
			let helped = person.helped.iter().filter( |help| help.is_after( read ) );
			let helped = helped.map( Help::to_json ).collect();
			Ok( ( Json::List( helped ) , Json::List( ending ) ) )
		})
	}

	/// What people should know of their own end dates.
	pub( crate ) fn ends_to_tell( &self , now: Timestamp ) -> Result<Vec<Thing>> {
		self.database.view( |tx| {
			let mut found = Vec::new();
			for ( place , account ) in tx.all::<Account>( ACCOUNTS )? {
				let Some( instance ) = self.instance( account.instance ) else { continue };
				let person = read_person( tx , account.person )?;
				let Some( day ) = account.ends_soon( &person.time_zone , now ) else { continue };
				if person.service || account.is_over( &person.time_zone , now ) {
					continue;
				}
				let ( id , day ) = ( Uuid::from_slice( &place )? , day.to_string() );
				let instance = instance.name();
				let names = [ ( "instance" , instance.as_str() ) , ( "day" , day.as_str() ) ];
				found.push( Thing {
					person: account.person ,
					about: format!( "ends {id} {day}" ) ,
					notice: Notice::of_host( "told.ends" , &names , "/_host/account" , now ) ,
				});
			}
			Ok( found )
		})
	}

	/// Whose end date in an instance is near or has come: the account, the name, the day, and
	/// whether it has.
	pub( crate ) fn ending_in( &self , instance: Uuid ) -> Result<Vec<( Uuid , String , String , bool )>> {
		let now = ( self.now )();
		self.database.view( |tx| {
			let mut found = Vec::new();
			for ( place , account ) in tx.all::<Account>( ACCOUNTS )? {
				if account.instance != instance || account.ends.is_none() {
					continue;
				}
				let zone = read_person( tx , account.person )?.time_zone;
				if let Some( day ) = account.ends_soon( &zone , now ) {
					let is_over = account.is_over( &zone , now );
					let id = Uuid::from_slice( &place )?;
					found.push( ( id , account.name , day.to_string() , is_over ) );
				}
			}
			Ok( found )
		})
	}

	/// Deletes what could open the end-to-end docs of a removed account, because it has none any
	/// more. The public halves stay, for the changes that it signed.
	pub( crate ) fn forget_gone( &self , id: Uuid ) -> Result<()> {
		let find = |tx: &Tx| tx.get::<Gone>( GONE_ACCOUNTS , id.as_bytes() );
		self.database.update( |tx| {
			let Some( gone ) = find( tx )? else { return Ok( () ) };
			let person = gone.account.person;
			let found: Option<Person> = tx.get( PEOPLE , person.as_bytes() )?;
			let Some( found ) = found.filter( |found| !found.owner ) else { return Ok( () ) };
			owner::forget_secrets( tx , person , id , !has_place( tx , person , &found )? )
		})
	}
}
