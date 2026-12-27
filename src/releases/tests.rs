use std::collections::{ BTreeMap , HashSet };
use std::fs;
use std::sync::{ Arc , Mutex };
use std::thread;
use std::time::Duration;

use anyhow::{ Result , bail };
use tempfile::TempDir;

use super::{ Builder , Images , Settings };
use crate::config::tests::sandboxes;
use crate::config::{ Builds , PeopleLimits };
use crate::disk::Space;
use crate::encryption::{ HostKeys , Key , Uuid };
use crate::outside::Hosts;
use crate::people::{ self , People };
use crate::pieces::tests::import;
use crate::pieces::{ Piece , PieceKind , Pieces };
use crate::runner::{ Build , Built , Runner , Sandbox , Start , Usage };
use crate::sandboxes::Sandboxes;
use crate::store::Database;

const GB: u64 = 1_000_000_000;
const MB: u64 = 1_000_000;

type Step =
	Box<dyn FnOnce( &Build , &mut dyn FnMut( &[ u8 ] ) , &mut dyn FnMut() -> bool ) -> Built + Send>;

/// Each build takes the next of these steps.
#[ derive( Default ) ]
struct Pretend {
	steps: Mutex<Vec<Step>> ,
	/// Whether each build was a fresh one.
	seen: Mutex<Vec<bool>> ,
}

impl Runner for Pretend {
	fn start( &self , _: &Start ) -> Result<Box<dyn Sandbox>> {
		bail!( "it only builds" );
	}

	fn usage( &self ) -> Usage {
		Usage::default()
	}

	fn build(
		&self ,
		what: &Build ,
		log: &mut dyn FnMut( &[ u8 ] ) ,
		goes_on: &mut dyn FnMut() -> bool ,
	) -> Result<Built> {
		self.seen.lock().unwrap().push( what.is_fresh );
		let step = self.steps.lock().unwrap().remove( 0 );
		Ok( step( what , log , goes_on ) )
	}

	fn stop( &self ) {}
}

struct Setup {
	pretend: Arc<Pretend> ,
	builder: Builder ,
	pieces: Arc<Pieces> ,
	people: Arc<People> ,
	_folder: TempDir ,
}

impl Setup {
	fn new( time: Duration , disk: u64 ) -> Self {
		let folder = TempDir::new().unwrap();
		let repo = folder.path().join( "repo" );
		for ( file , text ) in [ ( "film/Dockerfile" , "FROM alpine" ) , ( "bare/main" , "#!/bin/sh\n" ) ] {
			let path = repo.join( "lambdas" ).join( file );
			fs::create_dir_all( path.parent().unwrap() ).unwrap();
			fs::write( &path , text ).unwrap();
			crate::pieces::tests::make_executable( &path );
		}
		let keys = HostKeys::new( Key::random() );
		let data_dir = folder.path().join( "data" );
		let database = Database::open_host( &data_dir , &keys ).unwrap();
		let pieces = import( &data_dir , &database , &[ ( "test" , &repo ) ] );
		let people_settings = people::Settings {
			address: "https://lambda.example.com".to_owned() ,
			data_dir: data_dir.clone() ,
			link_lasts: Duration::from_secs( 60 ) ,
			signing_in: Default::default() ,
			invite_lasts: std::time::Duration::from_secs( 7 * 24 * 60 * 60 ) ,
			links: Default::default() ,
			limits: Default::default() ,
			has_backups: false ,
			pack: None ,
		};
		let people = Arc::new( People::open( people_settings , database , keys ).unwrap() );
		let pretend = Arc::new( Pretend::default() );
		let runner: Arc<dyn Runner> = pretend.clone();
		let limits = PeopleLimits {
			memory: 4 * GB ,
			cpu: 4 ,
			running: 4 ,
			queue: 4 ,
			storage: GB ,
			requests: 600 ,
		};
		let settings =
			crate::config::Sandboxes { memory: 4 * GB , nested_memory: 0 , ..sandboxes() };
		let shared = Arc::clone( &runner );
		let sandboxes =
			Sandboxes::open( settings , limits , shared , Arc::clone( &people ) , &[] ).unwrap();
		let mut hosts = Hosts::default();
		hosts.add( "example.com" ).unwrap();
		let builds = Builds {
			hosts ,
			time ,
			download: 1000 ,
			disk: 200 * MB ,
			every: Duration::from_secs( 1 ) ,
		};
		let space = Space::new( &data_dir , disk , Arc::clone( &runner ) );
		let builder = Builder::new( Settings { builds , data_dir , space } , runner , sandboxes );
		Self { pretend , builder , pieces , people , _folder: folder }
	}

	fn usual() -> Self {
		Self::new( Duration::from_secs( 60 ) , 4 * GB )
	}

	fn next(
		&self ,
		step: impl FnOnce( &Build , &mut dyn FnMut( &[ u8 ] ) , &mut dyn FnMut() -> bool ) -> Built
		+ Send
		+ 'static ,
	) {
		self.pretend.steps.lock().unwrap().push( Box::new( step ) );
	}

	fn lambda( &self , name: &str ) -> Arc<Piece> {
		self.pieces.find( name , PieceKind::Lambda ).unwrap()
	}

	/// Builds, and gives the problem with what was said.
	fn build( &self ) -> ( Option<String> , String ) {
		let report = self.builder.build( &self.lambda( "test/lambdas/film" ) , false );
		( report.problem , report.log )
	}

	fn seen( &self ) -> Vec<bool> {
		std::mem::take( &mut *self.pretend.seen.lock().unwrap() )
	}
}

#[ test ]
fn what_comes_out_of_a_build() {
	let setup = Setup::usual();
	setup.next( |what , log , goes_on| {
		assert_eq!( ( what.repo , what.memory , what.disk ) , ( "test" , GB , 200 * MB ) );
		log( b"one\x1b[31m\ntwo\r\n" );
		assert!( goes_on() );
		Built::Done( BTreeMap::new() )
	} );
	// Nothing in it can control a terminal.
	assert_eq!( setup.build() , ( None , "one[31m\ntwo\n".to_owned() ) );
	setup.next( |_ , log , _| {
		( 0..3000 ).for_each( |_| log( &[ b'a'; 1000 ] ) );
		log( b"the end" );
		Built::Failed( "it broke".to_owned() )
	} );
	let ( problem , log ) = setup.build();
	assert_eq!( problem.as_deref() , Some( "it broke" ) );
	assert!( log.starts_with( "(the start is left out)\na" ) && log.ends_with( "athe end" ) );
	assert!( log.len() < 1_000_100 , "{}" , log.len() );
	let bare = setup.builder.build( &setup.lambda( "test/lambdas/bare" ) , false );
	assert!( bare.problem.unwrap().contains( "no Dockerfile" ) );
	assert_eq!( setup.seen() , [ false , false ] );
}

#[ test ]
fn a_bad_cache_is_left_out_once() {
	let setup = Setup::usual();
	setup.next( |_ , log , _| {
		log( b"with the old one" );
		Built::BadCache
	} );
	setup.next( |_ , log , _| {
		log( b"with none" );
		Built::Done( BTreeMap::new() )
	} );
	assert_eq!( setup.build() , ( None , "with none".to_owned() ) );
	assert_eq!( setup.seen() , [ false , true ] );
	setup.next( |_ , _ , _| Built::BadCache );
	setup.next( |_ , _ , _| Built::BadCache );
	assert_eq!( setup.build().0.as_deref() , Some( "it was ended" ) );
}

#[ test ]
fn a_build_that_takes_too_long() {
	let setup = Setup::new( Duration::from_millis( 50 ) , 4 * GB );
	setup.next( |_ , _ , goes_on| {
		while goes_on() {
			thread::sleep( Duration::from_millis( 5 ) );
		}
		Built::Stopped
	} );
	let problem = setup.build().0.unwrap();
	assert!( problem.contains( "longer than" ) && problem.contains( "builds.time" ) , "{problem}" );
}

#[ test ]
fn there_has_to_be_room_on_the_disk() {
	// Without the last part, which is for docs, it is less than a build can take.
	let setup = Setup::new( Duration::from_secs( 60 ) , 200 * MB );
	let problem = setup.build().0.unwrap();
	assert!( problem.contains( "no room" ) , "{problem}" );
	assert!( setup.seen().is_empty() );
}

#[ test ]
fn only_one_at_a_time() {
	let setup = Setup::usual();
	let ( started , wait ) = std::sync::mpsc::channel();
	let ( go , ends ) = std::sync::mpsc::channel::<()>();
	setup.next( move |_ , _ , _| {
		started.send( () ).unwrap();
		ends.recv().unwrap();
		Built::Done( BTreeMap::new() )
	} );
	thread::scope( |scope| {
		let first = scope.spawn( || setup.build().0 );
		wait.recv().unwrap();
		assert!( setup.build().0.unwrap().contains( "another build" ) );
		go.send( () ).unwrap();
		assert_eq!( first.join().unwrap() , None );
	} );
}

#[ test ]
fn images_are_known_after_a_restart() {
	let setup = Setup::usual();
	let [ old , live , later ] = [ 1 , 2 , 3 ].map( |number| Uuid( [ number; 16 ] ) );
	let open = |versions: &[ Uuid ]| {
		let versions: HashSet<_> = versions.iter().copied().collect();
		Images::open( Arc::clone( &setup.people ) , &versions ).unwrap()
	};
	let env = BTreeMap::from( [ ( "PATH".to_owned() , "/bin".to_owned() ) ] );
	let images = open( &[] );
	for version in [ live , old , later ] {
		images.add( version , env.clone() ).unwrap();
		thread::sleep( Duration::from_millis( 2 ) );
	}
	assert_eq!( images.oldest_first() , [ live , old , later ] );
	// One in a repo counts as used.
	let images = open( &[ live ] );
	assert_eq!( images.oldest_first() , [ old , later , live ] );
	assert_eq!( images.find( live ) , Some( env ) );
	images.remove( old ).unwrap();
	assert_eq!( open( &[] ).oldest_first() , [ later , live ] );
	assert_eq!( images.find( old ) , None );
}
