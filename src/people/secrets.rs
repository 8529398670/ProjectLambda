//! The secrets in the `config.yaml` of an instance, such as the key of an outside service.

use std::collections::{ BTreeMap , BTreeSet , VecDeque };
use std::fmt;
use std::sync::{ Mutex , PoisonError };

use anyhow::{ Result , bail };
use zeroize::Zeroizing;

use crate::config::reader::Reader;
use crate::config::{ Given , read_given };
use crate::names;
use crate::pieces::{ PieceKind , full_name };
use crate::wire::Failure;
use crate::yaml;

/// A shorter part of a secret is not looked for in what lambdas write, because it would be
/// found in ordinary words too.
const SHORTEST: usize = 4;

/// What the logs have in the place of a secret.
const HIDDEN: &str = "[secret]";
/// How many tokens and keys that lambdas got are looked for in what is logged.
const MOST_GIVEN: usize = 300;

/// The secrets of one instance. They are wiped when this goes.
#[ derive( Default ) ]
pub struct Secrets {
	all: BTreeMap<String , Secret> ,
	/// The keys of outside services, by the name of the service.
	keys: BTreeMap<String , Given> ,
	/// What lambdas got of others: tokens, and keys of the host or of people. The newest is last.
	given: Mutex<VecDeque<Zeroizing<String>>> ,
	/// What to look for, the longest first.
	parts: Vec<Zeroizing<String>> ,
}

struct Secret {
	value: Zeroizing<String> ,
	/// The full names of the lambdas that may open it.
	lambdas: BTreeSet<String> ,
}

/// Keeps them out of every log.
impl fmt::Debug for Secrets {
	fn fmt( &self , out: &mut fmt::Formatter<'_> ) -> fmt::Result {
		out.write_str( "[secrets]" )
	}
}

impl Secrets {
	/// Reads them from the text of the `config.yaml`.
	///
	/// # Errors
	///
	/// With the line of each mistake, and never with a value.
	pub( crate ) fn read( text: &str ) -> Result<Self> {
		let node = yaml::parse( text )?;
		let reader = Reader::default();
		let section = reader.open( "" , Some( &node ) ).child( "secrets" );
		let mut secrets = Self::default();
		for ( name , _ ) in section.keys() {
			let one = section.child( name );
			let value = Zeroizing::new( one.text( "value" , "" ) );
			if !names::is_plain( name ) {
				section.wrong( name , "is not a name: only a-z, 0-9, - and _ can be in it" );
			}
			if value.is_empty() {
				section.wrong( name , "needs a value" );
			}
			let lambdas: BTreeSet<_> = one.texts( "lambdas" , &[] ).into_iter().collect();
			for lambda in &lambdas {
				if full_name( lambda , PieceKind::Lambda , None ).as_ref() != Some( lambda ) {
					let help =
						format!( "must hold names such as tools/lambdas/pay, not {lambda:?}" );
					one.wrong( "lambdas" , &help );
				}
			}
			one.finish();
			secrets.add( name , value , lambdas );
		}
		let services = reader.open( "" , Some( &node ) ).child( "service_keys" );
		for ( name , _ ) in services.keys() {
			if let Some( given ) = read_given( &services , name ) {
				for value in given.values.values() {
					secrets.note_given( value.reveal() );
				}
				secrets.keys.insert( name.to_owned() , given );
			}
		}
		let ( _ , problems ) = reader.finish();
		if !problems.is_empty() {
			let lines: Vec<_> = problems.iter().map( ToString::to_string ).collect();
			bail!( "{}" , lines.join( "; " ) );
		}
		Ok( secrets )
	}

	fn add( &mut self , name: &str , value: Zeroizing<String> , lambdas: BTreeSet<String> ) {
		// As it is, as each of its lines, and as JSON writes it.
		let written = Zeroizing::new( serde_json::Value::from( value.as_str() ).to_string() );
		let inside = &written[ 1..written.len() - 1 ];
		for part in value.lines().chain( [ value.as_str() , inside ] ) {
			let part = part.trim();
			if part.len() >= SHORTEST && !self.parts.iter().any( |other| other.as_str() == part ) {
				self.parts.push( Zeroizing::new( part.to_owned() ) );
			}
		}
		self.parts.sort_by_key( |part| usize::MAX - part.len() );
		self.all.insert( name.to_owned() , Secret { value , lambdas } );
	}

	/// Opens a secret for a lambda, which has to list it. `is_its_name` tells whether a full name
	/// is one of that lambda, which can have several after a rename.
	///
	/// # Errors
	///
	/// If there is none, or it is not for this lambda.
	pub fn open( &self , name: &str , is_its_name: impl Fn( &str ) -> bool ) -> Result<&str , Failure> {
		let secret = self.all.get( name ).ok_or_else( || Failure::no_secret( name ) )?;
		if !secret.lambdas.iter().any( |name| is_its_name( name ) ) {
			return Err( Failure::secret_not_allowed( name ) );
		}
		Ok( &secret.value )
	}

	/// The key of the instance for an outside service.
	#[ must_use ]
	pub( crate ) fn key_of( &self , service: &str ) -> Option<&Given> {
		self.keys.get( service )
	}

	/// Keeps something out of the logs that a lambda gets.
	pub( crate ) fn note_given( &self , value: &str ) {
		if value.len() < SHORTEST {
			return;
		}
		let mut given = self.given.lock().unwrap_or_else( PoisonError::into_inner );
		if given.iter().any( |one| one.as_str() == value ) {
			return;
		}
		if given.len() >= MOST_GIVEN {
			given.pop_front();
		}
		given.push_back( Zeroizing::new( value.to_owned() ) );
	}

	/// Whether there is one with this name.
	#[ must_use ]
	pub fn has( &self , name: &str ) -> bool {
		self.all.contains_key( name )
	}

	/// Gives a text without any of them.
	#[ must_use ]
	pub fn hide( &self , text: &str ) -> String {
		let mut text = text.to_owned();
		let given = self.given.lock().unwrap_or_else( PoisonError::into_inner );
		for part in self.parts.iter().chain( given.iter() ) {
			if text.contains( part.as_str() ) {
				text = text.replace( part.as_str() , HIDDEN );
			}
		}
		text
	}
}

#[ cfg( test ) ]
mod tests {
	use super::*;

	const GOOD: &str = "name: Lab\nsecrets:\n  shop:\n    value: \"abc \\\"def\\\"\"\n    \
		lambdas: [tools/lambdas/pay]\n  short:\n    value: ab\n    lambdas: []\n";

	#[ test ]
	fn only_the_named_lambdas_open_one() {
		let secrets = Secrets::read( GOOD ).unwrap();
		assert_eq!( secrets.open( "shop" , |name| name == "tools/lambdas/pay" ) , Ok( "abc \"def\"" ) );
		let code = |name , lambda| secrets.open( name , |one| one == lambda ).unwrap_err().code;
		assert_eq!( code( "shop" , "other/lambdas/pay" ) , "secret_not_allowed" );
		assert_eq!( code( "short" , "tools/lambdas/pay" ) , "secret_not_allowed" );
		assert_eq!( code( "none" , "tools/lambdas/pay" ) , "no_secret" );
		assert_eq!( format!( "{secrets:?}" ) , "[secrets]" );
	}

	#[ test ]
	fn no_text_keeps_one() {
		let secrets = Secrets::read( GOOD ).unwrap();
		assert_eq!( secrets.hide( "a abc \"def\" b" ) , "a [secret] b" );
		assert_eq!( secrets.hide( "{\"a\":\"abc \\\"def\\\"\"}" ) , "{\"a\":\"[secret]\"}" );
		assert_eq!( secrets.hide( "ab" ) , "ab" );
	}

	#[ test ]
	fn mistakes_do_not_show_a_value() {
		for ( text , says ) in [
			( "secrets: {a: hunter22}" , "secrets.a" ) ,
			( "secrets: {a: {value: [hunter22]}}" , "secrets.a.value" ) ,
			( "secrets: {A b: {value: hunter22}}" , "is not a name" ) ,
			( "secrets: {a: {value: hunter22, lambdas: [lambdas/pay]}}" , "not \"lambdas/pay\"" ) ,
		] {
			let error = format!( "{:#}" , Secrets::read( text ).unwrap_err() );
			assert!( error.contains( says ) && !error.contains( "hunter22" ) , "{error}" );
		}
	}
}
