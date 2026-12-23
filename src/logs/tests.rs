use tempfile::TempDir;

use super::*;
use crate::encryption::{ HostKeys , Key };

const LIMITS: LogLimits = LogLimits { a_day: 300_000 , all: 700_000 };

fn open( folder: &TempDir , keys: &HostKeys , limits: LogLimits ) -> Arc<Logs> {
	let database = Database::open_logs( folder.path() , keys ).unwrap();
	Logs::open( database , limits , HashMap::new() ).unwrap()
}

fn source( piece: u8 ) -> Source {
	Source { instance: Uuid( [ 1; 16 ] ) , piece: Uuid( [ piece; 16 ] ) }
}

fn line( number: usize , size: usize ) -> Line {
	Line {
		at: Timestamp::now().as_millisecond() ,
		request: Uuid( [ 9; 16 ] ) ,
		level: "output".to_owned() ,
		text: format!( "{number:06}{}" , "x".repeat( size ) ) ,
		fields: None ,
	}
}

impl Logs {
	/// Every line that is saved.
	pub( crate ) fn all( &self ) -> Vec<( Source , Line )> {
		self.flush();
		lock( &self.store ).all()
	}
}

#[ test ]
fn past_a_limit_the_oldest_lines_go() {
	let ( folder , keys ) = ( TempDir::new().unwrap() , HostKeys::new( Key::random() ) );
	let logs = open( &folder , &keys , LIMITS );
	logs.add( source( 2 ) , line( 0 , 10 ) );
	logs.flush();
	// One that writes without end fills only its own part.
	for number in 0..3000 {
		logs.add( source( 1 ) , line( number , 1000 ) );
	}
	let all = logs.all();
	let of = |piece| all.iter().filter( |( own , _ )| *own == source( piece ) ).collect::<Vec<_>>();
	assert_eq!( of( 2 ).len() , 1 );
	let greedy = of( 1 );
	assert!( greedy.last().unwrap().1.text.starts_with( "002999" ) );
	let size: usize = greedy.iter().map( |( _ , line )| line.size() ).sum();
	assert!( ( 150_000..=300_000 ).contains( &size ) , "{size}" );

	// Then all of them together are too much.
	for piece in 3..8 {
		for number in 0..250 {
			logs.add( source( piece ) , line( number , 1000 ) );
		}
		logs.flush();
	}
	let all = logs.all();
	assert!( !all.iter().any( |( own , _ )| *own == source( 1 ) || *own == source( 2 ) ) );
	assert!( all.iter().any( |( own , _ )| *own == source( 7 ) ) );
	let saved = lock( &logs.store ).size();
	assert!( saved <= LIMITS.all && saved > LIMITS.all / 2 , "{saved}" );
	drop( logs );
	// What was counted is still right after a restart.
	let again = loop {
		if let Ok( database ) = Database::open_logs( folder.path() , &keys ) {
			break Logs::open( database , LIMITS , HashMap::new() ).unwrap();
		}
		thread::sleep( Duration::from_millis( 20 ) );
	};
	assert_eq!( lock( &again.store ).size() , saved );
}

#[ test ]
fn old_lines_go() {
	let ( folder , keys ) = ( TempDir::new().unwrap() , HostKeys::new( Key::random() ) );
	let logs = open( &folder , &keys , LIMITS );
	logs.add( source( 1 ) , line( 1 , 10 ) );
	assert_eq!( logs.all().len() , 1 );
	let after = |days: i64| Timestamp::now() + jiff::SignedDuration::from_hours( 24 * days );
	lock( &logs.store ).drop_old( after( 29 ) ).unwrap();
	assert_eq!( logs.all().len() , 1 );
	lock( &logs.store ).drop_old( after( 32 ) ).unwrap();
	assert!( logs.all().is_empty() );
	assert_eq!( lock( &logs.store ).size() , 0 );
}
