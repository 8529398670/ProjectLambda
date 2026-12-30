//! That one message, one webhook or one full disk holds up nothing else.

use std::collections::VecDeque;
use std::io::{ Read as _ , Write as _ };
use std::net::TcpListener;
use std::sync::atomic::{ AtomicUsize , Ordering };
use std::sync::{ Arc , Mutex };
use std::thread::sleep;
use std::time::{ Duration , Instant };

use jiff::{ SignedDuration , Timestamp };
use serde_json::{ Value , json };

use super::apart::hook;
use super::client::{ Connection , send };
use super::jobs::{ Page , code };

fn at_home() -> Page {
	Page::open_with( |settings| {
		settings.sandboxes.private_addresses =
			vec![ "127.0.0.0/8".parse().unwrap() , "::1/128".parse().unwrap() ];
	})
}

/// A receiver that gives a status by the body, and keeps what it took.
fn receiver(
	status: impl Fn( &str ) -> &'static str + Send + 'static ,
) -> ( String , Arc<Mutex<VecDeque<String>>> ) {
	let listener = TcpListener::bind( ( "127.0.0.1" , 0 ) ).unwrap();
	let address = format!( "http://localhost:{}/x" , listener.local_addr().unwrap().port() );
	let took = Arc::new( Mutex::new( VecDeque::new() ) );
	let all = Arc::clone( &took );
	std::thread::spawn( move || {
		for stream in listener.incoming() {
			let Ok( mut stream ) = stream else { return };
			let ( mut text , mut part ) = ( Vec::new() , vec![ 0; 65536 ] );
			loop {
				let head = text.windows( 4 ).position( |four: &[ u8 ]| four == b"\r\n\r\n" );
				if let Some( head ) = head {
					let said = String::from_utf8_lossy( &text[ ..head ] ).to_ascii_lowercase();
					let size: usize = said
						.lines()
						.find_map( |line| {
							line.strip_prefix( "content-length: " )
								.map( |size| size.parse().unwrap() )
						})
						.unwrap_or( 0 );
					if text.len() >= head + 4 + size {
						break;
					}
				}
				let size = stream.read( &mut part ).unwrap_or( 0 );
				if size == 0 {
					break;
				}
				text.extend( &part[ ..size ] );
			}
			let text = String::from_utf8_lossy( &text ).into_owned();
			let body = text.split_once( "\r\n\r\n" ).map_or( "" , |( _ , body )| body ).to_owned();
			let status = status( &body );
			let _ = stream.write_all(
				format!( "HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n" )
					.as_bytes() ,
			);
			if status.starts_with( '2' ) {
				all.lock().unwrap().push_back( body );
			}
		}
	});
	( address , took )
}

/// An outgoing webhook to a server of the test.
fn outgoing( page: &Page , name: &str , address: &str ) {
	let input = json!( {
		"instance": page.home().id.to_string() , "name": name , "address": "https://example.com/a" ,
	});
	let made = page.screen( "webhooks.save" , &input );
	assert_eq!( code( &made ) , "" , "{made}" );
	page.home().point_webhook( name , address );
}

fn leave( page: &Page , name: &str , body: &str , at: Timestamp ) {
	page.home().database.update( |tx| crate::hooks::leave( tx , name , body , at ) ).unwrap();
}

#[ test ]
fn what_waits_for_a_webhook_is_read_once() {
	let page = at_home();
	let ( address , _ ) = receiver( |_| "500 No" );
	outgoing( &page , "down" , &address );
	let ( now , reads ) = ( Timestamp::now() , &page.host.webhooks.reads );
	for _ in 0..20 {
		leave( &page , "down" , "{}" , now );
	}
	// Each once for its name, and one to send it, which fails.
	page.host.webhooks.round( now );
	assert_eq!( reads.load( Ordering::Relaxed ) , 21 );
	for _ in 0..5 {
		page.host.webhooks.round( now );
	}
	assert_eq!( reads.load( Ordering::Relaxed ) , 21 );
}

#[ test ]
fn large_messages_go_out_a_few_at_a_time() {
	let page = at_home();
	let ( address , took ) = receiver( |_| "200 OK" );
	outgoing( &page , "there" , &address );
	let ( now , body ) = ( Timestamp::now() , "x".repeat( 4_500_000 ) );
	for _ in 0..6 {
		leave( &page , "there" , &body , now );
	}
	page.host.webhooks.round( now );
	assert_eq!( took.lock().unwrap().len() , 3 );
	page.host.webhooks.round( now );
	assert_eq!( took.lock().unwrap().len() , 6 );
}

#[ test ]
fn refused_messages_are_in_nobodys_way() {
	let page = at_home();
	let ( address , took ) =
		receiver( |body| if body.contains( "poison" ) { "400 Bad Request" } else { "200 OK" } );
	outgoing( &page , "there" , &address );
	let start = Timestamp::now();
	for at in 0..12 {
		leave( &page , "there" , &format!( "{{\"poison\":{at}}}" ) , start );
	}
	leave( &page , "there" , "{\"good\":1}" , start + SignedDuration::from_millis( 1 ) );
	for second in 1..=2 {
		page.host.webhooks.round( start + SignedDuration::from_secs( second ) );
	}
	assert_eq!( took.lock().unwrap().len() , 1 );
}

#[ test ]
fn silent_senders_leave_memory_for_the_signed_in() {
	let page = Page::open();
	let path =
		hook( &page , "one" , &json!( { "lambda": "test/lambdas/hook" , "size": 10_000_000 } ) );
	let mut open = Vec::new();
	for _ in 0..4 {
		let mut connection = Connection::open( &page.host );
		let head = "Host: lambda.example.com\r\nContent-Length: 10000000";
		connection.write( format!( "POST {path} HTTP/1.1\r\n{head}\r\n\r\n" ).as_bytes() );
		open.push( connection );
	}
	sleep( Duration::from_millis( 500 ) );
	let input = json!( { "x": "z".repeat( 3_000_000 ) , "steps": [] } );
	let made = page.send( "lambdas.call" , &json!( { "lambda": "lambdas/work" , "input": input } ) );
	assert_eq!( code( &made ) , "" , "{made}" );
}

/// Has 12 jobs wait for one that runs, changes the webhook, and says how many docs were made.
fn docs_after( change: impl FnOnce( &Page ) ) -> usize {
	let page = Page::open();
	let path = hook( &page , "shop" , &json!( { "per_minute": 6000 } ) );
	let long = json!( { "lambda": "lambdas/work" , "input": { "steps": [ { "sleep": 3 } ] } } );
	for _ in 0..12 {
		assert!( page.send( "lambdas.start" , &long )[ "job" ].is_string() );
	}
	for at in 0..12 {
		let doc = json!( { "collection": "a" , "id": format!( "by-hook-{at}" ) , "data": {} } );
		let steps = json!( { "steps": [ { "verb": "docs.create" , "input": doc } ] } );
		let answer = send( &page.host , "POST" , &path , &[] , steps.to_string().as_bytes() );
		assert_eq!( answer.status , 200 );
	}
	change( &page );
	let is_going = |job: &Value| job[ "state" ] == "waiting" || job[ "state" ] == "running";
	let started = Instant::now();
	while page.jobs().iter().any( is_going ) {
		assert!( started.elapsed() < Duration::from_secs( 90 ) );
		sleep( Duration::from_millis( 200 ) );
	}
	let all = page.good( "docs.list" , &json!( { "collection": "a" , "limit": 500 } ) );
	all[ "items" ].as_array().unwrap().len()
}

#[ test ]
fn a_webhook_that_is_gone_or_reaches_less_runs_nothing_more() {
	assert_eq!( docs_after( |_| {} ) , 12 );
	let removed = docs_after( |page| {
		let input = json!( { "instance": page.home().id.to_string() , "name": "shop" } );
		assert_eq!( code( &page.screen( "hooks.remove" , &input ) ) , "" );
	});
	assert!( removed < 12 , "{removed}" );
	let less = docs_after( |page| {
		hook( page , "shop" , &json!( { "per_minute": 6000 , "collections": { "a": "read" } } ) );
	});
	assert!( less < 12 , "{less}" );
}

#[ test ]
fn the_end_of_a_job_is_saved_once_there_is_room() {
	let page = at_home();
	let ( address , took ) = receiver( |_| "200 OK" );
	outgoing( &page , "there" , &address );
	page.good( "docs.create" , &json!( { "collection": "a" , "id": "sum" , "data": { "x": 0 } } ) );
	let add = json!( { "collection": "a" , "id": "sum" , "field": "x" , "by": 1 } );
	let steps = json!( [ { "verb": "docs.add_to_number" , "input": add } , { "sleep": 2 } ] );
	let start = json!( {
		"lambda": "lambdas/work" , "input": { "steps": steps } , "callback": { "webhook": "there" } ,
	});
	let sum = || {
		page.good( "docs.get" , &json!( { "collection": "a" , "id": "sum" } ) )[ "data" ][ "x" ].clone()
	};
	let id = page.send( "lambdas.start" , &start )[ "job" ].as_str().unwrap().to_owned();
	let started = Instant::now();
	while sum() != 1 {
		assert!( started.elapsed() < Duration::from_secs( 20 ) );
		sleep( Duration::from_millis( 100 ) );
	}
	page.host.jobs.is_disk_full.store( true , Ordering::Relaxed );
	sleep( Duration::from_secs( 4 ) );
	page.host.jobs.save_ends();
	assert_ne!( page.status( &id )[ "state" ] , "finished" );
	page.host.jobs.is_disk_full.store( false , Ordering::Relaxed );
	page.host.jobs.save_ends();
	page.host.jobs.save_ends();
	assert_eq!( page.status( &id )[ "state" ] , "finished" );
	page.host.webhooks.round( Timestamp::now() );
	assert_eq!( took.lock().unwrap().len() , 1 );
	let page = page.restart( |_| {} );
	assert_eq!( page.status( &id )[ "state" ] , "finished" );
}

#[ test ]
fn schedules_run_after_a_look_that_failed() {
	let page = Page::open();
	let input = json!( {
		"name": "Each" , "lambda": "lambdas/work" , "cron": "* * * * *" , "collections": {} , "input": { "steps": [] } ,
	});
	page.good( "schedules.save" , &input );
	let now = Timestamp::now();
	page.host.schedules.is_disk_full.store( true , Ordering::Relaxed );
	page.host.schedules.round( now );
	page.host.schedules.is_disk_full.store( false , Ordering::Relaxed );
	for minute in 1..=3 {
		page.host.schedules.round( now + SignedDuration::from_mins( minute ) );
	}
	assert!( !page.jobs().is_empty() );
}

/// Sends steps to an incoming webhook, which has to take them.
pub( super ) fn take( page: &Page , path: &str , steps: &Value ) {
	let steps = json!( { "steps": steps } ).to_string();
	assert_eq!( send( &page.host , "POST" , path , &[] , steps.as_bytes() ).status , 200 );
}

pub( super ) fn make( id: &str ) -> Value {
	json!( { "verb": "docs.create" , "input": { "collection": "a" , "id": id , "data": {} } } )
}

pub( super ) fn docs( page: &Page ) -> usize {
	let all = page.good( "docs.list" , &json!( { "collection": "a" , "limit": 500 } ) );
	all[ "items" ].as_array().unwrap().len()
}

pub( super ) fn until( what: &str , most: u64 , is_so: impl Fn() -> bool ) {
	let started = Instant::now();
	while !is_so() {
		assert!( started.elapsed() < Duration::from_secs( most ) , "{what}" );
		sleep( Duration::from_millis( 100 ) );
	}
}

#[ test ]
fn what_a_webhook_left_waits_for_room() {
	let page = Page::open();
	let path = hook( &page , "shop" , &json!( { "per_minute": 6000 } ) );
	page.host.jobs.is_disk_full.store( true , Ordering::Relaxed );
	for at in 0..5 {
		take( &page , &path , &json!( [ make( &format!( "h-{at}" ) ) ] ) );
	}
	sleep( Duration::from_secs( 4 ) );
	assert!( page.jobs().iter().all( |job| job[ "state" ] == "waiting" ) , "{:?}" , page.jobs() );
	assert_eq!( docs( &page ) , 0 );
	page.host.jobs.look_for_room();
	assert!( page.jobs().iter().all( |job| job[ "state" ] == "waiting" ) );
	page.host.jobs.is_disk_full.store( false , Ordering::Relaxed );
	page.host.jobs.look_for_room();
	until( "each runs" , 60 , || docs( &page ) == 5 );
	until( "each ends" , 20 , || page.jobs().iter().all( |job| job[ "state" ] == "finished" ) );
}

#[ test ]
fn what_waits_for_room_can_be_cancelled() {
	let page = Page::open();
	page.host.jobs.is_disk_full.store( true , Ordering::Relaxed );
	let id = page.start( "lambdas/work" , &json!( [ make( "never" ) ] ) );
	sleep( Duration::from_secs( 3 ) );
	page.of_job( "lambdas.cancel" , &id );
	page.host.jobs.is_disk_full.store( false , Ordering::Relaxed );
	page.host.jobs.save_ends();
	page.host.jobs.look_for_room();
	assert_eq!( page.status( &id )[ "state" ] , "cancelled" );
	let next = page.start( "lambdas/work" , &json!( [] ) );
	page.wait( &next , &[ "finished" ] );
	assert_eq!( docs( &page ) , 0 );
}

#[ test ]
fn a_message_that_was_taken_goes_out_once() {
	let page = at_home();
	let ( address , took ) = receiver( |_| "200 OK" );
	outgoing( &page , "there" , &address );
	let now = Timestamp::now();
	leave( &page , "there" , "{}" , now );
	page.host.webhooks.is_disk_full.store( true , Ordering::Relaxed );
	for second in 0..4 {
		page.host.webhooks.round( now + SignedDuration::from_secs( second ) );
	}
	assert_eq!( took.lock().unwrap().len() , 1 );
	page.host.webhooks.is_disk_full.store( false , Ordering::Relaxed );
	page.host.webhooks.round( now + SignedDuration::from_secs( 5 ) );
	assert_eq!( took.lock().unwrap().len() , 1 );
	let left = |tx: &crate::store::Tx| tx.all::<Value>( crate::store::CALLBACKS );
	assert!( page.home().database.view( left ).unwrap().is_empty() );
}

#[ test ]
fn a_message_arrives_as_it_was_signed() {
	let page = at_home();
	let ( address , took ) = receiver( |_| "200 OK" );
	outgoing( &page , "there" , &address );
	for text in
		[ "plain \"\\\n@".to_owned() , "\u{7f} \u{85} \u{9b}".to_owned() , "\"".repeat( 2_900_000 ) ]
	{
		let body =
			crate::hooks::body_of( "job.ended" , None , &crate::json::Json::from( text.as_str() ) );
		leave( &page , "there" , &body , Timestamp::now() );
		page.host.webhooks.round( Timestamp::now() + SignedDuration::from_secs( 1 ) );
		assert!( took.lock().unwrap().pop_back() == Some( body ) , "{} bytes" , text.len() );
	}
}

/// Takes each message on a thread of its own, after a while.
fn slow( wait: Duration ) -> ( String , Arc<AtomicUsize> ) {
	let listener = TcpListener::bind( ( "127.0.0.1" , 0 ) ).unwrap();
	let address = format!( "http://localhost:{}/x" , listener.local_addr().unwrap().port() );
	let took = Arc::new( AtomicUsize::new( 0 ) );
	let all = Arc::clone( &took );
	std::thread::spawn( move || {
		for mut stream in listener.incoming().flatten() {
			let all = Arc::clone( &all );
			std::thread::spawn( move || {
				let _ = stream.read( &mut [ 0; 4096 ] );
				sleep( wait );
				all.fetch_add( 1 , Ordering::Relaxed );
				let _ = stream.write_all(
					b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n" ,
				);
			});
		}
	});
	( address , took )
}

#[ test ]
fn slow_webhooks_take_turns_with_the_others() {
	let page = at_home();
	let now = Timestamp::now() - SignedDuration::from_secs( 5 );
	for at in 0..8 {
		let name = format!( "a{at}" );
		outgoing( &page , &name , &slow( Duration::from_millis( 1500 ) ).0 );
		for _ in 0..64 {
			leave( &page , &name , "{}" , now );
		}
	}
	let ( address , took ) = slow( Duration::ZERO );
	outgoing( &page , "z" , &address );
	leave( &page , "z" , "{}" , now );
	let _going = page.host.webhooks.start( || true ).unwrap();
	until( "the last one waits for all others" , 12 , || took.load( Ordering::Relaxed ) == 1 );
}

#[ test ]
fn a_removed_webhook_starts_no_other_job() {
	for is_removed in [ false , true ] {
		let page = Page::open();
		let path = hook( &page , "shop" , &json!( {} ) );
		let start = |steps: Value| {
			let input = json!( { "lambda": "lambdas/work" , "input": { "steps": steps } } );
			json!( { "verb": "lambdas.start" , "input": input } )
		};
		take(
			&page ,
			&path ,
			&json!( [ start( json!( [ { "sleep": 3 } , start( json!( [ make( "late" ) ] ) ) ] ) ) ] ) ,
		);
		let started = Instant::now();
		while page.jobs().len() < 2 {
			assert!( started.elapsed() < Duration::from_secs( 30 ) , "{:?}" , page.jobs() );
			sleep( Duration::from_millis( 100 ) );
		}
		sleep( Duration::from_millis( 1500 ) );
		if is_removed {
			let input = json!( { "instance": page.home().id.to_string() , "name": "shop" } );
			assert_eq!( code( &page.screen( "hooks.remove" , &input ) ) , "" );
		}
		let is_going = |job: &Value| job[ "state" ] == "waiting" || job[ "state" ] == "running";
		sleep( Duration::from_secs( 4 ) );
		until( "all of them end" , 30 , || !page.jobs().iter().any( is_going ) );
		assert_eq!( docs( &page ) , usize::from( !is_removed ) , "{:?}" , page.jobs() );
	}
}

#[ test ]
fn an_end_that_waits_is_saved_at_the_stop() {
	let page = Page::open();
	page.good( "docs.create" , &json!( { "collection": "a" , "id": "sum" , "data": { "x": 0 } } ) );
	let add = json!( { "collection": "a" , "id": "sum" , "field": "x" , "by": 1 } );
	let sum = |page: &Page| {
		page.good( "docs.get" , &json!( { "collection": "a" , "id": "sum" } ) )[ "data" ][ "x" ].clone()
	};
	let steps = json!( [ { "verb": "docs.add_to_number" , "input": add } , { "sleep": 2 } ] );
	let id = page.start( "lambdas/work" , &steps );
	until( "it runs" , 20 , || sum( &page ) == 1 );
	page.host.jobs.is_disk_full.store( true , Ordering::Relaxed );
	sleep( Duration::from_secs( 3 ) );
	page.host.jobs.is_disk_full.store( false , Ordering::Relaxed );
	let page = page.restart( |_| {} );
	assert_eq!( page.status( &id )[ "state" ] , "finished" );
	sleep( Duration::from_secs( 2 ) );
	assert_eq!( sum( &page ) , 1 );
}

#[ test ]
fn a_long_write_does_not_hold_the_line() {
	let page = Page::open();
	let home = page.home();
	let _ = page.start( "lambdas/work" , &json!( [] ) );
	let writing = std::thread::spawn( move || {
		let wait = |_: &crate::store::WriteTx| {
			sleep( Duration::from_secs( 4 ) );
			Ok( () )
		};
		home.database.update( wait ).unwrap();
	});
	sleep( Duration::from_millis( 1500 ) );
	let asked = Instant::now();
	page.host.jobs.going( crate::encryption::Uuid::random() );
	assert!( asked.elapsed() < Duration::from_secs( 1 ) , "{:?}" , asked.elapsed() );
	writing.join().unwrap();
}

#[ test ]
fn one_webhook_leaves_memory_for_the_others() {
	let page = Page::open();
	let large = hook( &page , "large" , &json!( { "size": 10_000_000 } ) );
	let small = hook( &page , "small" , &json!( {} ) );
	let mut open = Vec::new();
	for size in [ 10_000_000 , 5_499_999 ] {
		let mut connection = Connection::open( &page.host );
		let head = format!( "Host: lambda.example.com\r\nContent-Length: {size}" );
		connection.write( format!( "POST {large} HTTP/1.1\r\n{head}\r\n\r\n" ).as_bytes() );
		open.push( connection );
	}
	sleep( Duration::from_millis( 500 ) );
	take( &page , &small , &json!( [] ) );
}
