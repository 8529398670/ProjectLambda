//! What admins do with people, while those have pages, jobs and uploads open.

use std::thread;
use std::time::{ Duration , Instant };

use serde_json::{ Value , json };

use super::Host;
use super::accounts::{ Someone , new_file , with_two };
use super::client::get;
use super::sign_in::secret_of;
use crate::encryption::Uuid;
use crate::people::roles::Role;
use crate::web::GENERAL_LIMIT;

fn code( answer: &Value ) -> &str {
	answer[ "error" ][ "code" ].as_str().unwrap_or_default()
}

fn home( host: &Host ) -> Uuid {
	*host.people.instance_names().values().next().unwrap()
}

/// The account of somebody in the first instance, by their name.
fn account( host: &Host , name: &str ) -> Uuid {
	let all = host.people.accounts_of_instance( home( host ) ).unwrap();
	all.into_iter().find( |( _ , own )| own == name ).unwrap().0
}

fn add( host: &Host , name: &str , role: Role ) -> Someone {
	let link = host.people.add_test_person( home( host ) , name );
	host.people.set_test_role( account( host , name ) , role );
	Someone::new( host , secret_of( &link.address ) )
}

/// The same browser with a new connection. One of a session that ended is closed.
fn anew( who: &Someone ) -> Someone {
	Someone { browser: who.browser.without_line() , key: who.key.clone() }
}

fn good( answer: &Value ) -> &Value {
	assert_eq!( answer[ "error" ] , Value::Null , "{answer}" );
	&answer[ "result" ]
}

fn make( host: &Host , who: &Someone , id: &str ) -> Value {
	let input = json!( { "collection": "cards" , "id": id , "data": { "title": id } } );
	who.page( host , "docs.create" , &input )
}

fn cards( host: &Host , who: &Someone ) -> Vec<String> {
	let list = who.page( host , "docs.list" , &json!( { "collection": "cards" } ) );
	let items = good( &list )[ "items" ].as_array().unwrap().iter();
	items.map( |doc| doc[ "id" ].as_str().unwrap().to_owned() ).collect()
}

#[ test ]
fn somebody_is_removed_in_the_middle_of_everything() {
	let ( host , owner , kim ) = with_two();
	let lee = add( &host , "Lee" , Role::User );
	let id = account( &host , "Kim" );
	good( &make( &host , &kim , "mine" ) );
	let ( _ , start ) = new_file();
	good( &kim.page( &host , "files.start" , &start ) );
	let sleeps = json!( { "lambda": "lambdas/docs" , "input": { "requests": [
		{ "sleep": 20 } ,
		{ "verb": "docs.create" , "input": { "collection": "cards" , "id": "late" , "data": {} } } ,
	] } } );
	let job = kim.page( &host , "lambdas.start" , &sleeps );
	assert!( job[ "job" ].is_string() , "{job}" );

	let input = json!( { "account": id.to_string() , "instance": home( &host ).to_string() } );
	assert_eq!( code( &lee.shell( &host , "members.remove" , &input ) ) , "role_too_low" );
	good( &kim.shell( &host , "second.begin" , &json!( {} ) ) );
	let codes = || {
		let all = host.people.database().view( |tx| tx.all::<Value>( crate::store::SECONDS ) );
		all.unwrap().len()
	};
	assert_eq!( codes() , 1 );
	let ( saved , left ) = thread::scope( |scope| {
		let saving = scope.spawn( || {
			let mut saved = 0;
			loop {
				let answer = make( &host , &anew( &kim ) , &format!( "more-{saved}" ) );
				if !code( &answer ).is_empty() {
					let ended = [ "key_expired" , "connection_ended" ];
					assert!( ended.contains( &code( &answer ) ) , "{answer}" );
					return saved;
				}
				saved += 1;
			}
		} );
		thread::sleep( Duration::from_millis( 300 ) );
		let removed = owner.shell( &host , "members.remove" , &input );
		( saving.join().unwrap() , good( &removed )[ "left" ].as_u64().unwrap() )
	} );
	assert_eq!( codes() , 0 );
	// Every save that was answered is there, and none came after.
	assert!( saved > 0 );
	assert_eq!( left , saved + 1 );
	assert_eq!( code( &anew( &kim ).shell( &host , "session.me" , &json!( {} ) ) ) , "not_signed_in" );
	let started = Instant::now();
	while !host.sandboxes.running().is_empty() {
		assert!( started.elapsed() < Duration::from_secs( 10 ) , "the job goes on" );
		thread::sleep( Duration::from_millis( 50 ) );
	}

	let needs = owner.shell( &host , "attention.mine" , &json!( {} ) );
	let line = &good( &needs )[ "items" ][ 0 ];
	assert_eq!( ( &line[ "kind" ] , &line[ "name" ] ) , ( &json!( "left_behind" ) , &json!( "Kim" ) ) );
	let shown = owner.shell( &host , "members.left" , &input );
	let shown = &good( &shown )[ "items" ][ 0 ];
	assert_eq!( ( &shown[ "docs" ] , &shown[ "sealed" ] ) , ( &json!( left ) , &json!( 0 ) ) );
	assert_eq!( shown[ "apps" ][ 0 ][ "docs" ] , json!( left ) );

	// Somebody else gets all of it, with its files.
	assert_eq!( cards( &host , &lee ) , Vec::<String>::new() );
	let mut over = input.clone();
	over[ "to" ] = id.to_string().into();
	assert_eq!( code( &owner.shell( &host , "members.hand_over" , &over ) ) , "bad_input" );
	over[ "to" ] = account( &host , "Lee" ).to_string().into();
	let done = owner.shell( &host , "members.hand_over" , &over );
	assert_eq!( good( &done )[ "left" ] , 0 );
	assert_eq!( cards( &host , &lee ).len() as u64 , left );
	let change = json!( { "collection": "cards" , "id": "mine" , "fields": { "title": "Lee" } } );
	good( &lee.page( &host , "docs.set" , &change ) );
	let needs = owner.shell( &host , "attention.mine" , &json!( {} ) );
	assert_eq!( good( &needs )[ "items" ] , json!( [] ) );
}

#[ test ]
fn what_is_left_can_go_to_the_trash() {
	let ( host , owner , kim ) = with_two();
	for id in [ "a" , "b" ] {
		good( &make( &host , &kim , id ) );
	}
	let input = json!( { "account": account( &host , "Kim" ).to_string() , "instance": home( &host ).to_string() } );
	good( &owner.shell( &host , "members.remove" , &input ) );
	let mut over = input.clone();
	assert_eq!( code( &owner.shell( &host , "members.hand_over" , &over ) ) , "bad_input" );
	over[ "trash" ] = true.into();
	assert_eq!( good( &owner.shell( &host , "members.hand_over" , &over ) )[ "left" ] , 0 );
	let left = owner.shell( &host , "members.left" , &input );
	assert_eq!( good( &left )[ "items" ] , json!( [] ) );
}

#[ test ]
fn an_end_date_passes_while_a_page_is_open() {
	let ( host , owner , kim ) = with_two();
	good( &make( &host , &kim , "mine" ) );
	let set = |day: &str| {
		let input = json!( { "account": account( &host , "Kim" ).to_string() , "ends": day } );
		owner.shell( &host , "members.set_end" , &input )
	};
	assert_eq!( code( &set( "soon" ) ) , "bad_input" );
	let days = |count: i64| {
		let day = jiff::Timestamp::now().to_zoned_datetime( jiff::tz::TimeZone::UTC ).date();
		day.checked_add( jiff::Span::new().days( count ) ).unwrap().to_string()
	};
	good( &set( &days( 5 ) ) );
	assert_eq!( cards( &host , &kim ) , [ "mine" ] );
	let needs = owner.shell( &host , "attention.mine" , &json!( {} ) );
	assert_eq!( good( &needs )[ "items" ][ 0 ][ "kind" ] , "place_ends" );

	good( &set( &days( 0 ) ) );
	let refused = kim.page( &host , "docs.list" , &json!( { "collection": "cards" } ) );
	assert_eq!( code( &refused ) , "key_expired" );
	let open = || kim.shell( &host , "session.open_page" , &json!( { "path": "/test" } ) );
	assert_eq!( ( code( &open() ) , &open()[ "status" ] ) , ( "place_ended" , &json!( 401 ) ) );
	// Another time zone gives nobody another day.
	let far = json!( { "path": "/test" , "time_zone": "Etc/GMT+12" } );
	assert_eq!( code( &kim.shell( &host , "session.open_page" , &far ) ) , "place_ended" );
	// They are still signed in, and nothing is gone.
	assert_eq!( good( &kim.shell( &host , "session.me" , &json!( {} ) ) )[ "name" ] , "Kim" );
	good( &set( "" ) );
	let key = good( &open() )[ "key" ].as_str().unwrap().to_owned();
	assert_eq!( cards( &host , &Someone { browser: kim.browser.clone() , key } ) , [ "mine" ] );
}

#[ test ]
fn who_can_open_an_app() {
	let ( host , owner , kim ) = with_two();
	let lee = add( &host , "Lee" , Role::Admin );
	let list = || {
		owner.shell( &host , "app_rights.list" , &json!( { "instance": home( &host ).to_string() } ) )
	};
	let app = good( &list() )[ "items" ][ 0 ][ "id" ].clone();
	let save = |who: &Someone , more: Value| {
		let mut input = json!( { "instance": home( &host ).to_string() , "app": app } );
		input.as_object_mut().unwrap().extend( more.as_object().unwrap().clone() );
		who.shell( &host , "app_rights.save" , &input )
	};
	let open = |who: &Someone| {
		let opened = who.shell( &host , "session.open_page" , &json!( { "path": "/test" } ) );
		code( &opened ).to_owned()
	};
	let apps = |who: &Someone| {
		good( &who.shell( &host , "apps.list" , &json!( {} ) ) )[ "items" ].as_array().unwrap().len()
	};
	assert_eq!( code( &save( &kim , json!( {} ) ) ) , "role_too_low" );
	let own = account( &host , "Kim" ).to_string();
	assert_eq!( apps( &kim ) , 1 );
	good( &save( &lee , json!( { "is_limited": true } ) ) );
	let refused = kim.page( &host , "docs.list" , &json!( { "collection": "cards" } ) );
	assert_eq!( code( &refused ) , "key_expired" );
	assert_eq!( ( open( &kim ).as_str() , apps( &kim ) ) , ( "not_found" , 0 ) );
	// Admins can always.
	assert_eq!( ( open( &lee ).as_str() , open( &owner ).as_str() ) , ( "" , "" ) );
	good( &save( &lee , json!( { "is_limited": true , "people": [ own ] } ) ) );
	assert_eq!( ( open( &kim ).as_str() , apps( &kim ) ) , ( "" , 1 ) );
	// Being switched off wins.
	good( &save( &lee , json!( { "is_limited": true , "people": [ own ] , "off": [ own ] } ) ) );
	assert_eq!( open( &kim ) , "not_found" );
	assert_eq!(
		code( &save( &lee , json!( { "people": [ Uuid::random().to_string() ] } ) ) ) ,
		"bad_input"
	);
	good( &save( &lee , json!( {} ) ) );
	assert_eq!( open( &kim ) , "" );
}

#[ test ]
fn an_instance_that_is_copied_keeps_an_app_limited() {
	let ( host , owner , _ ) = with_two();
	let from = home( &host ).to_string();
	let rights = |instance: &str| {
		good( &owner.shell( &host , "app_rights.list" , &json!( { "instance": instance } ) ) ).clone()
	};
	let app = rights( &from )[ "items" ][ 0 ][ "id" ].clone();
	let copy = |name: &str| {
		let input =
			json!( { "name": name , "from": from , "apps": [ app ] , "collections": [] } );
		let made = good( &owner.shell( &host , "instances.make" , &input ) ).clone();
		let id = made[ "instance" ][ "id" ].as_str().unwrap().to_owned();
		rights( &id )[ "items" ][ 0 ][ "is_limited" ].clone()
	};
	assert_eq!( copy( "Open" ) , false );
	let limit = json!( { "instance": from , "app": app , "is_limited": true } );
	good( &owner.shell( &host , "app_rights.save" , &limit ) );
	assert_eq!( copy( "Limited" ) , true );
	// A group that is not there is refused, for an app and for an invite.
	let group = json!( [ Uuid::random().to_string() ] );
	let limit = json!( { "instance": from , "app": app , "is_limited": true , "groups": group } );
	assert_eq!( code( &owner.shell( &host , "app_rights.save" , &limit ) ) , "bad_input" );
}

#[ test ]
fn limits_of_one_person_and_of_an_instance() {
	let ( host , owner , kim ) = with_two();
	let ( lee , mo ) = ( add( &host , "Lee" , Role::InstanceAdmin ) , add( &host , "Mo" , Role::Admin ) );
	let own = account( &host , "Kim" ).to_string();
	let set = |who: &Someone , limits: Value| {
		who.shell( &host , "members.set_limits" , &json!( { "account": own , "limits": limits } ) )
	};
	assert_eq!( code( &set( &mo , json!( { "storage": 5_000_000 } ) ) ) , "role_too_low" );
	assert_eq!( code( &set( &lee , json!( { "storage": 3_000_000_000_u64 } ) ) ) , "bad_input" );
	good( &set( &owner , json!( { "storage": 3_000_000_000_u64 } ) ) );
	good( &set( &lee , json!( { "storage": 1_000_000 } ) ) );

	// Nobody sets their own, except the owner.
	let own_of = |who: &Someone , name: &str| {
		let input = json!( { "account": account( &host , name ).to_string() , "limits": {} } );
		code( &who.shell( &host , "members.set_limits" , &input ) ).to_owned()
	};
	assert_eq!(
		( own_of( &lee , "Lee" ).as_str() , own_of( &owner , "Sam" ).as_str() ) ,
		( "role_too_low" , "" )
	);

	// New docs are refused, and changes to what is there are not.
	let big = |id: &str| json!( { "collection": "cards" , "id": id , "data": { "t": "a".repeat( 450_000 ) } } );
	good( &kim.page( &host , "docs.create" , &big( "one" ) ) );
	good( &kim.page( &host , "docs.create" , &big( "two" ) ) );
	let refused = kim.page( &host , "docs.create" , &big( "three" ) );
	assert_eq!( ( code( &refused ) , &refused[ "status" ] ) , ( "storage_full" , &json!( 507 ) ) );
	let change = json!( { "collection": "cards" , "id": "one" , "fields": { "n": 1 } } );
	good( &kim.page( &host , "docs.set" , &change ) );
	let look = lee.shell( &host , "members.look" , &json!( { "account": own } ) );
	let shown = &good( &look )[ "use" ];
	assert!( shown[ "used" ].as_u64().unwrap() > 900_000 , "{shown}" );
	assert_eq!( shown[ "limits" ][ "storage" ] , 1_000_000 );
	assert!( !look.to_string().contains( "aaaa" ) );
	let needs = lee.shell( &host , "attention.mine" , &json!( {} ) );
	assert!( good( &needs ).to_string().contains( "storage_nearly_full" ) , "{needs}" );
	let needs = mo.shell( &host , "attention.mine" , &json!( {} ) );
	assert!( !needs.to_string().contains( "storage_nearly_full" ) , "{needs}" );

	// Those of the instance hold for whoever has no own.
	let instance = home( &host ).to_string();
	let save = |who: &Someone , limits: Value| {
		let input = json!( { "instance": instance , "limits": limits } );
		who.shell( &host , "instances.set_limits" , &input )
	};
	assert_eq!( code( &save( &mo , json!( {} ) ) ) , "role_too_low" );
	assert_eq!( code( &save( &lee , json!( { "requests": 5000 } ) ) ) , "bad_input" );
	good( &save( &lee , json!( { "requests": 30 } ) ) );
	let list = |who: &Someone| {
		who.page( &host , "docs.list" , &json!( { "collection": "cards" , "limit": 1 } ) )
	};
	let codes: Vec<_> = ( 0..40 ).map( |_| code( &list( &mo ) ).to_owned() ).collect();
	assert_eq!( codes.iter().filter( |code| code.is_empty() ).count() , 30 , "{codes:?}" );
	let refused = list( &mo );
	assert_eq!( code( &refused ) , "too_many_requests" );
	assert!( refused[ "error" ][ "retry_after" ].is_number() , "{refused}" );
	// The shell still works for them, and the owner has no limits.
	good( &mo.shell( &host , "session.me" , &json!( {} ) ) );
	assert!( ( 0..40 ).all( |_| code( &list( &owner ) ).is_empty() ) );
	let shown = lee.shell( &host , "instances.limits" , &json!( { "instance": instance } ) );
	assert_eq!( good( &shown )[ "limits" ][ "requests" ] , 30 );
}

#[ test ]
fn an_admin_helps_somebody_to_sign_in() {
	let ( host , owner , kim ) = with_two();
	let lee = add( &host , "Lee" , Role::Admin );
	let own = json!( { "account": account( &host , "Kim" ).to_string() } );
	let made = lee.shell( &host , "members.make_link" , &own );
	let link = secret_of( good( &made )[ "link" ].as_str().unwrap() ).to_owned();
	// It is told in every browser until it is read.
	let me = kim.shell( &host , "attention.mine" , &json!( {} ) );
	assert_eq!( good( &me )[ "helped" ][ 0 ][ "by" ] , "Lee" );
	let again = Someone::new( &host , &link );
	assert_eq!( good( &again.shell( &host , "session.me" , &json!( {} ) ) )[ "name" ] , "Kim" );
	// Whoever used the link can be the one who made it, so reading it there counts only there.
	let told = |who: &Someone| {
		let me = who.shell( &host , "attention.mine" , &json!( {} ) );
		good( &me )[ "helped" ].as_array().unwrap().len()
	};
	assert_eq!( told( &again ) , 1 );
	good( &again.shell( &host , "person.read_help" , &json!( {} ) ) );
	assert_eq!( ( told( &again ) , told( &kim ) ) , ( 0 , 1 ) );
	let more = again.shell( &host , "session.new_link" , &json!( {} ) );
	let more = Someone::new( &host , secret_of( good( &more )[ "link" ].as_str().unwrap() ) );
	good( &more.shell( &host , "person.read_help" , &json!( {} ) ) );
	assert_eq!( ( told( &more ) , told( &kim ) ) , ( 0 , 1 ) );
	good( &more.shell( &host , "session.sign_out" , &json!( {} ) ) );
	good( &kim.shell( &host , "person.read_help" , &json!( {} ) ) );
	let me = kim.shell( &host , "attention.mine" , &json!( {} ) );
	assert_eq!( good( &me )[ "helped" ] , json!( [] ) );

	// A device goes, and only that one.
	let look = lee.shell( &host , "members.look" , &own );
	let devices = good( &look )[ "devices" ].as_array().unwrap();
	assert_eq!( devices.len() , 2 );
	let mut end = own.clone();
	end[ "id" ] = devices[ 0 ][ "id" ].clone();
	good( &lee.shell( &host , "members.end_device" , &end ) );
	let still = [ &kim , &again ]
		.map( |one| code( &anew( one ).shell( &host , "session.me" , &json!( {} ) ) ).is_empty() );
	assert_eq!( still.iter().filter( |is_in| **is_in ).count() , 1 );

	// A link that nobody used is worth nothing once its maker is no admin.
	let made = lee.shell( &host , "members.make_link" , &own );
	let link = secret_of( good( &made )[ "link" ].as_str().unwrap() ).to_owned();
	host.people.set_test_role( account( &host , "Lee" ) , Role::User );
	let used = owner.shell( &host , "links.look" , &json!( { "link": link } ) );
	assert_eq!( code( &used ) , "not_found" );
	assert_eq!( code( &lee.shell( &host , "members.make_link" , &own ) ) , "role_too_low" );
	// Nobody helps themselves or the owner this way.
	let sam = json!( { "account": account( &host , "Sam" ).to_string() } );
	assert_eq!( code( &owner.shell( &host , "members.make_link" , &sam ) ) , "role_too_low" );
}

/// An account of the owner is the owner's, whatever its role is.
#[ test ]
fn admins_leave_the_accounts_of_the_owner_alone() {
	let ( host , owner , _ ) = with_two();
	let lee = add( &host , "Lee" , Role::InstanceAdmin );
	host.people.set_test_role( account( &host , "Sam" ) , Role::User );
	let own = json!( { "account": account( &host , "Sam" ).to_string() , "role": "viewer" , "ends": "2030-01-01" , "limits": {} , "id": Uuid::random().to_string() } );
	for verb in [ "set_role" , "set_end" , "set_limits" , "make_link" , "end_device" , "remove" ] {
		let refused = lee.shell( &host , &format!( "members.{verb}" ) , &own );
		assert_eq!( code( &refused ) , "role_too_low" , "{verb}" );
	}
	let look = lee.shell( &host , "members.look" , &own );
	let shown = good( &look );
	assert_eq!( ( &shown[ "is_owner" ] , &shown[ "may_change" ] ) , ( &json!( true ) , &json!( false ) ) );
	// The owner stays the owner with it.
	let limits = json!( { "account": own[ "account" ] , "limits": { "requests": 100 } } );
	good( &owner.shell( &host , "members.set_limits" , &limits ) );
}

/// People in one house have one address, and the budget of it is only for strangers.
#[ test ]
fn who_is_signed_in_does_not_use_up_the_address() {
	let ( host , owner , kim ) = with_two();
	for _ in 0..GENERAL_LIMIT {
		get( &host , "/_host/nothing" , &[] );
	}
	assert_eq!( get( &host , "/" , &[] ).status , 429 );
	assert_eq!( cards( &host , &kim ) , Vec::<String>::new() );
	good( &owner.shell( &host , "session.me" , &json!( {} ) ) );
	// The shell of each has a budget of its own.
	let me = || code( &kim.shell( &host , "session.me" , &json!( {} ) ) ).to_owned();
	assert!( ( 0..GENERAL_LIMIT ).any( |_| me() == "too_many_requests" ) );
	good( &owner.shell( &host , "session.me" , &json!( {} ) ) );
	assert_eq!( cards( &host , &kim ) , Vec::<String>::new() );
}

/// One person asks for as much as they can, and the board of another stays fast.
#[ test ]
#[ ignore = "it looks at how long something takes, so it runs by itself" ]
fn one_person_does_not_slow_the_others_down() {
	let ( host , owner , kim ) = with_two();
	let own = json!( { "account": account( &host , "Kim" ).to_string() , "limits": { "requests": 1_000_000 } } );
	good( &owner.shell( &host , "members.set_limits" , &own ) );
	let lee = add( &host , "Lee" , Role::User );
	let text = "words and more words ".repeat( 500 );
	for at in 0..300 {
		let data = json!( { "collection": "cards" , "id": format!( "k{at}" ) , "data": { "title": text , "n": at } } );
		good( &kim.page( &host , "docs.create" , &data ) );
	}
	for at in 0..20 {
		good( &make( &host , &lee , &format!( "l{at}" ) ) );
	}
	let end = Instant::now() + Duration::from_secs( 6 );
	let mut took = thread::scope( |scope| {
		for at in 0..24 {
			let ( host , kim ) = ( &host , &kim );
			scope.spawn( move || {
				let mut round = 0;
				while Instant::now() < end {
					round += 1;
					let find = json!( { "text": "more" , "fields": [ "title" ] } );
					let ( verb , input ) = match at % 3 {
						0 => (
							"docs.query" ,
							json!( { "collection": "cards" , "search": find } ) ,
						) ,
						1 => ( "docs.list" , json!( { "collection": "cards" } ) ) ,
						_ => (
							"docs.set" ,
							json!( { "collection": "cards" , "id": format!( "k{at}" ) , "fields": { "n": round } } ) ,
						) ,
					};
					// Every request is a new connection here, and a machine has only so many.
					if kim.page( host , verb , &input )[ "status" ] != 200 {
						thread::sleep( Duration::from_millis( 20 ) );
					}
				}
			} );
		}
		thread::sleep( Duration::from_millis( 500 ) );
		let mut took = Vec::new();
		while Instant::now() < end {
			let begun = Instant::now();
			assert_eq!( cards( &host , &lee ).len() , 20 );
			let set =
				json!( { "collection": "cards" , "id": "l1" , "fields": { "n": took.len() } } );
			good( &lee.page( &host , "docs.set" , &set ) );
			// A list and a save, so each has half of it.
			took.push( begun.elapsed() / 2 );
			thread::sleep( Duration::from_millis( 20 ) );
		}
		took
	} );
	took.sort();
	let ( middle , most ) = ( took[ took.len() / 2 ] , took[ took.len() * 95 / 100 ] );
	println!( "{} times, {middle:?} in the middle, 95 of 100 under {most:?}" , took.len() );
	assert!( most < Duration::from_millis( 200 ) , "{most:?}" );
}
