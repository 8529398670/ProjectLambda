//! Makes one person of two, for somebody who is there twice, and takes that apart again. Their accounts
//! go to the one who stays, and where both have one, that one stands for the other (see `merge.rs`).
//!
//! The host can open none of their keys, so the browsers do it one after the other. The owner signs
//! what is to happen. A browser of the one who goes seals the keys of their accounts for the other one,
//! or one of the owner's does if it can open them. The next browser of the one who stays takes them in
//! with a new key of its own, and only that write changes anything. It is the same the other way round.

use std::collections::{ BTreeMap , BTreeSet };
use std::sync::Arc;

use anyhow::Result;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use jiff::Timestamp;
use serde::{ Deserialize , Serialize };

use super::journal::{ Carrying , check_went , is_any_moving , save_went };
use super::merge::Preview;
use super::went::{ Firsts , Kind , Signature , Text , Ways , Went };
use crate::encryption::{ Statement , Uuid , hash_text };
use crate::json::Json;
use crate::keeping::after;
use crate::links;
use crate::log;
use crate::log::caught;
use crate::notices::{ Notice , Way , leave };
use crate::owner::{ self , Whose , read_id_of };
use crate::people::{ Human , People };
use crate::store::{ MERGES , Tx , UNIONS , WriteTx };
use crate::wire::{ Call , Failure , Input };

/// The keys of one account are not longer than this, sealed and written as JSON.
const LONGEST: usize = 1_000_000;

/// How far it is.
#[ derive( Clone , Copy , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
#[ serde( rename_all = "snake_case" ) ]
enum Stage {
	/// The one who goes has to give their keys.
	Asked ,
	/// The one who stays has to take them.
	Given ,
	/// They are one person, and something is left to do in the instances.
	Begun ,
	Done ,
	/// The one who stays has to give the accounts back.
	Parting ,
	/// They are two people again, and the one who is back has to take the keys.
	Returned ,
}

impl Stage {
	fn name( self ) -> &'static str {
		match self {
			Self::Asked => "asked" ,
			Self::Given => "given" ,
			Self::Begun => "begun" ,
			Self::Done => "done" ,
			Self::Parting => "parting" ,
			Self::Returned => "returned" ,
		}
	}
}

/// An instance where both have an account.
#[ derive( Clone , Debug , Serialize , Deserialize ) ]
struct Both {
	/// What its merge is called, once there is one.
	merge: Uuid ,
	from: Uuid ,
	into: Uuid ,
	role: String ,
	/// That the account goes, signed by the owner, and later by the account too.
	went: Went ,
	/// The same for its way back.
	#[ serde( default , skip_serializing_if = "Option::is_none" ) ]
	back: Option<Went> ,
}

/// The keys of one account, sealed for somebody else.
#[ derive( Clone , Debug , Serialize , Deserialize ) ]
struct Given {
	account: Uuid ,
	/// Each key with its number, as JSON.
	text: String ,
	/// The number of the key that can open them, and of the one that signed them.
	to: u64 ,
	key_number: u64 ,
	signature: String ,
}

#[ derive( Clone , Debug , Serialize , Deserialize ) ]
struct Union {
	by: Uuid ,
	at: Timestamp ,
	stage: Stage ,
	from: Uuid ,
	into: Uuid ,
	/// Their names, for the list.
	name: String ,
	into_name: String ,
	takes_more: bool ,
	/// Whether both have to say yes, because the owner can open what is theirs of only one or none.
	asks: bool ,
	/// What the owner saw before.
	preview: String ,
	went: Went ,
	both: Vec<Both> ,
	/// Every account of the one who goes.
	accounts: Vec<Uuid> ,
	/// An account of the one who stays, whose key the others are sealed for.
	to: Uuid ,
	/// The number that the key of the one who goes had then.
	key_number: u64 ,
	given: Vec<Given> ,
	/// That the one who went is back, once the owner signed that.
	#[ serde( default , skip_serializing_if = "Option::is_none" ) ]
	back: Option<Went> ,
}

fn all( tx: &Tx ) -> Result<Vec<( Uuid , Union )>> {
	let found = tx.all::<Union>( UNIONS )?.into_iter();
	let mut found: Vec<_> =
		found.map( |( place , one )| Ok( ( Uuid::from_slice( &place )? , one ) ) ).collect::<Result<_>>()?;
	found.sort_by_key( |( id , one )| ( one.at , *id ) );
	Ok( found )
}

fn find( tx: &Tx , id: Uuid ) -> Result<Union> {
	let found = tx.get::<Union>( UNIONS , id.as_bytes() )?;
	Ok( found.ok_or_else( || Failure::not_found( "There is no such merge." ) )? )
}

/// What a browser of somebody has to take in with its next key: accounts that are theirs again.
pub( crate ) fn returned_to( tx: &Tx , person: Uuid ) -> Result<Json> {
	let found = all( tx )?.into_iter();
	let mut found = found.filter( |( _ , one )| one.from == person && one.stage == Stage::Returned );
	let Some( ( id , one ) ) = found.next() else { return Ok( Json::Null ) };
	one.show_given( tx , id , one.into )
}

/// Forgets that, once a new key has all of them.
pub( crate ) fn has_taken( tx: &WriteTx , person: Uuid ) -> Result<()> {
	for ( id , one ) in all( tx )? {
		if one.from != person || one.stage != Stage::Returned {
			continue;
		}
		if !one.has_all( tx , person )? {
			return Err( key_missing().into() );
		}
		tx.delete( UNIONS , id.as_bytes() )?;
	}
	Ok( () )
}

/// Two merges of the same people do not go on at once. Somebody into whom another one was merged can
/// not go themselves before that is final, because there would be nobody to give it back.
fn check_free( tx: &Tx , union: &Union ) -> Result<()> {
	let refuse = |problem: &str| Err( Failure::not_possible( problem ).into() );
	for ( _ , other ) in all( tx )? {
		let is_in =
			[ other.from , other.into ].iter().any( |one| [ union.from , union.into ].contains( one ) );
		if is_in && other.stage != Stage::Done {
			return refuse( "One of the two is in another merge that goes on." );
		}
		if other.into == union.from {
			return refuse(
				"Somebody was merged into this person. Merge them the other way round." ,
			);
		}
	}
	Ok( () )
}

fn key_missing() -> Failure {
	Failure::bad_input( "accounts" , "A key of an account is missing." )
}

fn wrong_stage() -> Failure {
	Failure::not_possible( "This merge is at another point by now." )
}

/// A text that the owner signed, with the signatures of accounts beside it.
fn with_accounts( went: &Went , more: Vec<Signature> ) -> Went {
	let own = went.signatures.iter().filter( |one| one.account.is_none() ).cloned();
	Went { text: went.text.clone() , signatures: own.chain( more ).collect() }
}

impl Union {
	/// Whether the one who now has the accounts has a key for each number that there is.
	fn has_all( &self , tx: &Tx , person: Uuid ) -> Result<bool> {
		for given in &self.given {
			let numbers: Vec<Numbered> = serde_json::from_str( &given.text )?;
			for one in numbers {
				if !owner::has_key( tx , Whose::Person( person ) , given.account , one.number )? {
					return Ok( false );
				}
			}
		}
		Ok( true )
	}

	/// The sealed keys, with what says that they are the right ones. `by` signed the newest of them.
	fn show_given( &self , tx: &Tx , id: Uuid , by: Uuid ) -> Result<Json> {
		let mut items = Vec::new();
		for one in &self.given {
			let public = People::public_of( tx , one.account , one.key_number )?;
			items.push( Json::object( [
				( "account" , one.account.into() ) ,
				( "text" , one.text.as_str().into() ) ,
				( "to" , one.to.into() ) ,
				( "key_number" , one.key_number.into() ) ,
				( "signature" , one.signature.as_str().into() ) ,
				( "public" , public ) ,
			]));
		}
		Ok( Json::object( [
			( "id" , id.into() ) ,
			( "to" , self.to.into() ) ,
			( "went" , self.went.to_json() ) ,
			( "person" , by.into() ) ,
			( "texts" , owner::texts_of( tx , Whose::Person( by ) )? ) ,
			( "items" , Json::List( items ) ) ,
		]))
	}

	/// Whose turn it is.
	fn waits_for( &self ) -> Option<Uuid> {
		match self.stage {
			// The owner does it for somebody whose keys they can open.
			Stage::Asked if !self.asks => Some( self.by ) ,
			Stage::Asked | Stage::Returned => Some( self.from ) ,
			Stage::Given | Stage::Parting => Some( self.into ) ,
			Stage::Begun | Stage::Done => None ,
		}
	}
}

/// The number of a sealed key. What is in the key is not for the host.
#[ derive( Deserialize ) ]
struct Numbered {
	number: u64 ,
	#[ serde( rename = "key" ) ]
	_key: String ,
}

/// What it would do in each instance.
struct Plan {
	two: [ Human; 2 ] ,
	both: Vec<Preview> ,
	/// The instances that only the one who goes is in.
	alone: Vec<Uuid> ,
	takes_more: bool ,
	asks: bool ,
	hash: String ,
}

impl Carrying {
	fn preview_union( &self , tx: &Tx , call: &Call , input: &Input ) -> Result<Plan> {
		let two = self.people.read_union( tx , call , input )?;
		let takes_more = input.flag( "takes_more" )?;
		let roles = input.value( "roles" ).map( |_| input.object( "roles" ) ).transpose()?;
		let ( mut both , mut alone ) = ( Vec::new() , Vec::new() );
		let mut said = format!( "{}\n{}\n{takes_more}" , two[ 0 ].id , two[ 1 ].id );
		for ( from , instance ) in &two[ 0 ].places {
			let Some( ( into , _ ) ) = two[ 1 ].places.iter().find( |( _ , one )| one == instance ) else {
				alone.push( *instance );
				said += &format!( "\n{instance}" );
				continue;
			};
			let role = roles.and_then( |roles| roles.get( &from.to_string() ) );
			let role = role.and_then( |role| {
				if let Json::Text( role ) = role { Some( role.as_str() ) } else { None }
			});
			let plan =
				self.preview_two( self.people.two_of( tx , *from , *into )? , role , takes_more )?;
			said += &format!( "\n{}" , plan.hash );
			both.push( plan );
		}
		let asks = !two.iter().all( |one| one.recovers );
		Ok( Plan { two , both , alone , takes_more , asks , hash: hash_text( &said ) } )
	}

	/// What it would do, or taking one apart.
	pub( super ) fn plan_union( &self , call: &Call , input: &Input ) -> Result<Json> {
		if input.value( "apart" ).is_some() {
			return self.plan_parting( read_id_of( input , "apart" )? );
		}
		self.people.database().view( |tx| {
			let plan = self.preview_union( tx , call , input )?;
			let ( ways , [ from , into ] ) = ( Ways::read( tx )? , &plan.two );
			let texts = |kind , id| ways.show( kind , id ).unwrap_or_else( || Json::List( Vec::new() ) );
			let both = plan.both.iter().map( |one| {
				let more = [
					( "instance" , one.two.instance.name().into() ) ,
					( "went" , texts( Kind::Account , one.two.from.id ) ) ,
				];
				Json::object( one.parts().into_iter().chain( more ) )
			});
			let alone = plan.alone.iter().filter_map( |id| self.people.instance( *id ) );
			let person = |one: &Human| {
				Json::object( [
					( "id" , one.id.into() ) ,
					( "name" , one.name.as_str().into() ) ,
					( "first" , one.first.as_str().into() ) ,
					(
						"accounts" ,
						Json::List( one.places.iter().map( |( id , _ )| ( *id ).into() ).collect() ) ,
					) ,
					(
						"instances" ,
						Json::List( one.places.iter().map( |( _ , id )| ( *id ).into() ).collect() ) ,
					) ,
				])
			};
			Ok( Json::object( [
				( "from" , person( from ) ) ,
				( "into" , person( into ) ) ,
				( "both" , Json::List( both.collect() ) ) ,
				( "alone" , Json::List( alone.map( |one| one.name().into() ).collect() ) ) ,
				( "takes_more" , plan.takes_more.into() ) ,
				( "asks" , plan.asks.into() ) ,
				( "went" , texts( Kind::Person , from.id ) ) ,
				( "preview" , plan.hash.as_str().into() ) ,
			]))
		})
	}

	/// Notes what the owner signed, and asks the one who goes. Nothing changes yet.
	pub( super ) fn start_union( &self , call: &Call , input: &Input ) -> Result<( Uuid , String )> {
		let id = Uuid::random();
		let ( plan , went , both ) = {
			let plan = self.people.database().view( |tx| self.preview_union( tx , call , input ) )?;
			if input.text( "preview" )? != plan.hash {
				return Err( Failure::other_outcome().into() );
			}
			let [ from , into ] = &plan.two;
			let firsts = Firsts { from: from.first.clone() , to: into.first.clone() };
			let went = self.read_one( input , Kind::Person , from.id , into.id , Some( &firsts ) )?;
			let mut signed = BTreeMap::new();
			for one in input.objects( "both" )? {
				signed.insert( read_id_of( &one , "from" )? , one );
			}
			let mut both = Vec::new();
			for one in &plan.both {
				let ( from , into ) = ( one.two.from.id , one.two.into.id );
				let input = signed.get( &from ).ok_or_else( Failure::bad_signature )?;
				both.push( Both {
					merge: Uuid::random() ,
					from ,
					into ,
					role: one.role.clone() ,
					went: self.read_one( input , Kind::Account , from , into , None )? ,
					back: None ,
				});
			}
			( plan , went , both )
		};
		let [ from , into ] = plan.two;
		let Some( ( to , _ ) ) = into.places.first() else {
			return Err( Failure::other_outcome().into() );
		};
		let union = Union {
			by: call.signed_in()?.person ,
			at: Timestamp::now() ,
			stage: Stage::Asked ,
			from: from.id ,
			into: into.id ,
			name: from.name ,
			into_name: into.name ,
			takes_more: plan.takes_more ,
			asks: plan.asks ,
			preview: plan.hash ,
			went ,
			both ,
			accounts: from.all ,
			to: *to ,
			key_number: from.key_number ,
			given: Vec::new() ,
			back: None ,
		};
		self.people.database().update( |tx| {
			check_free( tx , &union )?;
			tell( tx , union.from , "told.merge_asked" , &union.into_name )?;
			tx.replace( UNIONS , id.as_bytes() , &union )
		})?;
		Ok( ( id , union.name ) )
	}

	/// Reads one text that the owner signed, which says exactly this.
	fn read_one(
		&self ,
		input: &Input ,
		kind: Kind ,
		from: Uuid ,
		to: Uuid ,
		keys: Option<&Firsts> ,
	) -> Result<Went> {
		let wrong = || Failure::bad_input( "went" , "It is about something else." );
		let mut went = self.read_went( input , kind , from , to )?;
		let ( Some( one ) , true ) = ( went.pop() , went.is_empty() ) else {
			return Err( wrong().into() );
		};
		let text: Text = serde_json::from_str( &one.text )?;
		if ( text.from , text.to , text.keys.as_ref() ) != ( from , to , keys ) {
			return Err( wrong().into() );
		}
		if !matches!( one.signatures.as_slice() , [ by ] if by.account.is_none() ) {
			return Err( Failure::bad_signature().into() );
		}
		Ok( one )
	}

	/// Finds one in which the caller has a part, and says whether they are the owner.
	fn union_for( &self , tx: &Tx , call: &Call , id: Uuid ) -> Result<( Union , bool )> {
		let ( union , person ) = ( find( tx , id )? , call.signed_in()?.person );
		let is_owner = self.people.is_owner( person )?;
		if !is_owner && ![ union.from , union.into ].contains( &person ) {
			return Err( Failure::not_found( "There is no such merge." ).into() );
		}
		Ok( ( union , is_owner ) )
	}

	/// Those that the caller has to do something for, or all of them for the owner.
	pub( super ) fn unions( &self , call: &Call ) -> Result<Json> {
		let person = call.signed_in()?.person;
		let is_owner = self.people.is_owner( person )?;
		self.people.database().view( |tx| {
			let mut items = Vec::new();
			for ( id , one ) in all( tx )? {
				let waits_for = one.waits_for();
				if !is_owner && waits_for != Some( person ) {
					continue;
				}
				items.push( Json::object( [
					( "id" , id.into() ) ,
					( "stage" , one.stage.name().into() ) ,
					( "name" , one.name.as_str().into() ) ,
					( "into_name" , one.into_name.as_str().into() ) ,
					( "at" , one.at.into() ) ,
					( "until" , self.until_union( &one ).into() ) ,
					( "asks" , one.asks.into() ) ,
					( "is_mine" , ( waits_for == Some( person ) ).into() ) ,
				]));
			}
			Ok( Json::object( [ ( "items" , Json::List( items ) ) ] ) )
		})
	}

	/// Everything that a browser needs for its part, and for checking that it is right.
	pub( super ) fn look_union( &self , call: &Call , input: &Input ) -> Result<Json> {
		let id = read_id_of( input , "id" )?;
		self.people.database().view( |tx| {
			let ( union , is_owner ) = self.union_for( tx , call , id )?;
			let whose = Whose::Person( union.from );
			let both = union.both.iter().map( |one| {
				let place =
					People::instance_of( tx , one.into )?.and_then( |id| self.people.instance( id ) );
				Ok( Json::object( [
					( "merge" , one.merge.into() ) ,
					( "from" , one.from.into() ) ,
					( "into" , one.into.into() ) ,
					( "instance" , place.map( |one| one.name() ).into() ) ,
					( "role" , one.role.as_str().into() ) ,
					(
						"is_apart" ,
						tx.get::<serde::de::IgnoredAny>( MERGES , one.merge.as_bytes() )?
							.is_none()
							.into() ,
					) ,
					( "went" , one.went.to_json() ) ,
					( "back" , one.back.as_ref().map( Went::to_json ).into() ) ,
				]))
			});
			let to = People::newest_public_of( tx , union.to )?;
			let mut places = BTreeSet::new();
			for account in &union.accounts {
				places.extend( People::instance_of( tx , *account )? );
			}
			let mut fields = vec![
				( "id" , id.into() ) ,
				( "stage" , union.stage.name().into() ) ,
				( "asks" , union.asks.into() ) ,
				( "name" , union.name.as_str().into() ) ,
				( "into_name" , union.into_name.as_str().into() ) ,
				( "takes_more" , union.takes_more.into() ) ,
				( "from" , union.from.into() ) ,
				( "into" , union.into.into() ) ,
				( "went" , union.went.to_json() ) ,
				( "back" , union.back.as_ref().map( Went::to_json ).into() ) ,
				( "both" , Json::List( both.collect::<Result<_>>()? ) ) ,
				(
					"accounts" ,
					Json::List( union.accounts.iter().map( |id| ( *id ).into() ).collect() ) ,
				) ,
				( "owner_texts" , owner::owner_texts( tx )? ) ,
				( "from_texts" , owner::texts_of( tx , whose )? ) ,
				( "into_texts" , owner::texts_of( tx , Whose::Person( union.into ) )? ) ,
				( "to" , union.to.into() ) ,
				( "to_public" , to ) ,
				( "instances" , Json::List( places.into_iter().map( Json::from ).collect() ) ) ,
			];
			if union.stage == Stage::Given {
				fields.push( ( "given" , union.show_given( tx , id , union.from )? ) );
			}
			// Nobody but the owner can open what the secret is sealed for.
			if is_owner && union.stage == Stage::Asked && !union.asks {
				fields.push( (
					"wrap" ,
					owner::wrap_of( tx , union.from )?.map( |wrap| wrap.to_json() ).into() ,
				));
				fields.push( ( "sealed" , owner::sealed_keys( tx , whose )? ) );
			}
			Ok( Json::object( fields ) )
		})
	}

	/// Reads the sealed keys of every account, each signed by that account.
	fn read_given( tx: &Tx , id: Uuid , union: &Union , input: &Input ) -> Result<Vec<Given>> {
		let mut found = Vec::new();
		for one in input.objects( "keys" )? {
			let number = |name: &str| {
				let missing = || Failure::bad_input( name , "A number is missing." );
				one.optional_number( name )?.ok_or_else( missing )
			};
			let given = Given {
				account: read_id_of( &one , "account" )? ,
				text: one.text( "text" )?.to_owned() ,
				to: number( "to" )? ,
				key_number: number( "key_number" )? ,
				signature: one.text( "signature" )?.to_owned() ,
			};
			let is_read = serde_json::from_str::<Vec<Numbered>>( &given.text )
				.is_ok_and( |all| !all.is_empty() );
			if given.text.len() > LONGEST || !is_read {
				return Err( Failure::bad_input( "keys" , "These are no sealed keys." ).into() );
			}
			let raw = <[ u8; 32 ]>::try_from( URL_SAFE_NO_PAD.decode( hash_text( &given.text ) )? )
				.map_err( |_| anyhow::anyhow!( "a hash has another size" ) )?;
			check_by(
				tx ,
				( given.account , given.key_number ) ,
				&Statement::merge_yes( id , &raw ) ,
				&given.signature ,
			)?;
			found.push( given );
		}
		let accounts: BTreeSet<_> = found.iter().map( |one| one.account ).collect();
		if found.len() != accounts.len() || accounts != union.accounts.iter().copied().collect() {
			return Err( Failure::bad_input( "keys" , "The keys of an account are missing." ).into() );
		}
		Ok( found )
	}

	/// Takes the yes of the one who goes, and the keys of their accounts.
	pub( super ) fn give_union( &self , call: &Call , input: &Input ) -> Result<String> {
		let id = read_id_of( input , "id" )?;
		self.people.database().update( |tx| {
			let ( mut union , is_owner ) = self.union_for( tx , call , id )?;
			if union.stage != Stage::Asked {
				return Err( wrong_stage().into() );
			}
			let is_theirs = call.signed_in()?.person == union.from;
			if !is_theirs && ( !is_owner || union.asks ) {
				return Err( Failure::not_allowed( "Somebody else has to say yes." ).into() );
			}
			let now = self.people.human( tx , union.from )?;
			// New keys, or a new place, have to go along too.
			if now.all.iter().collect::<BTreeSet<_>>() != union.accounts.iter().collect() {
				return Err( Failure::other_outcome().into() );
			}
			union.key_number = now.key_number;
			union.given = Self::read_given( tx , id , &union , input )?;
			let signed = read_signatures( input , "signatures" )?;
			let of_all: BTreeSet<_> = signed.iter().filter_map( |one| one.account ).collect();
			if of_all != union.accounts.iter().copied().collect() {
				return Err( Failure::bad_signature().into() );
			}
			union.went = with_accounts( &union.went , signed );
			check_accounts( tx , &union.went )?;
			let mut of_both = read_signatures( input , "both" )?;
			for one in &mut union.both {
				let at = of_both.iter().position( |by| by.account == Some( one.from ) );
				let by = of_both.swap_remove( at.ok_or_else( Failure::bad_signature )? );
				one.went = with_accounts( &one.went , vec![ by ] );
				check_accounts( tx , &one.went )?;
			}
			union.stage = Stage::Given;
			tell( tx , union.into , "told.merge_given" , &union.name )?;
			tx.replace( UNIONS , id.as_bytes() , &union )?;
			Ok( union.into_name )
		})
	}

	/// Ends one that has not begun, for the owner or because somebody says no.
	pub( super ) fn refuse_union( &self , call: &Call , input: &Input ) -> Result<String> {
		let id = read_id_of( input , "id" )?;
		self.people.database().update( |tx| {
			let ( union , is_owner ) = self.union_for( tx , call , id )?;
			if ![ Stage::Asked , Stage::Given ].contains( &union.stage ) {
				return Err( wrong_stage().into() );
			}
			if !is_owner {
				let is_from = call.signed_in()?.person == union.from;
				let by = if is_from { &union.name } else { &union.into_name };
				tell( tx , union.by , "told.merge_refused" , by )?;
			}
			tx.delete( UNIONS , id.as_bytes() )?;
			Ok( union.name )
		})
	}

	/// Makes them one person, in the same write with the new key of the one who stays.
	pub( super ) fn take_union( self: &Arc<Self> , call: &Call , input: &Input ) -> Result<String> {
		let ( id , signed_in ) = ( read_id_of( input , "id" )? , call.signed_in()? );
		let union = self.people.database().view( |tx| Ok( self.union_for( tx , call , id )?.0 ) )?;
		if union.stage != Stage::Given || signed_in.person != union.into {
			return Err( wrong_stage().into() );
		}
		let mut plans = Vec::new();
		for one in &union.both {
			let two =
				self.people.database().view( |tx| self.people.two_of( tx , one.from , one.into ) )?;
			let plan = self.preview_two( two , Some( &one.role ) , union.takes_more )?;
			let schedules = self.schedules_of( &plan.two )?;
			plans.push( ( one , plan , schedules ) );
		}
		let places: BTreeSet<_> = union.both.iter().map( |one| one.from ).collect();
		let change = Input::from( input.object( "change" )?.clone() );
		let done = self.people.change_list_with(
			signed_in ,
			&change ,
			|tx| {
				let now = find( tx , id )?;
				let from = self.people.human( tx , union.from )?;
				self.people.human( tx , union.into )?;
				// Since the yes there can be a new key, or a place that nobody has seen.
				let is_same = from.key_number == now.key_number
					&& from.all.iter().collect::<BTreeSet<_>>()
						== now.accounts.iter().collect();
				let shared = from.places.iter().filter( |( account , _ )| places.contains( account ) );
				if now.stage != Stage::Given || !is_same || shared.count() != places.len() {
					return Err( Failure::other_outcome().into() );
				}
				if is_any_moving( tx , &union.accounts )? {
					return Err( Failure::is_moving().into() );
				}
				People::hand_over( tx , &union.accounts , union.from , union.into )?;
				for ( one , plan , schedules ) in &plans {
					let two = self.people.two_of( tx , one.from , one.into )?;
					let _ = self.begin_merge(
						tx ,
						one.merge ,
						( &two , plan ) ,
						schedules ,
						( union.by , Some( id ) ) ,
					)?;
					save_went( tx , &one.went )?;
				}
				save_went( tx , &union.went )?;
				People::end_sign_in( tx , union.from )?;
				tell( tx , union.by , "told.merge_done" , &union.name )?;
				tx.replace(
					UNIONS ,
					id.as_bytes() ,
					&Union { stage: Stage::Begun , at: Timestamp::now() , ..now } ,
				)
			} ,
			|tx| {
				if union.has_all( tx , union.into )? { Ok( () ) } else { Err( key_missing().into() ) }
			} ,
		);
		if let Err( error ) = done {
			self.ask_again( id , &union )?;
			return Err( error );
		}
		self.finish_union( id )?;
		Ok( union.name )
	}

	/// Has the one who goes give their keys again if they have newer ones.
	fn ask_again( &self , id: Uuid , union: &Union ) -> Result<()> {
		self.people.database().update( |tx| {
			let now = owner::key_number( tx , Whose::Person( union.from ) )?;
			let found =
				tx.get::<Union>( UNIONS , id.as_bytes() )?.filter( |one| one.stage == Stage::Given );
			let Some( one ) = found.filter( |one| one.key_number != now ) else { return Ok( () ) };
			tx.replace(
				UNIONS ,
				id.as_bytes() ,
				&Union { stage: Stage::Asked , given: Vec::new() , ..one } ,
			)
		})
	}

	/// Does what is left in the instances. Doing it again changes nothing.
	fn finish_union( &self , id: Uuid ) -> Result<()> {
		let union = self.people.database().view( |tx| find( tx , id ) )?;
		if union.stage != Stage::Begun {
			return Ok( () );
		}
		for one in &union.both {
			self.people.end_account( one.from )?;
			self.finish_merge( one.merge , &self.merge( one.merge )? )?;
		}
		for account in &union.accounts {
			self.people.end_account( *account )?;
			let place = self.people.database().view( |tx| People::instance_of( tx , *account ) )?;
			if let Some( place ) = place.and_then( |id| self.people.instance( id ) ) {
				place.database
					.update( |tx| links::forget_account( tx , *account , Timestamp::now() ) )?;
			}
		}
		self.people.mark_renewed( union.into , &union.accounts.iter().copied().collect() )?;
		self.people.follow_pick()?;
		self.people.database().update( |tx| {
			tx.replace( UNIONS , id.as_bytes() , &Union { stage: Stage::Done , ..find( tx , id )? } )
		})
	}

	fn until_union( &self , union: &Union ) -> Timestamp {
		after( union.at , self.removed )
	}

	/// What taking it apart gives back.
	fn plan_parting( &self , id: Uuid ) -> Result<Json> {
		let union = self.people.database().view( |tx| find( tx , id ) )?;
		if union.stage != Stage::Done {
			return Err( wrong_stage().into() );
		}
		let mut both = Vec::new();
		for one in &union.both {
			both.push( self.plan_apart( one.merge )? );
		}
		self.people.database().view( |tx| {
			let ways = Ways::read( tx )?;
			let texts =
				ways.show( Kind::Person , union.from ).unwrap_or_else( || Json::List( Vec::new() ) );
			let first = owner::first_text_hash( tx , union.from )?;
			Ok( Json::object( [
				( "id" , id.into() ) ,
				( "from" , union.from.into() ) ,
				( "into" , union.into.into() ) ,
				( "name" , union.name.as_str().into() ) ,
				( "into_name" , union.into_name.as_str().into() ) ,
				( "first" , first.into() ) ,
				( "went" , texts ) ,
				( "recovers" , owner::wrap_of( tx , union.from )?.is_some().into() ) ,
				( "both" , Json::List( both.clone() ) ) ,
			]))
		})
	}

	/// Notes that the owner takes it apart. A browser of the one who has everything now does that.
	pub( super ) fn part_union( &self , input: &Input ) -> Result<String> {
		let id = read_id_of( input , "id" )?;
		let mut union = self.people.database().view( |tx| find( tx , id ) )?;
		if union.stage != Stage::Done {
			return Err( wrong_stage().into() );
		}
		let first = self.people.database().view( |tx| owner::first_text_hash( tx , union.from ) )?;
		let first = first.ok_or_else( wrong_stage )?;
		let firsts = Firsts { from: first.clone() , to: first };
		union.back =
			Some( self.read_one( input , Kind::Person , union.from , union.from , Some( &firsts ) )? );
		let signed = input.objects( "both" )?;
		for one in &mut union.both {
			let mut sent = None;
			for input in &signed {
				if read_id_of( input , "from" )? == one.from {
					sent = Some( self.read_one(
						input ,
						Kind::Account ,
						one.from ,
						one.from ,
						None ,
					)? );
				}
			}
			one.back = Some( sent.ok_or_else( Failure::bad_signature )? );
		}
		union.stage = Stage::Parting;
		self.people.database().update( |tx| {
			if find( tx , id )?.stage != Stage::Done {
				return Err( wrong_stage().into() );
			}
			tell( tx , union.into , "told.merge_parting" , &union.name )?;
			tx.replace( UNIONS , id.as_bytes() , &union )
		})?;
		Ok( union.name )
	}

	/// Whether a browser of this person gives back the docs of a merge that is a part of one of these.
	pub( super ) fn may_part( &self , call: &Call , union: Uuid ) -> Result<bool> {
		let person = call.signed_in()?.person;
		self.people.database().view( |tx| {
			let found = tx.get::<Union>( UNIONS , union.as_bytes() )?;
			Ok( found.is_some_and( |one| one.stage == Stage::Parting && one.into == person ) )
		})
	}

	/// Gives the accounts back, once none of them stands for another one any more.
	pub( super ) fn return_union( &self , call: &Call , input: &Input ) -> Result<String> {
		let id = read_id_of( input , "id" )?;
		let union = self.people.database().update( |tx| {
			let ( mut union , _ ) = self.union_for( tx , call , id )?;
			if union.stage != Stage::Parting || call.signed_in()?.person != union.into {
				return Err( wrong_stage().into() );
			}
			for one in &union.both {
				if tx.get::<serde::de::IgnoredAny>( MERGES , one.merge.as_bytes() )?.is_some() {
					return Err( Failure::other_outcome().into() );
				}
			}
			if is_any_moving( tx , &union.accounts )? {
				return Err( Failure::is_moving().into() );
			}
			let Some( back ) = &union.back else { return Err( wrong_stage().into() ) };
			let signed = read_signatures( input , "signatures" )?;
			let of_all: BTreeSet<_> = signed.iter().filter_map( |one| one.account ).collect();
			if of_all != union.accounts.iter().copied().collect() {
				return Err( Failure::bad_signature().into() );
			}
			let back = with_accounts( back , signed );
			check_accounts( tx , &back )?;
			union.given = Self::read_given( tx , id , &union , input )?;
			save_went( tx , &back )?;
			People::hand_over( tx , &union.accounts , union.into , union.from )?;
			for account in &union.accounts {
				owner::forget_sealed( tx , Whose::Person( union.into ) , *account )?;
			}
			People::needs_new_key( tx , union.from )?;
			tell( tx , union.by , "told.merge_apart" , &union.name )?;
			union.stage = Stage::Returned;
			tx.replace( UNIONS , id.as_bytes() , &union )?;
			Ok( union )
		})?;
		for account in &union.accounts {
			self.people.end_account( *account )?;
		}
		self.people.follow_pick()?;
		Ok( union.name )
	}

	/// Goes on with every one that a stop has left, and forgets those that are final by now.
	pub( super ) fn tidy_unions( &self , now: Timestamp ) -> Result<()> {
		for ( id , union ) in self.people.database().view( all )? {
			if let Err( error ) = caught( || self.finish_union( id ) ) {
				log!( "[error] a merge of two people: {error:#}" );
			}
			// One that nobody answered ends too. What is on its way back is not final.
			let can_end = [ Stage::Asked , Stage::Given , Stage::Done ].contains( &union.stage );
			if !can_end || self.until_union( &union ) > now {
				continue;
			}
			self.people.database().update( |tx| {
				if union.stage == Stage::Done {
					for one in &union.both {
						tx.delete( MERGES , one.merge.as_bytes() )?;
					}
					owner::forget_way_back( tx , union.from )?;
				}
				tx.delete( UNIONS , id.as_bytes() )
			})?;
		}
		Ok( () )
	}
}

fn tell( tx: &WriteTx , person: Uuid , kind: &str , name: &str ) -> Result<()> {
	let notice = Notice::of_host( kind , &[ ( "name" , name ) ] , "/" , Timestamp::now() );
	leave( tx , person , &notice , Way::default() ).map( drop )
}

fn read_signatures( input: &Input , name: &str ) -> Result<Vec<Signature>> {
	let mut found = Vec::new();
	for one in input.objects( name )? {
		found.push( Signature {
			account: Some( read_id_of( &one , "account" )? ) ,
			key_number: one.optional_number( "key_number" )?.unwrap_or( 1 ) ,
			signature: one.text( "signature" )?.to_owned() ,
		});
	}
	Ok( found )
}

fn check_by(
	tx: &Tx ,
	( account , number ): ( Uuid , u64 ) ,
	statement: &Statement ,
	signature: &str ,
) -> Result<()> {
	let raw = URL_SAFE_NO_PAD.decode( signature ).map_err( |_| Failure::bad_signature() )?;
	let signer = People::signer_of( tx , account , number )?;
	if signer.is_some_and( |key| key.check( statement , &raw ).is_ok() ) {
		return Ok( () );
	}
	Err( Failure::bad_signature().into() )
}

/// Checks what the accounts signed of a text. The owner's signature was checked when it came, and there
/// can be a newer key since.
fn check_accounts( tx: &Tx , went: &Went ) -> Result<()> {
	let signatures: Vec<_> =
		went.signatures.iter().filter( |one| one.account.is_some() ).cloned().collect();
	check_went( tx , &Went { text: went.text.clone() , signatures } )
}
