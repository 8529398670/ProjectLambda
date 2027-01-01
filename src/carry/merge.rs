//! Makes one account of two, and takes that apart again. The one that stays stands for the other one,
//! so nothing is moved. The record of a merge is in the host's database and the rest of it in that of
//! the instance, so each step can be done again after a stop.

use std::sync::Arc;

use anyhow::{ Context as _ , Result };
use jiff::Timestamp;
use serde::{ Deserialize , Serialize };

use super::journal::{ BATCH , Carrying , check_went , is_any_moving , save_went };
use super::verbs::read_resigned;
use super::went::{ Kind , Ways , Went };
use crate::docs::apart::{ Pair , Returns };
use crate::docs::carrying::Proofs;
use crate::encryption::{ Uuid , hash_text };
use crate::json::Json;
use crate::keeping::after;
use crate::links;
use crate::lists;
use crate::log;
use crate::log::caught;
use crate::owner::read_id_of;
use crate::people::{ Instance , Kept , People , Two };
use crate::schedules::{ self , Schedule };
use crate::store::{ MERGES , Tx , WriteTx };
use crate::wire::{ Call , Failure , Input };

/// How far a merge is.
#[ derive( Clone , Copy , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
#[ serde( rename_all = "snake_case" ) ]
enum Stage {
	/// The account that went is gone, and the other one does not stand for it yet.
	Begun ,
	Done ,
	/// It is being taken apart.
	Ending ,
}

/// What is needed to take a merge apart. It is deleted once that is not possible any more.
#[ derive( Clone , Debug , Serialize , Deserialize ) ]
pub( super ) struct Merge {
	by: Uuid ,
	at: Timestamp ,
	stage: Stage ,
	instance: Uuid ,
	from: Uuid ,
	into: Uuid ,
	/// Their names, for the list.
	name: String ,
	into_name: String ,
	/// Whether the greater of two rights on one list counts.
	takes_more: bool ,
	kept: Kept ,
	/// What ran for the account that went.
	schedules: Vec<( Uuid , Schedule )> ,
	/// That it is in its own place again, once that was signed.
	#[ serde( default , skip_serializing_if = "Vec::is_empty" ) ]
	back: Vec<Went> ,
	/// Whether docs that no browser gave back stay where they are.
	#[ serde( default ) ]
	leaves_rest: bool ,
	/// The merge of two people that this is a part of. It is taken apart with that one only.
	#[ serde( default , skip_serializing_if = "Option::is_none" ) ]
	union: Option<Uuid> ,
}

impl Merge {
	fn pair( &self ) -> Pair {
		Pair { from: self.from , into: self.into }
	}
}

/// What a merge would do.
pub( super ) struct Preview {
	pub two: Two ,
	pub role: String ,
	pub takes_more: bool ,
	docs: u64 ,
	/// The lists on which both are with different rights.
	lists: Vec<Uuid> ,
	schedules: usize ,
	pub hash: String ,
}

impl Preview {
	pub fn parts( &self ) -> Vec<( &'static str , Json )> {
		let roles = [ &self.two.from.role , &self.two.into.role ].map( |role| role.as_str().into() );
		vec![
			( "from" , self.two.from.id.into() ) ,
			( "into" , self.two.into.id.into() ) ,
			( "name" , self.two.from.name.as_str().into() ) ,
			( "into_name" , self.two.into.name.as_str().into() ) ,
			( "roles" , Json::List( roles.into() ) ) ,
			( "role" , self.role.as_str().into() ) ,
			( "takes_more" , self.takes_more.into() ) ,
			( "docs" , self.docs.into() ) ,
			( "lists" , ( self.lists.len() as u64 ).into() ) ,
			( "schedules" , ( self.schedules as u64 ).into() ) ,
		]
	}
}

fn all( tx: &Tx ) -> Result<Vec<( Uuid , Merge )>> {
	let found = tx.all::<Merge>( MERGES )?.into_iter();
	let mut found: Vec<_> =
		found.map( |( place , one )| Ok( ( Uuid::from_slice( &place )? , one ) ) ).collect::<Result<_>>()?;
	found.sort_by_key( |( id , one )| ( one.at , *id ) );
	Ok( found )
}

pub( super ) fn texts_of( tx: &Tx , account: Uuid ) -> Result<Json> {
	Ok( Ways::read( tx )?.show( Kind::Account , account ).unwrap_or_else( || Json::List( Vec::new() ) ) )
}

impl Carrying {
	pub( super ) fn merge( &self , id: Uuid ) -> Result<Merge> {
		let found = self.people.database().view( |tx| tx.get::<Merge>( MERGES , id.as_bytes() ) )?;
		Ok( found.ok_or_else( || Failure::not_found( "There is no such merge." ) )? )
	}

	fn merge_place( &self , merge: &Merge ) -> Result<Arc<Instance>> {
		self.people.instance( merge.instance ).context( "the instance of a merge is gone" )
	}

	fn preview_merge( &self , call: &Call , input: &Input ) -> Result<Preview> {
		let two = self.people.database().view( |tx| self.people.read_two( tx , call , input ) )?;
		self.preview_two( two , input.optional_text( "role" )? , input.flag( "takes_more" )? )
	}

	/// The same for two accounts that were read already.
	pub( super ) fn preview_two(
		&self ,
		two: Two ,
		role: Option<&str> ,
		takes_more: bool ,
	) -> Result<Preview> {
		let ( from , into ) = ( two.from.id , two.into.id );
		let role = match role {
			Some( role ) if role == two.from.role || role == two.into.role => role.to_owned() ,
			Some( _ ) => return Err( Failure::bad_input( "role" , "One of the two has it." ).into() ) ,
			None => two.lower_role().to_owned() ,
		};
		let returns = self.docs.count_returns( &two.instance , Pair { from , into } )?;
		let ( lists , schedules ) = two
			.instance
			.database
			.view( |tx| Ok( ( lists::clashes( tx , from , into )? , schedules::count( tx , from )? ) ) )?;
		let said = format!( "{from}\n{into}\n{role}\n{takes_more}\n{lists:?}" );
		Ok( Preview {
			two ,
			role ,
			takes_more ,
			docs: returns.docs ,
			lists ,
			schedules ,
			hash: hash_text( &said ) ,
		})
	}

	/// What a merge would do, or taking one apart.
	pub( super ) fn plan_merge( &self , call: &Call , input: &Input ) -> Result<Json> {
		if input.value( "apart" ).is_some() {
			return self.plan_apart( read_id_of( input , "apart" )? );
		}
		let plan = self.preview_merge( call , input )?;
		let texts = self.people.database().view( |tx| texts_of( tx , plan.two.from.id ) )?;
		let more = [ ( "went" , texts ) , ( "preview" , plan.hash.as_str().into() ) ];
		Ok( Json::object( plan.parts().into_iter().chain( more ) ) )
	}

	/// Merges as a preview said, and gives the merge with the name of the account that went.
	pub( super ) fn start_merge(
		self: &Arc<Self> ,
		call: &Call ,
		input: &Input ,
	) -> Result<( Uuid , String )> {
		let plan = self.preview_merge( call , input )?;
		if input.text( "preview" )? != plan.hash {
			return Err( Failure::other_outcome().into() );
		}
		let ( from , into ) = ( plan.two.from.id , plan.two.into.id );
		let went = self.read_went( input , Kind::Account , from , into )?;
		check_signed( &went , from )?;
		let schedules = self.schedules_of( &plan.two )?;
		let id = Uuid::random();
		let merge = self.people.database().update( |tx| {
			// Somebody can have been removed since, or got another role.
			let two = self.people.read_two( tx , call , input )?;
			went.iter().try_for_each( |one| save_went( tx , one ) )?;
			let by = call.signed_in()?.person;
			self.begin_merge( tx , id , ( &two , &plan ) , &schedules , ( by , None ) )
		})?;
		self.people.end_account( from )?;
		self.finish_merge( id , &merge )?;
		Ok( ( id , merge.name ) )
	}

	pub( super ) fn schedules_of( &self , two: &Two ) -> Result<Vec<( Uuid , Schedule )>> {
		two.instance.database.view( |tx| schedules::all( tx , Some( two.from.id ) ) )
	}

	/// Ends the account that goes, and notes what is needed to bring it back. `two` is how they are
	/// now, and `plan` what was seen before.
	pub( super ) fn begin_merge(
		&self ,
		tx: &WriteTx ,
		id: Uuid ,
		( two , plan ): ( &Two , &Preview ) ,
		schedules: &[ ( Uuid , Schedule ) ] ,
		( by , union ): ( Uuid , Option<Uuid> ) ,
	) -> Result<Merge> {
		let ( from , into ) = ( two.from.id , two.into.id );
		if ( &two.from.role , &two.into.role ) != ( &plan.two.from.role , &plan.two.into.role ) {
			return Err( Failure::other_outcome().into() );
		}
		if is_any_moving( tx , &[ from , into ] )? {
			return Err( Failure::is_moving().into() );
		}
		let kept = self.people.stand_for( tx , two , &plan.role )?;
		let merge = Merge {
			by ,
			at: Timestamp::now() ,
			stage: Stage::Begun ,
			instance: two.instance.id ,
			from ,
			into ,
			name: two.from.name.clone() ,
			into_name: two.into.name.clone() ,
			takes_more: plan.takes_more ,
			kept ,
			schedules: schedules.to_vec() ,
			back: Vec::new() ,
			leaves_rest: false ,
			union ,
		};
		tx.replace( MERGES , id.as_bytes() , &merge )?;
		Ok( merge )
	}

	/// Has the one that stays stand for the other one. Doing it again changes nothing.
	pub( super ) fn finish_merge( &self , id: Uuid , merge: &Merge ) -> Result<()> {
		let place = self.merge_place( merge )?;
		place.database.update( |tx| {
			lists::stand_for( tx , merge.from , merge.into , merge.takes_more )?;
			if merge.stage == Stage::Begun {
				links::forget_account( tx , merge.from , Timestamp::now() )?;
				schedules::hand_on( tx , merge.from , merge.into )?;
			}
			Ok( () )
		})?;
		if merge.stage == Stage::Begun {
			let done = Merge { stage: Stage::Done , ..merge.clone() };
			// The guest places of the one that went stand for the one that stays now.
			self.people.settle_links()?;
			self.people.database().update( |tx| tx.replace( MERGES , id.as_bytes() , &done ) )?;
		}
		Ok( () )
	}

	/// Checks that a merge is the newest one of what it made.
	fn check_apart( tx: &Tx , merge: &Merge ) -> Result<()> {
		if !People::has_place_here( tx , merge.into )? {
			let problem = "The account that stayed was merged or removed since.";
			return Err( Failure::not_possible( problem ).into() );
		}
		Ok( () )
	}

	pub( super ) fn plan_apart( &self , id: Uuid ) -> Result<Json> {
		let merge = self.merge( id )?;
		let texts = self.people.database().view( |tx| {
			Self::check_apart( tx , &merge )?;
			texts_of( tx , merge.from )
		})?;
		let place = self.merge_place( &merge )?;
		let Returns { docs , sealed , shared } = self.docs.count_returns( &place , merge.pair() )?;
		let mut names = Vec::new();
		for ( collection , doc ) in &shared {
			let Some( found ) = place.collections.by_id( *collection ) else { continue };
			names.push( Json::object( [
				( "collection" , found.name.as_str().into() ) ,
				( "name" , self.docs.name_for_owner( &place , &found , *doc )?.into() ) ,
			]));
		}
		Ok( Json::object( [
			( "id" , id.into() ) ,
			( "from" , merge.from.into() ) ,
			( "into" , merge.into.into() ) ,
			( "name" , merge.name.as_str().into() ) ,
			( "into_name" , merge.into_name.as_str().into() ) ,
			( "docs" , docs.into() ) ,
			( "sealed" , sealed.into() ) ,
			( "shared" , Json::List( names ) ) ,
			( "went" , texts ) ,
			( "preview" , apart_hash( id , &shared ).into() ) ,
		]))
	}

	/// The owner takes their own accounts apart. For two people it is the one who has both, once the
	/// owner said so.
	fn check_may_part( &self , call: &Call , merge: &Merge ) -> Result<()> {
		let may = match merge.union {
			None => self.people.is_owner( call.signed_in()?.person )? ,
			Some( union ) => self.may_part( call , union )? ,
		};
		if may { Ok( () ) } else { Err( Failure::not_allowed( "Somebody else does that." ).into() ) }
	}

	/// The docs that a browser has to give back.
	pub( super ) fn merge_due( &self , call: &Call , input: &Input ) -> Result<Json> {
		let merge = self.merge( read_id_of( input , "id" )? )?;
		self.check_may_part( call , &merge )?;
		let place = self.merge_place( &merge )?;
		let without = input.optional_list( "without" )?.unwrap_or_default();
		let is_without = |doc: Uuid| {
			without
				.iter()
				.any( |one| matches!( one , Json::Text( id ) if *id == doc.to_string() ) )
		};
		let mut due = self.docs.returns_due( &place , merge.pair() , BATCH + without.len() )?;
		due.retain( |( _ , doc )| !is_without( *doc ) );
		due.truncate( BATCH );
		let ( mut items , mut proofs , mut bytes ) = ( Vec::new() , Proofs::default() , 0 );
		for doc in due {
			let Some( ( item , size ) ) =
				self.docs.show_due( &place , doc , Some( merge.into ) , &mut proofs )?
			else {
				continue;
			};
			if !items.is_empty() && bytes + size > super::verbs::MOST_BYTES {
				break;
			}
			bytes += size;
			items.push( Json::object( [
				( "collection" , doc.0.into() ) ,
				( "to" , doc.0.into() ) ,
				( "doc" , item ) ,
			]));
		}
		let old = [ ( "instance" , merge.instance.into() ) , ( "account" , merge.into.into() ) ];
		let parts = [
			( "instance" , merge.instance.into() ) ,
			( "account" , merge.from.into() ) ,
			( "from" , Json::object( old ) ) ,
			( "items" , Json::List( items ) ) ,
		];
		Ok( Json::object( parts.into_iter().chain( self.docs.show_proofs( &place , &proofs )? ) ) )
	}

	/// Takes them, signed by the account to which they go back.
	pub( super ) fn merge_put( &self , call: &Call , input: &Input ) -> Result<()> {
		let merge = self.merge( read_id_of( input , "id" )? )?;
		self.check_may_part( call , &merge )?;
		let ( signed , place ) = ( read_resigned( input )? , self.merge_place( &merge )? );
		for some in signed.chunk_by( |one , other| one.key_number == other.key_number ) {
			if some.iter().any( |one| one.account != merge.from ) {
				return Err( Failure::bad_signature().into() );
			}
			let number = some[ 0 ].key_number;
			let signer = |tx: &Tx| People::signer_of( tx , merge.from , number );
			let signer =
				self.people.database().view( signer )?.ok_or_else( Failure::bad_signature )?;
			self.docs.give_back_signed( &place , merge.pair() , some , &signer )?;
		}
		Ok( () )
	}

	/// Takes a merge apart, and gives the name of the account that comes back. Nothing may wait for a
	/// browser any more, unless it is to stay.
	pub( super ) fn take_apart( &self , call: &Call , input: &Input ) -> Result<String> {
		let id = read_id_of( input , "id" )?;
		let mut merge = self.merge( id )?;
		self.check_may_part( call , &merge )?;
		if merge.stage != Stage::Done {
			return Err( Failure::is_moving().into() );
		}
		let went = self.read_went( input , Kind::Account , merge.from , merge.from )?;
		check_signed( &went , merge.from )?;
		( merge.stage , merge.back ) = ( Stage::Ending , went );
		merge.leaves_rest = input.flag( "leaves_rest" )?;
		self.people.database().update( |tx| {
			Self::check_apart( tx , &merge )?;
			if is_any_moving( tx , &[ merge.into ] )? {
				return Err( Failure::is_moving().into() );
			}
			merge.back.iter().try_for_each( |one| check_went( tx , one ) )?;
			tx.replace( MERGES , id.as_bytes() , &merge )
		})?;
		if self.end_merge( id , &merge )? {
			return Ok( merge.name );
		}
		// Something was changed again, and the browser goes on with that.
		merge.stage = Stage::Done;
		self.people.database().update( |tx| tx.replace( MERGES , id.as_bytes() , &merge ) )?;
		Err( Failure::other_outcome().into() )
	}

	/// Does the two writes of that. Doing it again changes nothing.
	pub( super ) fn end_merge( &self , id: Uuid , merge: &Merge ) -> Result<bool> {
		let place = self.merge_place( merge )?;
		let is_over =
			self.docs.give_back_rest( &place , merge.pair() , merge.leaves_rest , |tx| {
				lists::stand_apart( tx , merge.from , merge.into )?;
				schedules::bring_back( tx , merge.from , &merge.schedules )
			})?;
		if !is_over {
			return Ok( false );
		}
		self.people.database().update( |tx| {
			People::stand_apart( tx , merge.from , merge.into , &merge.kept )?;
			merge.back.iter().try_for_each( |one| save_went( tx , one ) )?;
			tx.delete( MERGES , id.as_bytes() )
		})?;
		self.people.settle_links()?;
		Ok( true )
	}

	/// Goes on with every merge that a stop has left, and forgets those that are final by now.
	pub( crate ) fn tidy_merges( &self , now: Timestamp ) -> Result<()> {
		if let Err( error ) = self.tidy_unions( now ) {
			log!( "[error] merges of people: {error:#}" );
		}
		for ( id , merge ) in self.people.database().view( all )? {
			let done = caught( || match merge.stage {
				Stage::Ending => {
					if !self.end_merge( id , &merge )? {
						let done = Merge { stage: Stage::Done , ..merge.clone() };
						self.people
							.database()
							.update( |tx| tx.replace( MERGES , id.as_bytes() , &done ) )?;
					}
					Ok( () )
				}
				_ => self.finish_merge( id , &merge ) ,
			});
			if let Err( error ) = done {
				log!( "[error] a merge: {error:#}" );
			}
			if merge.stage == Stage::Done && merge.union.is_none() && self.until( &merge ) <= now {
				self.people.database().update( |tx| tx.delete( MERGES , id.as_bytes() ) )?;
			}
		}
		Ok( () )
	}

	fn until( &self , merge: &Merge ) -> Timestamp {
		after( merge.at , self.removed )
	}

	/// The merges that can be taken apart.
	pub( super ) fn merges( &self ) -> Result<Json> {
		let found = self.people.database().view( |tx| {
			let mut found = Vec::new();
			for ( id , merge ) in all( tx )? {
				if merge.union.is_none() && People::has_place_here( tx , merge.into )? {
					found.push( ( id , merge ) );
				}
			}
			Ok( found )
		})?;
		let items = found.into_iter().map( |( id , merge )| {
			let until = self.until( &merge );
			Json::object( [
				( "id" , id.into() ) ,
				( "instance" , merge.instance.into() ) ,
				( "from" , merge.from.into() ) ,
				( "into" , merge.into.into() ) ,
				( "name" , merge.name.into() ) ,
				( "into_name" , merge.into_name.into() ) ,
				( "at" , merge.at.into() ) ,
				( "until" , until.into() ) ,
			])
		});
		Ok( Json::object( [ ( "items" , Json::List( items.collect() ) ) ] ) )
	}
}

/// What was seen before a merge is taken apart. What others were given since is a part of it.
fn apart_hash( id: Uuid , shared: &[ ( Uuid , Uuid ) ] ) -> String {
	hash_text( &format!( "{id}\n{shared:?}" ) )
}

/// Browsers follow only what the owner and the account itself signed.
pub( super ) fn check_signed( went: &[ Went ] , account: Uuid ) -> Result<()> {
	let has = |went: &Went , by| went.signatures.iter().any( |one| one.account == by );
	if went.len() == 1 && has( &went[ 0 ] , None ) && has( &went[ 0 ] , Some( account ) ) {
		return Ok( () );
	}
	Err( Failure::bad_signature().into() )
}
