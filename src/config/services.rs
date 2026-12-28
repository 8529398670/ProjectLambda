//! The outside services that lambdas can use for somebody: those where people sign in, and those
//! that give out a key. The host knows none by itself.

use std::collections::BTreeMap;

use super::Hidden;
use super::reader::Section;
use crate::names::is_plain;
use crate::outside::Hosts;

/// The one field of a service with a plain key.
pub const KEY: &str = "key";

/// What a service of either kind can have beside its fields.
const A_DAY: &str = "a_day";

/// What the sign-in of the host itself says, which no setting can change.
const OWN: [ &str; 7 ] = [
	"client_id" ,
	"code_challenge" ,
	"code_challenge_method" ,
	"redirect_uri" ,
	"response_type" ,
	"scope" ,
	"state" ,
];

#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub struct Service {
	/// As people know it.
	pub title: String ,
	/// Where its tokens and keys are for. A lambda that uses it reaches these.
	pub hosts: Hosts ,
	pub kind: ServiceKind ,
}

#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub enum ServiceKind {
	SignIn( SignIn ) ,
	Key( KeyService ) ,
}

/// One with OAuth 2.0.
#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub struct SignIn {
	/// Where the browser goes.
	pub address: String ,
	/// Where the host gets tokens.
	pub tokens: String ,
	/// Where the host says that it needs one no more, if there is such an address.
	pub revoke: Option<String> ,
	pub client_id: String ,
	pub client_secret: Hidden ,
	/// What else the first address wants to hear.
	pub more: Vec<( String , String )> ,
}

#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub struct KeyService {
	/// Where somebody gets a key.
	pub get_it_at: Option<String> ,
	/// What there is to fill in, each with how a person knows it.
	pub fields: Vec<( String , String )> ,
	/// The key of the host.
	pub own: Option<Given> ,
}

/// A key that somebody gave.
#[ derive( Clone , Debug , PartialEq , Eq ) ]
pub struct Given {
	pub values: BTreeMap<String , Hidden> ,
	/// How many times a day it is handed out.
	pub a_day: Option<u64> ,
}

/// Whether the host or a browser can go there. Another machine only over HTTPS.
fn is_address( address: &str ) -> bool {
	let rest =
		address.strip_prefix( "https://" ).or_else( || address.strip_prefix( "http://127.0.0.1:" ) );
	rest.is_some_and( |rest| {
		!rest.is_empty()
			&& rest.bytes().all( |byte| byte.is_ascii_graphic() && !b"\"<>\\`@#".contains( &byte ) )
	})
}

/// Reads a key, which is a text, or more than one of them by the names of their fields.
pub( crate ) fn read_given( section: &Section , name: &str ) -> Option<Given> {
	if !section.has( name ) {
		return None;
	}
	let node = section.node( name )?;
	if matches!( node.value , crate::yaml::Value::Text( _ ) ) {
		let value = section.text( name , "" );
		if value.is_empty() {
			section.wrong( name , "is empty" );
		}
		return Some( Given {
			values: [ ( KEY.to_owned() , Hidden::new( value ) ) ].into() ,
			a_day: None ,
		});
	}
	let inside = section.child( name );
	let mut values = BTreeMap::new();
	for ( field , _ ) in inside.keys().filter( |( field , _ )| *field != A_DAY ) {
		let value = inside.text( field , "" );
		if value.is_empty() {
			inside.wrong( field , "is empty" );
		}
		values.insert( field.to_owned() , Hidden::new( value ) );
	}
	let a_day = inside.has( A_DAY ).then( || inside.number( A_DAY , 1000 , 1 , 1_000_000_000 ) );
	inside.finish();
	Some( Given { values , a_day } )
}

pub( super ) fn read_services( services: &Section ) -> BTreeMap<String , Service> {
	let mut all = BTreeMap::new();
	for ( name , _ ) in services.keys() {
		let one = services.child( name );
		if !is_plain( name ) {
			services.wrong( name , "is not a name: only a-z, 0-9, - and _ can be in it" );
		}
		let title = one.text( "name" , name );
		let mut hosts = Hosts::default();
		for written in one.texts( "hosts" , &[] ) {
			if let Err( wrong ) = hosts.add( &written ) {
				one.wrong( "hosts" , &format!( "{written:?} {wrong}" ) );
			}
		}
		let address = |key: &str| {
			let address = one.text( key , "" );
			if !is_address( &address ) {
				one.wrong( key , &format!( "must start with https://, not {address:?}" ) );
			}
			address
		};
		let kind = if one.has( "sign_in" ) {
			let more = one.child( "more" );
			let mut extra = Vec::new();
			for ( key , _ ) in more.keys() {
				if OWN.contains( &key ) {
					more.wrong( key , "is what the host says itself" );
				}
				extra.push( ( key.to_owned() , more.text( key , "" ) ) );
			}
			more.finish();
			let client_id = one.text( "client_id" , "" );
			if client_id.is_empty() {
				one.wrong( "client_id" , "is needed. The service gives one" );
			}
			ServiceKind::SignIn( SignIn {
				address: address( "sign_in" ) ,
				tokens: address( "tokens" ) ,
				revoke: one.has( "revoke" ).then( || address( "revoke" ) ) ,
				client_id ,
				client_secret: Hidden::new( one.text( "client_secret" , "" ) ) ,
				more: extra ,
			})
		} else {
			let named = one.child( "fields" );
			let mut fields: Vec<_> = named
				.keys()
				.map( |( field , _ )| ( field.to_owned() , named.text( field , field ) ) )
				.collect();
			named.finish();
			if let Some( ( field , _ ) ) =
				fields.iter().find( |( field , _ )| !is_plain( field ) || field == A_DAY )
			{
				one.wrong( "fields" , &format!( "{field:?} cannot be the name of one" ) );
			}
			if fields.is_empty() {
				fields.push( ( KEY.to_owned() , String::new() ) );
			}
			let own = read_given( &one , KEY );
			if own.as_ref().is_some_and( |own| !has_all( &fields , &own.values ) ) {
				one.wrong( KEY , "must have each of the fields and no other" );
			}
			ServiceKind::Key( KeyService {
				get_it_at: one.has( "get_it_at" ).then( || address( "get_it_at" ) ) ,
				fields ,
				own ,
			})
		};
		one.finish();
		all.insert( name.to_owned() , Service { title , hosts , kind } );
	}
	services.finish();
	all
}

/// Whether a key has every field, and no other.
#[ must_use ]
pub( crate ) fn has_all<T>( fields: &[ ( String , String ) ] , values: &BTreeMap<String , T> ) -> bool {
	fields.len() == values.len() && fields.iter().all( |( field , _ )| values.contains_key( field ) )
}
