//! Lambdas that never end: how they are switched on, watched, stopped and started again.

use std::sync::Arc;
use std::thread::sleep;
use std::time::{ Duration , Instant };

use jiff::{ SignedDuration , Timestamp };
use serde_json::{ Value , json };

use super::HOME;
use super::jobs::{ Page , code };
use super::sign_in::{ Browser , secret_of };
use crate::lambdas::failing;
use crate::pieces::{ PieceKind , Trial };
use crate::runner::Runner;

const PATIENCE: Duration = Duration::from_secs( 60 );

/// A host whose lambda may be quiet for three seconds.
fn open() -> Page {
	open_on( None )
}

fn open_on( runner: Option<Arc<dyn Runner>> ) -> Page {
	Page::open_on( |settings| settings.always.quiet = Duration::from_secs( 3 ) , runner )
}

impl Page {
	fn switch( &self , name: &str , is_on: bool ) -> Value {
		self.switch_with( name , is_on , &json!( { "a": "change" } ) )
	}

	fn switch_with( &self , name: &str , is_on: bool , collections: &Value ) -> Value {
		let input = json!( {
			"instance": self.home().id.to_string() ,
			"lambda": format!( "test/lambdas/{name}" ) ,
			"is_on": is_on ,
			"collections": collections ,
		});
		let answer = self.screen( "always.save" , &input );
		self.host.always.round();
		answer
	}

	fn of_always( &self , name: &str ) -> Value {
		let instance = json!( { "instance": self.home().id.to_string() } );
		let mut all = self.screen( "always.list" , &instance );
		let all = all[ "result" ][ "items" ].as_array_mut().unwrap();
		let name = format!( "test/lambdas/{name}" );
		all.iter_mut().find( |one| one[ "lambda" ] == name ).map( Value::take ).unwrap()
	}

	fn order( &self , id: &str , order: &str ) {
		let data = json!( { "order": order } );
		let id = format!( "do-{id}" );
		self.good( "docs.create" , &json!( { "collection": "a" , "id": id , "data": data } ) );
	}

	/// The docs whose IDs start like this, by what is in them.
	fn found( &self , start: &str ) -> Vec<Value> {
		let all = self.good( "docs.list" , &json!( { "collection": "a" , "limit": 200 } ) );
		let all = all[ "items" ].as_array().unwrap().iter();
		all.filter( |one| one[ "id" ].as_str().unwrap().starts_with( start ) )
			.map( |one| one[ "data" ].clone() )
			.collect()
	}

	/// Looks after them until this is so.
	fn stay_until( &self , what: &str , is_so: impl Fn() -> bool ) {
		let started = Instant::now();
		while !is_so() {
			if started.elapsed() > PATIENCE {
				let all = self.screen(
					"always.list" ,
					&json!( { "instance": self.home().id.to_string() } ) ,
				);
				panic!( "{what}: {all}" );
			}
			self.host.always.round();
			sleep( Duration::from_millis( 100 ) );
		}
	}

	fn is( &self , name: &str , state: &str ) -> bool {
		self.of_always( name )[ "state" ] == state
	}
}

#[ test ]
fn one_goes_on_where_it_was() {
	let page = open();
	page.host.always.round();
	assert!( page.is( "stay" , "off" ) );
	assert_eq!( code( &page.switch( "stay" , true ) ) , "" );
	page.stay_until( "it starts" , || page.found( "start-" ).len() == 1 );
	page.order( "1" , "count" );
	page.stay_until( "it does the first" , || page.found( "did-1" ) == [ json!( { "count": 1 } ) ] );
	assert!( page.is( "stay" , "runs" ) );
	assert_eq!( page.of_always( "stay" )[ "collections" ] , json!( { "a": "change" } ) );
	// It is asked to stop with the host, saves its note, and hears of everything since.
	let page = page.restart( |_| {} );
	page.order( "2" , "count" );
	page.stay_until( "it does the second" , || page.found( "did-2" ) == [ json!( { "count": 2 } ) ] );
	let starts = page.found( "start-" );
	assert_eq!( starts.len() , 2 , "{starts:?}" );
	assert!( starts.contains( &json!( { "left": "host_stops" , "count": 1 } ) ) , "{starts:?}" );

	// Other settings start it anew, and switched off it keeps its note.
	page.switch( "stay" , true );
	page.stay_until( "it starts anew" , || page.found( "start-" ).len() == 3 );
	page.switch( "stay" , false );
	page.stay_until( "it is off" , || page.is( "stay" , "off" ) );
	page.order( "3" , "count" );
	page.switch( "stay" , true );
	page.stay_until( "it does the third" , || page.found( "did-3" ) == [ json!( { "count": 3 } ) ] );
	assert_eq!( page.found( "start-" ).len() , 4 );
	assert!( page.found( "start-" ).contains( &json!( { "left": "switched_off" , "count": 2 } ) ) );
}

#[ test ]
fn whatever_goes_wrong_it_starts_again() {
	let page = open();
	page.switch( "stay" , true );
	page.stay_until( "it starts" , || page.found( "start-" ).len() == 1 );
	for ( at , ( order , says ) ) in [
		( "end" , "it ended, with the exit code 3. It wrote: I was told to end" ) ,
		( "print" , "it wrote on stdout" ) ,
		( "quiet" , "it did not say that it is alive for 3 s" ) ,
	]
	.into_iter()
	.enumerate()
	{
		page.order( order , order );
		page.stay_until( order , || page.is( "stay" , "waits" ) );
		let now = page.of_always( "stay" );
		assert!( now[ "reason" ].as_str().unwrap().starts_with( says ) , "{now}" );
		assert_eq!( now[ "failures" ] , at + 1 );
		page.stay_until( "again" , || page.is( "stay" , "runs" ) );
		page.stay_until( "it did it once" , || page.found( "start-" ).len() == at + 2 );
	}
	// Only a real sandbox holds a lambda to its memory.
	if super::link_folder().is_some() {
		page.order( "eat" , "eat" );
		page.stay_until( "eat" , || page.is( "stay" , "waits" ) );
		let reason = page.of_always( "stay" )[ "reason" ].to_string();
		assert!( reason.contains( "it used all the memory it can have" ) , "{reason}" );
		page.stay_until( "again" , || page.is( "stay" , "runs" ) );
	}
	let failed = || {
		let stay = page.host.apps.pieces().id_of( "test/lambdas/stay" ).unwrap();
		let all = page.host.people.database().view( failing ).unwrap();
		all.iter().any( |( lambda , _ )| *lambda == stay )
	};
	assert!( !failed() );
	page.order( "always" , "always end" );
	page.stay_until( "the owner is told" , failed );
	// Whoever saves it does not have to wait.
	page.switch( "stay" , true );
	assert!( !page.is( "stay" , "waits" ) );
}

#[ test ]
fn what_keeps_one_from_running() {
	let page = open();
	let wrong =
		|collections: Value| code( &page.switch_with( "stay" , true , &collections ) ).to_owned();
	assert_eq!( wrong( json!( { "b": "read" } ) ) , "not_listed" );
	assert_eq!( wrong( json!( { "a": "all" } ) ) , "bad_input" );
	assert_eq!( code( &page.switch( "work" , true ) ) , "not_found" );
	// It takes no calls, and nobody else can use what is only for it.
	let call = page.send( "lambdas.call" , &json!( { "lambda": "lambdas/stay" , "input": {} } ) );
	assert_eq!( code( &call ) , "not_supported" , "{call}" );
	let job = page.send( "lambdas.start" , &json!( { "lambda": "lambdas/stay" , "input": {} } ) );
	assert_eq!( code( &job ) , "not_supported" , "{job}" );
	let verbs =
		[ "always.alive" , "docs.watch" , "channels.listen" ].map( |verb| json!( { "verb": verb } ) );
	let input = json!( { "lambda": "lambdas/work" , "input": { "steps": verbs } } );
	let used = page.good( "lambdas.call" , &input );
	for answer in used[ "answers" ].as_array().unwrap() {
		assert_eq!( code( answer ) , "not_allowed" , "{answer}" );
	}

	// Two small ones leave room for a call, and a large one does not fit besides them.
	page.switch( "stay" , true );
	page.switch( "stay-too" , true );
	let large = page.switch( "stay-big" , true );
	assert_eq!( code( &large ) , "not_allowed" , "{large}" );
	page.stay_until( "both run" , || page.is( "stay" , "runs" ) && page.is( "stay-too" , "runs" ) );
	let held = page.host.sandboxes.held();
	assert_eq!( held , 2 * page.host.settings.sandboxes.one_memory );
	assert_eq!( code( &page.send( "lambdas.call" , &input ) ) , "" );
	page.switch( "stay-too" , false );
	page.stay_until( "its room is free" , || page.host.sandboxes.held() == held / 2 );

	// A maintenance stops it, and then it goes on.
	let plan = json!( {
		"mode": "closed" ,
		"starts": Timestamp::now() - SignedDuration::from_mins( 1 ) ,
		"ends": Timestamp::now() + SignedDuration::from_mins( 10 ) ,
	});
	assert_eq!( code( &page.screen( "maintenance.plan" , &plan ) ) , "" );
	page.stay_until( "it rests" , || !page.is( "stay" , "runs" ) );
	assert_eq!( code( &page.screen( "maintenance.end" , &json!( {} ) ) ) , "" );
	page.stay_until( "it goes on" , || page.is( "stay" , "runs" ) );

	// Without one of its collections it waits for that to come back.
	let home = page.home();
	let collection = home.collections.find( "a" ).unwrap();
	home.collections.remove( &collection , &home.database , Timestamp::now() ).unwrap();
	page.stay_until( "it is held" , || page.is( "stay" , "no_collection" ) );
}

#[ test ]
fn one_listens_and_others_go_on() {
	let page = open();
	page.switch( "stay" , true );
	page.stay_until( "it starts" , || page.found( "start-" ).len() == 1 );
	page.good( "docs.create" , &json!( { "collection": "a" , "id": "room" , "data": {} } ) );
	page.order( "1" , "listen" );
	page.stay_until( "it listens" , || page.found( "did-1" ).len() == 1 );
	for at in 2..6 {
		page.order( &at.to_string() , "count" );
	}
	page.stay_until( "it goes on" , || page.found( "did-5" ).len() == 1 );
	assert!( page.is( "stay" , "runs" ) );
}

#[ test ]
fn as_many_as_the_settings_say() {
	let page = Page::open_with( |settings| settings.always.most = 1 );
	assert_eq!( code( &page.switch( "stay" , true ) ) , "" );
	let second = page.switch( "stay-too" , true );
	assert_eq!( code( &second ) , "not_allowed" , "{second}" );
	// It can take the place of the first, and that one can be saved again meanwhile.
	assert_eq!( code( &page.switch( "stay" , true ) ) , "" );
	page.switch( "stay" , false );
	page.stay_until( "it is off" , || page.is( "stay" , "off" ) );
	assert_eq!( code( &page.switch( "stay-too" , true ) ) , "" );
	page.stay_until( "the second runs" , || page.is( "stay-too" , "runs" ) );
}

#[ test ]
fn calls_are_as_fast_beside_five() {
	let page = Page::open_with( |settings| {
		// Besides the five there is room for a call, and for one that is ready for the next.
		settings.sandboxes.memory += 5 * settings.sandboxes.one_memory;
	});
	let call = json!( { "lambda": "lambdas/work" , "input": { "steps": [] } } );
	// In a row every second call gets the one that is ready, so only an even number says something.
	let usual = || {
		let began = Instant::now();
		for _ in 0..10 {
			page.good( "lambdas.call" , &call );
		}
		began.elapsed()
	};
	usual();
	let before = usual();
	let five = [ "stay" , "stay-too" , "stay-c" , "stay-d" , "stay-js" ];
	for name in five {
		assert_eq!( code( &page.switch( name , true ) ) , "" , "{name}" );
	}
	assert_eq!( code( &page.switch( "stay-big" , true ) ) , "not_allowed" );
	page.stay_until( "all five run" , || page.found( "start-" ).len() == 5 );
	let beside = usual();
	println!( "ten calls took {before:?}, and {beside:?} beside five" );
	assert!( beside < before * 3 / 2 + Duration::from_millis( 200 ) , "{before:?} {beside:?}" );
	assert!( five.iter().all( |name| page.is( name , "runs" ) ) );
}

#[ test ]
fn whoever_switched_it_on_is_gone() {
	let page = open();
	let home = page.home().id;
	let link = page.host.people.add_test_person( home , "Kim" );
	let kim = Browser::signed_in_with( &page.host , secret_of( &link.address ) );
	let all = page.host.people.accounts_of_instance( home ).unwrap();
	let account = all.into_iter().find( |( _ , name )| name == "Kim" ).unwrap().0;
	let on = json!( {
		"instance": home.to_string() ,
		"lambda": "test/lambdas/stay" ,
		"is_on": true ,
		"collections": { "a": "change" } ,
	});
	let by_kim = || kim.send( &page.host , HOME , "always.save" , &on ).envelope();
	assert_eq!( code( &by_kim() ) , "role_too_low" );
	let about = json!( {
		"instance": home.to_string() , "account": account.to_string() , "role": "instance-admin" ,
	});
	let raised = page.screen( "members.set_role" , &about );
	assert_eq!( code( &raised ) , "" , "{raised}" );
	assert_eq!( code( &by_kim() ) , "" );
	page.stay_until( "it runs" , || page.is( "stay" , "runs" ) );
	assert_eq!( page.of_always( "stay" )[ "person" ] , "Kim" );
	let removed = page.screen( "members.remove" , &about );
	assert_eq!( code( &removed ) , "" , "{removed}" );
	page.stay_until( "it rests" , || page.is( "stay" , "no_person" ) );
	// Somebody else takes it over.
	assert_eq!( code( &page.switch( "stay" , true ) ) , "" );
	page.stay_until( "it runs again" , || page.is( "stay" , "runs" ) );
	assert_eq!( page.of_always( "stay" )[ "person" ] , "Sam" );
}

#[ test ]
fn a_new_version_is_tried_first() {
	let page = open();
	let tester = page.host.engine.tester();
	if tester.instance.collections.find( "a" ).is_none() {
		let text = "name: a\nnew_docs: {encryption: host-readable}\n";
		tester.instance.collections.add( text , &tester.instance.database ).unwrap();
	}
	let lambda = page.host.apps.pieces().find( "test/lambdas/stay" , PieceKind::Lambda ).unwrap();
	let trial = Arc::new( Trial::new( &[ Arc::clone( &lambda ) ] ) );
	let lambdas = &page.host.engine.host().lambdas;
	lambdas.check( &lambda , &trial , tester ).unwrap();
	assert!( page.found( "start-" ).is_empty() , "it was tried where people are" );
}

#[ test ]
fn one_in_javascript() {
	let page = open();
	assert_eq!( code( &page.switch( "stay-js" , true ) ) , "" );
	page.stay_until( "it runs" , || page.found( "start-" ).len() == 1 );
	page.order( "1" , "count" );
	page.stay_until( "it does it" , || page.found( "did-1" ) == [ json!( { "count": 1 } ) ] );
	page.order( "end" , "end" );
	page.stay_until( "it ends" , || page.is( "stay-js" , "waits" ) );
	let now = page.of_always( "stay-js" );
	assert!( now[ "reason" ].as_str().unwrap().contains( "I was told to end" ) , "{now}" );
	page.order( "2" , "count" );
	page.stay_until( "it goes on" , || page.found( "did-2" ) == [ json!( { "count": 3 } ) ] );
	page.switch( "stay-js" , false );
	page.stay_until( "it is off" , || page.is( "stay-js" , "off" ) );
}
