//! Where accounts, people, lists, collections and instances went, as signed texts. The host keeps
//! them for good, so that old addresses go on working and a browser can check what was signed
//! before. A browser follows only what is signed, so the host cannot make one up.

use std::collections::{ BTreeMap , BTreeSet , HashMap , HashSet };

use anyhow::{ Context as _ , Result , ensure };
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{ Deserialize , Serialize };

use crate::docs::check::Signers;
use crate::encryption::{ SignPublicKey , Statement , Uuid , hash_text };
use crate::json::Json;
use crate::store::{ Tx , WENT };

/// What went somewhere.
#[ derive( Clone , Copy , Debug , PartialEq , Eq , Hash , Serialize , Deserialize ) ]
#[ serde( rename_all = "lowercase" ) ]
pub( crate ) enum Kind {
	Account ,
	Person ,
	List ,
	Collection ,
	Instance ,
}

/// One text. Each old UUID has a chain of its own. One that leads to itself says that it is in its
/// own place again.
#[ derive( Clone , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
#[ serde( deny_unknown_fields ) ]
pub( crate ) struct Text {
	pub kind: Kind ,
	pub from: Uuid ,
	pub to: Uuid ,
	/// The first one of an old UUID has 1.
	pub number: u64 ,
	/// The hash of the text before it.
	pub previous: Option<String> ,
	/// Whose keys the two people have, for a text about a person and for no other. Without it the host
	/// could say so itself.
	#[ serde( default , skip_serializing_if = "Option::is_none" ) ]
	pub keys: Option<Firsts> ,
}

/// The hashes of the first texts about the keys of two people.
#[ derive( Clone , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
#[ serde( deny_unknown_fields ) ]
pub( crate ) struct Firsts {
	pub from: String ,
	pub to: String ,
}

/// A signature of an account, or of the owner key if there is no account.
#[ derive( Clone , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
pub( crate ) struct Signature {
	#[ serde( default , skip_serializing_if = "Option::is_none" ) ]
	pub account: Option<Uuid> ,
	/// The number of the key.
	pub key_number: u64 ,
	pub signature: String ,
}

/// A text as the host keeps it.
#[ derive( Clone , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
pub( crate ) struct Went {
	pub text: String ,
	pub signatures: Vec<Signature> ,
}

impl Went {
	pub fn to_json( &self ) -> Json {
		let signatures = self.signatures.iter().map( |one| {
			let account = one.account.map( |id| ( "account" , id.into() ) );
			let parts = [
				( "key_number" , one.key_number.into() ) ,
				( "signature" , one.signature.as_str().into() ) ,
			];
			Json::object( parts.into_iter().chain( account ) )
		});
		Json::object( [
			( "text" , self.text.as_str().into() ) ,
			( "signatures" , Json::List( signatures.collect() ) ) ,
		])
	}
}

impl Text {
	/// Checks that a text can come right after the one before, which is the last of the same UUID.
	pub fn follows( &self , before: Option<( &Self , &str )> ) -> bool {
		if self.keys.is_some() != ( self.kind == Kind::Person ) {
			return false;
		}
		let Some( ( before , text ) ) = before else {
			return self.number == 1 && self.previous.is_none() && self.from != self.to;
		};
		( self.kind , self.from ) == ( before.kind , before.from )
			&& before.number.checked_add( 1 ) == Some( self.number )
			&& self.previous.as_ref() == Some( &hash_text( text ) )
	}
}

/// Where the text of an old UUID with this number is.
pub( crate ) fn place_of( from: Uuid , number: u64 ) -> Vec<u8> {
	[ from.as_bytes() , &number.to_be_bytes()[ .. ] ].concat()
}

/// Every way that something went, read once.
#[ derive( Clone , Debug , Default ) ]
pub( crate ) struct Ways {
	/// The texts of each old UUID, the first one first.
	all: BTreeMap<Uuid , Vec<( Text , Went )>> ,
	/// The old UUIDs that lead to one, now or before.
	into: HashMap<Uuid , Vec<Uuid>> ,
}

impl Ways {
	pub fn read( tx: &Tx ) -> Result<Self> {
		let mut ways = Self::default();
		for ( place , went ) in tx.all::<Went>( WENT )? {
			let text: Text = serde_json::from_str( &went.text )?;
			ensure!( place == place_of( text.from , text.number ) , "a way is in another place" );
			let into = ways.into.entry( text.to ).or_default();
			if text.to != text.from && !into.contains( &text.from ) {
				into.push( text.from );
			}
			ways.all.entry( text.from ).or_default().push( ( text , went ) );
		}
		Ok( ways )
	}

	/// Everything that is the same thing as this, in whatever place it was. It has the thing itself.
	pub fn same( &self , kind: Kind , id: Uuid ) -> HashSet<Uuid> {
		let ( mut found , mut next ) = ( HashSet::from( [ id ] ) , vec![ id ] );
		while let Some( id ) = next.pop() {
			let on = self.all.get( &id ).into_iter().flatten();
			let on = on.filter( |( text , _ )| text.kind == kind ).map( |( text , _ )| text.to );
			let of_kind =
				|from: &&Uuid| self.all[ *from ].iter().any( |( text , _ )| text.kind == kind );
			let back = self.into.get( &id ).into_iter().flatten().filter( of_kind ).copied();
			for one in on.chain( back ) {
				if found.insert( one ) {
					next.push( one );
				}
			}
		}
		found
	}

	/// The people who gave an account to somebody else when their sign-ins were merged. It signed the
	/// texts about that.
	pub fn givers( &self , account: Uuid ) -> Vec<Uuid> {
		let signed = |( text , went ): &( Text , Went )| {
			text.kind == Kind::Person
				&& went.signatures.iter().any( |one| one.account == Some( account ) )
		};
		let found = self.all.iter().filter( |( _ , texts )| texts.iter().any( signed ) );
		found.map( |( from , _ )| *from ).collect()
	}

	/// The texts of one old UUID alone.
	pub fn way( &self , from: Uuid ) -> Option<Vec<Json>> {
		let texts = self.all.get( &from )?;
		Some( texts.iter().map( |( _ , went )| went.to_json() ).collect() )
	}

	/// Everybody who is named where one of these people went, and themselves.
	pub fn named( &self , people: &[ Uuid ] ) -> BTreeSet<Uuid> {
		let texts = people.iter().filter_map( |id| self.all.get( id ) ).flatten();
		texts.flat_map( |( text , _ )| [ text.from , text.to ] ).chain( people.iter().copied() ).collect()
	}

	/// The texts of all that is the same thing, for a browser to check. There is nothing if it went
	/// nowhere.
	pub fn show( &self , kind: Kind , id: Uuid ) -> Option<Json> {
		let mut ids: Vec<Uuid> = self.same( kind , id ).into_iter().collect();
		ids.sort_unstable();
		let texts = ids.iter().filter_map( |id| self.all.get( id ) ).flatten();
		let texts = texts.filter( |( text , _ )| text.kind == kind );
		let texts: Vec<Json> = texts.map( |( _ , went )| went.to_json() ).collect();
		( !texts.is_empty() ).then_some( Json::List( texts ) )
	}

	/// Checks that each text follows from the one before, and every signature. `owners` are the keys
	/// that the owner had. It gives how many were signed by an account of which no key is known.
	pub fn check( &self , owners: &[ SignPublicKey ] , signers: &Signers ) -> Result<u64> {
		let mut unknown = 0;
		for texts in self.all.values() {
			let mut before = None::<( &Text , &str )>;
			for ( text , went ) in texts {
				let name = || format!( "where {} went, number {}" , text.from , text.number );
				ensure!( text.follows( before ) , "{} does not follow" , name() );
				ensure!( !went.signatures.is_empty() , "nobody signed {}" , name() );
				let statement = Statement::merged_into( &went.text );
				for one in &went.signatures {
					let signature =
						URL_SAFE_NO_PAD.decode( &one.signature ).with_context( name )?;
					let Some( account ) = one.account else {
						let is_right = owners
							.iter()
							.any( |key| key.check( &statement , &signature ).is_ok() );
						ensure!( is_right , "the owner did not sign {}" , name() );
						continue;
					};
					match signers.get( &( account , one.key_number ) ) {
						Some( key ) => key.check( &statement , &signature ).with_context( name )? ,
						None => unknown += 1 ,
					}
				}
				before = Some( ( text , &went.text ) );
			}
		}
		Ok( unknown )
	}
}

#[ cfg( test ) ]
mod tests {
	use tempfile::TempDir;

	use super::*;
	use crate::encryption::{ HostKeys , Key , SignKey };
	use crate::store::Database;

	const A: Uuid = Uuid( [ 1; 16 ] );
	const B: Uuid = Uuid( [ 2; 16 ] );
	const C: Uuid = Uuid( [ 3; 16 ] );

	fn text( from: Uuid , to: Uuid , number: u64 , before: Option<&Went> ) -> String {
		let previous = before.map( |before| hash_text( &before.text ) );
		let text = Text { kind: Kind::Account , from , to , number , previous , keys: None };
		serde_json::to_string( &text ).unwrap()
	}

	fn signed( text: String , by: &SignKey , account: Option<Uuid> ) -> Went {
		let signature = URL_SAFE_NO_PAD.encode( by.sign( &Statement::merged_into( &text ) ) );
		Went { text , signatures: vec![ Signature { account , key_number: 1 , signature } ] }
	}

	/// What is read after these were saved.
	fn saved( all: &[ &Went ] ) -> Ways {
		let ( dir , keys ) = ( TempDir::new().unwrap() , HostKeys::new( Key::random() ) );
		let database = Database::open_host( dir.path() , &keys ).unwrap();
		let save = |tx: &crate::store::WriteTx| {
			for went in all {
				let text: Text = serde_json::from_str( &went.text )?;
				tx.put( WENT , &place_of( text.from , text.number ) , went )?;
			}
			Ok( () )
		};
		database.update( save ).unwrap();
		database.view( Ways::read ).unwrap()
	}

	#[ test ]
	fn it_finds_all_that_is_the_same() {
		let owner = SignKey::random();
		let first = signed( text( A , B , 1 , None ) , &owner , None );
		let second = signed( text( B , C , 1 , None ) , &owner , None );
		let ways = saved( &[ &first , &second ] );
		for id in [ A , B , C ] {
			assert_eq!( ways.same( Kind::Account , id ) , HashSet::from( [ A , B , C ] ) );
		}
		assert_eq!( ways.same( Kind::List , A ) , HashSet::from( [ A ] ) );
		assert_eq!( ways.check( &[ owner.public() ] , &Signers::new() ).unwrap() , 0 );
		let Some( Json::List( shown ) ) = ways.show( Kind::Account , C ) else { panic!( "no list" ) };
		assert!( ways.show( Kind::List , A ).is_none() );
		assert_eq!( shown.len() , 2 );
	}

	#[ test ]
	fn what_came_back_ends_in_its_own_place() {
		let owner = SignKey::random();
		let first = signed( text( A , B , 1 , None ) , &owner , None );
		let back = signed( text( A , A , 2 , Some( &first ) ) , &owner , None );
		let ways = saved( &[ &first , &back ] );
		ways.check( &[ owner.public() ] , &Signers::new() ).unwrap();
		// What was signed in between can still be checked.
		assert!( ways.same( Kind::Account , A ).contains( &B ) );
	}

	#[ test ]
	fn what_is_made_up_or_left_out_is_found() {
		let ( owner , other ) = ( SignKey::random() , SignKey::random() );
		let wrong = |all: &[ &Went ]| {
			saved( all ).check( &[ owner.public() ] , &Signers::new() ).unwrap_err().to_string()
		};
		let first = signed( text( A , B , 1 , None ) , &owner , None );
		let second = signed( text( A , C , 2 , Some( &first ) ) , &owner , None );
		assert!( wrong( &[ &signed( text( A , B , 1 , None ) , &other , None ) ] ).contains( "owner" ) );
		assert!( wrong( &[ &second ] ).contains( "follow" ) );
		let other_first = signed( text( A , C , 1 , None ) , &owner , None );
		assert!( wrong( &[ &other_first , &second ] ).contains( "follow" ) );
		let nobody = Went { signatures: Vec::new() , ..first.clone() };
		assert!( wrong( &[ &nobody ] ).contains( "nobody" ) );
		// One that starts where it is went nowhere.
		assert!( wrong( &[ &signed( text( A , A , 1 , None ) , &owner , None ) ] ).contains( "follow" ) );

		// An account signs for itself, with a key that the host knows.
		let by_account = signed( text( A , B , 1 , None ) , &other , Some( A ) );
		let signers = Signers::from( [ ( ( A , 1 ) , other.public() ) ] );
		assert_eq!( saved( &[ &by_account ] ).check( &[] , &signers ).unwrap() , 0 );
		assert_eq!( saved( &[ &by_account ] ).check( &[] , &Signers::new() ).unwrap() , 1 );
		let signers = Signers::from( [ ( ( A , 1 ) , owner.public() ) ] );
		saved( &[ &by_account ] ).check( &[] , &signers ).unwrap_err();
	}
}
