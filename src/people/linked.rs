//! Instances that work together. The owner links two of them, and everybody whom the link covers gets
//! a guest place in the other one: an account like any other, which belongs to the link. What the
//! link allows is looked up here and in the lists, and never kept anywhere that it could be old.

use std::collections::btree_map::Entry;
use std::collections::{ BTreeMap , BTreeSet };
use std::sync::{ Arc , PoisonError };

use anyhow::Result;
use jiff::Timestamp;
use serde::{ Deserialize , Serialize };

use super::joining::read_uuid;
use super::sessions::still_signed_in;
use super::start_over::accounts_of;
use super::{ Account , Instance , Member , People , Person };
use crate::encryption::Uuid;
use crate::json::Json;
use crate::lists::{ self , Guest };
use crate::owner;
use crate::store::{ ACCOUNTS , HANDING_OVER , INSTANCE_LINKS , KNOWN_PEOPLE , PEOPLE , Tx };
use crate::wire::{ Call , Failure , Input };

/// One link. It is never deleted before its instance is, so that linking again finds the guests.
#[ derive( Clone , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
pub( super ) struct InstanceLink {
	sides: [ Side; 2 ] ,
	/// Whether people find each other.
	sees: bool ,
	/// Whether anything can be shared across.
	shares: bool ,
	/// Whether the apps of the other side open.
	opens: bool ,
	/// Whether the group of everybody means the other side too.
	counts: bool ,
	/// What the guests are: `viewer` or `user`.
	role: String ,
	made: Timestamp ,
	ended: Option<Timestamp> ,
}

/// Whom it covers in one of them.
#[ derive( Clone , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
struct Side {
	instance: Uuid ,
	/// Nobody else is covered than who is in one of these, if there are any.
	groups: Option<BTreeSet<Uuid>> ,
}

/// All accounts, and the people who have them.
type Everybody = ( Vec<( Uuid , Account )> , BTreeMap<Uuid , Person> );

/// A guest place that somebody is to have.
struct Wanted {
	link: Uuid ,
	person: Uuid ,
	stands_for: Uuid ,
	to: Uuid ,
	name: String ,
	role: String ,
	guest: Guest ,
}

fn all( tx: &Tx ) -> Result<Vec<( Uuid , InstanceLink )>> {
	let all = tx.all::<InstanceLink>( INSTANCE_LINKS )?.into_iter();
	all.map( |( place , link )| Ok( ( Uuid::from_slice( &place )? , link ) ) ).collect()
}

/// Takes the links of an instance away that is deleted for good.
pub( super ) fn purge_links( tx: &crate::store::WriteTx , instance: Uuid ) -> Result<()> {
	for ( id , link ) in all( tx )? {
		if link.sides.iter().any( |side| side.instance == instance ) {
			tx.delete( INSTANCE_LINKS , id.as_bytes() )?;
		}
	}
	Ok( () )
}

impl InstanceLink {
	fn read( people: &People , input: &Input , now: Timestamp ) -> Result<Self> {
		let side = |name: &str| {
			let one = Input::from( input.object( name )?.clone() );
			let id = read_uuid( &one , "instance" )?;
			let there = people.instance( id ).filter( |one| !one.is_test );
			there.ok_or_else( || Failure::not_found( "There is no such instance." ) )?;
			let groups =
				one.value( "groups" ).map( |_| people.read_groups( &one , id ) ).transpose()?;
			if groups.as_ref().is_some_and( BTreeSet::is_empty ) {
				let problem = "Pick a group, or cover everyone.";
				return Err( Failure::bad_input( "groups" , problem ).into() );
			}
			anyhow::Ok( Side { instance: id , groups } )
		};
		let sides = [ side( "from" )? , side( "to" )? ];
		if sides[ 0 ].instance == sides[ 1 ].instance {
			return Err( Failure::bad_input( "to" , "Pick two different instances." ).into() );
		}
		let role = input.text( "role" )?;
		if ![ "viewer" , "user" ].contains( &role ) {
			return Err( Failure::bad_input( "role" , "role must be viewer or user." ).into() );
		}
		let link = Self {
			sides ,
			sees: input.flag( "sees" )? ,
			shares: input.flag( "shares" )? ,
			opens: input.flag( "opens" )? ,
			counts: input.flag( "counts" )? ,
			role: role.to_owned() ,
			made: now ,
			ended: None ,
		};
		if link.shares && !link.sees {
			let problem = "People have to see each other before they can share.";
			return Err( Failure::bad_input( "shares" , problem ).into() );
		}
		if link.counts && !link.shares {
			let problem = "Nobody can count as everyone if nothing can be shared.";
			return Err( Failure::bad_input( "counts" , problem ).into() );
		}
		Ok( link )
	}

	fn is_between( &self , other: &Self ) -> bool {
		let own =
			|link: &Self| link.sides.iter().map( |side| side.instance ).collect::<BTreeSet<_>>();
		own( self ) == own( other )
	}

	/// The sides with the one that each leads to.
	fn ways( &self ) -> [ ( &Side , &Side ); 2 ] {
		let [ one , other ] = &self.sides;
		[ ( one , other ) , ( other , one ) ]
	}

	fn side_of( &self , instance: Uuid ) -> Option<&Side> {
		self.sides.iter().find( |side| side.instance == instance )
	}

	fn guest( &self ) -> Guest {
		Guest { shares: self.shares , counts: self.counts }
	}
}

impl People {
	/// Whether a link can lead somewhere now.
	fn works( &self , link: &InstanceLink ) -> bool {
		let is_there = |side: &Side| self.instance( side.instance ).is_some();
		link.ended.is_none() && link.sides.iter().all( is_there )
	}

	/// Whether somebody at home in an instance is covered by this side of a link.
	fn covers( &self , side: &Side , account: Uuid ) -> Result<bool> {
		side.groups.as_ref().map_or( Ok( true ) , |groups| self.is_in( side.instance , account , groups ) )
	}

	/// Who is to have a guest place by a link, and how many are in both places already.
	fn wanted(
		&self ,
		( id , link ): ( Uuid , &InstanceLink ) ,
		accounts: &[ ( Uuid , Account ) ] ,
		people: &BTreeMap<Uuid , Person> ,
	) -> Result<( Vec<Wanted> , BTreeSet<Uuid> )> {
		let now = ( self.now )();
		let ( mut wanted , mut both ) = ( Vec::<Wanted>::new() , BTreeSet::new() );
		for ( side , other ) in link.ways() {
			for ( account , one ) in accounts {
				let Some( person ) = people.get( &one.person ) else { continue };
				let is_here = one.instance == side.instance && !one.is_guest();
				// The owner is everywhere, and a service account nowhere else.
				if !is_here
					|| person.owner || person.service
					|| one.is_over( &person.time_zone , now )
					|| !self.covers( side , *account )?
				{
					continue;
				}
				// Also if their time there is over, because that is what somebody decided.
				let is_at_home = |( _ , there ): &( Uuid , Account )| {
					there.person == one.person
						&& there.instance == other.instance
						&& !there.is_guest()
				};
				if accounts.iter().any( is_at_home ) {
					both.insert( one.person );
					continue;
				}
				if wanted.iter().any( |had| had.person == one.person && had.to == other.instance )
				{
					continue;
				}
				wanted.push( Wanted {
					link: id ,
					person: one.person ,
					stands_for: *account ,
					to: other.instance ,
					name: one.name.clone() ,
					role: link.role.clone() ,
					guest: link.guest() ,
				});
			}
		}
		Ok( ( wanted , both ) )
	}

	/// All accounts, and the people who have them. Of each person the oldest account comes first.
	fn everybody_now( tx: &Tx ) -> Result<Everybody> {
		let mut accounts = Vec::new();
		let mut people = BTreeMap::new();
		for ( place , account ) in tx.all::<Account>( ACCOUNTS )? {
			if let Entry::Vacant( place ) = people.entry( account.person ) {
				// While a host is taken over from an export, an account can be there before its person.
				let Some( person ) = tx.get( PEOPLE , account.person.as_bytes() )? else { continue };
				place.insert( person );
			}
			accounts.push( ( Uuid::from_slice( &place )? , account ) );
		}
		accounts.sort_by_key( |( id , one )| ( one.made , *id ) );
		Ok( ( accounts , people ) )
	}

	/// Gives everybody whom a link covers their guest place, pauses the places that none covers any
	/// more, and ends what is open in those that changed. Doing it again changes nothing.
	///
	/// # Errors
	///
	/// Those of the disk.
	pub( crate ) fn settle_links( &self ) -> Result<()> {
		if self.settle_guests()? { self.follow_the_pick() } else { Ok( () ) }
	}

	/// The same without what the overall pick says of new accounts. It says if there are any.
	pub( super ) fn settle_guests( &self ) -> Result<bool> {
		let _one_at_a_time = self.linking.lock().unwrap_or_else( PoisonError::into_inner );
		let ( links , ( accounts , people ) ) =
			self.database.view( |tx| Ok( ( all( tx )? , Self::everybody_now( tx )? ) ) )?;
		if links.is_empty() && !accounts.iter().any( |( _ , one )| one.is_guest() ) {
			return Ok( false );
		}
		let now = ( self.now )();
		let mut wanted = Vec::new();
		for ( id , link ) in links.iter().filter( |( _ , link )| self.works( link ) ) {
			wanted.extend( self.wanted( ( *id , link ) , &accounts , &people )?.0 );
		}
		let ( mut changed , mut new ) = ( Vec::new() , Vec::new() );
		let mut rights: BTreeMap<Uuid , Vec<( Uuid , Guest , bool )>> = BTreeMap::new();
		for ( id , account ) in accounts.iter().filter( |( _ , one )| one.is_guest() ) {
			let is_it = |one: &Wanted| {
				( Some( one.link ) , one.person , one.to )
					== ( account.link , account.person , account.instance )
			};
			let found = wanted.iter().position( is_it ).map( |at| wanted.swap_remove( at ) );
			let ( after , guest ) = match found {
				Some( found ) => {
					let after = Account {
						name: found.name ,
						role: found.role ,
						stands_for: Some( found.stands_for ) ,
						uncovered: None ,
						..account.clone()
					};
					( after , found.guest )
				}
				None => {
					let uncovered = account.uncovered.or( Some( now ) );
					( Account { uncovered , ..account.clone() } , Guest::default() )
				}
			};
			let is_same = ( &after.name , &after.role , after.stands_for , after.uncovered )
				== ( &account.name , &account.role , account.stands_for , account.uncovered );
			if !is_same {
				changed.push( ( *id , after ) );
			}
			let is_left = account.uncovered.is_none() && found_none( &changed , *id );
			rights.entry( account.instance ).or_default().push( ( *id , guest , is_left ) );
		}
		for one in wanted {
			let id = Uuid::random();
			rights.entry( one.to ).or_default().push( ( id , one.guest , false ) );
			let account = Account {
				made: Some( now ) ,
				link: Some( one.link ) ,
				stands_for: Some( one.stands_for ) ,
				..Account::new( one.person , one.to , one.name , one.role )
			};
			new.push( ( id , account ) );
		}
		// Before anybody has the account. Without this it would be one like those at home.
		let mut ended: BTreeSet<Uuid> = changed.iter().map( |( id , _ )| *id ).collect();
		for ( instance , guests ) in rights {
			let Some( instance ) = self.instance_at( instance ) else { continue };
			let is_new = |id: &Uuid| new.iter().any( |( one , _ )| one == id );
			ended.extend( save_rights( &instance , &guests , now )?.iter().filter( |id| !is_new( id ) ) );
		}
		if !changed.is_empty() || !new.is_empty() {
			self.database.update( |tx| {
				for ( id , after ) in &changed {
					// Somebody can have removed it since.
					if tx.get::<Account>( ACCOUNTS , id.as_bytes() )?.is_some() {
						tx.change( ACCOUNTS , id.as_bytes() , |one: &mut Account| {
							one.name.clone_from( &after.name );
							one.role.clone_from( &after.role );
							( one.stands_for , one.uncovered ) =
								( after.stands_for , after.uncovered );
						})?;
					}
				}
				for ( id , account ) in &new {
					let own = account
						.stands_for
						.map( |own| tx.get::<Account>( ACCOUNTS , own.as_bytes() ) );
					if own.transpose()?.flatten().is_some() {
						tx.put( ACCOUNTS , id.as_bytes() , account )?;
					}
				}
				Ok( () )
			})?;
		}
		if !ended.is_empty() {
			self.end_those( &|_ , account , _ , _| ended.contains( &account ) )?;
		}
		Ok( !new.is_empty() )
	}

	/// An instance, also one that was put away.
	fn instance_at( &self , id: Uuid ) -> Option<Arc<Instance>> {
		self.instances.read().unwrap_or_else( PoisonError::into_inner ).get( &id ).cloned()
	}

	/// The link that made a guest place, while it covers it.
	fn link_behind( &self , tx: &Tx , account: &Account ) -> Result<Option<InstanceLink>> {
		let Some( id ) = account.link.filter( |_| account.uncovered.is_none() ) else {
			return Ok( None );
		};
		// Without the account at home there is nobody whom the link covers.
		if let Some( home ) = account.stands_for
			&& tx.get::<Account>( ACCOUNTS , home.as_bytes() )?.is_none()
		{
			return Ok( None );
		}
		let found: Option<InstanceLink> = tx.get( INSTANCE_LINKS , id.as_bytes() )?;
		Ok( found.filter( |link| self.works( link ) ) )
	}

	/// Whether a guest can open apps at all.
	pub( super ) fn lets_open( &self , tx: &Tx , account: Uuid ) -> Result<bool> {
		let Some( account ) = tx.get::<Account>( ACCOUNTS , account.as_bytes() )? else {
			return Ok( false );
		};
		if !account.is_guest() {
			return Ok( true );
		}
		Ok( self.link_behind( tx , &account )?.is_some_and( |link| link.opens ) )
	}

	/// The guest places of one of somebody's accounts where docs can be for them, by the name of the
	/// instance. With none of the two ticks there is nothing to see.
	pub( crate ) fn sides_of( &self , member: &Member ) -> Result<Vec<Member>> {
		if member.stands_for.is_some() {
			return Ok( Vec::new() );
		}
		let person = self.database.view( |tx| {
			let found: Option<Account> = tx.get( ACCOUNTS , member.id.as_bytes() )?;
			Ok( found.map( |one| one.person ) )
		})?;
		let Some( person ) = person else { return Ok( Vec::new() ) };
		let mut found = self.accounts_of( person )?;
		found.retain( |one| one.stands_for == Some( member.id ) && !one.is_over );
		let mut sides = Vec::new();
		for one in found {
			let can = self.database.view( |tx| {
				let account: Option<Account> = tx.get( ACCOUNTS , one.id.as_bytes() )?;
				let link = account.map( |account| self.link_behind( tx , &account ) ).transpose()?;
				Ok( link.flatten().is_some_and( |link| link.shares || link.opens ) )
			})?;
			if can {
				sides.push( one );
			}
		}
		Ok( sides )
	}

	/// Whom of its instance an account does not find. Somebody at home finds the guests that a link
	/// lets them see, if it covers them too. A guest finds whom the link covers there, and never the
	/// guests of another one.
	pub( crate ) fn hidden_from( &self , viewer: Uuid ) -> Result<BTreeSet<Uuid>> {
		let ( own , accounts , links ) = self.database.view( |tx| {
			let own: Option<Account> = tx.get( ACCOUNTS , viewer.as_bytes() )?;
			Ok( ( own , Self::everybody_now( tx )?.0 , all( tx )? ) )
		})?;
		let Some( own ) = own else { return Ok( BTreeSet::new() ) };
		let here = accounts.iter().filter( |( _ , one )| one.instance == own.instance );
		let links: BTreeMap<_ , _> = links.into_iter().collect();
		let lets_see = |link: Option<Uuid>| {
			let link = link.and_then( |id| links.get( &id ) );
			link.filter( |link| link.sees && self.works( link ) )
		};
		let is_owner = self.is_owner( own.person )?;
		let mut covered: BTreeMap<( Uuid , Uuid ) , bool> = BTreeMap::new();
		let mut is_covered = |link: Uuid , account: Uuid| {
			if let Some( known ) = covered.get( &( link , account ) ) {
				return Ok( *known );
			}
			let side = links.get( &link ).and_then( |link| link.side_of( own.instance ) );
			let found = side.map_or( Ok( false ) , |side| self.covers( side , account ) )?;
			covered.insert( ( link , account ) , found );
			anyhow::Ok( found )
		};
		let mut hidden = BTreeSet::new();
		for ( id , one ) in here {
			if *id == viewer || one.person == own.person {
				continue;
			}
			let is_seen = match ( own.link , one.link ) {
				( None , None ) => true ,
				( None , Some( link ) ) => {
					one.uncovered.is_none()
						&& lets_see( Some( link ) ).is_some()
						&& ( is_owner || is_covered( link , viewer )? )
				}
				( Some( link ) , None ) => lets_see( Some( link ) ).is_some() && is_covered( link , *id )? ,
				( Some( link ) , Some( other ) ) => {
					link == other && one.uncovered.is_none() && lets_see( Some( link ) ).is_some()
				}
			};
			if !is_seen {
				hidden.insert( *id );
			}
		}
		Ok( hidden )
	}

	/// Every link, the instances that there are to choose from, and whom the owner still has to vouch
	/// for.
	pub( crate ) fn list_links( &self ) -> Result<Json> {
		let ( links , ( accounts , people ) , unknown ) = self
			.database
			.view( |tx| Ok( ( all( tx )? , Self::everybody_now( tx )? , self.unknown_guests( tx )? ) ) )?;
		let mut items = Vec::new();
		for ( id , link ) in links.iter().filter( |( _ , link )| link.ended.is_none() ) {
			let mut sides = Vec::new();
			for ( side , other ) in link.ways() {
				let Some( instance ) = self.instance_at( side.instance ) else { continue };
				let covered = accounts.iter().filter( |( _ , one )| {
					one.link == Some( *id )
						&& one.instance == other.instance
						&& one.uncovered.is_none()
				});
				let groups = side.groups.as_ref().map( |groups| {
					let there = self.groups_in( side.instance )?;
					let there = there.into_iter().filter( |( id , _ )| groups.contains( id ) );
					anyhow::Ok( Json::List( there.map( show_group ).collect() ) )
				});
				sides.push( Json::object( [
					( "instance" , instance.to_json() ) ,
					( "groups" , groups.transpose()?.into() ) ,
					( "people" , ( covered.count() as u64 ).into() ) ,
				]));
			}
			let ( _ , both ) = self.wanted( ( *id , link ) , &accounts , &people )?;
			items.push( Json::object( [
				( "id" , ( *id ).into() ) ,
				( "sides" , Json::List( sides ) ) ,
				( "sees" , link.sees.into() ) ,
				( "shares" , link.shares.into() ) ,
				( "opens" , link.opens.into() ) ,
				( "counts" , link.counts.into() ) ,
				( "role" , link.role.as_str().into() ) ,
				( "both" , ( both.len() as u64 ).into() ) ,
				( "made_at" , link.made.into() ) ,
				( "works" , self.works( link ).into() ) ,
			]));
		}
		let mut instances = Vec::new();
		for id in self.instance_names().into_values() {
			let Some( instance ) = self.instance( id ).filter( |one| !one.is_test ) else { continue };
			let groups = self.groups_in( id )?.into_iter().map( show_group ).collect();
			let Json::Object( mut shown ) = instance.to_json() else { continue };
			shown.insert( "groups".to_owned() , Json::List( groups ) );
			instances.push( Json::Object( shown ) );
		}
		Ok( Json::object( [
			( "items" , Json::List( items ) ) ,
			( "instances" , Json::List( instances ) ) ,
			( "unknown" , Json::List( unknown ) ) ,
		]))
	}

	/// The guests whom nobody vouches for where they are, but who have said what their key is.
	fn unknown_guests( &self , tx: &Tx ) -> Result<Vec<Json>> {
		let mut found = Vec::new();
		for ( place , guest ) in tx.all::<Account>( ACCOUNTS )? {
			if !guest.is_guest()
				|| guest.uncovered.is_some()
				|| self.instance( guest.instance ).is_none()
				|| owner::first_text_hash( tx , guest.person )?.is_none()
			{
				continue;
			}
			let mut is_known = false;
			for by in tx.places( KNOWN_PEOPLE , guest.person.as_bytes() , None , usize::MAX )? {
				let by = tx.get::<Account>( ACCOUNTS , &by[ 16.. ] )?;
				is_known |= by.is_some_and( |by| {
					by.instance == guest.instance && by.person != guest.person
				});
			}
			if !is_known {
				found.push( Json::object( [
					( "account" , Uuid::from_slice( &place )?.into() ) ,
					( "person" , guest.person.into() ) ,
					( "instance" , guest.instance.into() ) ,
				]));
			}
		}
		Ok( found )
	}

	/// Counts whom a link would cover on each side, before it is saved.
	pub( crate ) fn preview_link( &self , input: &Input ) -> Result<( [ Uuid; 2 ] , [ u64; 2 ] , u64 )> {
		let link = InstanceLink::read( self , input , ( self.now )() )?;
		let ( accounts , people ) = self.database.view( Self::everybody_now )?;
		let ( wanted , both ) = self.wanted( ( Uuid::random() , &link ) , &accounts , &people )?;
		let count = |to: Uuid| wanted.iter().filter( |one| one.to == to ).count() as u64;
		let [ one , other ] = [ 0 , 1 ].map( |at| link.sides[ at ].instance );
		Ok( ( [ one , other ] , [ count( other ) , count( one ) ] , both.len() as u64 ) )
	}

	/// Saves a link between two instances. There is one for both, so this changes it if it is there,
	/// and brings an ended one back with all its guests.
	pub( crate ) fn save_link( &self , call: &Call , input: &Input ) -> Result<Json> {
		let session = call.signed_in()?.session;
		let new = InstanceLink::read( self , input , ( self.now )() )?;
		let id = self.database.update( |tx| {
			still_signed_in( tx , session )?;
			let old = all( tx )?.into_iter().find( |( _ , link )| link.is_between( &new ) );
			let ( id , made ) =
				old.map_or( ( Uuid::random() , new.made ) , |( id , link )| ( id , link.made ) );
			let link = InstanceLink { made , ..new.clone() };
			tx.replace( INSTANCE_LINKS , id.as_bytes() , &link )?;
			Ok( id )
		})?;
		self.follow_link( id )?;
		let name = self.name_of_link( &new );
		Ok( Json::object( [ ( "id" , id.into() ) , ( "name" , name.into() ) ] ) )
	}

	/// Ends one. Its guests are out at once, and nothing of theirs is deleted.
	pub( crate ) fn end_link( &self , call: &Call , input: &Input ) -> Result<Json> {
		let ( session , id ) = ( call.signed_in()?.session , read_uuid( input , "id" )? );
		let link = self.database.update( |tx| {
			still_signed_in( tx , session )?;
			let found: Option<InstanceLink> = tx.get( INSTANCE_LINKS , id.as_bytes() )?;
			let found = found.filter( |link| link.ended.is_none() );
			let found = found.ok_or_else( || Failure::not_found( "There is no such link." ) )?;
			let ended = Some( ( self.now )() );
			tx.put( INSTANCE_LINKS , id.as_bytes() , &InstanceLink { ended , ..found.clone() } )?;
			Ok( found )
		})?;
		self.follow_link( id )?;
		Ok( Json::object( [ ( "name" , self.name_of_link( &link ).into() ) ] ) )
	}

	/// What a link changes for its guests counts at once, also in pages that are open.
	fn follow_link( &self , id: Uuid ) -> Result<()> {
		self.settle_links()?;
		// The pages of those at home show the other side too, and have to ask again what there is.
		let accounts = self.database.view( |tx| {
			let mut found = BTreeSet::new();
			for ( place , one ) in tx.all::<Account>( ACCOUNTS )? {
				if one.link == Some( id ) {
					found.insert( Uuid::from_slice( &place )? );
					found.extend( one.stands_for );
				}
			}
			Ok( found )
		})?;
		self.end_those( &|_ , account , _ , _| accounts.contains( &account ) )
	}

	fn name_of_link( &self , link: &InstanceLink ) -> String {
		let names = link.sides.iter().filter_map( |side| self.instance_at( side.instance ) );
		names.map( |one| one.name() ).collect::<Vec<_>>().join( " – " )
	}

	/// The places of their own that somebody has, without those as a guest.
	pub( super ) fn homes_of( tx: &Tx , person: Uuid ) -> Result<Vec<( Uuid , Account )>> {
		let mut found = accounts_of( tx , person )?;
		found.retain( |( _ , one )| !one.is_guest() );
		Ok( found )
	}
}

/// Whether the change of an account was that nothing covers it any more.
fn found_none( changed: &[ ( Uuid , Account ) ] , id: Uuid ) -> bool {
	changed.last().is_some_and( |( one , after )| *one == id && after.uncovered.is_some() )
}

/// Writes what the guests of an instance can have there, and gives those for whom that changed.
fn save_rights(
	instance: &Instance ,
	guests: &[ ( Uuid , Guest , bool ) ] ,
	now: Timestamp ,
) -> Result<BTreeSet<Uuid>> {
	let mut wanted = Vec::new();
	instance.database.view( |tx| {
		for ( id , guest , is_left ) in guests {
			if *is_left || !lists::has_guest( tx , *id , *guest )? {
				wanted.push( ( *id , *guest , *is_left ) );
			}
		}
		Ok( () )
	})?;
	if wanted.is_empty() {
		return Ok( BTreeSet::new() );
	}
	instance.database.update( |tx| {
		let mut changed = BTreeSet::new();
		for ( id , guest , is_left ) in &wanted {
			if lists::set_guest( tx , *id , *guest , now )? {
				changed.insert( *id );
			}
			// What they own is counted anew, for the admins.
			if *is_left {
				tx.delete( HANDING_OVER , id.as_bytes() )?;
			}
		}
		Ok( changed )
	})
}

fn show_group( ( id , name ): ( Uuid , String ) ) -> Json {
	Json::object( [ ( "id" , id.into() ) , ( "name" , name.into() ) ] )
}

#[ cfg( test ) ]
impl People {
	/// Links two instances with these of the ticks: `sees`, `shares`, `opens` and `counts`.
	pub( crate ) fn link_test_instances( &self , one: Uuid , other: Uuid , ticks: &[ &str ] ) -> Uuid {
		let has = |tick| ticks.contains( &tick );
		let link = InstanceLink {
			sides: [ one , other ].map( |instance| Side { instance , groups: None } ) ,
			sees: has( "sees" ) ,
			shares: has( "shares" ) ,
			opens: has( "opens" ) ,
			counts: has( "counts" ) ,
			role: "user".to_owned() ,
			made: Timestamp::now() ,
			ended: has( "ended" ).then( Timestamp::now ) ,
		};
		let id = self.database.update( |tx| {
			let old = all( tx )?.into_iter().find( |( _ , old )| old.is_between( &link ) );
			let id = old.map_or_else( Uuid::random , |( id , _ )| id );
			tx.replace( INSTANCE_LINKS , id.as_bytes() , &link )?;
			Ok( id )
		});
		let id = id.unwrap();
		self.settle_links().unwrap();
		id
	}

	/// Makes an account the place of a guest, whose own one is in another instance.
	pub( crate ) fn make_test_guest( &self , account: Uuid , home: Uuid , link: Uuid ) -> Uuid {
		let id = Uuid::random();
		let made = self.database.update( |tx| {
			let one: Account = tx.get( ACCOUNTS , account.as_bytes() )?.unwrap();
			let own = Account { instance: home , ..one.clone() };
			tx.put( ACCOUNTS , id.as_bytes() , &own )?;
			let guest = Account { link: Some( link ) , stands_for: Some( id ) , ..one };
			tx.put( ACCOUNTS , account.as_bytes() , &guest )
		});
		made.unwrap();
		self.settle_links().unwrap();
		id
	}

	pub( crate ) fn test_lets_open( &self , account: Uuid ) -> bool {
		self.database.view( |tx| self.lets_open( tx , account ) ).unwrap()
	}

	/// The guest places of an instance: the account, whom it stands for, and whether it is covered.
	pub( crate ) fn test_guests_in( &self , instance: Uuid ) -> Vec<( Uuid , Uuid , bool )> {
		let all = self.database.view( |tx| tx.all::<Account>( ACCOUNTS ) ).unwrap().into_iter();
		all.filter( |( _ , one )| one.instance == instance && one.is_guest() )
			.map( |( id , one )| {
				let id = Uuid::from_slice( &id ).unwrap();
				( id , one.stands_for.unwrap() , one.uncovered.is_none() )
			})
			.collect()
	}
}
