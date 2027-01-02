//! What the host saves of each always-on lambda, in the database of its instance.

use std::collections::BTreeMap;

use anyhow::{ Context as _ , Result };
use jiff::Timestamp;
use serde::{ Deserialize , Serialize };

use crate::encryption::Uuid;
use crate::json::Json;
use crate::schedules::Does;
use crate::store::{ ALWAYS , ALWAYS_NOTES , Tx , WriteTx };

/// One that was switched on at some time. There is one at most for each lambda, so two copies of it
/// never run.
#[ derive( Clone , Debug , PartialEq , Eq , Serialize , Deserialize ) ]
pub struct Record {
	/// The full name, as it was then.
	pub lambda: String ,
	/// Who switched it on. It acts for them.
	pub account: Uuid ,
	pub since: Timestamp ,
	pub is_on: bool ,
	/// Another one each time that somebody saves it, so that what runs is started anew.
	pub stamp: Uuid ,
	/// What it can do in which collection.
	pub collections: BTreeMap<String , Does> ,
	/// The collections that were there then. Without one of them it does not run.
	pub known: Vec<Uuid> ,
}

pub fn find( tx: &Tx , lambda: Uuid ) -> Result<Option<Record>> {
	tx.get( ALWAYS , lambda.as_bytes() )
}

pub fn put( tx: &WriteTx , lambda: Uuid , record: &Record ) -> Result<()> {
	tx.put( ALWAYS , lambda.as_bytes() , record )
}

/// All of an instance, by the lambda.
pub fn all( tx: &Tx ) -> Result<Vec<( Uuid , Record )>> {
	let found = tx.all::<Record>( ALWAYS )?;
	found.into_iter()
		.map( |( place , one )| {
			Ok( ( Uuid::from_slice( &place ).context( "the place of an always-on lambda" )? , one ) )
		})
		.collect()
}

/// The last note of a lambda, or null.
pub fn note( tx: &Tx , lambda: Uuid ) -> Result<Json> {
	let text: Option<String> = tx.get( ALWAYS_NOTES , lambda.as_bytes() )?;
	Ok( text.and_then( |text| Json::parse( text.as_bytes() ).ok() ).unwrap_or( Json::Null ) )
}

/// Saves what it starts from the next time.
pub fn save_note( tx: &WriteTx , lambda: Uuid , text: &str ) -> Result<()> {
	tx.replace( ALWAYS_NOTES , lambda.as_bytes() , &text )
}

/// Those that act for an account, for the page of its person.
pub fn show_for( tx: &Tx , account: Uuid ) -> Result<Json> {
	let own = all( tx )?.into_iter().filter( |( _ , one )| one.account == account && one.is_on );
	let shown = own
		.map( |( _ , one )| Json::object( [ ( "name" , one.lambda.into() ) , ( "since" , one.since.into() ) ] ) );
	Ok( Json::List( shown.collect() ) )
}
