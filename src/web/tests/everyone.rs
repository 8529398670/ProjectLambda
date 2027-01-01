//! The table of everyone, with many people in several instances.

use std::collections::BTreeSet;
use std::time::Instant;

use serde_json::{ Value , json };

use super::accounts::{ Someone , with_two };
use super::sign_in::secret_of;
use super::{ Host , Uuid };
use crate::people::roles::Role;

fn good( answer: &Value ) -> &Value {
	assert_eq!( answer[ "error" ] , Value::Null , "{answer}" );
	&answer[ "result" ]
}

fn code( answer: &Value ) -> &str {
	answer[ "error" ][ "code" ].as_str().unwrap_or_default()
}

fn names( page: &Value ) -> Vec<String> {
	let items = page[ "items" ].as_array().unwrap().iter();
	items.map( |one| one[ "name" ].as_str().unwrap().to_owned() ).collect()
}

/// Everything that a filter finds, page by page.
fn all( host: &Host , who: &Someone , filter: &Value ) -> Vec<String> {
	let ( mut found , mut cursor ) = ( Vec::new() , String::new() );
	loop {
		let mut input = filter.clone();
		input[ "cursor" ] = cursor.into();
		let answer = who.shell( host , "everyone.list" , &input );
		let page = good( &answer );
		found.extend( names( page ) );
		cursor = page[ "next" ].as_str().unwrap().to_owned();
		if cursor.is_empty() {
			assert_eq!( page[ "count" ] , found.len() as u64 , "{filter}" );
			return found;
		}
	}
}

#[ test ]
fn a_thousand_people_in_five_instances() {
	let ( host , owner , kim ) = with_two();
	let home = *host.people.instance_names().values().next().unwrap();
	let mut instances = vec![ home ];
	instances.extend( ( 0..4 ).map( |_| host.people.add_test_instance().id ) );
	for ( at , instance ) in instances.iter().enumerate() {
		let names: Vec<_> = ( 0..200 ).map( |n| format!( "Person {at}-{n:03}" ) ).collect();
		host.people.add_test_people( *instance , &names );
	}

	// Pages of any size give everybody once, in order. The owner and Kim are there too.
	for limit in [ 7 , 100 , 500 ] {
		let found = all( &host , &owner , &json!( { "limit": limit } ) );
		assert_eq!( found.len() , 1002 );
		assert_eq!( found.iter().collect::<BTreeSet<_>>().len() , 1002 );
		let mut sorted = found.clone();
		sorted.sort_by_key( |name| name.to_lowercase() );
		assert_eq!( found , sorted );
	}

	let third = instances[ 3 ].to_string();
	let count = |filter: Value| all( &host , &owner , &filter ).len();
	assert_eq!( count( json!( { "search": "PERSON 3-01" } ) ) , 10 );
	assert_eq!( count( json!( { "instance": third , "limit": 500 } ) ) , 200 );
	assert_eq!( count( json!( { "instance": third , "search": "person 2" } ) ) , 0 );
	assert_eq!( count( json!( { "role": "admin" } ) ) , 0 );
	assert_eq!( count( json!( { "role": "owner" } ) ) , 1 );
	assert_eq!( count( json!( { "group": Uuid::random().to_string() } ) ) , 0 );
	assert_eq!( count( json!( { "is_service": true } ) ) , 0 );
	// Only the owner and Kim have been here.
	assert_eq!( count( json!( { "unused_days": 1 , "limit": 500 } ) ) , 1000 );
	let rights = owner.shell( &host , "app_rights.list" , &json!( { "instance": home.to_string() } ) );
	let app = &good( &rights )[ "items" ][ 0 ][ "id" ];
	assert_eq!( count( json!( { "app": app , "limit": 500 } ) ) , 202 );
	let first = all( &host , &owner , &json!( { "sort": "used" , "limit": 500 } ) );
	assert!( first[ ..2 ].contains( &"Kim".to_owned() ) , "{:?}" , &first[ ..2 ] );

	for wrong in
		[ json!( { "sort": "age" } ) , json!( { "role": "king" } ) , json!( { "cursor": "?" } ) ]
	{
		assert_eq!( code( &owner.shell( &host , "everyone.list" , &wrong ) ) , "bad_input" );
	}

	// An admin has the same table of their own instance, and learns nothing of the others.
	assert_eq!( code( &kim.shell( &host , "everyone.list" , &json!( {} ) ) ) , "role_too_low" );
	let own = host.people.accounts_of_instance( home ).unwrap();
	let id = own.iter().find( |( _ , name )| name == "Kim" ).unwrap().0;
	host.people.set_test_role( id , Role::Admin );
	assert_eq!( all( &host , &kim , &json!( {} ) ).len() , 202 );
	let other = kim.shell( &host , "everyone.list" , &json!( { "instance": third } ) );
	assert_eq!( code( &other ) , "not_found" );

	// The size of the table is no reason to wait.
	let started = Instant::now();
	good( &owner.shell( &host , "everyone.list" , &json!( {} ) ) );
	assert!( started.elapsed().as_secs() < 2 , "{:?}" , started.elapsed() );
}

/// The accounts of some people, by their names.
fn account( host: &Host , instance: Uuid , name: &str ) -> String {
	let all = host.people.accounts_of_instance( instance ).unwrap().into_iter();
	all.filter( |( _ , own )| own == name ).map( |( id , _ )| id ).next().unwrap().to_string()
}

fn reasons( preview: &Value ) -> Vec<&str> {
	let not = good( preview )[ "not" ].as_array().unwrap().iter();
	not.map( |one| one[ "why" ].as_str().unwrap() ).collect()
}

/// Previews a change and does it.
fn change( host: &Host , who: &Someone , accounts: &[ String ] , change: &Value ) -> Value {
	let mut input = json!( { "accounts": accounts , "change": change } );
	input[ "hash" ] = good( &who.shell( host , "everyone.preview" , &input ) )[ "hash" ].clone();
	who.shell( host , "everyone.do" , &input )
}

#[ test ]
fn each_role_changes_only_those_below_it() {
	let ( host , owner , kim ) = with_two();
	let home = *host.people.instance_names().values().next().unwrap();
	let set = |name: &str , role| {
		host.people.set_test_role( account( &host , home , name ).parse().unwrap() , role );
	};
	let roles = [ Role::Viewer , Role::User , Role::Admin , Role::InstanceAdmin ];
	let names = roles.map( |role| format!( "The {role}" ) );
	host.people.add_test_people( home , &names );
	let ids = names.clone().map( |name| account( &host , home , &name ) );
	let reset = || roles.iter().zip( &names ).for_each( |( role , name )| set( name , *role ) );
	let own_name = host.people.accounts_of_instance( home ).unwrap();
	let own_name = own_name.into_iter().map( |( _ , name )| name );
	let own_name = own_name.into_iter().find( |name| name != "Kim" && !name.starts_with( "The " ) );
	let owner_id = account( &host , home , &own_name.unwrap() );

	let end = json!( { "what": "end" , "ends": "2999-01-01" } );
	for role in roles {
		reset();
		set( "Kim" , role );
		// One at a time.
		for ( other , id ) in roles.iter().zip( &ids ) {
			let input = json!( { "accounts": [ id ] , "change": end } );
			let seen = kim.shell( &host , "everyone.preview" , &input );
			if role < Role::Admin {
				assert_eq!( code( &seen ) , "role_too_low" , "{role} {other}: {seen}" );
				continue;
			}
			let want: &[ &str ] = if role.may_manage( *other ) { &[] } else { &[ "role_too_low" ] };
			assert_eq!( reasons( &seen ) , want , "{role} {other}: {seen}" );
		}
		if role < Role::Admin {
			continue;
		}
		// All of them together, with oneself, the owner and somebody who is not there.
		let mut all = ids.to_vec();
		all.extend( [ account( &host , home , "Kim" ) , owner_id.clone() , Uuid::random().to_string() ] );
		let done = change( &host , &kim , &all , &end );
		let want = roles.iter().filter( |other| role.may_manage( **other ) ).count();
		assert_eq!( good( &done )[ "count" ] , want , "{role}" );
		good( &kim.shell( &host , "everyone.undo" , &json!( { "direction": "undo" } ) ) );
	}

	// Limits need an instance admin, and no admin makes somebody more than they are.
	set( "Kim" , Role::Admin );
	let limits = json!( { "accounts": ids[ ..1 ] , "change": { "what": "limits" , "limits": { "running": 1 } } } );
	assert_eq!( reasons( &kim.shell( &host , "everyone.preview" , &limits ) ) , [ "role_too_low" ] );
	let up = json!( { "accounts": ids[ ..1 ] , "change": { "what": "role" , "role": "instance-admin" } } );
	assert_eq!( reasons( &kim.shell( &host , "everyone.preview" , &up ) ) , [ "role_too_low" ] );
	assert_eq!( reasons( &owner.shell( &host , "everyone.preview" , &limits ) ) , Vec::<&str>::new() );
}

#[ test ]
fn a_change_does_what_its_preview_said_and_goes_back() {
	let ( host , owner , _ ) = with_two();
	let home = *host.people.instance_names().values().next().unwrap();
	let names: Vec<_> = ( 0..20 ).map( |n| format!( "Person {n:02}" ) ).collect();
	host.people.add_test_people( home , &names );
	let role_of = |name: &str| {
		let list = owner.shell( &host , "everyone.list" , &json!( { "search": name } ) );
		good( &list )[ "items" ][ 0 ][ "places" ][ 0 ][ "role" ].as_str().unwrap().to_owned()
	};

	// The filter itself says who.
	let mut input = json!( { "filter": { "search": "person 0" } , "change": { "what": "role" , "role": "viewer" } } );
	let seen = owner.shell( &host , "everyone.preview" , &input );
	assert_eq!( good( &seen )[ "will" ].as_array().unwrap().len() , 10 );
	input[ "hash" ] = good( &seen )[ "hash" ].clone();
	// Somebody is one already by then, so it is another outcome.
	let third = account( &host , home , "Person 03" ).parse().unwrap();
	host.people.set_test_role( third , Role::Viewer );
	assert_eq!( code( &owner.shell( &host , "everyone.do" , &input ) ) , "changed" );
	assert_eq!( role_of( "Person 04" ) , "user" );
	let seen = owner.shell( &host , "everyone.preview" , &input );
	assert_eq!( reasons( &seen ) , [ "same" ] );
	input[ "hash" ] = good( &seen )[ "hash" ].clone();
	assert_eq!( good( &owner.shell( &host , "everyone.do" , &input ) )[ "count" ] , 9 );
	assert_eq!( role_of( "Person 04" ) , "viewer" );

	// Whoever was changed since stays as they are.
	let fifth = account( &host , home , "Person 05" ).parse().unwrap();
	host.people.set_test_role( fifth , Role::Admin );
	let undone = owner.shell( &host , "everyone.undo" , &json!( { "direction": "undo" } ) );
	assert_eq!( ( &good( &undone )[ "count" ] , &good( &undone )[ "passed" ] ) , ( &json!( 8 ) , &json!( 1 ) ) );
	assert_eq!(
		[ role_of( "Person 03" ) , role_of( "Person 04" ) , role_of( "Person 05" ) ] ,
		[ "viewer" , "user" , "admin" ]
	);
	good( &owner.shell( &host , "everyone.undo" , &json!( { "direction": "redo" } ) ) );
	assert_eq!( role_of( "Person 04" ) , "viewer" );

	// Closing an app, and opening it again.
	let rights = owner.shell( &host , "app_rights.list" , &json!( { "instance": home.to_string() } ) );
	let app = good( &rights )[ "items" ][ 0 ][ "id" ].clone();
	let ids = [ account( &host , home , "Person 10" ) , account( &host , home , "Person 11" ) ];
	let can_open = || {
		let list =
			owner.shell( &host , "everyone.list" , &json!( { "app": app , "search": "person 1" } ) );
		good( &list )[ "count" ].as_u64().unwrap()
	};
	assert_eq!( can_open() , 10 );
	good( &change( &host , &owner , &ids , &json!( { "what": "app" , "app": app , "open": false } ) ) );
	assert_eq!( can_open() , 8 );
	good( &owner.shell( &host , "everyone.undo" , &json!( { "direction": "undo" } ) ) );
	assert_eq!( can_open() , 10 );

	// Another name, everywhere at once.
	let renamed = json!( { "account": ids[ 0 ] , "name": "Robin" } );
	good( &owner.shell( &host , "everyone.rename" , &renamed ) );
	assert_eq!( role_of( "Robin" ) , "user" );
	good( &owner.shell( &host , "everyone.undo" , &json!( { "direction": "undo" } ) ) );
	assert_eq!( role_of( "Person 10" ) , "user" );

	// Removing cannot go back, and takes the person from the table.
	let done = change( &host , &owner , &ids , &json!( { "what": "remove" } ) );
	assert_eq!( ( &good( &done )[ "count" ] , &good( &done )[ "left" ] ) , ( &json!( 2 ) , &json!( 0 ) ) );
	assert_eq!( can_open() , 8 );
}

#[ test ]
fn why_an_app_does_not_open() {
	let ( host , owner , kim ) = with_two();
	let home = *host.people.instance_names().values().next().unwrap();
	let id = account( &host , home , "Kim" );
	let app = host.apps.in_instance( home )[ 0 ].0.to_string();
	let why = |who: &Someone , more: Value| {
		let mut input = more;
		input[ "account" ] = id.clone().into();
		let found = who.shell( &host , "why.look" , &input );
		good( &found )[ "why" ].as_str().unwrap().to_owned()
	};
	let opens = || {
		let opened = kim.browser.send(
			&host ,
			super::HOME ,
			"session.open_page" ,
			&json!( { "path": "/test" } ) ,
		);
		code( &opened.envelope() ).to_owned()
	};
	// Both ways of asking agree with a real request.
	let check = |want: &str , real: &str| {
		assert_eq!( why( &owner , json!( { "app": app } ) ) , want );
		assert_eq!( why( &owner , json!( { "link": format!( "{}/test" , super::HOME ) } ) ) , want );
		assert_eq!( opens() , real , "{want}" );
	};
	let save = |rights: Value| {
		let mut input = rights;
		( input[ "app" ] , input[ "instance" ] ) = ( app.clone().into() , home.to_string().into() );
		good( &owner.shell( &host , "app_rights.save" , &input ) );
	};
	check( "opens" , "" );
	save( json!( { "is_limited": false , "off": [ id ] } ) );
	check( "off" , "not_found" );
	save( json!( { "is_limited": true , "people": [] } ) );
	check( "limited" , "not_found" );
	// The button for it opens the app to this one person.
	good( &change(
		&host ,
		&owner ,
		std::slice::from_ref( &id ) ,
		&json!( { "what": "app" , "app": app , "open": true } ) ,
	));
	check( "opens" , "" );
	good( &change(
		&host ,
		&owner ,
		std::slice::from_ref( &id ) ,
		&json!( { "what": "end" , "ends": "2020-01-01" } ) ,
	));
	check( "place_ended" , "place_ended" );
	good( &change( &host , &owner , std::slice::from_ref( &id ) , &json!( { "what": "end" } ) ) );
	check( "opens" , "" );

	// Nothing is said of what is elsewhere, or nowhere.
	for link in [ "/nothing" , "/test/~elsewhere" , "https://other.example/test" , "" , "//" ] {
		assert_eq!( why( &owner , json!( { "link": link } ) ) , "no_such_thing" , "{link}" );
	}
	assert_eq!( why( &owner , json!( { "app": Uuid::random().to_string() } ) ) , "no_such_thing" );

	// A doc in the link, by its ID.
	let doc =
		json!( { "collection": "cards" , "id": "secret-plan" , "data": { "title": "Private" } } );
	good( &owner.page( &host , "docs.create" , &doc ) );
	let input = json!( { "account": id , "link": "/test/card/secret-plan?view=all" } );
	let found = owner.shell( &host , "why.look" , &input );
	assert_eq!( good( &found )[ "why" ] , "not_shared" );
	assert!( !found.to_string().contains( "Private" ) , "{found}" );
	assert!( good( &found )[ "owner" ].is_string() , "{found}" );
	let theirs = json!( { "collection": "cards" , "id": "secret-plan" } );
	assert_eq!( code( &kim.page( &host , "docs.get" , &theirs ) ) , "key_expired" );
}

#[ test ]
fn the_page_of_a_person_and_adding_them_elsewhere() {
	let ( host , owner , kim ) = with_two();
	let home = *host.people.instance_names().values().next().unwrap();
	let far = host.people.add_test_instance().id;
	let id = account( &host , home , "Kim" );
	let add = |who: &Someone , role: &str , instance: Uuid| {
		let input = json!( { "account": id , "instance": instance.to_string() , "role": role } );
		who.shell( &host , "everyone.add" , &input )
	};
	assert_eq!( code( &add( &kim , "user" , far ) ) , "not_allowed" );
	assert_eq!( code( &add( &owner , "owner" , far ) ) , "bad_input" );
	assert_eq!( code( &add( &owner , "user" , Uuid::random() ) ) , "not_found" );
	assert_eq!( code( &add( &owner , "user" , home ) ) , "not_possible" );
	let added = add( &owner , "admin" , far );
	let there = good( &added )[ "id" ].clone();
	assert_eq!( code( &add( &owner , "user" , far ) ) , "not_possible" );

	// Their row opens where they joined first, or where they are looked for.
	let last = host.people.add_test_instance().id;
	let later = good( &add( &owner , "user" , last ) )[ "id" ].clone();
	for ( filter , want ) in [
		( json!( { "search": "Kim" } ) , [ &json!( id ) , &there , &later ] ) ,
		(
			json!( { "search": "Kim" , "instance": last.to_string() } ) ,
			[ &later , &json!( id ) , &there ] ,
		) ,
	] {
		let list = owner.shell( &host , "everyone.list" , &filter );
		let places = good( &list )[ "items" ][ 0 ][ "places" ].as_array().unwrap().clone();
		assert_eq!(
			places.iter().map( |one| &one[ "account" ] ).collect::<Vec<_>>() ,
			want ,
			"{filter}"
		);
	}

	// Their next browser hears that this account has no keys.
	let read = kim.shell( &host , "owner.read" , &json!( {} ) );
	assert!( good( &read )[ "without_keys" ].as_array().unwrap().contains( &there ) , "{read}" );

	good( &kim.shell( &host , "api_keys.make" , &json!( { "name": "Script" , "accounts": [ id ] } ) ) );
	let look = owner.shell( &host , "everyone.look" , &json!( { "account": id } ) );
	let look = good( &look );
	assert_eq!( ( &look[ "id" ] , &look[ "account" ] ) , ( &json!( id ) , &json!( id ) ) );
	let places = look[ "places" ].as_array().unwrap();
	assert_eq!( places.len() , 2 );
	assert_eq!( ( &places[ 0 ][ "account" ] , &places[ 0 ][ "role" ] ) , ( &there , &json!( "admin" ) ) );
	assert_eq!( look[ "keys" ][ 0 ][ "name" ] , "Script" );
	assert!( look[ "use" ][ "used" ].is_number() && look[ "schedules" ].is_array() , "{look}" );

	// An admin gets nothing about the other instance.
	host.people.add_test_people( home , &[ "Lee".to_owned() ] );
	let link = host.people.add_test_person( home , "Ada" );
	let ada = Someone::new( &host , secret_of( &link.address ) );
	host.people.set_test_role( account( &host , home , "Ada" ).parse().unwrap() , Role::Admin );
	let look = ada.shell( &host , "everyone.look" , &json!( { "account": id } ) );
	assert_eq!( good( &look )[ "places" ] , json!( [] ) );
	assert!( good( &look )[ "pick" ].is_null() && !look.to_string().contains( &far.to_string() ) );
	let look = ada.shell( &host , "everyone.look" , &json!( { "account": there } ) );
	assert_eq!( code( &look ) , "not_found" );
}
