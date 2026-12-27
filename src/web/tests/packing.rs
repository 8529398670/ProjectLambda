//! Packed apps: what is in a pack, and what a host does that has only this one.

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{ Value , json };
use tempfile::TempDir;

use super::exporting::with_app;
use crate::apps::Apps;
use crate::encryption::{ HostKeys , Key };
use crate::packed::{ Made , Pack , is_pack };
use crate::people::{ self , People };
use crate::pieces::{ PieceKind , Pieces };
use crate::store::Database;

/// The data folder of a host that came with a pack.
struct Place {
	folder: TempDir ,
	key: Key ,
}

impl Place {
	fn new( tar: &[ u8 ] ) -> Self {
		let folder = TempDir::new().unwrap();
		tar::Archive::new( tar ).unpack( folder.path().join( "pack" ) ).unwrap();
		fs::write( folder.path().join( "config.yaml" ) , "secrets: {bank: {value: abcdef}}\n" )
			.unwrap();
		Self { folder , key: Key::random() }
	}

	fn path( &self , name: &str ) -> std::path::PathBuf {
		self.folder.path().join( name )
	}

	/// Writes something else in one of the files of the pack.
	fn change( &self , name: &str , change: impl FnOnce( &mut String ) ) {
		let path = self.path( "pack" ).join( name );
		let mut text = fs::read_to_string( &path ).unwrap();
		change( &mut text );
		fs::write( path , text ).unwrap();
	}

	/// Does what the start of the host does.
	fn start( &self ) -> anyhow::Result<( Arc<Pack> , Arc<People> , Apps )> {
		let data = self.path( "data" );
		let keys = HostKeys::new( self.key.clone() );
		let database = Database::open_host( &data , &keys )?;
		let pieces = Arc::new( Pieces::open( &data , &database )? );
		let pack = Arc::new( Pack::open( &self.path( "pack" ) , &self.path( "config.yaml" ) )? );
		pack.install( &pieces , &database )?;
		let settings = people::Settings {
			address: "http://localhost".to_owned() ,
			data_dir: data.clone() ,
			link_lasts: Duration::from_secs( 60 ) ,
			signing_in: Default::default() ,
			invite_lasts: std::time::Duration::from_secs( 7 * 24 * 60 * 60 ) ,
			links: Default::default() ,
			limits: Default::default() ,
			has_backups: false ,
			pack: Some( Arc::clone( &pack ) ) ,
		};
		let people = Arc::new( People::open( settings , database , keys )? );
		pack.add_collections( &people )?;
		let apps = Apps::open( &data , Arc::clone( &people ) , pieces )?;
		pack.add_app( &people , &apps )?;
		Ok( ( pack , people , apps ) )
	}
}

fn pack() -> ( Vec<u8> , crate::encryption::Uuid ) {
	let host = with_app();
	let of = host.engine.host();
	let made = Made::gather( &of.people , &of.apps , &*of.runner , "test" ).unwrap();
	let ( size , mut tar ) = ( made.size() , Vec::new() );
	made.write( &mut tar ).unwrap();
	assert_eq!( tar.len() as u64 , size );
	let missing = Made::gather( &of.people , &of.apps , &*of.runner , "none" );
	assert!( missing.is_err_and( |error| error.to_string() == "there is no app none" ) );
	( tar , of.apps.contents( "test" , None ).unwrap().unwrap().id )
}

#[ test ]
fn a_pack_has_the_code_and_no_docs() {
	let ( tar , id ) = pack();
	let place = Place::new( &tar );
	assert!( is_pack( &place.path( "pack" ) ) );
	// The words of its docs, which are open on that host.
	for hidden in [ &b"readablereadable"[ .. ] , b"instances:" ] {
		assert!( !tar.windows( hidden.len() ).any( |part| part == hidden ) );
	}
	let ( pack , people , apps ) = place.start().unwrap();
	// There is nobody yet who could have it.
	assert!( apps.shown().unwrap().is_empty() );
	let instance = people.add_test_instance();
	pack.add_app( &people , &apps ).unwrap();
	let app = apps.contents( "test" , None ).unwrap().unwrap();
	assert_eq!( ( app.id , pack.slug() ) , ( id , "test" ) );
	assert!( app.collections.iter().all( |name| instance.collections.find( name ).is_some() ) );
	let about: Value =
		serde_json::from_slice( &fs::read( place.path( "pack/pack.json" ) ).unwrap() ).unwrap();
	let ids: BTreeSet<_> = about[ "collections" ]
		.as_array()
		.unwrap()
		.iter()
		.map( |one| one[ "id" ].as_str().unwrap() )
		.collect();
	assert_eq!( ids.len() , app.collections.len() );
	for one in instance.collections.all() {
		assert!( ids.contains( &*one.id.to_string() ) , "{} has another ID" , one.name );
	}
	let live = apps.pieces().all();
	assert_eq!( live.len() , about[ "pieces" ].as_array().unwrap().len() );
	assert!( live.iter().any( |piece| piece.kind == PieceKind::Lambda ) );
}

#[ test ]
fn a_newer_pack_takes_the_place_of_the_one_before() {
	let ( tar , id ) = pack();
	let place = Place::new( &tar );
	let start = |place: &Place| {
		let ( _ , people , apps ) = place.start().unwrap();
		let shown = apps.shown().unwrap().pop();
		let live = apps.pieces().all().len();
		drop( ( people , apps ) );
		( shown , live )
	};
	{
		let ( pack , people , apps ) = place.start().unwrap();
		let instance = people.add_test_instance();
		assert!( instance.secrets.has( "bank" ) , "the secrets are in the settings of the host" );
		pack.add_app( &people , &apps ).unwrap();
	}
	let ( before , count ) = start( &place );
	let before = before.unwrap();
	assert!( !before.has_before , "it was saved again without a change" );

	place.change( "app.yaml" , |text| *text = text.replace( "name: Test" , "name: Newer" ) );
	let ( after , _ ) = start( &place );
	let after = after.unwrap();
	assert_eq!( ( after.id , &*after.name , after.problem ) , ( id , "Newer" , None ) );

	// A page that the newer one does not have is not there any more.
	place.change( "app.yaml" , |text| {
		*text = text.replace( "  /reports: test/pages/reports\n" , "" );
	} );
	place.change( "pack.json" , |text| {
		let mut about: Value = serde_json::from_str( text ).unwrap();
		let pieces = about[ "pieces" ].as_array_mut().unwrap();
		pieces.retain( |one| one[ "path" ] != "pages/reports" );
		*text = about.to_string();
	} );
	let ( last , left ) = start( &place );
	assert_eq!( ( last.unwrap().problem , left ) , ( None , count - 1 ) );
}

#[ test ]
fn a_wrong_pack_stops_the_start() {
	let ( tar , _ ) = pack();
	let place = Place::new( &tar );
	let problem = |place: &Place| match place.start() {
		Ok( _ ) => panic!( "it started" ) ,
		Err( error ) => format!( "{error:#}" ) ,
	};
	{
		let ( pack , people , apps ) = place.start().unwrap();
		people.add_test_instance();
		pack.add_app( &people , &apps ).unwrap();
	}
	let versions = place.path( "pack/versions" );
	let one = fs::read_dir( &versions ).unwrap().next().unwrap().unwrap().path();
	let good = fs::read( &one ).unwrap();
	fs::write( &one , [ &good[ .. ] , b"more" ].concat() ).unwrap();
	assert!( problem( &place ).ends_with( "it is damaged" ) );
	fs::write( &one , good ).unwrap();
	place.change( "pack.json" , |text| {
		let mut about: Value = serde_json::from_str( text ).unwrap();
		about[ "app" ][ "id" ] = json!( "00000000-0000-4000-8000-000000000000" );
		*text = about.to_string();
	} );
	assert!( problem( &place ).starts_with( "the data folder belongs to another app" ) );
	assert!( !is_pack( Path::new( "/" ) ) );
}
