//! Backups of a whole host, with a folder in memory in place of the real one.

use std::collections::{ BTreeMap , HashMap , HashSet };
use std::fs;
use std::io::Read as _;
use std::sync::atomic::{ AtomicBool , AtomicU64 , Ordering };
use std::time::{ Duration , Instant };

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use jiff::tz::TimeZone;
use jiff::{ SignedDuration , Timestamp };
use serde_json::{ Value , json };

use super::releases::{ Releasing , Repo };
use super::{ Host , Setup };
use crate::backup::keys::Saved;
use crate::backup::moment::{ LIST , List };
use crate::backup::{ Backups , Needs , Next , What , file_name };
use crate::encryption::{
	BoxKey , FileOpener , PART_GROWS , PART_SIZE , START_SIZE , SealedKind , SentSum , Sum , Uuid ,
};
use crate::store::{
	DOC_BODY , DOC_META , FILES , GONE_EARLY , LIST_HEADS , LIST_KEYS , LISTS , LISTS_OF , RETRY_KEYS ,
};

/// A list that tests put docs under.
pub( super ) const L: Uuid = Uuid( [ 77; 16 ] );

const LAMBDA: ( &str , &str ) = ( "Authorization" , "Bearer lambda-key" );

/// Something that goes wrong on the way.
#[ derive( Clone , Copy , Debug , PartialEq , Eq ) ]
enum Trouble {
	/// The sender ends before it starts to send.
	EndsBefore ,
	/// It ends in the middle, and a part is there.
	EndsWithin ,
	/// It ends once all was sent, before it could say so.
	EndsAfter ,
	/// There is no room for all of it.
	Full ,
	/// What is there is not what was sent.
	Wrong ,
	/// It is not there although it was sent.
	Lost ,
}

/// Where the backups go, and what docker/backup.sh does.
#[ derive( Default ) ]
pub( super ) struct Place {
	pub files: BTreeMap<String , Vec<u8>> ,
	/// How many things were done.
	steps: usize ,
	/// What goes wrong at which of them.
	trouble: Option<( usize , Trouble )> ,
	/// The names in the order in which they came.
	pub sent: Vec<String> ,
}

fn md5( bytes: &[ u8 ] ) -> String {
	let mut sum = SentSum::default();
	sum.add( bytes );
	sum.end().1
}

pub( super ) fn said( path: &str , bytes: &[ u8 ] ) -> Value {
	json!( { "Path": path , "Size": bytes.len() , "IsDir": false , "Hashes": { "md5": md5( bytes ) } } )
}

impl Place {
	/// The next file arrives, and the host does not hear of it.
	pub fn end_after_next( &mut self ) {
		self.trouble = Some( ( self.steps , Trouble::EndsAfter ) );
	}

	fn stat( &self , name: &str ) -> String {
		self.files.get( name ).map( |bytes| said( name , bytes ).to_string() ).unwrap_or_default()
	}

	/// Goes on until there is nothing to do, or something went wrong.
	pub fn run( &mut self , backups: &Backups ) -> Result<() , String> {
		loop {
			let next = backups.next().unwrap();
			let trouble = self.trouble.filter( |( at , _ )| *at == self.steps ).map( |( _ , what )| what );
			self.steps += 1;
			assert!( self.steps < 100_000 , "it never ends: {next:?}" );
			match next {
				Next::Nothing => return Ok( () ) ,
				Next::List => {
					let all: Vec<_> =
						self.files.iter().map( |( name , bytes )| said( name , bytes ) ).collect();
					backups.listed( &Value::from( all ).to_string() ).unwrap();
				}
				Next::Delete( name ) => {
					if trouble == Some( Trouble::EndsBefore ) {
						return Err( "ended".to_owned() );
					}
					self.files.remove( &name );
					if trouble.is_some() {
						return Err( "ended".to_owned() );
					}
					backups.done( &name , "" ).unwrap()?;
				}
				Next::Send( name , size ) => self.send( backups , &name , size , trouble )? ,
			}
		}
	}

	fn send(
		&mut self ,
		backups: &Backups ,
		name: &str ,
		size: u64 ,
		trouble: Option<Trouble> ,
	) -> Result<() , String> {
		if trouble == Some( Trouble::EndsBefore ) {
			return Err( "ended".to_owned() );
		}
		let mut bytes = Vec::new();
		backups.read( name ).unwrap().send( &mut bytes ).unwrap();
		assert_eq!( bytes.len() as u64 , size , "{name}" );
		let half = bytes[ ..bytes.len() / 2 ].to_vec();
		match trouble {
			Some( Trouble::EndsWithin ) => {
				self.files.insert( name.to_owned() , half );
				return Err( "ended".to_owned() );
			}
			Some( Trouble::Full ) => {
				self.files.insert( name.to_owned() , half );
				backups.failed( "no room" );
				return Err( "no room".to_owned() );
			}
			Some( Trouble::Wrong ) => bytes[ 0 ] ^= 1 ,
			_ => {}
		}
		self.files.insert( name.to_owned() , bytes );
		match trouble {
			Some( Trouble::EndsAfter ) => return Err( "ended".to_owned() ) ,
			Some( Trouble::Lost ) => drop( self.files.remove( name ) ) ,
			_ => {}
		}
		self.sent.push( name.to_owned() );
		backups.done( name , &self.stat( name ) ).unwrap()
	}

	pub fn nights( &self ) -> Vec<String> {
		self.files.keys().filter( |name| name.starts_with( "nightly/" ) ).cloned().collect()
	}

	/// Opens one backup as only the owner can, and checks everything that it lists.
	pub fn open( &self , name: &str , key: &BoxKey ) -> Opened {
		let opened = Opened::read( &open( &self.files[ name ] , key , SealedKind::Nightly ) );
		self.check( name , &opened.list , key );
		opened
	}

	fn check( &self , name: &str , list: &List , key: &BoxKey ) {
		for ( other , sent ) in &list.files {
			let bytes = self.files.get( other ).unwrap_or_else( || panic!( "{name} needs {other}" ) );
			assert_eq!(
				( bytes.len() as u64 , md5( bytes ) ) ,
				( sent.size , sent.md5.clone() ) ,
				"{other}"
			);
			let content = match &sent.what {
				What::File { .. } => bytes.clone() ,
				What::Version( _ ) => open( bytes , key , SealedKind::Version ) ,
				What::Repo { .. } => open( bytes , key , SealedKind::Repo ) ,
				other => panic!( "{other:?}" ) ,
			};
			let mut sum = Sum::default();
			sum.add( &content );
			assert_eq!( sum.end().1 , sent.hash , "{other}" );
		}
	}
}

fn open( sealed: &[ u8 ] , key: &BoxKey , kind: SealedKind ) -> Vec<u8> {
	let ( start , rest ) = sealed.split_at( START_SIZE );
	let mut opener = FileOpener::new( key , kind , start ).unwrap();
	let parts: Vec<_> = rest.chunks( PART_SIZE + PART_GROWS ).collect();
	let last = parts.len() - 1;
	let parts = parts.iter().enumerate();
	parts.flat_map( |( at , part )| opener.open( part , at == last ).unwrap() ).collect()
}

/// A bucket and a place in it.
type At = ( String , Vec<u8> );

/// What is in the file of a night.
pub( super ) struct Opened {
	list: List ,
	texts: HashMap<String , String> ,
	/// The places of the records of each database, by the bucket.
	records: HashMap<String , HashSet<At>> ,
}

impl Opened {
	fn read( tar: &[ u8 ] ) -> Self {
		let ( mut list , mut texts , mut records ) = ( None , HashMap::new() , HashMap::new() );
		for entry in tar::Archive::new( tar ).entries().unwrap() {
			let mut entry = entry.unwrap();
			let name = entry.path().unwrap().to_str().unwrap().to_owned();
			let mut content = Vec::new();
			entry.read_to_end( &mut content ).unwrap();
			if name == LIST {
				list = Some( serde_json::from_slice::<List>( &content ).unwrap() );
			} else if name.ends_with( ".db" ) {
				records.insert( name , places( &content ) );
			} else {
				texts.insert( name , String::from_utf8( content ).unwrap() );
			}
		}
		let list = list.unwrap();
		for ( name , counts ) in &list.records {
			assert_eq!( counts.values().sum::<u64>() , records[ name ].len() as u64 , "{name}" );
		}
		Self { list , texts , records }
	}

	pub fn of( &self , instance: Uuid ) -> &HashSet<At> {
		&self.records[ &format!( "instances/{instance}/instance.db" ) ]
	}
}

fn places( mut records: &[ u8 ] ) -> HashSet<At> {
	let mut found = HashSet::new();
	while !records.is_empty() {
		let ( sizes , rest ) = records.split_at( 24 );
		let size =
			|at: usize| u64::from_be_bytes( sizes[ at * 8.. ][ ..8 ].try_into().unwrap() ) as usize;
		let ( bucket , rest ) = rest.split_at( size( 0 ) );
		let ( place , rest ) = rest.split_at( size( 1 ) );
		found.insert( ( String::from_utf8( bucket.to_vec() ).unwrap() , place.to_vec() ) );
		records = &rest[ size( 2 ).. ];
	}
	found
}

pub( super ) fn save_keys( host: &Host ) -> Saved {
	let saved = Saved::new( host.key.clone() );
	host.backups.new_keys( saved.public() ).unwrap();
	assert!( !host.backups.confirm( "WRONG" ).unwrap() );
	let typed = format!( " {} " , saved.code().to_lowercase() );
	assert!( host.backups.confirm( &typed ).unwrap() );
	saved
}

/// A host with a doc that has files, and keys that the owner saved.
pub( super ) fn started() -> ( Host , Saved ) {
	let host =
		Host::start_with( Setup::Pretended , |settings| settings.backups.to = "drive".to_owned() );
	host.people.add_test_member( Uuid( [ 1; 16 ] ) , host.instance );
	ask(
		&host ,
		"docs.create" ,
		&json!( { "collection": "cards" , "id": "a" , "data": { "words": "readable" } } ) ,
	);
	assert_eq!( host.backups.next().unwrap() , Next::Nothing );
	assert_eq!( host.backups.needs().unwrap() , Needs::Keys );
	let saved = save_keys( &host );
	( host , saved )
}

pub( super ) fn ask( host: &Host , verb: &str , input: &Value ) -> Value {
	let body = json!( { "verb": verb , "input": input } ).to_string();
	let headers = [ ( "Content-Type" , "application/json" ) , LAMBDA ];
	let mut answer =
		host.send_as_lambda( "POST" , "/_host/api" , &headers , body.as_bytes() ).envelope();
	assert_eq!( answer[ "error" ] , Value::Null , "{verb} {input}" );
	answer[ "result" ].take()
}

pub( super ) fn attach( host: &Host , name: &str , bytes: &[ u8 ] ) -> String {
	let about =
		json!( { "collection": "cards" , "doc": "a" , "name": name , "type": "text/plain" } );
	let about = URL_SAFE_NO_PAD.encode( about.to_string() );
	let answer =
		host.send_as_lambda( "POST" , "/_host/file" , &[ LAMBDA , ( "Host-File" , &about ) ] , bytes );
	answer.envelope()[ "result" ][ "id" ].as_str().unwrap().to_owned()
}

pub( super ) fn later( host: &Host , hours: i64 ) {
	*host.backups.later.lock().unwrap() += SignedDuration::from_hours( hours );
}

/// Goes on to noon, so that an hour more is the same day whenever the tests run.
fn at_noon( host: &Host ) {
	let hour = Timestamp::now().to_zoned_datetime( TimeZone::system() ).hour();
	later( host , ( 36 - i64::from( hour ) ) % 24 );
}

#[ test ]
fn a_backup_has_everything_and_shows_nothing() {
	let ( host , saved ) = started();
	at_noon( &host );
	let file = attach( &host , "readable.txt" , &b"readable".repeat( 1000 ) );
	let throwaway = "name: scratch\ndelete_after: 1d\nthrowaway: true\n";
	let instance = host.people.instance( host.instance ).unwrap();
	let made = instance.collections.add( throwaway , &instance.database );
	let scratch = instance.collections.all().into_iter().find( |one| one.name == "scratch" );
	let scratch = scratch.unwrap_or_else( || panic!( "it was not made: {}" , made.is_ok() ) ).id;
	let in_scratch = [ scratch.as_bytes() , &[ 7; 16 ][ .. ] ].concat();
	instance.database.update( |tx| tx.put( DOC_BODY , &in_scratch , &"gone" ) ).unwrap();
	let mut place = Place::default();
	place.run( &host.backups ).unwrap();

	let [ night ] = &place.nights()[ .. ] else { panic!( "{:?}" , place.sent ) };
	// It comes after everything that it lists.
	assert_eq!( place.sent.iter().rev().find( |name| !name.starts_with( "access/" ) ) , Some( night ) );
	let opened = place.open( night , &saved.opener() );
	assert!( opened.list.files.contains_key( &file_name( host.instance , file.parse().unwrap() ) ) );
	assert!( opened.texts[ "config/config.yaml" ].contains( "address" ) );
	let settings = opened.texts.keys().filter( |name| name.contains( "/collections/" ) ).count();
	assert_eq!( settings , 3 );
	let own = opened.of( host.instance );
	let counted = instance.database.view( |tx| {
		Ok( [ DOC_BODY , FILES ].map( |bucket| tx.places( bucket , &[] , None , 100 ).unwrap() ) )
	});
	for ( bucket , places ) in [ DOC_BODY , FILES ].into_iter().zip( counted.unwrap() ) {
		for place in places.into_iter().filter( |place| *place != in_scratch ) {
			assert!( own.contains( &( bucket.name().to_owned() , place ) ) );
		}
	}
	assert!( !own.contains( &( DOC_BODY.name().to_owned() , in_scratch ) ) );
	assert!( own.iter().all( |( bucket , _ )| bucket != RETRY_KEYS.name() ) );
	assert_eq!( host.backups.needs().unwrap() , Needs::Nothing );

	// Nobody else gets anything out of the folder, not even its host.
	let secret = saved.secret.to_hex();
	let raw: Vec<_> =
		( 0..32 ).map( |at| u8::from_str_radix( &secret[ at * 2.. ][ ..2 ] , 16 ).unwrap() ).collect();
	let words =
		[ &b"readable"[ .. ] , b"cards" , b"scratch" , b"lambda.example" , secret.as_bytes() , &raw ];
	for ( name , bytes ) in &place.files {
		for word in words {
			assert!( !bytes.windows( word.len() ).any( |part| part == word ) , "{name}" );
		}
	}
	let start = &place.files[ night ][ ..START_SIZE ];
	for wrong in [ &saved.secret , &saved.report ] {
		assert!( FileOpener::new( &BoxKey::saved( wrong ) , SealedKind::Nightly , start ).is_err() );
	}

	// The same things are not sent again, and only what is new comes with the next one.
	let before = place.sent.len();
	place.run( &host.backups ).unwrap();
	assert_eq!( place.sent.len() , before );
	let second = attach( &host , "b" , b"more" );
	place.run( &host.backups ).unwrap();
	assert_eq!( place.sent[ before.. ] , [ file_name( host.instance , second.parse().unwrap() ) ] );
	later( &host , 24 );
	place.run( &host.backups ).unwrap();
	assert_eq!( ( place.nights().len() , place.sent.len() ) , ( 2 , before + 2 ) );

	// The owner can want one at any time.
	host.backups.want().unwrap().unwrap();
	later( &host , 1 );
	place.run( &host.backups ).unwrap();
	assert_eq!( place.nights().len() , 2 , "two of one day are one" );
	let shown: Value = serde_json::from_str( &host.backups.show().unwrap().to_string() ).unwrap();
	assert_eq!( shown[ "items" ].as_array().unwrap().len() , 2 );
	assert_eq!( ( &shown[ "waiting" ] , &shown[ "problem" ] ) , ( &json!( 0 ) , &Value::Null ) );

	// It says when none comes any more.
	later( &host , 30 );
	host.backups.failed( "no\u{7} room" );
	assert_eq!( host.backups.needs().unwrap() , Needs::Late( Some( "no room".to_owned() ) ) );
}

#[ test ]
fn every_break_is_put_right_by_the_next_run() {
	let ( host , saved ) = started();
	attach( &host , "a" , &[ 1; 5000 ] );
	attach( &host , "b" , &[ 2; 5000 ] );
	let mut place = Place::default();
	place.run( &host.backups ).unwrap();
	let steps = place.steps;
	assert!( steps > 4 );
	for trouble in [
		Trouble::EndsBefore ,
		Trouble::EndsWithin ,
		Trouble::EndsAfter ,
		Trouble::Full ,
		Trouble::Wrong ,
		Trouble::Lost ,
	] {
		let mut at = 0;
		loop {
			// Each time there is something new to send and something to delete.
			later( &host , 24 );
			let gone = attach( &host , "c" , &[ 3; 5000 ] );
			attach( &host , "d" , format!( "{trouble:?} {at}" ).as_bytes() );
			let gone = json!( { "file": gone } );
			ask( &host , "files.delete" , &gone );
			ask( &host , "files.purge" , &gone );
			( place.steps , place.trouble ) = ( 0 , Some( ( at , trouble ) ) );
			let broke = place.run( &host.backups ).is_err();
			let took = place.steps;
			place.trouble = None;
			place.run( &host.backups ).unwrap();
			for night in place.nights() {
				place.open( &night , &saved.opener() );
			}
			if !broke && at >= took {
				break;
			}
			at += 1;
		}
		assert!( at > 2 , "{trouble:?} was tried only {at} times" );
	}
	// Nothing is left over from what broke off.
	let known: HashSet<String> = {
		let database = host.people.database();
		let all = database.view( |tx| tx.all::<Value>( crate::store::BACKUP_FILES ) ).unwrap();
		all.into_iter().map( |( place , _ )| String::from_utf8( place ).unwrap() ).collect()
	};
	assert_eq!( known , place.files.keys().cloned().collect() );
}

#[ test ]
fn what_is_lost_comes_again() {
	let ( host , saved ) = started();
	let file = file_name( host.instance , attach( &host , "a" , &[ 1; 5000 ] ).parse().unwrap() );
	let mut place = Place::default();
	place.run( &host.backups ).unwrap();
	let night = place.nights().remove( 0 );
	// A file that is gone, and one that somebody changed. Files of others are left alone.
	let bytes = place.files.remove( &file ).unwrap();
	place.files.insert( "holiday.jpg".to_owned() , vec![ 1 ] );
	later( &host , 24 );
	place.run( &host.backups ).unwrap();
	assert_eq!( place.files[ &file ] , bytes );
	place.files.get_mut( &file ).unwrap()[ 9 ] ^= 1;
	later( &host , 24 );
	place.run( &host.backups ).unwrap();
	assert_eq!( place.files[ &file ] , bytes );
	assert!( place.files.contains_key( "holiday.jpg" ) );

	// A lost night is said, and another one is made at once if it was the last.
	let last = place.nights().pop().unwrap();
	place.files.remove( &last );
	place.files.remove( &night );
	later( &host , 24 );
	place.run( &host.backups ).unwrap();
	let shown: Value = serde_json::from_str( &host.backups.show().unwrap().to_string() ).unwrap();
	let there: Vec<_> =
		shown[ "items" ].as_array().unwrap().iter().map( |one| &one[ "is_there" ] ).collect();
	assert_eq!( there , [ true , false , true , false ] );
	// They were only out of reach for a while. After a restart it is all still known.
	let repo = std::path::Path::new( env!( "CARGO_MANIFEST_DIR" ) ).join( "tests/browser/repo" );
	let much_later = *host.backups.later.lock().unwrap();
	let host = host.restart( &repo );
	*host.backups.later.lock().unwrap() = much_later;
	let before = place.sent.len();
	place.run( &host.backups ).unwrap();
	assert_eq!( place.sent.len() , before );
	for night in place.nights() {
		place.open( &night , &saved.opener() );
	}
}

#[ test ]
fn pairs_are_whole_at_every_moment() {
	let ( host , saved ) = started();
	let other = host.people.add_test_instance();
	let own = host.people.instance( host.instance ).unwrap();
	let ( is_over , longest ) = ( AtomicBool::new( false ) , AtomicU64::new( 0 ) );
	let number = AtomicU64::new( 0 );
	let place_of = |kind: u8 , number: u64| [ &[ kind; 24 ][ .. ] , &number.to_be_bytes() ].concat();
	let body = "x".repeat( 2000 );
	let mut place = Place::default();
	std::thread::scope( |scope| {
		scope.spawn( || {
			while !is_over.load( Ordering::Acquire ) {
				let next = number.fetch_add( 1 , Ordering::AcqRel );
				let started = Instant::now();
				// Two in one transaction, and one in another instance after them.
				own.database
					.update( |tx| {
						tx.put( DOC_BODY , &place_of( 1 , next ) , &body )?;
						tx.put( DOC_BODY , &place_of( 2 , next ) , &body )
					})
					.unwrap();
				other.database
					.update( |tx| tx.put( DOC_BODY , &place_of( 3 , next ) , &body ) )
					.unwrap();
				longest.fetch_max( started.elapsed().as_micros() as u64 , Ordering::AcqRel );
				std::thread::sleep( Duration::from_millis( 1 ) );
			}
		});
		while number.load( Ordering::Acquire ) < 200 {
			std::thread::sleep( Duration::from_millis( 10 ) );
		}
		// Other tests run at the same time, so the calmest round of each kind counts.
		let ( mut without , mut with ) = ( u64::MAX , u64::MAX );
		for _ in 0..6 {
			longest.store( 0 , Ordering::Release );
			std::thread::sleep( Duration::from_millis( 200 ) );
			without = without.min( longest.swap( 0 , Ordering::AcqRel ) );
			later( &host , 24 );
			place.run( &host.backups ).unwrap();
			with = with.min( longest.load( Ordering::Acquire ) );
		}
		is_over.store( true , Ordering::Release );
		assert!( with < without + 100_000 , "{with} instead of {without} microseconds" );
	});
	let mut most = 0;
	for night in place.nights() {
		let opened = place.open( &night , &saved.opener() );
		let has = |records: &HashSet<At> , kind: u8 , number: u64| {
			records.contains( &( DOC_BODY.name().to_owned() , place_of( kind , number ) ) )
		};
		let ( here , there ) = ( opened.of( host.instance ) , opened.of( other.id ) );
		for number in 0..number.load( Ordering::Acquire ) {
			let [ first , second ] = [ 1 , 2 ].map( |kind| has( here , kind , number ) );
			assert_eq!( first , second , "{night} has half of {number}" );
			assert!( first || !has( there , 3 , number ) , "{night} has what came after {number}" );
			most = most.max( if first { number } else { 0 } );
		}
	}
	assert!( most > 100 , "only {most} were saved" );
}

#[ test ]
fn two_years_of_nights() {
	let ( host , saved ) = started();
	at_noon( &host );
	let instance = host.people.instance( host.instance ).unwrap();
	let mut place = Place::default();
	let ( mut lists , mut files ) = ( HashMap::new() , Vec::<String>::new() );
	let mut all: Vec<( String , Timestamp )> = Vec::new();
	for night in 0..730 {
		if night % 3 == 0 {
			files.push( attach( &host , "a" , format!( "night {night}" ).as_bytes() ) );
		}
		if files.len() > 5 {
			let gone: Uuid = files.remove( night % 5 ).parse().unwrap();
			instance.database.update( |tx| tx.delete( FILES , gone.as_bytes() ) ).unwrap();
			fs::remove_file(
				host.settings
					.data_dir
					.join( format!( "instances/{}/files/{gone}" , host.instance ) ) ,
			)
			.unwrap();
		}
		later( &host , 24 );
		place.run( &host.backups ).unwrap();
		let nights = place.nights();
		let newest = nights.last().unwrap().clone();
		assert!( !lists.contains_key( &newest ) , "there is none for night {night}" );
		let opened = place.open( &newest , &saved.opener() );
		all.push( ( newest.clone() , opened.list.at ) );
		lists.insert( newest , opened.list );
		// Every file of each one is there, and none that nobody needs.
		let mut needed: HashSet<&String> = HashSet::new();
		for night in &nights {
			needed.extend( lists[ night ].files.keys() );
		}
		let files: HashSet<_> =
			place.files.keys().filter( |name| name.starts_with( "files/" ) ).collect();
		let of_files: HashSet<_> =
			needed.iter().copied().filter( |name| name.starts_with( "files/" ) ).collect();
		assert!( of_files.is_subset( &files ) , "night {night}" );
		assert!( files.len() <= of_files.len() + 1 , "night {night}" );
		// The last seven are there, and one of each month and week that is not older than that.
		let is_there = |at: usize| nights.contains( &all[ at ].0 );
		assert!( ( all.len().saturating_sub( 7 )..all.len() ).all( is_there ) , "night {night}" );
		assert!( nights.len() <= 7 + 4 + 12 );
	}
	let zone = jiff::tz::TimeZone::system();
	let nights = place.nights();
	let months: HashSet<_> = nights
		.iter()
		.map( |name| lists[ name ].at.to_zoned_datetime( zone.clone() ).date().first_of_month() )
		.collect();
	assert_eq!( months.len() , 12 );
	for night in &nights {
		place.check( night , &lists[ night ] , &saved.opener() );
	}
	// In the first days of a month the last seven are in two months already.
	assert!( nights.len() >= 7 + 2 + 10 , "{}" , nights.len() );
}

#[ test ]
fn new_keys_seal_everything_again() {
	let ( host , old ) = started();
	attach( &host , "a" , b"one" );
	let mut place = Place::default();
	place.run( &host.backups ).unwrap();
	let first = place.nights().remove( 0 );
	let before = place.sent.len();
	let new = save_keys( &host );
	place.run( &host.backups ).unwrap();
	// Files are sealed with keys of their docs, so they stay.
	assert!( place.sent[ before.. ].iter().all( |name| !name.starts_with( "files/" ) ) );
	later( &host , 24 );
	place.run( &host.backups ).unwrap();
	let last = place.nights().pop().unwrap();
	place.open( &first , &old.opener() );
	place.open( &last , &new.opener() );
	let shown =
		|| serde_json::from_str::<Value>( &host.backups.show().unwrap().to_string() ).unwrap();
	assert_eq!( shown()[ "older_keys" ].as_array().unwrap().len() , 1 );
	assert!( shown()[ "older_keys" ][ 0 ][ "until" ].is_string() );
	// Once the last one with the old keys is gone, nothing needs these.
	for _ in 0..13 {
		for _ in 0..8 {
			later( &host , 24 );
			place.run( &host.backups ).unwrap();
		}
		later( &host , 23 * 24 );
	}
	assert!( !place.files.contains_key( &first ) );
	assert_eq!( shown()[ "older_keys" ] , json!( [] ) );
	for night in place.nights() {
		place.open( &night , &new.opener() );
	}
}

/// What the files about access say was deleted for good.
fn said_gone( place: &Place , saved: &Saved ) -> Vec<String> {
	let mut found = Vec::new();
	for bytes in
		place.files.iter().filter( |( name , _ )| name.starts_with( "access/" ) ).map( |( _ , bytes )| bytes )
	{
		let tar = open( bytes , &saved.opener() , SealedKind::Access );
		let mut entries = tar::Archive::new( &tar[ .. ] );
		let mut about = entries.entries().unwrap().next().unwrap().unwrap();
		let about: Value = serde_json::from_reader( &mut about ).unwrap();
		let gone = about[ "gone" ].as_array().unwrap();
		found.extend( gone.iter().map( |one| {
			format!( "{} {}" , one[ "kind" ].as_str().unwrap() , one[ "id" ].as_str().unwrap() )
		}));
	}
	found.sort();
	found
}

#[ test ]
fn what_is_deleted_for_good_stays_gone() {
	let ( host , saved ) = started();
	let mut place = Place::default();
	// There is no backup that has it, so nobody has to know.
	let file = json!( { "file": attach( &host , "a" , b"one" ) } );
	ask( &host , "files.delete" , &file );
	ask( &host , "files.purge" , &file );
	place.run( &host.backups ).unwrap();
	assert_eq!( said_gone( &place , &saved ) , [ ""; 0 ] );

	let file = attach( &host , "a" , b"one" );
	let doc =
		ask( &host , "docs.create" , &json!( { "collection": "cards" , "id": "b" , "data": {} } ) );
	let doc = doc[ "uuid" ].as_str().unwrap().to_owned();
	later( &host , 24 );
	place.run( &host.backups ).unwrap();
	ask( &host , "files.delete" , &json!( { "file": file } ) );
	ask( &host , "files.purge" , &json!( { "file": file } ) );
	ask( &host , "docs.delete" , &json!( { "collection": "cards" , "id": "b" } ) );
	ask( &host , "docs.purge" , &json!( { "collection": "cards" , "id": "b" } ) );
	place.run( &host.backups ).unwrap();
	let wanted = [ format!( "doc {doc}" ) , format!( "file {file}" ) ];
	assert_eq!( said_gone( &place , &saved ) , wanted );
	// It says so again if that got lost.
	place.files.retain( |name , _| !name.starts_with( "access/" ) );
	later( &host , 24 );
	place.run( &host.backups ).unwrap();
	place.run( &host.backups ).unwrap();
	assert_eq!( said_gone( &place , &saved ) , wanted );

	// Once every backup is younger, it is forgotten.
	for _ in 0..13 {
		for _ in 0..8 {
			later( &host , 24 );
			place.run( &host.backups ).unwrap();
		}
		later( &host , 23 * 24 );
	}
	assert_eq!( said_gone( &place , &saved ) , [ ""; 0 ] );
	let instance = host.people.instance( host.instance ).unwrap();
	let left = instance.database.view( |tx| tx.all::<Value>( GONE_EARLY ) ).unwrap();
	assert!( left.is_empty() , "{left:?}" );
}

#[ test ]
fn repos_are_kept_with_their_history() {
	let repo = Repo::new();
	repo.lambda( "a" , "one" );
	repo.commit();
	let all = Releasing::new( &repo );
	let host = &all.host;
	super::manage::finish_in( host );
	all.turn();
	let saved = save_keys( host );
	let mut place = Place::default();
	place.run( &host.backups ).unwrap();
	let bundles = |place: &Place| {
		place.files
			.iter()
			.filter( |( name , _ )| name.starts_with( "repos/" ) )
			.map( |( _ , bytes )| open( bytes , &saved.opener() , SealedKind::Repo ) )
			.collect::<Vec<_>>()
	};
	let before = bundles( &place );
	assert_eq!( before.len() , 1 );
	assert!( before[ 0 ].starts_with( b"# v" ) && !host.settings.data_dir.join( "sending" ).exists() );
	// Only a new commit makes another one.
	later( host , 24 );
	place.run( &host.backups ).unwrap();
	assert_eq!( bundles( &place ).len() , 1 );
	repo.lambda( "a" , "two" );
	repo.commit();
	all.turn();
	later( host , 24 );
	place.run( &host.backups ).unwrap();
	assert_eq!( bundles( &place ).len() , 2 );
	for night in place.nights() {
		let opened = place.open( &night , &saved.opener() );
		assert!( opened.list.files.values().any( |sent| matches!( sent.what , What::Version( _ ) ) ) );
	}
}

/// Saves a version of the list `L` as a browser would sign it, with nobody's key. The first member
/// manages it, and all of them have its secret. It gives its text.
pub( super ) fn put_list(
	host: &Host ,
	( number , before ): ( u64 , Option<&str> ) ,
	members: &[ Uuid ] ,
	is_hosts: bool ,
) -> String {
	let instance = host.people.instance( host.instance ).unwrap();
	let on = members.iter().enumerate().map( |( at , account )| {
		if at == 0 {
			json!( { "account": account.to_string() , "can": "change" , "manages": true } )
		} else {
			json!( { "account": account.to_string() , "can": "read" } )
		}
	});
	let text = json!( {
		"id": L.to_string() , "kind": "list" , "number": number ,
		"previous": before.map( crate::encryption::hash_text ) ,
		"secret": {
			"number": 1 , "check": URL_SAFE_NO_PAD.encode( [ 1; 32 ] ) , "box": URL_SAFE_NO_PAD.encode( [ 1; 1216 ] ) ,
		} ,
		"members": on.collect::<Vec<_>>() ,
	})
	.to_string();
	let signature = if is_hosts { "" } else { "AAAA" };
	let version = json!( { "text": text , "signature": signature , "by": members[ 0 ].to_string() , "key_number": 1 } );
	instance
		.database
		.update( |tx| {
			tx.put( LISTS , &[ &L.0[ .. ] , &number.to_be_bytes() ].concat() , &version )?;
			tx.replace( LIST_HEADS , &L.0 , &json!( { "number": number , "is_hosts": is_hosts } ) )?;
			tx.delete_all( LIST_KEYS , &L.0 )?;
			tx.delete_all( LISTS_OF , &[] )?;
			for account in members {
				let key = json!( { "secret": 1 , "number": 1 , "key": "AAAA" } );
				tx.put( LIST_KEYS , &[ L.0 , account.0 ].concat() , &key )?;
				let reaches = json!( { "at": 1 , "opens": true } );
				tx.put( LISTS_OF , &[ account.0 , L.0 ].concat() , &reaches )?;
			}
			Ok( () )
		})
		.unwrap();
	text
}

/// Puts the doc `a` under that list.
pub( super ) fn put_under( host: &Host ) {
	let instance = host.people.instance( host.instance ).unwrap();
	instance
		.database
		.update( |tx| {
			for ( place , mut meta ) in tx.all::<Value>( DOC_META )? {
				if meta[ "id" ] == "a" {
					meta[ "list" ] =
						json!( { "list": L.to_string() , "number": 1 , "secret": 1 } );
					tx.put( DOC_META , &place , &meta )?;
				}
			}
			Ok( () )
		})
		.unwrap();
}

/// Who gets to a list.
pub( super ) fn on_list( database: &crate::store::Database ) -> Vec<Uuid> {
	let places = database.view( |tx| tx.places( LISTS_OF , &[] , None , 100 ) ).unwrap();
	places.iter().map( |place| Uuid::from_slice( &place[ ..16 ] ).unwrap() ).collect()
}
