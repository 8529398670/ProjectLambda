//! Passkeys that sign in and open no docs, because they give no secret. The host checks them
//! itself. Those that open docs are on the person's own list, and sign with a key of that.

use anyhow::Result;
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use jiff::Timestamp;
use serde::{ Deserialize , Serialize };

use super::device::Device;
use super::leaving::has_place;
use super::second::count_passkey;
use super::sessions::{ Entry , Way , end_session , still_signed_in };
use super::verbs::read_name;
use super::{ People , read_person };
use crate::encryption::{ PasskeyKey , Said , Uuid , hash_piece };
use crate::json::Json;
use crate::owner::{ self , read_id };
use crate::store::{ PASSKEYS , Tx , WriteTx };
use crate::wire::{ Call , Cookie , Failure , Input };

/// How many of these one person can have.
const MOST: usize = 20;

/// The most that a browser sends of each part, in bytes.
const LONGEST: usize = 8 * 1024;

#[ derive( Clone , Debug , Serialize , Deserialize ) ]
pub( super ) struct Simple {
	pub id: Uuid ,
	key: PasskeyKey ,
	name: String ,
	added: Timestamp ,
	#[ serde( default ) ]
	used: Option<Timestamp> ,
	/// What the passkey says how often it was used. Many always say 0, so it is only kept.
	counter: u32 ,
	/// Whether it was made in a browser that came with the link of somebody else. Whoever signs in
	/// with it then counts as that one too.
	#[ serde( default ) ]
	by_help: bool ,
}

impl Simple {
	pub fn to_json( &self ) -> Json {
		Json::object( [
			( "id" , self.id.into() ) ,
			( "name" , self.name.as_str().into() ) ,
			( "added_at" , self.added.into() ) ,
			( "used_at" , self.used.into() ) ,
		] )
	}
}

/// The one answer for whatever is not right about a passkey.
fn bad_passkey() -> Failure {
	Failure::not_found( "This passkey does not work here." )
}

fn place_of( person: Uuid , credential: &[ u8 ] ) -> Vec<u8> {
	[ person.as_bytes() , hash_piece( credential ).as_bytes() ].concat()
}

/// Those of one person, the oldest first.
pub( super ) fn simple_of( tx: &Tx , person: Uuid ) -> Result<Vec<Simple>> {
	let found = tx.list::<Simple>( PASSKEYS , person.as_bytes() , None , usize::MAX )?;
	let mut found: Vec<_> = found.into_iter().map( |( _ , one )| one ).collect();
	found.sort_by_key( |one| one.added );
	Ok( found )
}

/// Every passkey of a person, of both kinds.
pub( super ) fn passkeys_of( tx: &Tx , person: Uuid ) -> Result<Vec<Uuid>> {
	let mut all = owner::passkeys_of( tx , read_person( tx , person )?.whose( person ) )?;
	all.extend( simple_of( tx , person )?.iter().map( |one| one.id ) );
	Ok( all )
}

fn read_bytes( input: &Input , name: &str ) -> Result<Vec<u8> , Failure> {
	let text = input.text( name )?;
	let raw = Some( text ).filter( |text| text.len() <= LONGEST * 4 / 3 + 4 );
	let raw = raw.and_then( |text| URL_SAFE_NO_PAD.decode( text ).ok() );
	raw.ok_or_else( || Failure::bad_input( name , "It is not good." ) )
}

impl People {
	/// Saves a passkey that a browser has just made for this connection.
	pub( super ) fn add_passkey( &self , call: &Call , input: &Input ) -> Result<Json> {
		let from = call.signed_in()?;
		let handshake = call.handshake.ok_or_else( Failure::not_sealed )?;
		let ( client , data ) = ( read_bytes( input , "client" )? , read_bytes( input , "data" )? );
		let name = read_name( input , "name" )?;
		let said = Said {
			client: &client ,
			data: &data ,
			address: &self.settings.address ,
			challenge: &handshake ,
		};
		let new = said.read_new().map_err( |_| bad_passkey() )?;
		let id = Uuid::random();
		self.database.update( |tx| {
			still_signed_in( tx , from.session )?;
			let hash = hash_piece( &new.id );
			let is_there = tx
				.places( PASSKEYS , &[] , None , usize::MAX )?
				.iter()
				.any( |place| place.ends_with( hash.as_bytes() ) );
			if is_there {
				return Err( Failure::not_possible( "This passkey is saved already." ).into() );
			}
			if simple_of( tx , from.person )?.len() >= MOST {
				return Err( Failure::not_possible(
					"You have too many passkeys. Remove one first." ,
				)
				.into() );
			}
			let ( key , counter , added ) = ( new.key.clone() , new.counter , ( self.now )() );
			let by_help = self.tell_of_new_way( tx , from )?;
			let name = name.clone();
			let one = Simple { id , key , name , added , used: None , counter , by_help };
			tx.put( PASSKEYS , &place_of( from.person , &new.id ) , &one )
		} )?;
		Ok( Json::object( [ ( "id" , id.into() ) ] ) )
	}

	pub( super ) fn remove_passkey( &self , call: &Call , input: &Input ) -> Result<()> {
		let ( from , id ) = ( call.signed_in()? , read_id( input )? );
		self.database.update( |tx| {
			still_signed_in( tx , from.session )?;
			for ( place , one ) in
				tx.list::<Simple>( PASSKEYS , from.person.as_bytes() , None , usize::MAX )?
			{
				if one.id == id {
					return tx.delete( PASSKEYS , &place );
				}
			}
			Err( Failure::not_found( "There is no such passkey." ).into() )
		} )
	}

	/// Signs in with one. The person was asked by their device, so no code is needed.
	pub( super ) fn sign_in_with_passkey( &self , input: &Input , call: &mut Call ) -> Result<Json> {
		let missing = || Failure::bad_input( "device" , "device is missing." );
		let device = Device::read( input )?.ok_or_else( missing )?;
		let handshake = call.handshake.ok_or_else( Failure::not_sealed )?;
		let ( credential , signature ) =
			( read_bytes( input , "passkey" )? , read_bytes( input , "signature" )? );
		let ( client , data ) = ( read_bytes( input , "client" )? , read_bytes( input , "data" )? );
		let said = Said {
			client: &client ,
			data: &data ,
			address: &self.settings.address ,
			challenge: &handshake ,
		};
		let hash = hash_piece( &credential );
		let cookie = self.database.update( |tx| {
			let places = tx.places( PASSKEYS , &[] , None , usize::MAX )?;
			let place = places.iter().find( |place| place.ends_with( hash.as_bytes() ) );
			let place = place.ok_or_else( bad_passkey )?;
			let mut one: Simple = tx.get( PASSKEYS , place )?.ok_or_else( bad_passkey )?;
			one.counter = said.check_signed( &one.key , &signature ).map_err( |_| bad_passkey() )?;
			let person = Uuid::from_slice( &place[ ..16 ] )?;
			if !has_place( tx , person , &read_person( tx , person )? )? {
				return Err( bad_passkey().into() );
			}
			one.used = Some( ( self.now )() );
			tx.put( PASSKEYS , place , &one )?;
			count_passkey( tx , person , one.id )?;
			self.enter( tx , person , device.clone() , one.by_help , call )
		} )?;
		call.set_cookie = Some( cookie );
		Ok( Json::object( [ ( "next" , "/".into() ) ] ) )
	}

	/// Signs a browser in that has shown who it is, and gives its cookie. The session that it had
	/// ends.
	pub( super ) fn enter(
		&self ,
		tx: &WriteTx ,
		person: Uuid ,
		device: Device ,
		by_help: bool ,
		call: &Call ,
	) -> Result<Cookie> {
		if let Ok( old ) = call.signed_in() {
			end_session( tx , old.session , Way::Leaves )?;
		}
		let entry = Entry { device: Some( device ) , by_help , ..Entry::new( person , call ) };
		Ok( self.new_session( tx , entry )?.1 )
	}
}
