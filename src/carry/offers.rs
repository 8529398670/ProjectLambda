//! Copies of docs that somebody offers to somebody else. The browser of whoever has the docs seals
//! them for the other account at the moment of the offer, and the browser of the other one saves
//! them as its own. So the host never sees what is in them, and the two need not be here at the same
//! time.

use std::collections::{ BTreeMap , BTreeSet };
use std::sync::Arc;

use anyhow::{ Context as _ , Result };
use jiff::{ SignedDuration , Timestamp };
use serde::{ Deserialize , Serialize };

use super::journal::Carrying;
use crate::attached::{ folder_of , piece_of , place_of_whole };
use crate::collections::{ Collection , Encryption };
use crate::docs::{ opens_doc , read_bytes };
use crate::encryption::{ Statement , Uuid };
use crate::json::Json;
use crate::log;
use crate::notices::{ Notice , Way , leave };
use crate::owner::{ is_by_owner , read_id_of };
use crate::people::{ Instance , Member , People , Rank };
use crate::room::{ Held , HeldBytes , Share };
use crate::store::{ OFFERED , OFFERS , Tx , WriteTx };
use crate::wire::{ Beside , Call , Failure , Input };

/// How long an offer stays.
const KEPT: SignedDuration = SignedDuration::from_hours( 30 * 24 );
/// How many an account can have open at once.
const MOST: usize = 100;
/// How many parts one has at most.
const MOST_PARTS: u64 = 10_000;
/// How large the sealed parts of one can be together, in Base64url.
const MOST_BYTES: u64 = 1024 * 1024 * 1024;
/// How much somebody can write about what it is, as JSON and as a name.
const LONGEST: usize = 20_000;
const LONGEST_NAME: usize = 200;

#[ derive( Clone , Copy , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
#[ serde( rename_all = "snake_case" ) ]
enum State {
	/// Whoever has the docs still has to say yes.
	Asked ,
	/// Their browser seals the docs as soon as the other account has keys.
	Sealing ,
	/// The other one can take it.
	Ready ,
}

impl State {
	fn name( self ) -> &'static str {
		match self {
			Self::Asked => "asked" ,
			Self::Sealing => "sealing" ,
			Self::Ready => "ready" ,
		}
	}
}

#[ derive( Clone , Debug , Serialize , Deserialize ) ]
struct Offer {
	at: Timestamp ,
	/// The person who began it.
	by: Uuid ,
	from: Uuid ,
	from_instance: Uuid ,
	to: Uuid ,
	to_instance: Uuid ,
	/// What goes along, as the browser that seals it reads it.
	what: String ,
	/// What it is called for both of them.
	name: String ,
	state: State ,
	/// What the owner signed, if they have somebody else send it. That browser asks nobody then, and
	/// the host could say such a thing by itself.
	#[ serde( default , skip_serializing_if = "Option::is_none" ) ]
	by_owner: Option<ByOwner> ,
	/// How many parts there are, and how large they are together.
	parts: u64 ,
	size: u64 ,
	docs: u64 ,
}

#[ derive( Clone , Debug , Serialize , Deserialize ) ]
struct ByOwner {
	key_number: u64 ,
	signature: String ,
}

/// Some of the docs, sealed for the account that they go to.
#[ derive( Serialize , Deserialize ) ]
struct Part {
	sealed: String ,
	/// Who sealed it, by the key of the account that it is from.
	key_number: u64 ,
	signature: String ,
	/// The files of those docs, which that account can read while this is here.
	files: BTreeSet<Uuid> ,
}

fn all( tx: &Tx ) -> Result<Vec<( Uuid , Offer )>> {
	let found = tx.all::<Offer>( OFFERS )?.into_iter();
	found.map( |( place , offer )| Ok( ( Uuid::from_slice( &place )? , offer ) ) ).collect()
}

fn place_of( id: Uuid , number: u64 ) -> Vec<u8> {
	[ id.as_bytes() , &number.to_be_bytes()[ .. ] ].concat()
}

fn gone() -> Failure {
	Failure::not_found( "There is no such offer any more." )
}

fn number_of( input: &Input , name: &str ) -> Result<u64 , Failure> {
	let missing = || Failure::bad_input( name , &format!( "{name} is missing." ) );
	input.optional_number( name )?.ok_or_else( missing )
}

fn tell( tx: &WriteTx , person: Uuid , kind: &str , name: &str , what: &str ) -> Result<()> {
	let names = [ ( "name" , name ) , ( "what" , what ) ];
	let notice = Notice::of_host( kind , &names , "/_host/copies" , Timestamp::now() );
	leave( tx , person , &notice , Way::default() ).map( drop )
}

/// Forgets the offers from and to an account.
pub( crate ) fn forget_account( tx: &WriteTx , account: Uuid ) -> Result<()> {
	for ( id , offer ) in all( tx )? {
		if [ offer.from , offer.to ].contains( &account ) {
			tx.delete( OFFERS , id.as_bytes() )?;
		}
	}
	Ok( () )
}

/// Offers all docs of the first account to the second one, which comes to be in the same step.
pub( crate ) fn offer_all(
	tx: &WriteTx ,
	people: &People ,
	( by , name ): ( Uuid , &str ) ,
	[ ( from , from_instance ) , ( to , to_instance ) ]: [ ( Uuid , Uuid ); 2 ] ,
	is_agreed: bool ,
) -> Result<()> {
	let offer = Offer {
		at: Timestamp::now() ,
		by ,
		from ,
		from_instance ,
		to ,
		to_instance ,
		what: "{\"kind\":\"all\"}".to_owned() ,
		name: String::new() ,
		state: if is_agreed { State::Sealing } else { State::Asked } ,
		by_owner: None ,
		parts: 0 ,
		size: 0 ,
		docs: 0 ,
	};
	tx.put( OFFERS , Uuid::random().as_bytes() , &offer )?;
	if !is_agreed && let Some( person ) = people.who_hears( tx , from )? {
		tell( tx , person , "told.copy_asked" , name , "" )?;
	}
	Ok( () )
}

/// Has the browser of somebody make copies of docs that stay with others, for themself. What their
/// browser seals it takes at once, and nobody is asked.
pub( super ) fn offer_own(
	tx: &WriteTx ,
	( id , by ): ( Uuid , Uuid ) ,
	( account , instance ): ( Uuid , Uuid ) ,
	lists: &BTreeSet<Uuid> ,
) -> Result<()> {
	let lists = Json::List( lists.iter().map( |one| Json::from( *one ) ).collect() );
	let what = Json::object( [ ( "kind" , "lists".into() ) , ( "lists" , lists ) ] );
	tx.put(
		OFFERS ,
		id.as_bytes() ,
		&Offer {
			at: Timestamp::now() ,
			by ,
			from: account ,
			from_instance: instance ,
			to: account ,
			to_instance: instance ,
			what: what.to_string() ,
			name: String::new() ,
			state: State::Sealing ,
			by_owner: None ,
			parts: 0 ,
			size: 0 ,
			docs: 0 ,
		} ,
	)
}

/// The collections of one instance that are end-to-end, and which the host can read in another one.
fn opened_in( from: &Instance , to: &Instance ) -> Vec<Json> {
	let is_open = |one: &Collection| one.encryption == Encryption::HostReadable;
	let all = from.collections.all().into_iter().filter( |one| !is_open( one ) );
	let opened = all.filter( |one| to.collections.find( &one.name ).is_some_and( |one| is_open( &one ) ) );
	opened.map( |one| one.name.as_str().into() ).collect()
}

/// Which side of an offer the caller is on.
#[ derive( Clone , Copy , PartialEq , Eq ) ]
enum Side {
	From ,
	To ,
}

impl Carrying {
	fn offer( &self , call: &Call , id: Uuid , side: Side ) -> Result<Offer> {
		let person = call.signed_in()?.person;
		let found: Option<Offer> =
			self.people.database().view( |tx| tx.get( OFFERS , id.as_bytes() ) )?;
		let offer = found.ok_or_else( gone )?;
		let account = if side == Side::From { offer.from } else { offer.to };
		let own = self.people.accounts_of( person )?;
		if own.iter().any( |one| one.id == account && !one.is_over ) {
			Ok( offer )
		} else {
			Err( gone().into() )
		}
	}

	fn change_offer( &self , id: Uuid , change: impl FnOnce( &mut Offer ) -> Result<()> ) -> Result<()> {
		self.people.database().update( |tx| {
			let mut offer: Offer = tx.get( OFFERS , id.as_bytes() )?.ok_or_else( gone )?;
			change( &mut offer )?;
			tx.put( OFFERS , id.as_bytes() , &offer )
		})
	}

	pub( super ) fn place_for_copies( &self , id: Uuid ) -> Result<( Uuid , Member , Arc<Instance> )> {
		let nobody = || Failure::not_found( "There is no such account." );
		let person = self.people.person_of_account( id )?.ok_or_else( nobody )?;
		let member = self
			.people
			.accounts_of( person )?
			.into_iter()
			.find( |one| one.id == id && !one.is_over && one.stands_for.is_none() );
		let member = member.ok_or_else( nobody )?;
		let instance = self
			.people
			.instance( member.instance )
			.filter( |one| !one.is_test )
			.ok_or_else( nobody )?;
		Ok( ( person , member , instance ) )
	}

	/// Checks who can have docs of one account copied to another one, and says whether the person who
	/// has them still has to agree.
	fn check_offer( &self , call: &Call , from: Uuid , to: Uuid ) -> Result<( Member , Member , State )> {
		let caller = call.signed_in()?.person;
		let ( whose , from , _ ) = self.place_for_copies( from )?;
		let ( other , to , _ ) = self.place_for_copies( to )?;
		if from.id == to.id {
			return Err( Failure::bad_input( "to" , "These docs are there already." ).into() );
		}
		let is_owner = self.people.is_owner( caller )?;
		let is_same = from.instance == to.instance;
		let is_near = self
			.people
			.accounts_of( caller )?
			.iter()
			.any( |one| one.instance == from.instance && !one.is_over );
		let state = if caller == whose || is_owner {
			State::Sealing
		} else if is_same
			&& is_near && self
			.people
			.managed_by( call )?
			.iter()
			.any( |( id , _ )| *id == from.instance )
		{
			State::Asked
		} else {
			return Err(
				Failure::not_allowed( "You cannot copy the docs of somebody else." ).into()
			);
		};
		if to.role == Rank::Viewer.as_str() {
			return Err(
				Failure::not_allowed( "Somebody who can only look cannot take a copy." ).into()
			);
		}
		if !is_same && !( self.people.may_mirror( whose )? && self.people.may_mirror( other )? ) {
			return Err( Failure::mirrors_off().into() );
		}
		Ok( ( from , to , state ) )
	}

	/// Everybody to whom the caller can offer a copy from one of their accounts.
	pub( super ) fn who_takes( &self , call: &Call , input: &Input ) -> Result<Json> {
		let ( from , mut items ) = ( read_id_of( input , "from" )? , Vec::new() );
		// Nothing goes from an account whose time is over, and its page has to open all the same.
		let Ok( ( .. , here ) ) = self.place_for_copies( from ) else {
			return Ok( Json::object( [ ( "items" , Json::List( items ) ) ] ) );
		};
		for instance in self.people.instances() {
			for other in self.people.others_in( instance.id , false )? {
				let id = other.id;
				if self.check_offer( call , from , id ).is_ok() {
					items.push( Json::object( [
						( "id" , id.into() ) ,
						( "name" , other.name.into() ) ,
						( "instance" , instance.to_json() ) ,
						( "reads" , Json::List( opened_in( &here , &instance ) ) ) ,
					]));
				}
			}
		}
		Ok( Json::object( [ ( "items" , Json::List( items ) ) ] ) )
	}

	/// Offers a copy. Nothing of it is there before a browser has sealed it.
	pub( super ) fn make_offer( &self , call: &Call , input: &Input ) -> Result<( Json , String )> {
		let caller = call.signed_in()?.person;
		let ( from , to , state ) =
			self.check_offer( call , read_id_of( input , "from" )? , read_id_of( input , "to" )? )?;
		let ( what , name ) = ( input.text( "what" )? , input.text( "name" )?.trim() );
		if what.len() > LONGEST {
			return Err( Failure::bad_input( "what" , "That is too much to name." ).into() );
		}
		if name.chars().count() > LONGEST_NAME {
			let problem = format!( "A name can have {LONGEST_NAME} characters." );
			return Err( Failure::bad_input( "name" , &problem ).into() );
		}
		let id = Uuid::random();
		let offer = Offer {
			at: Timestamp::now() ,
			by: caller ,
			from: from.id ,
			from_instance: from.instance ,
			to: to.id ,
			to_instance: to.instance ,
			what: what.to_owned() ,
			name: name.to_owned() ,
			state ,
			by_owner: None ,
			parts: 0 ,
			size: 0 ,
			docs: 0 ,
		};
		let by = self.people.name_of( caller )?;
		self.people.database().update( |tx| {
			if all( tx )?.iter().filter( |( _ , one )| one.from == from.id ).count() >= MOST {
				return Err( Failure::not_allowed( "Too many offers are open." ).into() );
			}
			tx.put( OFFERS , id.as_bytes() , &offer )?;
			if state == State::Asked
				&& let Some( person ) = self.people.who_hears( tx , from.id )?
			{
				tell( tx , person , "told.copy_asked" , &by , name )?;
			}
			Ok( () )
		})?;
		let answer = [ ( "id" , id.into() ) , ( "state" , state.name().into() ) ];
		Ok( ( Json::object( answer ) , format!( "{} → {}" , from.name , to.name ) ) )
	}

	/// Takes what the owner signed for one that they began for somebody else.
	pub( super ) fn sign_offer( &self , call: &Call , input: &Input ) -> Result<()> {
		let id = read_id_of( input , "id" )?;
		let person = call.signed_in()?.person;
		if !self.people.is_owner( person )? {
			return Err( Failure::not_allowed( "Only the owner can do that." ).into() );
		}
		let signature = input.text( "signature" )?.to_owned();
		let key_number = number_of( input , "key_number" )?;
		self.people.database().update( |tx| {
			let mut offer: Offer = tx.get( OFFERS , id.as_bytes() )?.ok_or_else( gone )?;
			let statement = Statement::copy_offer( id , offer.from , offer.to , &offer.what );
			if offer.by != person || !is_by_owner( tx , &statement , &signature )? {
				return Err( Failure::bad_signature().into() );
			}
			offer.by_owner = Some( ByOwner { key_number , signature } );
			tx.replace( OFFERS , id.as_bytes() , &offer )
		})
	}

	/// Whoever has the docs agrees to what somebody else began.
	pub( super ) fn agree_to_offer( &self , call: &Call , input: &Input ) -> Result<String> {
		let id = read_id_of( input , "id" )?;
		let name = self.offer( call , id , Side::From )?.name;
		self.change_offer( id , |offer| {
			if offer.state == State::Asked {
				offer.state = State::Sealing;
			}
			Ok( () )
		})?;
		Ok( name )
	}

	/// Takes one sealed part. The same one can come again after a break.
	pub( super ) fn put_part( &self , call: &Call , input: &Input ) -> Result<Json> {
		let id = read_id_of( input , "id" )?;
		let offer = self.offer( call , id , Side::From )?;
		let number = number_of( input , "number" )?;
		if offer.state != State::Sealing || number >= MOST_PARTS {
			return Err( gone().into() );
		}
		let sealed = input.text( "sealed" )?;
		let key_number = number_of( input , "key_number" )?;
		let signer =
			self.people.database().view( |tx| People::signer_of( tx , offer.from , key_number ) )?;
		let statement =
			Statement::carry_part( id , number , offer.to , &read_bytes( input , "sealed" )? );
		let signature = read_bytes( input , "signature" )?;
		if signer.is_none_or( |signer| signer.check( &statement , &signature ).is_err() ) {
			return Err( Failure::bad_input( "signature" , "The signature is not good." ).into() );
		}
		let wrong = |_| Failure::bad_input( "files" , "files must be UUIDs." );
		let files = input.optional_texts( "files" )?.unwrap_or_default();
		let files = files.iter().map( |one| one.parse().map_err( wrong ) );
		let files = files.collect::<Result<BTreeSet<Uuid> , Failure>>()?;
		let from = self.people.instance( offer.from_instance ).ok_or_else( gone )?;
		let size = from.database.update( |tx| {
			for file in &files {
				let place = place_of_whole( tx , *file )?;
				let opens = place.map( |place| opens_doc( tx , &from , place , offer.from ) );
				if !opens.transpose()?.unwrap_or_default() {
					return Err( Failure::no_file().into() );
				}
			}
			let others = tx.list::<Part>( OFFERED , id.as_bytes() , None , usize::MAX )?;
			let place = place_of( id , number );
			let others = others.iter().filter( |( at , _ )| *at != place );
			let size = others.map( |( _ , part )| part.sealed.len() as u64 ).sum::<u64>()
				+ sealed.len() as u64;
			if size > MOST_BYTES {
				return Err( Failure::not_allowed( "This is too much for one copy." ).into() );
			}
			tx.put(
				OFFERED ,
				&place ,
				&Part {
					sealed: sealed.to_owned() ,
					key_number ,
					signature: input.text( "signature" )?.to_owned() ,
					files: files.clone() ,
				} ,
			)?;
			Ok( size )
		})?;
		self.change_offer( id , |offer| {
			offer.size = size;
			Ok( () )
		})?;
		Ok( Json::Null )
	}

	/// All parts are there. From now on the other one can take it.
	pub( super ) fn finish_offer( &self , call: &Call , input: &Input ) -> Result<Json> {
		let id = read_id_of( input , "id" )?;
		let offer = self.offer( call , id , Side::From )?;
		let ( parts , docs ) = ( number_of( input , "parts" )? , number_of( input , "docs" )? );
		let from = self.people.instance( offer.from_instance ).ok_or_else( gone )?;
		let there = from.database.update( |tx| {
			// A try before this one can have had more of them.
			for place in tx.places( OFFERED , id.as_bytes() , None , usize::MAX )? {
				if place >= place_of( id , parts ) {
					tx.delete( OFFERED , &place )?;
				}
			}
			tx.places( OFFERED , id.as_bytes() , None , usize::MAX )
		})?;
		if offer.state != State::Sealing || parts == 0 || there.len() as u64 != parts {
			return Err( Failure::bad_input( "parts" , "Some parts are missing." ).into() );
		}
		let by = self.people.member_in( offer.from )?.name;
		self.change_offer( id , |offer| {
			( offer.state , offer.parts , offer.docs ) = ( State::Ready , parts , docs );
			Ok( () )
		})?;
		// What is for whoever sealed it goes on at once.
		let is_own = offer.from == offer.to;
		self.people.database().update( |tx| match self.people.who_hears( tx , offer.to )? {
			Some( person ) if !is_own => tell( tx , person , "told.copy_offered" , &by , &offer.name ) ,
			_ => Ok( () ) ,
		})?;
		Ok( Json::Null )
	}

	/// The offers that the caller has something to do with.
	pub( super ) fn offers( &self , call: &Call ) -> Result<Json> {
		let person = call.signed_in()?.person;
		let own = self.people.accounts_of( person )?;
		let is_own = |id: Uuid| own.iter().any( |one| one.id == id && !one.is_over );
		let mut items = Vec::new();
		for ( id , offer ) in self.people.database().view( all )? {
			let ( gives , takes ) = ( is_own( offer.from ) , is_own( offer.to ) );
			// Whoever shall get it hears of it once it is there.
			if !gives && offer.by != person && !( takes && offer.state == State::Ready ) {
				continue;
			}
			let side = |account: Uuid , instance: Uuid| {
				let name =
					self.people.member_in( account ).map( |one| one.name ).unwrap_or_default();
				let instance = self.people.instance( instance ).map( |one| one.to_json() );
				Json::object( [
					( "id" , account.into() ) ,
					( "name" , name.into() ) ,
					( "instance" , instance.into() ) ,
				])
			};
			items.push( Json::object( [
				( "id" , id.into() ) ,
				( "at" , offer.at.to_string().into() ) ,
				( "state" , offer.state.name().into() ) ,
				( "name" , offer.name.as_str().into() ) ,
				(
					"what" ,
					if gives || offer.by == person {
						offer.what.as_str().into()
					} else {
						Json::Null
					} ,
				) ,
				( "from" , side( offer.from , offer.from_instance ) ) ,
				( "to" , side( offer.to , offer.to_instance ) ) ,
				( "gives" , gives.into() ) ,
				( "is_by_me" , ( offer.by == person ).into() ) ,
				(
					"by_owner" ,
					offer.by_owner
						.map( |one| {
							Json::object( [
								( "key_number" , one.key_number.into() ) ,
								( "signature" , one.signature.into() ) ,
							])
						})
						.into() ,
				) ,
				( "takes" , takes.into() ) ,
				( "parts" , offer.parts.into() ) ,
				( "docs" , offer.docs.into() ) ,
				( "size" , offer.size.into() ) ,
				( "ends_at" , offer.at.checked_add( KEPT )?.to_string().into() ) ,
			]));
		}
		Ok( Json::object( [ ( "items" , Json::List( items ) ) ] ) )
	}

	fn part( &self , id: Uuid , offer: &Offer , number: u64 ) -> Result<Part> {
		let from = self.people.instance( offer.from_instance ).ok_or_else( gone )?;
		let part = from.database.view( |tx| tx.get( OFFERED , &place_of( id , number ) ) )?;
		Ok( part.ok_or_else( gone )? )
	}

	/// Gives one sealed part to whoever it is for. The first one stays until all others are saved, and
	/// says what there is.
	pub( super ) fn read_part( &self , call: &Call , input: &Input ) -> Result<Json> {
		let id = read_id_of( input , "id" )?;
		let offer = self.offer( call , id , Side::To )?;
		if offer.state != State::Ready {
			return Err( gone().into() );
		}
		let from = self.people.instance( offer.from_instance ).ok_or_else( gone )?;
		let left =
			from.database.view( |tx| tx.places( OFFERED , id.as_bytes() , None , usize::MAX ) )?;
		let left = left
			.iter()
			.filter_map( |place| Some( u64::from_be_bytes( place.get( 16.. )?.try_into().ok()? ) ) );
		let left = left.map( Json::from ).collect();
		let part = self.part( id , &offer , number_of( input , "number" )? )?;
		Ok( Json::object( [
			( "sealed" , part.sealed.into() ) ,
			( "key_number" , part.key_number.into() ) ,
			( "signature" , part.signature.into() ) ,
			( "left" , Json::List( left ) ) ,
		]))
	}

	/// Gives a sealed piece of a file that came with a part.
	pub( super ) fn read_offered_file( &self , call: &mut Call , input: &Input ) -> Result<Json> {
		if call.came_beside.is_none() {
			let message = "The contents of a file do not come with this kind of request.";
			return Err( Failure::not_supported( message ).into() );
		}
		let ( id , file ) = ( read_id_of( input , "id" )? , read_id_of( input , "file" )? );
		let offer = self.offer( call , id , Side::To )?;
		let part = self.part( id , &offer , number_of( input , "number" )? )?;
		if offer.state != State::Ready || !part.files.contains( &file ) {
			return Err( Failure::no_file().into() );
		}
		let from = self.people.instance( offer.from_instance ).ok_or_else( gone )?;
		let path = folder_of( &self.data_dir , from.id ).join( file.to_string() );
		let piece = number_of( input , "piece" )?;
		let bytes = from.database.view( |tx| piece_of( tx , &path , file , piece ) )?;
		let mut held = Held::of( Share::Answers );
		if !held.grow( bytes.len() ) {
			return Err( Failure::no_room().into() );
		}
		call.gives_beside = Some( Beside::Piece( HeldBytes { bytes , held: Some( held ) } ) );
		Ok( Json::Null )
	}

	/// Makes what is missing where a copy arrives, if the caller may do that there, and gives what is
	/// missing otherwise.
	pub( super ) fn prepare_copy( &self , call: &Call , input: &Input ) -> Result<Json> {
		let id = read_id_of( input , "id" )?;
		let offer = self.offer( call , id , Side::To )?;
		let here = |id| self.people.instance( id ).ok_or_else( gone );
		let ( from , to ) = ( here( offer.from_instance )? , here( offer.to_instance )? );
		let names = input.optional_texts( "collections" )?.unwrap_or_default();
		let missing: Vec<String> =
			names.into_iter().filter( |name| to.collections.find( name ).is_none() ).collect();
		let may_make = self
			.people
			.managed_by( call )?
			.iter()
			.any( |( id , rank )| *id == to.id && *rank >= Rank::InstanceAdmin );
		let mut left = Vec::new();
		for name in missing {
			match from.collections.find( &name ) {
				Some( found ) if may_make && input.flag( "make" )? => {
					to.collections
						.add( &from.collections.text_for_others( &found )? , &to.database )?;
				}
				_ => left.push( Json::from( name ) ) ,
			}
		}
		Ok( Json::object( [ ( "missing" , Json::List( left ) ) , ( "may_make" , may_make.into() ) ] ) )
	}

	/// Notes which part the browser of the receiver has saved. The first one comes last.
	pub( super ) fn took( self: &Arc<Self> , call: &Call , input: &Input ) -> Result<Json> {
		let id = read_id_of( input , "id" )?;
		let offer = self.offer( call , id , Side::To )?;
		let number = number_of( input , "number" )?;
		if number == 0 {
			self.drop_offer( id , Some( &offer ) )?;
			// A move can wait for it.
			if offer.from == offer.to {
				self.go_on()?;
			}
		} else if let Some( from ) = self.people.instance( offer.from_instance ) {
			from.database.update( |tx| tx.delete( OFFERED , &place_of( id , number ) ) )?;
		}
		Ok( Json::Null )
	}

	/// Either of them, and whoever began it, can end an offer.
	pub( super ) fn refuse_offer( &self , call: &Call , input: &Input ) -> Result<String> {
		let id = read_id_of( input , "id" )?;
		let person = call.signed_in()?.person;
		let found: Option<Offer> =
			self.people.database().view( |tx| tx.get( OFFERS , id.as_bytes() ) )?;
		let offer = found.ok_or_else( gone )?;
		let own = self.people.accounts_of( person )?;
		let takes = own.iter().any( |one| one.id == offer.to );
		if !takes && offer.by != person && !own.iter().any( |one| one.id == offer.from ) {
			return Err( gone().into() );
		}
		self.drop_offer( id , Some( &offer ) )?;
		if takes && offer.state == State::Ready {
			let by = self.people.member_in( offer.to )?.name;
			self.people.database().update( |tx| {
				match self.people.who_hears( tx , offer.from )? {
					Some( other ) if other != person => {
						tell( tx , other , "told.copy_refused" , &by , &offer.name )
					}
					_ => Ok( () ) ,
				}
			})?;
		}
		Ok( offer.name )
	}

	fn drop_offer( &self , id: Uuid , offer: Option<&Offer> ) -> Result<()> {
		// First the record, so that nobody finds one without its parts.
		self.people.database().update( |tx| tx.delete( OFFERS , id.as_bytes() ) )?;
		if let Some( from ) = offer.and_then( |offer| self.people.instance( offer.from_instance ) ) {
			from.database.update( |tx| tx.delete_all( OFFERED , id.as_bytes() ) )?;
		}
		Ok( () )
	}

	/// Drops what nobody took in time, and parts without an offer.
	pub( crate ) fn sweep_offers( self: &Arc<Self> , now: Timestamp ) -> Result<()> {
		let offers: BTreeMap<Uuid , Offer> =
			self.people.database().view( all )?.into_iter().collect();
		for ( id , offer ) in &offers {
			if now.duration_since( offer.at ) > KEPT {
				self.drop_offer( *id , Some( offer ) )?;
				if offer.from == offer.to {
					self.go_on()?;
				}
			}
		}
		for instance in self.people.instances() {
			let places =
				instance.database.view( |tx| tx.places( OFFERED , &[] , None , usize::MAX ) )?;
			for place in places {
				let id = Uuid::from_slice( place.get( ..16 ).context( "a part without an offer" )? )?;
				// One that was made since is not in the list yet.
				let is_there = || {
					self.people.database().view( |tx| tx.get::<Offer>( OFFERS , id.as_bytes() ) )
				};
				if is_there()?.is_none() {
					instance.database.update( |tx| tx.delete( OFFERED , &place ) )?;
				}
			}
		}
		Ok( () )
	}

	/// Sweeps now and then, for as long as this is there.
	pub fn sweep_often( self: &Arc<Self> ) -> Result<()> {
		let weak = Arc::downgrade( self );
		std::thread::Builder::new().name( "offers".to_owned() ).spawn( move || {
			loop {
				let Some( carrying ) = weak.upgrade() else { return };
				if let Err( error ) = log::caught( || carrying.sweep_offers( Timestamp::now() ) ) {
					log!( "[error] offers of copies: {error:#}" );
				}
				if let Err( error ) = log::caught( || carrying.tidy_merges( Timestamp::now() ) ) {
					log!( "[error] merges: {error:#}" );
				}
				drop( carrying );
				std::thread::sleep( std::time::Duration::from_hours( 1 ) );
			}
		})?;
		Ok( () )
	}
}
