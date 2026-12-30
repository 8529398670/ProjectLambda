//! Backups while somebody uploads and deletes all the time, and what a restore brings back.

use serde_json::{ Value , json };
use tempfile::TempDir;

use super::backups::{ Place , ask , attach , later , said , started };
use super::standing::put_back;
use crate::backup::{ Next , file_name };
use crate::encryption::Uuid;
use crate::store::{ BACKUPS , FILES , GONE_EARLY };

fn drop_file( host: &super::Host , id: &str ) {
	let file = json!( { "file": id } );
	ask( host , "files.delete" , &file );
	ask( host , "files.purge" , &file );
}

/// Does one step of docker/backup.sh. It says what that was.
fn step( host: &super::Host , place: &mut Place ) -> Next {
	let next = host.backups.next().unwrap();
	match &next {
		Next::Nothing => {}
		Next::List => {
			let all: Vec<_> =
				place.files.iter().map( |( name , bytes )| said( name , bytes ) ).collect();
			host.backups.listed( &Value::from( all ).to_string() ).unwrap();
		}
		Next::Delete( name ) => {
			place.files.remove( name );
			host.backups.done( name , "" ).unwrap().unwrap();
		}
		Next::Send( name , _ ) => {
			let mut bytes = Vec::new();
			host.backups.read( name ).unwrap().send( &mut bytes ).unwrap();
			let about = said( name , &bytes ).to_string();
			place.files.insert( name.clone() , bytes );
			place.sent.push( name.clone() );
			host.backups.done( name , &about ).unwrap().unwrap();
		}
	}
	next
}

/// Somebody has a few small files at any time, and each is only there for as long as two steps take.
#[ test ]
fn files_that_come_and_go_keep_no_backup_away() {
	let ( host , _saved ) = started();
	let mut place = Place::default();
	place.run( &host.backups ).unwrap();
	assert_eq!( place.nights().len() , 1 );
	later( &host , 24 );
	let mut files = std::collections::VecDeque::new();
	let mut steps = 0;
	while place.nights().len() < 2 && steps < 400 {
		for _ in 0..2 {
			files.push_back( attach( &host , "x" , format!( "{steps}" ).as_bytes() ) );
		}
		while files.len() > 4 {
			drop_file( &host , &files.pop_front().unwrap() );
		}
		step( &host , &mut place );
		steps += 1;
	}
	assert_eq!( place.nights().len() , 2 , "no backup after {steps} steps" );
}

/// The same person stops: the control for the test above.
#[ test ]
fn without_them_it_comes() {
	let ( host , _saved ) = started();
	let mut place = Place::default();
	place.run( &host.backups ).unwrap();
	later( &host , 24 );
	attach( &host , "x" , b"1" );
	let mut steps = 0;
	while place.nights().len() < 2 && steps < 400 {
		step( &host , &mut place );
		steps += 1;
	}
	assert_eq!( place.nights().len() , 2 );
	assert!( steps < 20 , "{steps}" );
}

/// The host ends after it noted in the instance that a list was sent, and before it noted the list.
#[ test ]
fn a_kill_between_the_two_notes_of_a_list() {
	let ( host , saved ) = started();
	let file = attach( &host , "a" , b"secret" );
	let mut place = Place::default();
	place.run( &host.backups ).unwrap();
	drop_file( &host , &file );
	let Next::Send( name , _ ) = host.backups.next().unwrap() else { panic!( "nothing is sent" ) };
	assert!( name.starts_with( "access/" ) , "{name}" );
	let mut bytes = Vec::new();
	host.backups.read( &name ).unwrap().send( &mut bytes ).unwrap();
	let about = said( &name , &bytes ).to_string();
	place.files.insert( name.clone() , bytes );
	let database = host.people.database();
	let before: Option<Value> = database.view( |tx| tx.get( BACKUPS , &[ 2 ] ) ).unwrap();
	host.backups.done( &name , &about ).unwrap().unwrap();
	// As if it had ended before the second of its two updates.
	database.update( |tx| tx.replace( BACKUPS , &[ 2 ] , &before.clone().unwrap() ) ).unwrap();
	place.run( &host.backups ).unwrap();
	let ground = TempDir::new().unwrap();
	let applied = put_back( &saved , &place , &ground ).applied;
	assert_eq!( applied.gone , 1 , "what was deleted for good is back" );
}

fn is_back_after( verb: impl Fn( &super::Host , &str ) ) -> ( usize , bool ) {
	let ( host , saved ) = started();
	let file = attach( &host , "a" , b"secret" );
	let mut place = Place::default();
	place.run( &host.backups ).unwrap();
	verb( &host , &file );
	place.run( &host.backups ).unwrap();
	let instance = host.people.instance( host.instance ).unwrap();
	let noted = instance.database.view( |tx| tx.places( GONE_EARLY , &[] , None , 9 ) ).unwrap().len();
	let ground = TempDir::new().unwrap();
	put_back( &saved , &place , &ground );
	let keys = crate::encryption::HostKeys::new( saved.secret.clone() ).instance( host.instance );
	let data = ground.path().join( "new/data" );
	let new = crate::store::Database::open_instance( &data , host.instance , &keys ).unwrap();
	let id: Uuid = file.parse().unwrap();
	let is_back = new.view( |tx| tx.get::<Value>( FILES , id.as_bytes() ) ).unwrap().is_some();
	( noted , is_back )
}

/// Two ways to delete a file for good.
#[ test ]
fn a_file_deleted_for_good_at_once_stays_gone() {
	let purged = is_back_after( drop_file );
	assert_eq!( purged , ( 1 , false ) , "by the trash" );
	let at_once = is_back_after( |host , file| {
		ask( host , "files.delete" , &json!( { "file": file , "for_good": true } ) );
	});
	assert_eq!( at_once , ( 1 , false ) , "at once" );
}

/// Somebody deletes a file for good in every step, and there is nothing else to send.
#[ test ]
fn lists_of_access_have_an_end() {
	let ( host , _saved ) = started();
	let mut place = Place::default();
	let files: Vec<_> =
		( 0..150 ).map( |at| attach( &host , "x" , format!( "{at}" ).as_bytes() ) ).collect();
	place.run( &host.backups ).unwrap();
	let before = place.sent.len();
	let mut steps = 0;
	for file in &files {
		drop_file( &host , file );
		steps += 1;
		if step( &host , &mut place ) == Next::Nothing {
			break;
		}
	}
	let lists = place.sent[ before.. ].iter().filter( |one| one.starts_with( "access/" ) ).count();
	let bytes: usize = place
		.files
		.iter()
		.filter( |( name , _ )| name.starts_with( "access/" ) )
		.map( |( _ , one )| one.len() )
		.sum();
	assert!( steps < 150 , "one run sent {lists} lists of access, {bytes} bytes, and did not end" );
}

/// The same with less of it: one new file in every so many steps, and never more than four.
fn slowly( every: usize ) -> ( usize , usize ) {
	let ( host , _saved ) = started();
	let mut place = Place::default();
	place.run( &host.backups ).unwrap();
	later( &host , 24 );
	let mut files = std::collections::VecDeque::new();
	let ( mut steps , mut runs ) = ( 0 , 0 );
	while place.nights().len() < 2 && steps < 300 {
		if steps % every == 0 {
			files.push_back( attach( &host , "x" , format!( "{steps}" ).as_bytes() ) );
			if files.len() > 4 {
				drop_file( &host , &files.pop_front().unwrap() );
			}
		}
		runs += usize::from( step( &host , &mut place ) == Next::Nothing );
		steps += 1;
	}
	( steps , runs )
}

#[ test ]
fn slowly_it_comes() {
	let all: Vec<_> = [ 1 , 2 , 3 , 5 ].map( |every| ( every , slowly( every ) ) ).into();
	assert!( all.iter().all( |( _ , ( steps , _ ) )| *steps < 300 ) );
}

/// Whether a backup holds something now.
fn is_held( host: &super::Host ) -> bool {
	let held = std::fs::read_dir( host.settings.data_dir.join( "held" ) );
	held.is_ok_and( |mut held| held.next().is_some() )
}

/// Each file of the night can be deleted before it is sent.
#[ test ]
fn a_file_that_goes_while_it_is_needed_is_still_sent() {
	let ( host , saved ) = started();
	let mut place = Place::default();
	place.run( &host.backups ).unwrap();
	later( &host , 24 );
	let all: Vec<_> = ( 0..3 ).map( |at| attach( &host , "x" , format!( "{at}" ).as_bytes() ) ).collect();
	// Those are the queue, and these come after it.
	step( &host , &mut place );
	let more: Vec<_> = ( 3..6 ).map( |at| attach( &host , "x" , format!( "{at}" ).as_bytes() ) ).collect();
	let mut left = more.iter();
	let mut steps = 0;
	while place.nights().len() < 2 && steps < 60 {
		let had = is_held( &host );
		step( &host , &mut place );
		if had && let Some( file ) = left.next() {
			drop_file( &host , file );
		}
		steps += 1;
	}
	assert_eq!( place.nights().len() , 2 , "{steps}" );
	assert!(
		all.iter()
			.chain( &more )
			.all( |id| place.files.contains_key( &file_name( host.instance , id.parse().unwrap() ) ) )
	);
	assert!( !is_held( &host ) );
	let ground = TempDir::new().unwrap();
	put_back( &saved , &place , &ground );
}
