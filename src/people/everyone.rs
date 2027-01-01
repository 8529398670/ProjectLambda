//! The table of everyone: a row for each person, with their places in the instances where the
//! caller manages people. It is searched, filtered and sorted here, in one pass over the records.

use std::collections::{ BTreeMap , HashMap };

use anyhow::Result;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use jiff::{ SignedDuration , Timestamp };

use super::leaving::rank_of;
use super::roles::Role;
use super::sessions::Session;
use super::{ Account , Member , People , Person };
use crate::encryption::Uuid;
use crate::json::Json;
use crate::lists;
use crate::store::{ ACCOUNTS , PEOPLE , SESSIONS , Tx };
use crate::wire::{ Call , Failure , Input };

/// How many rows a page has if nobody says, and at most.
const USUAL: u64 = 100;
const MOST: u64 = 500;

/// Whether an account can open the app that the table is filtered by.
pub( crate ) type Opens<'a> = &'a dyn Fn( &Member , Uuid ) -> Result<bool>;

#[ derive( Clone , Copy , Debug , PartialEq , Eq ) ]
enum Sort {
	Name ,
	/// The highest role first.
	Role ,
	/// Whoever was here last first, and at the end those who never were.
	Used ,
}

/// Which people are wanted.
#[ derive( Clone , Debug ) ]
pub( super ) struct Filter {
	search: String ,
	instance: Option<Uuid> ,
	group: Option<Uuid> ,
	role: Option<Role> ,
	app: Option<Uuid> ,
	/// Only those who were not here for this many days.
	unused: Option<u64> ,
	/// Service accounts, and nobody else.
	is_service: bool ,
}

/// One place of somebody.
pub( super ) struct Place {
	pub id: Uuid ,
	pub account: Account ,
	pub rank: Role ,
	/// What the caller is there.
	pub own: Role ,
	is_over: bool ,
	groups: Vec<( Uuid , String )> ,
}

/// One person, with the places that the caller may know of.
pub( super ) struct Row {
	pub id: Uuid ,
	pub person: Person ,
	used: Option<Timestamp> ,
	pub places: Vec<Place> ,
}

fn read_id( input: &Input , name: &str ) -> Result<Option<Uuid> , Failure> {
	let text = input.optional_text( name )?.filter( |text| !text.is_empty() );
	let wrong = |_| Failure::bad_input( name , "This must be a UUID in lowercase." );
	text.map( str::parse ).transpose().map_err( wrong )
}

impl Filter {
	pub fn read( input: &Input ) -> Result<Self , Failure> {
		let role = match input.optional_text( "role" )?.filter( |text| !text.is_empty() ) {
			None => None ,
			Some( word ) => {
				let role = Role::read( word );
				if role.as_str() != word {
					return Err( Failure::bad_input( "role" , "There is no such role." ) );
				}
				Some( role )
			}
		};
		Ok( Self {
			search: input.optional_text( "search" )?.unwrap_or_default().trim().to_lowercase() ,
			instance: read_id( input , "instance" )? ,
			group: read_id( input , "group" )? ,
			role ,
			app: read_id( input , "app" )? ,
			unused: input.optional_number( "unused_days" )? ,
			is_service: input.flag( "is_service" )? ,
		})
	}

	fn fits_place( &self , place: &Place , zone: &str , opens: Opens<'_> ) -> Result<bool> {
		let fits = self.instance.is_none_or( |id| id == place.account.instance )
			&& self.role.is_none_or( |role| role == place.rank )
			&& self.group.is_none_or( |id| place.groups.iter().any( |( one , _ )| *one == id ) );
		let Some( app ) = self.app.filter( |_| fits ) else { return Ok( fits ) };
		let member = Member {
			id: place.id ,
			instance: place.account.instance ,
			name: place.account.name.clone() ,
			role: place.account.role.clone() ,
			time_zone: zone.to_owned() ,
			is_over: place.is_over ,
			stands_for: place.account.guest_of() ,
		};
		opens( &member , app )
	}

	/// Whether somebody is wanted. All that is asked of a place has to hold for the same one.
	fn fits( &self , row: &Row , now: Timestamp , opens: Opens<'_> ) -> Result<bool> {
		if row.person.service != self.is_service {
			return Ok( false );
		}
		let has_name = |place: &Place| place.account.name.to_lowercase().contains( &self.search );
		if !self.search.is_empty() && !row.places.iter().any( has_name ) {
			return Ok( false );
		}
		if let Some( days ) = self.unused {
			let hours = i64::try_from( days.min( 36_500 ) * 24 ).unwrap_or( i64::MAX );
			let since = now - SignedDuration::from_hours( hours );
			if row.used.is_some_and( |used| used > since ) {
				return Ok( false );
			}
		}
		for place in &row.places {
			if self.fits_place( place , &row.person.time_zone , opens )? {
				return Ok( true );
			}
		}
		Ok( false )
	}
}

impl Row {
	/// What they are called where the caller sees them.
	pub fn name( &self ) -> &str {
		self.places.first().map_or( &self.person.name , |place| &place.account.name )
	}

	/// What the table is sorted by. The person makes it different for everybody.
	fn key( &self , sort: Sort ) -> String {
		let name = self.name().to_lowercase();
		let first = match sort {
			Sort::Name => String::new() ,
			Sort::Role => {
				let most = self.places.iter().map( |place| place.rank ).max();
				( Role::Owner as u8 - most.unwrap_or( Role::Viewer ) as u8 ).to_string()
			}
			Sort::Used => {
				let used = self.used.map_or( 0 , Timestamp::as_second );
				format!( "{:020}" , i64::MAX - used )
			}
		};
		format!( "{first}\0{name}\0{}" , self.id )
	}

	fn to_json( &self , people: &People , from: Uuid ) -> Json {
		let places = self.places.iter().map( |place| {
			let groups = place.groups.iter().map( |( id , name )| {
				Json::object( [ ( "id" , ( *id ).into() ) , ( "name" , name.as_str().into() ) ] )
			});
			let instance = people.instance( place.account.instance ).map( |one| one.to_json() );
			Json::object( [
				( "account" , place.id.into() ) ,
				( "instance" , instance.unwrap_or( Json::Null ) ) ,
				( "name" , place.account.name.as_str().into() ) ,
				( "role" , place.account.role.as_str().into() ) ,
				( "groups" , Json::List( groups.collect() ) ) ,
				( "ends" , place.account.ends.map( |day| day.to_string() ).into() ) ,
				( "is_over" , place.is_over.into() ) ,
				( "is_guest" , place.account.is_guest().into() ) ,
				( "may_change" , ( self.id != from && place.own.may_manage( place.rank ) ).into() ) ,
			])
		});
		Json::object( [
			( "person" , self.id.into() ) ,
			( "name" , self.name().into() ) ,
			( "used_at" , self.used.into() ) ,
			( "is_self" , ( self.id == from ).into() ) ,
			( "is_owner" , self.person.owner.into() ) ,
			( "is_service" , self.person.service.into() ) ,
			( "places" , Json::List( places.collect() ) ) ,
		])
	}
}

/// When each person was here last, give or take a quarter of an hour.
fn last_uses( tx: &Tx ) -> Result<HashMap<Uuid , Timestamp>> {
	let mut found = HashMap::new();
	for ( _ , session ) in tx.all::<Session>( SESSIONS )? {
		let last = found.entry( session.person ).or_insert( session.used() );
		*last = session.used().max( *last );
	}
	Ok( found )
}

impl People {
	/// Everyone in the instances where somebody manages people, whom a filter finds.
	pub( super ) fn rows( &self , from: Uuid , filter: &Filter , opens: Opens<'_> ) -> Result<Vec<Row>> {
		let now = ( self.now )();
		let ( owns , accounts , mut people , uses ) = self.database.view( |tx| {
			if let Some( instance ) = filter.instance {
				self.managing( tx , from , instance )?;
			}
			let mut owns = BTreeMap::new();
			for id in self.instance_names().into_values() {
				if let Some( role ) =
					self.role_in( tx , from , id )?.filter( |own| *own >= Role::Admin )
				{
					owns.insert( id , role );
				}
			}
			let mut people = HashMap::new();
			for ( place , person ) in tx.all::<Person>( PEOPLE )? {
				people.insert( Uuid::from_slice( &place )? , person );
			}
			let mut accounts = Vec::new();
			for ( place , account ) in tx.all::<Account>( ACCOUNTS )? {
				if let Some( own ) = owns.get( &account.instance ) {
					let rank = rank_of( tx , &account )?;
					accounts.push( ( Uuid::from_slice( &place )? , account , rank , *own ) );
				}
			}
			Ok( ( owns , accounts , people , last_uses( tx )? ) )
		})?;
		if owns.is_empty() {
			return Err( Failure::role_too_low().into() );
		}
		let mut groups: HashMap<Uuid , Vec<( Uuid , String )>> = HashMap::new();
		for instance in owns.keys().filter_map( |id| self.instance( *id ) ) {
			for ( id , name , members ) in instance.database.view( lists::groups_with_members )? {
				for account in members {
					groups.entry( account ).or_default().push( ( id , name.clone() ) );
				}
			}
		}
		let mut places: BTreeMap<Uuid , Vec<Place>> = BTreeMap::new();
		for ( id , account , rank , own ) in accounts {
			let zone = people.get( &account.person ).map_or( "" , |one| &one.time_zone );
			let is_over = account.is_over( zone , now );
			let groups = groups.remove( &id ).unwrap_or_default();
			let place = Place { id , rank , own , is_over , groups , account };
			places.entry( place.account.person ).or_default().push( place );
		}
		let mut found = Vec::new();
		for ( id , mut places ) in places {
			let Some( person ) = people.remove( &id ) else { continue };
			// The first one is what the row opens: where they are looked for, or else where they joined first.
			places.sort_by_key( |one| {
				let is_elsewhere = filter.instance.is_some_and( |id| id != one.account.instance );
				( is_elsewhere , one.account.is_guest() , one.account.made , one.id )
			});
			let row = Row { id , person , used: uses.get( &id ).copied() , places };
			if filter.fits( &row , now , opens )? {
				found.push( row );
			}
		}
		Ok( found )
	}

	/// The accounts that a filter finds. Of somebody with several it is each that fits.
	pub( super ) fn places(
		&self ,
		from: Uuid ,
		filter: &Filter ,
		opens: Opens<'_> ,
	) -> Result<Vec<Uuid>> {
		let mut found = Vec::new();
		for row in self.rows( from , filter , opens )? {
			for place in &row.places {
				if filter.fits_place( place , &row.person.time_zone , opens )? {
					found.push( place.id );
				}
			}
		}
		Ok( found )
	}

	/// Shows a page of the table.
	pub( crate ) fn list_everyone(
		&self ,
		call: &Call ,
		input: &Input ,
		opens: Opens<'_> ,
	) -> Result<Json> {
		let from = call.signed_in()?.person;
		let sort = match input.optional_text( "sort" )?.unwrap_or( "name" ) {
			"name" => Sort::Name ,
			"role" => Sort::Role ,
			"used" => Sort::Used ,
			_ => {
				let problem = "sort must be name, role or used.";
				return Err( Failure::bad_input( "sort" , problem ).into() );
			}
		};
		let limit = input.optional_number( "limit" )?.unwrap_or( USUAL ).clamp( 1 , MOST );
		let wrong = || Failure::bad_input( "cursor" , "That cursor is not good." );
		let after = match input.optional_text( "cursor" )?.filter( |text| !text.is_empty() ) {
			Some( text ) => {
				let raw = URL_SAFE_NO_PAD.decode( text ).map_err( |_| wrong() )?;
				Some( String::from_utf8( raw ).map_err( |_| wrong() )? )
			}
			None => None ,
		};
		let rows = self.rows( from , &Filter::read( input )? , opens )?;
		let count = rows.len() as u64;
		let mut rows: Vec<_> = rows.into_iter().map( |row| ( row.key( sort ) , row ) ).collect();
		rows.sort_by( |( one , _ ) , ( other , _ )| one.cmp( other ) );
		rows.retain( |( key , _ )| after.as_ref().is_none_or( |after| key > after ) );
		let has_more = rows.len() as u64 > limit;
		rows.truncate( usize::try_from( limit )? );
		let next = rows.last().filter( |_| has_more );
		let next = next.map( |( key , _ )| URL_SAFE_NO_PAD.encode( key ) ).unwrap_or_default();
		let items = rows.iter().map( |( _ , row )| row.to_json( self , from ) ).collect();
		Ok( Json::object( [
			( "items" , Json::List( items ) ) ,
			( "next" , next.into() ) ,
			( "count" , count.into() ) ,
		]))
	}
}
