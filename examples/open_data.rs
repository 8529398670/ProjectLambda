//! Prints everything that the host's secret key opens. tests/disk.js looks in it for what
//! the host must not know.
//!
//! It reads the settings of the folder it runs in, and the host must not be running.

use std::io::{ Write as _ , stdout };

use anyhow::{ Context as _ , Result };
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use projectlambda::config;
use projectlambda::encryption::{ HostKeys , InstanceKeys , Uuid , open_body , unwrap_doc_key };
use projectlambda::store::{
	COPIES , COPY_BODY , DOC_BODY , DOC_META , Database , HOST_BUCKETS , INSTANCE_BUCKETS , INSTANCES ,
	LINES , LOG_SIZES , Tx ,
};
use serde_json::Value;

fn main() -> Result<()> {
	let ( settings , _ ) = config::load()?;
	let ( secret , _ ) = config::load_secret( &settings )?;
	let keys = HostKeys::new( secret );
	Database::open_logs( &settings.data_dir , &keys )?.view( |tx| {
		show( tx.all( LINES )? )?;
		show( tx.all( LOG_SIZES )? )
	} )?;
	let host = Database::open_host( &settings.data_dir , &keys )?;
	let places = host.view( |tx| {
		for bucket in HOST_BUCKETS {
			show( tx.all( bucket )? )?;
		}
		tx.all::<Value>( INSTANCES )
	} )?;
	for ( place , _ ) in places {
		let id = Uuid::from_slice( &place )?;
		let keys = keys.instance( id );
		Database::open_instance( &settings.data_dir , id , &keys )?.view( |tx| {
			for bucket in
				INSTANCE_BUCKETS.into_iter().filter( |one| ![ DOC_BODY , COPY_BODY ].contains( one ) )
			{
				show( tx.all( bucket )? )?;
			}
			show_bodies( tx , &keys )
		} )?;
	}
	Ok( () )
}

fn show( records: Vec<( Vec<u8> , Value )> ) -> Result<()> {
	for ( _ , record ) in records {
		writeln!( stdout() , "{record}" )?;
	}
	Ok( () )
}

/// Prints the body of each doc and of each old copy whose key the host can open.
fn show_bodies( tx: &Tx , keys: &InstanceKeys ) -> Result<()> {
	for ( place , meta ) in tx.all::<Value>( DOC_META )? {
		let body = tx.body( &place )?.context( "a doc has no body" )?;
		show_body( keys , &place , &meta , &body )?;
	}
	for ( place , kept ) in tx.all::<Value>( COPIES )? {
		let body = tx.old_body( &place )?.context( "an old copy has no body" )?;
		show_body( keys , &place , &kept[ "meta" ] , &body )?;
	}
	Ok( () )
}

fn show_body( keys: &InstanceKeys , place: &[ u8 ] , meta: &Value , body: &[ u8 ] ) -> Result<()> {
	let doc = Uuid::from_slice( &place[ 16..32 ] )?;
	let wrapped = URL_SAFE_NO_PAD.decode( meta[ "key" ].as_str().context( "a doc has no key" )? )?;
	let revision = meta[ "revision" ].as_u64().context( "a doc has no revision" )?;
	if let Ok( key ) = unwrap_doc_key( &keys.doc_keys , doc , &wrapped ) {
		let text = open_body( &key , doc , revision , body ).ok().context( "a body does not open" )?;
		writeln!( stdout() , "{}" , String::from_utf8( text )? )?;
	} else {
		writeln!( stdout() , "closed" )?;
	}
	Ok( () )
}
