//! What is different when a group goes to another instance: it gets a new list there, which the
//! browser of somebody who manages both makes, and all docs under the old one come under that.

use std::collections::BTreeMap;

use anyhow::{ Context as _ , Result };
use serde::{ Deserialize , Serialize };

use super::journal::{ Carry , Carrying };
use crate::docs::carrying::{ GroupRoute , Left as DocsLeft };
use crate::encryption::{ Uuid , hash_text };
use crate::json::Json;
use crate::lists::{ self , SealedSecret , Under };
use crate::owner;
use crate::people::{ Instance , Place , Placed };
use crate::store::Tx;
use crate::wire::{ Call , Failure , Input };

/// A group on its way.
#[ derive( Clone , Debug , Serialize , Deserialize ) ]
pub( crate ) struct Group {
	/// Its members who are there too, each with the account there.
	pub members: BTreeMap<Uuid , Uuid> ,
	/// What the browser did that made the new one.
	pub ready: Option<Ready> ,
}

/// The new group as it fits one version of the old one.
#[ derive( Clone , Debug , Serialize , Deserialize ) ]
pub( crate ) struct Ready {
	/// The number of that version.
	pub number: u64 ,
	/// Who made it, in the new place.
	pub by: Uuid ,
	/// The secret of the old group, sealed for the new one.
	pub key: SealedSecret ,
}

/// What a move of a group would do.
pub( crate ) struct GroupPreview {
	pub group: Uuid ,
	pub into: Uuid ,
	pub from: Uuid ,
	pub to: Uuid ,
	pub name: String ,
	pub members: Vec<Placed> ,
	/// By the collection, as in the preview for a person.
	pub docs: BTreeMap<Uuid , ( String , DocsLeft )> ,
	pub missing: Vec<String> ,
	/// The apps that are limited to the group there as well.
	pub apps: Vec<String> ,
	/// How many lists of single docs have the group on them. Those docs stay.
	pub shared: u64 ,
	pub hash: String ,
}

/// The newest version of a group that can go.
fn group_in( tx: &Tx , id: Uuid ) -> Result<( String , lists::text::List )> {
	let missing = || Failure::not_found( "There is no such group." );
	let ( head , list ) = lists::find( tx , id )?.ok_or_else( missing )?;
	if head.gone.is_some() || list.kind != lists::text::Kind::Group {
		return Err( missing().into() );
	}
	Ok( ( head.name.unwrap_or_default() , list ) )
}

impl Carrying {
	/// Says what would happen if a group went. `members` of the input has what becomes of each.
	pub( crate ) fn preview_group( &self , call: &Call , input: &Input ) -> Result<GroupPreview> {
		let group = owner::read_id_of( input , "group" )?;
		let into = match input.optional_text( "into" )? {
			Some( _ ) => owner::read_id_of( input , "into" )? ,
			None => Uuid::random() ,
		};
		let ( from , to ) = self
			.people
			.two_places( owner::read_id_of( input , "from" )? , owner::read_id_of( input , "to" )? )?;
		let ( name , list ) = from.database.view( |tx| group_in( tx , group ) )?;
		// Everybody here is an ordinary group there, which has the name of the instance.
		let name = if group == lists::everyone_of( from.id ) { from.name() } else { name };
		let mut picked = BTreeMap::new();
		for one in input.objects( "members" )? {
			let place = match one.text( "place" )? {
				"move" => Place::Move ,
				"both" => Place::Both ,
				"leave" => Place::Leave ,
				_ => {
					return Err(
						Failure::bad_input( "members" , "Pick move, both or leave." ).into()
					);
				}
			};
			picked.insert( owner::read_id_of( &one , "account" )? , place );
		}
		let accounts =
			list.accounts().map( |id| ( id , picked.get( &id ).copied().unwrap_or_default() ) );
		let members = self.people.places_for( call , &to , accounts.collect() )?;
		let manages = |one: &Placed| one.place != Place::Leave && list.is_managed_by( one.account );
		if !members.iter().any( manages ) {
			let problem = "Somebody who manages the group has to be in the other instance too.";
			return Err( Failure::not_possible( problem ).into() );
		}
		let ( mut docs , mut missing ) = ( BTreeMap::new() , Vec::new() );
		for collection in from.collections.all() {
			if collection.keep.is_throwaway {
				continue;
			}
			let left = self.docs.count_under( &from , &collection , group )?;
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
		let apps = self.apps_of( to.id , ( from.id , group ) )?;
		let apps = apps.into_iter().map( |( _ , name )| name ).collect::<Vec<_>>();
		let shared = from.database.view( |tx| lists::count_with( tx , group ) )?;
		// Who goes where cannot change until it starts. What is counted can, and goes along too.
		let names: Vec<_> = docs.values().map( |( name , _ )| name ).collect();
		let places: Vec<_> =
			members.iter().map( |one| ( one.account.to_string() , one.place ) ).collect();
		let said = format!(
			"{group}\n{}\n{}\n{into}\n{}\n{places:?}\n{names:?}\n{missing:?}\n{apps:?}" ,
			from.id , to.id , list.number ,
		);
		Ok( GroupPreview {
			group ,
			into ,
			from: from.id ,
			to: to.id ,
			name ,
			members ,
			docs ,
			missing ,
			apps ,
			shared ,
			hash: hash_text( &said ) ,
		})
	}

	/// The groups of an instance, with how many are in each.
	pub( super ) fn groups( &self , input: &Input ) -> Result<Json> {
		let instance = self.people.instance( owner::read_id_of( input , "instance" )? );
		let instance =
			instance.ok_or_else( || Failure::not_found( "There is no such instance." ) )?;
		let all = instance.database.view( lists::groups_with_members )?;
		let everyone = lists::everyone_of( instance.id );
		let everyone = instance
			.database
			.view( |tx| Ok( group_in( tx , everyone ).is_ok().then_some( everyone ) ) )?;
		let all = all.into_iter().filter( |( id , .. )| *id != lists::everyone_of( instance.id ) );
		let all = all.map( |( id , name , members )| {
			let members = members.into_iter().map( Json::from ).collect();
			Json::object( [
				( "id" , id.into() ) ,
				( "name" , name.into() ) ,
				( "members" , Json::List( members ) ) ,
			])
		});
		Ok( Json::object( [
			( "items" , Json::List( all.collect() ) ) ,
			( "everyone" , everyone.map_or( Json::Null , Json::from ) ) ,
		]))
	}

	/// The apps of an instance that are limited to a group of another one.
	pub( super ) fn apps_of( &self , to: Uuid , group: ( Uuid , Uuid ) ) -> Result<Vec<( Uuid , String )>> {
		let mut found = Vec::new();
		for ( id , name , _ ) in self.apps.in_instance( to ) {
			if self.people.is_limited_to( id , group )? {
				found.push( ( id , name ) );
			}
		}
		Ok( found )
	}

	/// How docs under a group go, once its new one fits how the old one is now.
	pub( super ) fn group_route(
		carry: &Carry ,
		from: &Instance ,
		to: &Instance ,
	) -> Result<Option<GroupRoute>> {
		let Some( ready ) = carry.group.as_ref().and_then( |group| group.ready.as_ref() ) else {
			return Ok( None );
		};
		let old = from.database.view( |tx| lists::find( tx , carry.account ) )?;
		let new = to.database.view( |tx| lists::find( tx , carry.into ) )?;
		let Some( ( ( _ , old ) , ( head , new ) ) ) = old.zip( new ) else { return Ok( None ) };
		let fits = old.number == ready.number
			&& old.secret.number == ready.key.secret
			&& head.gone.is_none();
		Ok( fits.then( || GroupRoute {
			group: carry.account ,
			under: Under { list: new.id , number: new.number , secret: new.secret.number } ,
			key: ready.key.clone() ,
			heir: ready.by ,
		}))
	}

	/// Whether the group that goes has no new one yet that fits it.
	pub( super ) fn needs_group( &self , carry: &Carry ) -> Result<bool> {
		if carry.group.is_none() {
			return Ok( false );
		}
		let ( from , to ) = self.both( carry )?;
		Ok( Self::group_route( carry , &from , &to )?.is_none() )
	}

	/// The accounts of somebody in the old and the new place with which they can carry a group.
	pub( super ) fn manager_of( &self , carry: &Carry , person: Uuid ) -> Result<Option<( Uuid , Uuid )>> {
		let Some( group ) = &carry.group else { return Ok( None ) };
		let from = self.people.instance( carry.from ).context( "an instance of a move is gone" )?;
		let Some( ( _ , list ) ) = from.database.view( |tx| lists::find( tx , carry.account ) )? else {
			return Ok( None );
		};
		for ( old , new ) in &group.members {
			if list.is_managed_by( *old ) && self.people.has_account( person , &[ *old ] )? {
				return Ok( Some( ( *old , *new ) ) );
			}
		}
		Ok( None )
	}

	/// What a browser needs to make the new group: who is in it, and with which rights.
	pub( super ) fn show_group( &self , carry: &Carry ) -> Result<Option<Json>> {
		let Some( group ) = &carry.group else { return Ok( None ) };
		let ( from , _ ) = self.both( carry )?;
		let ( _ , list ) = from.database.view( |tx| group_in( tx , carry.account ) )?;
		let members = list.members.iter().filter_map( |member| {
			let was = member.who()?.id();
			let account = *group.members.get( &was )?;
			let until = member.until.map( |until| ( "until" , until.into() ) );
			let parts = [
				( "was" , was.into() ) ,
				( "account" , account.into() ) ,
				( "can" , member.can.as_str().into() ) ,
				( "manages" , member.manages.into() ) ,
			];
			Some( Json::object( parts.into_iter().chain( until ) ) )
		});
		Ok( Some( Json::object( [
			( "id" , carry.account.into() ) ,
			( "into" , carry.into.into() ) ,
			( "name" , carry.name.as_str().into() ) ,
			( "number" , list.number.into() ) ,
			( "secret" , list.secret.number.into() ) ,
			( "is_ready" , ( !self.needs_group( carry )? ).into() ) ,
			( "members" , Json::List( members.collect() ) ) ,
		])))
	}

	/// Takes what a browser says of the new group that it made.
	pub( super ) fn read_ready( &self , carry: &Carry , person: Uuid , input: &Input ) -> Result<Ready> {
		let ( from , to ) = self.both( carry )?;
		let ( _ , by ) = self
			.manager_of( carry , person )?
			.ok_or_else( || Failure::not_allowed( "You do not manage this group." ) )?;
		let ( _ , old ) = from.database.view( |tx| group_in( tx , carry.account ) )?;
		let ( _ , new ) = to.database.view( |tx| group_in( tx , carry.into ) )?;
		let number = input.optional_number( "number" )?.unwrap_or_default();
		let key = SealedSecret {
			secret: input.optional_number( "secret" )?.unwrap_or_default() ,
			number: input.optional_number( "key_number" )?.unwrap_or_default() ,
			key: owner::read_sealed( input , "key" , owner::LONGEST_KEY )? ,
		};
		// Somebody can have changed either one since.
		if number != old.number
			|| key.secret != old.secret.number
			|| key.number != new.secret.number
		{
			return Err( Failure::changed( None ).into() );
		}
		if !new.is_managed_by( by ) {
			return Err( Failure::not_allowed( "You do not manage the new group." ).into() );
		}
		Ok( Ready { number , by , key } )
	}
}
