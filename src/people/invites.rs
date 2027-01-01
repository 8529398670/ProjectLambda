//! Invites: links with which somebody gets an account in an instance. One is for one person, or it
//! is a group link with several places. Who can make one, see it and end it is decided here, and
//! what happens when it is used is in `joining`.

use std::collections::{ BTreeMap , BTreeSet };
use std::time::Duration;

use anyhow::Result;
use jiff::{ SignedDuration , Timestamp };
use serde::{ Deserialize , Serialize };

use super::joining::read_uuid;
use super::leaving::rank_of;
use super::links::{ Link , bad_link };
use super::members::Found;
use super::roles::Role;
use super::sessions::still_signed_in;
use super::verbs::read_name;
use super::{ Account , People , read_person };
use crate::carry;
use crate::encryption::{ SecretHash , Uuid };
use crate::json::Json;
use crate::keys::{ Credential , HOST_SCOPE };
use crate::owner::{ self , LONGEST_KEY , read_id , read_sealed };
use crate::store::{ ACCOUNTS , INVITES , Tx , WriteTx };
use crate::wire::{ Call , Failure , Input , SignedIn };

const DAY: Duration = Duration::from_secs( 24 * 60 * 60 );

/// The longest that an invite can work, in days.
const MOST_DAYS: u64 = 365;

/// How many people can come with one group link.
const MOST_PLACES: u64 = 1000;

/// How long it is there after its end, for the one who made it to vouch for whoever came with it.
const KEPT_FOR: SignedDuration = SignedDuration::from_hours( 365 * 24 );

/// How long it is told that one ran out.
const TOLD_FOR: SignedDuration = SignedDuration::from_hours( 30 * 24 );

#[ derive( Clone , Debug , Serialize , Deserialize ) ]
pub( super ) struct Invite {
	pub hash: SecretHash ,
	pub instance: Uuid ,
	pub role: String ,
	/// The account that made it. One from `host invite` has none.
	#[ serde( default ) ]
	pub by: Option<Uuid> ,
	made: Timestamp ,
	ends: Timestamp ,
	/// Whether nobody can come with it any more.
	#[ serde( default ) ]
	pub used: bool ,
	/// The key in the link, sealed for the account that made it.
	#[ serde( default ) ]
	pub key: Option<SealedKey> ,
	/// Who it is for, if it is for one person and says so.
	#[ serde( default ) ]
	name: Option<String> ,
	/// How many can come with it, if it is a group link.
	#[ serde( default ) ]
	places: Option<u64> ,
	/// The accounts that were made with it.
	#[ serde( default ) ]
	pub joined: Vec<Uuid> ,
	#[ serde( default ) ]
	cancelled: bool ,
	/// The groups that whoever comes with it gets into.
	#[ serde( default ) ]
	pub groups: BTreeSet<Uuid> ,
	/// Who came and is not in a group yet, with that group. Only the browser of somebody who
	/// manages it can put them there.
	#[ serde( default ) ]
	coming: Vec<( Uuid , Uuid )> ,
	/// The account here that whoever comes with it gets the limits of, and a copy of its docs.
	#[ serde( default ) ]
	like: Option<Like> ,
}

/// What a new person gets of somebody who is there.
#[ derive( Clone , Copy , Debug , Serialize , Deserialize ) ]
struct Like {
	account: Uuid ,
	limits: bool ,
	docs: bool ,
	/// The person who made the invite.
	by: Uuid ,
	/// Whether that one of the two can have the docs copied without a yes.
	is_agreed: bool ,
}

/// Something that only an account opens, with the number of its key.
#[ derive( Clone , Debug , Serialize , Deserialize ) ]
pub( super ) struct SealedKey {
	pub number: u64 ,
	pub key: String ,
}

impl Invite {
	/// Whether several people can come with it.
	pub fn is_group( &self ) -> bool {
		self.places.is_some()
	}

	/// Notes who came with it.
	pub fn take_place( &mut self , account: Uuid ) {
		self.joined.push( account );
		self.coming.extend( self.groups.iter().map( |group| ( account , *group ) ) );
		self.used = self.places.is_none_or( |places| self.joined.len() as u64 >= places );
	}
}

/// What a new invite is about.
struct For {
	id: Uuid ,
	instance: Uuid ,
	role: Role ,
	by: Option<( SignedIn , Uuid )> ,
	key: Option<SealedKey> ,
	lasts: Duration ,
	name: Option<String> ,
	places: Option<u64> ,
	groups: BTreeSet<Uuid> ,
	/// The invite that this one takes the place of.
	instead: Option<Uuid> ,
	like: Option<Like> ,
}

/// Reads the word for a role that somebody can be given.
pub( super ) fn read_role( word: Option<&str> ) -> Result<Role , Failure> {
	let word = word.unwrap_or( Role::User.as_str() );
	let role = Role::read( word );
	if role.as_str() != word || !Role::Owner.may_give( role ) {
		return Err( Failure::bad_input( "role" , "There is no such role." ) );
	}
	Ok( role )
}

/// Reads for how many days an invite works, if it says so.
fn read_days( input: &Input ) -> Result<Option<Duration> , Failure> {
	let Some( days ) = input.optional_number( "days" )? else { return Ok( None ) };
	if !( 1..=MOST_DAYS ).contains( &days ) {
		return Err( Failure::bad_input( "days" , "An invite can last from 1 to 365 days." ) );
	}
	Ok( Some( DAY * u32::try_from( days ).unwrap_or( u32::MAX ) ) )
}

fn no_invite() -> Failure {
	Failure::not_found( "There is no such invite." )
}

impl People {
	/// Makes an invite on the machine of the host. Nobody can vouch for whoever comes with it.
	///
	/// # Errors
	///
	/// `bad_input` or `not_found` if there is no such instance or role, `not_allowed` as long as the
	/// owner has no key, and those of the disk.
	pub fn invite( &self , instance: &str , role: Option<&str> ) -> Result<Link> {
		let found = self.find_instance( instance ).filter( |one| !one.is_test );
		let instance = found.ok_or_else( || Failure::not_found( "There is no such instance." ) )?.id;
		self.write_invite( &For {
			id: Uuid::random() ,
			instance ,
			role: read_role( role )? ,
			by: None ,
			key: None ,
			lasts: self.settings.invite_lasts ,
			name: None ,
			places: None ,
			groups: BTreeSet::new() ,
			instead: None ,
			like: None ,
		})
	}

	/// Makes one in a browser, for the instance of one of the caller's accounts.
	pub( super ) fn make_invite( &self , call: &Call , input: &Input ) -> Result<Json> {
		let from = call.signed_in()?;
		let by: Uuid = read_uuid( input , "account" )?;
		let own = self.accounts_of( from.person )?.into_iter().find( |one| one.id == by );
		let own = own.ok_or_else( || Failure::not_found( "You have no such account." ) )?;
		let role = read_role( input.optional_text( "role" )? )?;
		let places = input.optional_number( "places" )?;
		if places.is_some_and( |places| !( 1..=MOST_PLACES ).contains( &places ) ) {
			let problem = "A group link has from 1 to 1000 places.";
			return Err( Failure::bad_input( "places" , problem ).into() );
		}
		if places.is_some() && role > Role::User {
			let problem = "A group link is for viewers and users.";
			return Err( Failure::bad_input( "role" , problem ).into() );
		}
		let name = input.optional_text( "name" )?.map( |_| read_name( input , "name" ) ).transpose()?;
		let instead = input.optional_text( "instead" )?.map( |_| read_uuid( input , "instead" ) );
		let number = input.optional_number( "number" )?;
		let number = number.ok_or_else( || Failure::bad_input( "number" , "number is missing." ) )?;
		let key = Some( SealedKey { number , key: read_sealed( input , "key" , LONGEST_KEY )? } );
		let link = self.write_invite( &For {
			id: read_id( input )? ,
			instance: own.instance ,
			role ,
			by: Some( ( from , by ) ) ,
			key ,
			lasts: read_days( input )?.unwrap_or( self.settings.invite_lasts ) ,
			name ,
			places ,
			groups: self.read_groups( input , own.instance )? ,
			instead: instead.transpose()? ,
			like: self.read_like( from.person , own.instance , places , input )? ,
		})?;
		Ok( link.into() )
	}

	/// Reads whom a new person shall be like.
	fn read_like(
		&self ,
		by: Uuid ,
		instance: Uuid ,
		places: Option<u64> ,
		input: &Input ,
	) -> Result<Option<Like>> {
		let Some( like ) = input.optional_object( "like" )? else { return Ok( None ) };
		if places.is_some() {
			let problem = "A group link is for several people, who cannot all be like somebody.";
			return Err( Failure::bad_input( "like" , problem ).into() );
		}
		let like = Input::from( like.clone() );
		self.database.view( |tx| {
			let Found { id , account , own } = self.member_to_see( tx , by , &like )?;
			let ( is_self , is_owner ) = ( account.person == by , own == Role::Owner );
			if account.instance != instance
				|| !is_self && !own.may_manage( rank_of( tx , &account )? )
			{
				return Err( Failure::role_too_low().into() );
			}
			let ( limits , docs ) = ( like.flag( "limits" )? , like.flag( "docs" )? );
			Ok( Some( Like { account: id , limits , docs , by , is_agreed: is_self || is_owner } ) )
		})
	}

	/// Gives a new account what the invite says it gets of somebody else.
	pub( super ) fn make_like(
		&self ,
		tx: &WriteTx ,
		invite: &Invite ,
		( id , account ): ( Uuid , &mut Account ) ,
	) -> Result<()> {
		let Some( like ) = invite.like else { return Ok( () ) };
		// Whoever it was can be gone since.
		let Some( from ) = tx.get::<Account>( ACCOUNTS , like.account.as_bytes() )? else {
			return Ok( () );
		};
		if like.limits {
			account.limits = from.limits;
		}
		if like.docs && account.role != Role::Viewer.as_str() {
			let places = [ ( like.account , from.instance ) , ( id , account.instance ) ];
			let by = read_person( tx , like.by )?.name;
			carry::offer_all( tx , self , ( like.by , &by ) , places , like.is_agreed )?;
		}
		Ok( () )
	}

	fn write_invite( &self , what: &For ) -> Result<Link> {
		let credential = Credential::with_id( HOST_SCOPE , what.id );
		let now = ( self.now )();
		let ends = Timestamp::from_second( ( now + what.lasts ).as_second() )?;
		let invite = Invite {
			hash: credential.hash() ,
			instance: what.instance ,
			role: what.role.as_str().to_owned() ,
			by: what.by.map( |( _ , account )| account ) ,
			made: now ,
			ends ,
			used: false ,
			key: what.key.clone() ,
			name: what.name.clone() ,
			places: what.places ,
			joined: Vec::new() ,
			cancelled: false ,
			groups: what.groups.clone() ,
			coming: Vec::new() ,
			like: what.like ,
		};
		self.database.update( |tx| {
			if let Some( ( from , account ) ) = what.by {
				still_signed_in( tx , from.session )?;
				if !self.may_give( tx , account , what.role )? {
					return Err( Failure::role_too_low().into() );
				}
				if let Some( old ) = what.instead {
					self.cancel_in( tx , from.person , old )?;
				}
			}
			let Some( owner ) = owner::owner_hash( tx )? else {
				let problem =
					"First open the host in a browser of the owner that can open docs. It makes a key \
					 that new people need.";
				return Err( Failure::not_allowed( problem ).into() );
			};
			for ( place , found ) in tx.all::<Invite>( INVITES )? {
				if found.ends + KEPT_FOR <= now {
					tx.delete( INVITES , &place )?;
				}
			}
			if tx.get::<Invite>( INVITES , what.id.as_bytes() )?.is_some() {
				let problem = "There is already an invite with this ID.";
				return Err( Failure::bad_input( "id" , problem ).into() );
			}
			tx.put( INVITES , what.id.as_bytes() , &invite )?;
			let address = format!(
				"{}/_host/join#invite={}&host={}&owner={owner}" ,
				self.settings.address ,
				credential.reveal() ,
				self.keys.connections.public().fingerprint()
			);
			Ok( Link { address , ends } )
		})
	}

	/// Whether an account can give somebody a role now.
	fn may_give( &self , tx: &Tx , account: Uuid , role: Role ) -> Result<bool> {
		let found: Option<Account> = tx.get( ACCOUNTS , account.as_bytes() )?;
		let Some( found ) = found else { return Ok( false ) };
		let zone = read_person( tx , found.person )?.time_zone;
		Ok( !found.is_over( &zone , ( self.now )() ) && rank_of( tx , &found )?.may_give( role ) )
	}

	/// Whether whoever made an invite could still make it. It stops when they could not.
	fn has_maker( &self , tx: &Tx , invite: &Invite ) -> Result<bool> {
		let role = Role::read( &invite.role );
		invite.by.map_or( Ok( true ) , |account| self.may_give( tx , account , role ) )
	}

	/// Gives an invite that works now. Whatever is not right about it, the answer is that of a bad
	/// link.
	pub( super ) fn find_invite( &self , tx: &Tx , text: &str ) -> Result<( Uuid , Invite )> {
		let credential = Credential::parse_host( text ).ok_or_else( bad_link )?;
		let found: Option<Invite> = tx.get( INVITES , credential.id.as_bytes() )?;
		let works = |found: &Invite| {
			credential.matches( &found.hash )
				&& !found.used && ( self.now )() < found.ends
				&& self.instance( found.instance ).is_some()
		};
		let found = found.filter( works ).ok_or_else( bad_link )?;
		if !self.has_maker( tx , &found )? {
			return Err( bad_link().into() );
		}
		Ok( ( credential.id , found ) )
	}

	/// Gives a group link that somebody can come back with, also when no place is left on it.
	pub( super ) fn find_group_link( &self , tx: &Tx , text: &str ) -> Result<( Uuid , Invite )> {
		let credential = Credential::parse_host( text ).ok_or_else( bad_link )?;
		let found: Option<Invite> = tx.get( INVITES , credential.id.as_bytes() )?;
		let found = found.filter( |found| credential.matches( &found.hash ) ).ok_or_else( bad_link )?;
		if !self.lets_back( tx , &found )? {
			return Err( bad_link().into() );
		}
		Ok( ( credential.id , found ) )
	}

	/// Whether those who came with an invite can come back with it.
	pub( super ) fn lets_back( &self , tx: &Tx , invite: &Invite ) -> Result<bool> {
		let is_there = invite.is_group()
			&& !invite.cancelled
			&& ( self.now )() < invite.ends
			&& self.instance( invite.instance ).is_some();
		Ok( is_there && self.has_maker( tx , invite )? )
	}

	/// Says where an invite leads, and uses nothing up.
	pub( super ) fn look_at_invite( &self , call: &Call , input: &Input ) -> Result<Json> {
		self.database.view( |tx| {
			let text = input.text( "invite" )?;
			// Whoever has a PIN can still use one that is full.
			let ( _ , found ) =
				self.find_invite( tx , text ).or_else( |_| self.find_group_link( tx , text ) )?;
			let maker = match found.by {
				Some( account ) => tx.get::<Account>( ACCOUNTS , account.as_bytes() )? ,
				None => None ,
			};
			let ( mut current , mut is_there ) = ( None , false );
			if let Ok( from ) = call.signed_in() {
				let person = read_person( tx , from.person )?;
				is_there = person.owner
					|| tx.all::<Account>( ACCOUNTS )?.iter().any( |( _ , one )| {
						one.person == from.person
							&& one.instance == found.instance
							&& !one.is_guest()
					});
				current = Some( person.name );
			}
			Ok( Json::object( [
				( "instance" , self.instance( found.instance ).map( |one| one.name() ).into() ) ,
				( "by" , maker.map( |account| account.name ).into() ) ,
				( "role" , found.role.into() ) ,
				( "is_group" , found.places.is_some().into() ) ,
				( "name" , found.name.into() ) ,
				( "signed_in_as" , current.into() ) ,
				( "is_there" , is_there.into() ) ,
				( "is_full" , found.used.into() ) ,
				( "owner_texts" , owner::owner_texts( tx )? ) ,
			]))
		})
	}

	/// Lists the invites of an instance, the newest first.
	pub( super ) fn list_invites( &self , call: &Call , input: &Input ) -> Result<Json> {
		let ( from , instance ) = ( call.signed_in()? , read_uuid( input , "instance" )? );
		let now = ( self.now )();
		self.database.view( |tx| {
			let own = self.managing( tx , from.person , instance )?;
			let mut found = tx.all::<Invite>( INVITES )?;
			found.retain( |( _ , invite )| invite.instance == instance );
			found.sort_by_key( |( _ , invite )| std::cmp::Reverse( invite.made ) );
			let name_of = |account: Uuid| -> Result<Option<String>> {
				let found: Option<Account> = tx.get( ACCOUNTS , account.as_bytes() )?;
				Ok( found.map( |account| account.name ) )
			};
			let mut items = Vec::new();
			for ( place , invite ) in found {
				let state = if invite.cancelled {
					"cancelled"
				} else if invite.used {
					"full"
				} else if !self.has_maker( tx , &invite )? {
					"stopped"
				} else if invite.ends <= now {
					"over"
				} else {
					"open"
				};
				let mut joined = Vec::new();
				for account in &invite.joined {
					// Whoever was removed since is not named.
					joined.extend( name_of( *account )?.map( Json::from ) );
				}
				let by = invite.by.map( name_of ).transpose()?.flatten();
				items.push( Json::object( [
					( "id" , Uuid::from_slice( &place )?.into() ) ,
					( "state" , state.into() ) ,
					( "may_change" , own.may_give( Role::read( &invite.role ) ).into() ) ,
					( "role" , invite.role.into() ) ,
					( "name" , invite.name.into() ) ,
					( "by" , by.into() ) ,
					( "made_at" , invite.made.into() ) ,
					( "ends_at" , invite.ends.into() ) ,
					( "places" , invite.places.into() ) ,
					(
						"groups" ,
						Json::List( invite.groups.iter().map( |id| ( *id ).into() ).collect() ) ,
					) ,
					( "count" , ( invite.joined.len() as u64 ).into() ) ,
					( "joined" , Json::List( joined ) ) ,
				]));
			}
			Ok( Json::object( [ ( "items" , Json::List( items ) ) ] ) )
		})
	}

	/// The invites of an instance that ran out before everyone joined, by who they were for or who
	/// made them. After a month nobody needs to know.
	pub( crate ) fn invites_over( &self , instance: Uuid , now: Timestamp ) -> Result<Vec<String>> {
		self.database.view( |tx| {
			let mut found = Vec::new();
			for ( _ , invite ) in tx.all::<Invite>( INVITES )? {
				let is_over = invite.ends <= now && now < invite.ends + TOLD_FOR;
				if invite.instance != instance || invite.used || !is_over {
					continue;
				}
				let maker = match invite.by {
					Some( by ) => tx.get::<Account>( ACCOUNTS , by.as_bytes() )? ,
					None => None ,
				};
				let maker = maker.map( |maker| maker.name );
				found.push( invite.name.or( maker ).unwrap_or_default() );
			}
			Ok( found )
		})
	}

	/// Who came to an instance with an invite and is not in a group of it yet: the group, and them.
	pub( crate ) fn coming_to( &self , instance: Uuid ) -> Result<BTreeMap<Uuid , BTreeSet<Uuid>>> {
		self.database.view( |tx| {
			let mut found = BTreeMap::<_ , BTreeSet<_>>::new();
			for ( _ , invite ) in tx.all::<Invite>( INVITES )? {
				for ( account , group ) in
					invite.coming.iter().filter( |_| invite.instance == instance )
				{
					found.entry( *group ).or_default().insert( *account );
				}
			}
			Ok( found )
		})
	}

	/// Notes who is in a group now, so that nobody is put there again who is taken off later.
	pub( crate ) fn came_to( &self , group: Uuid , members: &BTreeSet<Uuid> ) -> Result<()> {
		let is_there = |( account , to ): &( Uuid , Uuid )| *to == group && members.contains( account );
		let all = self.database.view( |tx| tx.all::<Invite>( INVITES ) )?;
		if !all.iter().any( |( _ , invite )| invite.coming.iter().any( is_there ) ) {
			return Ok( () );
		}
		self.database.update( |tx| {
			for ( place , mut invite ) in tx.all::<Invite>( INVITES )? {
				let before = invite.coming.len();
				invite.coming.retain( |one| !is_there( one ) );
				if invite.coming.len() < before {
					tx.put( INVITES , &place , &invite )?;
				}
			}
			Ok( () )
		})
	}

	/// Stops an invite.
	pub( super ) fn cancel_invite( &self , call: &Call , input: &Input ) -> Result<()> {
		let ( from , id ) = ( call.signed_in()? , read_id( input )? );
		self.database.update( |tx| {
			still_signed_in( tx , from.session )?;
			self.cancel_in( tx , from.person , id )
		})
	}

	fn cancel_in( &self , tx: &WriteTx , person: Uuid , id: Uuid ) -> Result<()> {
		let mut invite = self.invite_to_change( tx , person , id )?;
		// Those with a PIN could still come back with a full group link.
		if !invite.used || invite.is_group() {
			( invite.used , invite.cancelled ) = ( true , true );
			tx.put( INVITES , id.as_bytes() , &invite )?;
		}
		Ok( () )
	}

	/// Has an invite end later or earlier, counted from now.
	pub( super ) fn extend_invite( &self , call: &Call , input: &Input ) -> Result<Json> {
		let ( from , id ) = ( call.signed_in()? , read_id( input )? );
		let lasts = read_days( input )?;
		let lasts = lasts.ok_or_else( || Failure::bad_input( "days" , "days is missing." ) )?;
		let ends = Timestamp::from_second( ( ( self.now )() + lasts ).as_second() )?;
		self.database.update( |tx| {
			still_signed_in( tx , from.session )?;
			let mut invite = self.invite_to_change( tx , from.person , id )?;
			if invite.used {
				let problem = "Nobody can come with this invite any more. Make a new one.";
				return Err( Failure::not_possible( problem ).into() );
			}
			invite.ends = ends;
			tx.put( INVITES , id.as_bytes() , &invite )
		})?;
		Ok( Json::object( [ ( "ends_at" , ends.into() ) ] ) )
	}

	/// Finds an invite that somebody may change: they could have made it themselves.
	fn invite_to_change( &self , tx: &Tx , person: Uuid , id: Uuid ) -> Result<Invite> {
		let invite: Option<Invite> = tx.get( INVITES , id.as_bytes() )?;
		let invite = invite.ok_or_else( no_invite )?;
		let Some( own ) = self.role_in( tx , person , invite.instance )? else {
			return Err( no_invite().into() );
		};
		if !own.may_give( Role::read( &invite.role ) ) {
			return Err( Failure::role_too_low().into() );
		}
		Ok( invite )
	}
}

/// After a restore nobody knows which invites were used since, or cancelled, so that a group link
/// does not take PINs any more either. Who came with one stays.
pub( crate ) fn end_invites( tx: &WriteTx ) -> Result<()> {
	for ( place , mut invite ) in tx.all::<Invite>( INVITES )? {
		if !invite.used || invite.is_group() && !invite.cancelled {
			invite.used = true;
			invite.cancelled |= invite.is_group();
			tx.put( INVITES , &place , &invite )?;
		}
	}
	Ok( () )
}
