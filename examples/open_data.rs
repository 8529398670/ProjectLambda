//! Prints everything that the host's secret key opens. tests/disk.js looks in it for what
//! the host must not know.
//!
//! It reads the settings of the folder it runs in, and the host must not be running.

use std::collections::HashMap;
use std::io::{ Write as _ , stdout };

use anyhow::{ Context as _ , Result };
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use projectlambda::config;
use projectlambda::encryption::{
	CollectionKey , DocKey , HostKeys , InstanceKeys , Uuid , WrappedFor , open_body , open_escrow ,
	unwrap_doc_key , unwrap_for_collection ,
};
use projectlambda::store::{
	COPIES , COPY_BODY , DOC_BODY , DOC_META , Database , ESCROW , HOST_BUCKETS , INSTANCE_BUCKETS ,
	INSTANCES , LINES , LOG_SIZES , Tx ,
};
use serde_json::Value;

fn main() -> Result<()> {
	let ( settings , _ ) = config::load()?;
	let ( secret , _ ) = config::load_secret( &settings )?;
	let keys = HostKeys::new( secret );
	Database::open_logs( &settings.data_dir , &keys )?.view( |tx| {
		show( tx.all( LINES )? )?;
		show( tx.all( LOG_SIZES )? )
	})?;
	let host = Database::open_host( &settings.data_dir , &keys )?;
	let places = host.view( |tx| {
		for bucket in HOST_BUCKETS {
			show( tx.all( bucket )? )?;
		}
		tx.all::<Value>( INSTANCES )
	})?;
	for ( place , _ ) in places {
		let id = Uuid::from_slice( &place )?;
		let keys = keys.instance( id );
		Database::open_instance( &settings.data_dir , id , &keys )?.view( |tx| {
			for bucket in
				INSTANCE_BUCKETS.into_iter().filter( |one| ![ DOC_BODY , COPY_BODY ].contains( one ) )
			{
				show( tx.all( bucket )? )?;
			}
			let lent = lent( tx , id , &keys )?;
			show_bodies( tx , &keys , &lent )
		})?;
	}
	Ok( () )
}

fn show( records: Vec<( Vec<u8> , Value )> ) -> Result<()> {
	for ( _ , record ) in records {
		writeln!( stdout() , "{record}" )?;
	}
	Ok( () )
}

/// What browsers sealed for the host, by whose keys these are and their number.
type Lent = HashMap<( Uuid , u64 ) , Value>;

fn lent( tx: &Tx , instance: Uuid , keys: &InstanceKeys ) -> Result<Lent> {
	let mut found = Lent::new();
	for ( place , kept ) in tx.all::<Value>( ESCROW )? {
		let ( whose , number ) = place.split_at( 16 );
		let ( whose , number ) = ( Uuid::from_slice( whose )? , u64::from_be_bytes( number.try_into()? ) );
		let sealed =
			URL_SAFE_NO_PAD.decode( kept[ "sealed" ].as_str().context( "nothing sealed" )? )?;
		let raw = open_escrow( &keys.escrow() , instance , whose , number , &sealed )
			.ok()
			.context( "lent keys do not open" )?;
		found.insert( ( whose , number ) , serde_json::from_slice( &raw )? );
	}
	Ok( found )
}

/// The key of an end-to-end doc that lent keys open.
fn with_lent( lent: &Lent , place: &[ u8 ] , meta: &Value , wrapped: &[ u8 ] ) -> Result<Option<DocKey>> {
	let ( collection , doc ) = ( Uuid::from_slice( &place[ ..16 ] )? , Uuid::from_slice( &place[ 16..32 ] )? );
	let id = |value: &Value| {
		value.as_str().context( "an ID" ).and_then( |text| Ok( text.parse::<Uuid>()? ) )
	};
	let ( whose , wrapped_for ) = if let Some( list ) = meta[ "list" ].as_object() {
		let ( list , secret ) = ( id( &list[ "list" ] )? , list[ "secret" ].as_u64().context( "a secret" )? );
		( ( list , secret ) , WrappedFor::List( list , secret ) )
	} else {
		let number = meta[ "sealed" ][ "key_number" ].as_u64().context( "a key number" )?;
		( ( id( &meta[ "owner" ] )? , number ) , WrappedFor::Account( number ) )
	};
	let Some( given ) = lent.get( &whose ) else { return Ok( None ) };
	let raw = |value: &Value| value.as_str().and_then( |text| URL_SAFE_NO_PAD.decode( text ).ok() );
	if let Some( key ) = raw( &given[ "docs" ][ doc.to_string() ] ) {
		return Ok( DocKey::read( key ) );
	}
	let key = raw( &given[ "collections" ][ collection.to_string() ] ).and_then( CollectionKey::read );
	Ok( key.and_then( |key| unwrap_for_collection( &key , collection , doc , wrapped_for , wrapped ).ok() ) )
}

/// Prints the body of each doc and of each old copy whose key the host can open.
fn show_bodies( tx: &Tx , keys: &InstanceKeys , lent: &Lent ) -> Result<()> {
	for ( place , meta ) in tx.all::<Value>( DOC_META )? {
		let body = tx.body( &place )?.context( "a doc has no body" )?;
		show_body( keys , lent , &place , &meta , &body )?;
	}
	for ( place , kept ) in tx.all::<Value>( COPIES )? {
		let body = tx.old_body( &place )?.context( "an old copy has no body" )?;
		show_body( keys , lent , &place , &kept[ "meta" ] , &body )?;
	}
	Ok( () )
}

fn show_body(
	keys: &InstanceKeys ,
	lent: &Lent ,
	place: &[ u8 ] ,
	meta: &Value ,
	body: &[ u8 ] ,
) -> Result<()> {
	let doc = Uuid::from_slice( &place[ 16..32 ] )?;
	let wrapped = URL_SAFE_NO_PAD.decode( meta[ "key" ].as_str().context( "a doc has no key" )? )?;
	let revision = meta[ "revision" ].as_u64().context( "a doc has no revision" )?;
	let key = match unwrap_doc_key( &keys.doc_keys , doc , &wrapped ) {
		Ok( key ) => Some( key ) ,
		Err( _ ) if meta[ "sealed" ].is_object() => with_lent( lent , place , meta , &wrapped )? ,
		Err( _ ) => None ,
	};
	if let Some( key ) = key {
		let text = open_body( &key , doc , revision , body ).ok().context( "a body does not open" )?;
		writeln!( stdout() , "{}" , String::from_utf8( text )? )?;
	} else {
		writeln!( stdout() , "closed" )?;
	}
	Ok( () )
}
