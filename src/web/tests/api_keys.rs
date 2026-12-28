//! Keys for scripts: what each reaches, how it ends, and what never works with one.

use std::fs;
use std::os::unix::fs::PermissionsExt as _;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::{ Value , json };
use tempfile::TempDir;

use super::client::{ Answer , send };
use super::sign_in::{ Browser , finish , secret_of };
use super::{ HOME , Host , Setup };
use crate::encryption::Uuid;
use crate::people::roles::Role;
use crate::store::API_KEYS;

const DOCS: &str = include_str!( "../../../tests/browser/repo/lambdas/docs/main" );
const TYPED: &str = "input: {type: object, properties: {count: {type: integer, minimum: 1}}, required: [count]}\n\
	output: {type: object}\ndescription: Counts\n";

fn repo() -> TempDir {
	let folder = TempDir::new().unwrap();
	let write = |name: &str , file: &str , text: &str| {
		let place = folder.path().join( name );
		fs::create_dir_all( &place ).unwrap();
		fs::write( place.join( file ) , text ).unwrap();
		fs::set_permissions( place.join( file ) , fs::Permissions::from_mode( 0o755 ) ).unwrap();
	};
	for ( name , config ) in [
		( "one" , "collections: {a: write, b: read}\nlambdas: [lambdas/docs, lambdas/typed]\n" ) ,
		( "two" , "collections: {c: write}\n" ) ,
	] {
		write( &format!( "pages/{name}" ) , "index.html" , "<!doctype html>" );
		write( &format!( "pages/{name}" ) , "config.yaml" , config );
	}
	write( "lambdas/docs" , "config.yaml" , "collections: {a: write, c: write}\n" );
	write( "lambdas/docs" , "main" , DOCS );
	write( "lambdas/typed" , "config.yaml" , TYPED );
	write( "lambdas/typed" , "main" , DOCS );
	folder
}

/// A host with two apps, and the owner's browser.
pub( super ) struct Shell {
	pub host: Host ,
	pub owner: Browser ,
	_repo: TempDir ,
}

impl Shell {
	pub fn open() -> Self {
		Self::open_with( repo() )
	}

	/// With this repo, which has the pages `one` and `two`.
	pub fn open_with( repo: TempDir ) -> Self {
		let host = finish( Host::start_from( Setup::WithLambdas , repo.path() , |_| {} ) );
		let home = *host.people.instance_names().values().next().unwrap();
		let instance = host.people.instance( home ).unwrap();
		for name in [ "a" , "b" , "c" , "d" ] {
			let text = format!( "name: {name}\nnew_docs: {{encryption: host-readable}}\n" );
			instance.collections.add( &text , &instance.database ).unwrap();
		}
		for name in [ "one" , "two" ] {
			let app = format!(
				"name: {name}\nslug: {name}\nicon: check\npages: {{/: test/pages/{name}}}\n"
			);
			host.apps.add( &app ).unwrap().unwrap();
		}
		let owner = Browser::signed_in( &host );
		Self { host , owner , _repo: repo }
	}

	pub fn home( &self ) -> Uuid {
		*self.host.people.instance_names().values().next().unwrap()
	}

	pub fn ask( &self , who: &Browser , verb: &str , input: &Value ) -> Value {
		who.send( &self.host , HOME , verb , input ).envelope()
	}

	/// The ID of a new key, and the key.
	pub fn make( &self , who: &Browser , input: Value ) -> ( String , String ) {
		let mut input = input;
		input[ "name" ] = "Script".into();
		let made = self.ask( who , "api_keys.make" , &input );
		let text = |name: &str| {
			made[ "result" ][ name ].as_str().unwrap_or_else( || panic!( "{made}" ) ).to_owned()
		};
		( text( "id" ) , text( "key" ) )
	}

	/// Someone else in the instance, with their account.
	pub fn person( &self , name: &str , role: Role ) -> ( Browser , Uuid ) {
		let link = self.host.people.add_test_person( self.home() , name );
		let browser = Browser::signed_in_with( &self.host , secret_of( &link.address ) );
		let all = self.host.people.accounts_of_instance( self.home() ).unwrap();
		let account = all.into_iter().find( |( _ , own )| own == name ).unwrap().0;
		self.host.people.set_test_role( account , role );
		( browser , account )
	}

	fn script( &self , key: &str , request: &Value ) -> Answer {
		self.script_with( key , &[] , request )
	}

	fn script_with( &self , key: &str , more: &[ ( &str , &str ) ] , request: &Value ) -> Answer {
		let bearer = format!( "Bearer {key}" );
		let mut headers = vec![ ( "Content-Type" , "application/json" ) ];
		headers.push( ( "Authorization" , &bearer ) );
		headers.extend( more );
		send( &self.host , "POST" , "/_host/api" , &headers , request.to_string().as_bytes() )
	}

	pub fn code( &self , key: &str , verb: &str , input: &Value ) -> String {
		self.script( key , &json!( { "verb": verb , "input": input } ) ).code()
	}

	fn create( &self , key: &str , collection: &str ) -> String {
		self.code( key , "docs.create" , &json!( { "collection": collection , "data": { "x": 1 } } ) )
	}
}

#[ test ]
fn a_key_reaches_what_was_ticked_and_no_more() {
	let shell = Shell::open();
	let list =
		|key: &str , name: &str| shell.code( key , "docs.list" , &json!( { "collection": name } ) );

	// Without ticks it is all that the pages of its account's apps list.
	let ( _ , all ) = shell.make( &shell.owner , json!( {} ) );
	let codes = [ "a" , "b" , "c" , "d" ].map( |name| ( shell.create( &all , name ) , list( &all , name ) ) );
	let own = |write: &str , read: &str| ( write.to_owned() , read.to_owned() );
	assert_eq!(
		codes ,
		[ own( "" , "" ) , own( "not_allowed" , "" ) , own( "" , "" ) , own( "not_listed" , "not_listed" ) ]
	);

	// What is ticked never gives more than there is.
	let ticks = json!( { "collections": { "a": false , "b": true , "d": true } , "lambdas": [] } );
	let ( _ , some ) = shell.make( &shell.owner , ticks );
	let codes = [ "a" , "b" , "c" , "d" ].map( |name| ( shell.create( &some , name ) , list( &some , name ) ) );
	assert_eq!(
		codes ,
		[
			own( "not_allowed" , "" ) ,
			own( "not_allowed" , "" ) ,
			own( "not_listed" , "not_listed" ) ,
			own( "not_listed" , "not_listed" ) ,
		]
	);
	// By the UUID of a collection, in a query and through a lambda it is the same.
	let instance = shell.host.people.instance( shell.home() ).unwrap();
	let other = instance.collections.find( "c" ).unwrap().id.to_string();
	assert_eq!( list( &some , &other ) , "not_listed" );
	assert_eq!( shell.code( &some , "docs.query" , &json!( { "collection": "c" } ) ) , "not_listed" );
	let request = json!( { "verb": "docs.list" , "input": { "collection": "c" } } );
	let through =
		json!( { "lambda": "test/lambdas/docs" , "input": { "requests": [ request ] } } );
	assert_eq!( shell.code( &some , "lambdas.call" , &through ) , "not_listed" );
	// Only the lambda's own list counts inside of it, as for a page.
	assert_eq!( shell.code( &all , "lambdas.call" , &through ) , "" );

	// One for an app has only that.
	let apps = shell.host.apps.in_instance( shell.home() );
	let two = apps.iter().find( |( _ , name , _ )| name == "two" ).unwrap().0.to_string();
	let ( _ , key ) = shell.make( &shell.owner , json!( { "app": two } ) );
	assert_eq!(
		( shell.create( &key , "a" ) , shell.create( &key , "c" ) ) ,
		( "not_listed".into() , String::new() )
	);

	// A lambda by its full name or by its UUID.
	let described = shell.script( &all , &json!( { "verb": "lambdas.describe" } ) ).envelope();
	let items = described[ "result" ][ "items" ].as_array().unwrap();
	assert_eq!( items.len() , 2 , "{described}" );
	let id = items[ 1 ][ "id" ].as_str().unwrap();
	assert_eq!(
		( &items[ 1 ][ "name" ] , &items[ 1 ][ "description" ] ) ,
		( &json!( "test/lambdas/typed" ) , &json!( "Counts" ) )
	);
	let ( _ , by_id ) = shell.make( &shell.owner , json!( { "lambdas": [ id ] } ) );
	for name in [ id , "test/lambdas/typed" ] {
		let input = json!( { "lambda": name , "input": { "count": 1 , "requests": [] } } );
		assert_eq!( shell.code( &by_id , "lambdas.call" , &input ) , "" , "{name}" );
	}
	assert_eq!( shell.code( &by_id , "lambdas.call" , &through ) , "not_listed" );
}

#[ test ]
fn a_call_that_does_not_fit_is_not_made() {
	let shell = Shell::open();
	let ( _ , key ) = shell.make( &shell.owner , json!( {} ) );
	for ( input , field ) in [
		( json!( { "count": 0 , "requests": [] } ) , "input.count" ) ,
		( json!( { "count": "1" } ) , "input.count" ) ,
		( json!( [] ) , "input" ) ,
		( json!( {} ) , "input.count" ) ,
	] {
		let sent = json!( { "lambda": "test/lambdas/typed" , "input": input } );
		for verb in [ "lambdas.call" , "lambdas.start" ] {
			let answer =
				shell.script( &key , &json!( { "verb": verb , "input": sent } ) ).envelope();
			let error = &answer[ "error" ];
			assert_eq!(
				( &error[ "code" ] , &error[ "details" ][ "field" ] ) ,
				( &json!( "bad_input" ) , &json!( field ) ) ,
				"{answer}"
			);
		}
	}
}

#[ test ]
fn what_the_account_loses_the_key_loses_at_once() {
	let shell = Shell::open();
	let ( ada , account ) = shell.person( "Ada" , Role::User );
	let ( _ , key ) = shell.make( &ada , json!( {} ) );
	assert_eq!( shell.create( &key , "a" ) , "" );

	shell.host.people.set_test_role( account , Role::Viewer );
	assert_eq!( shell.create( &key , "a" ) , "read_only" );
	assert_eq!( shell.code( &key , "docs.list" , &json!( { "collection": "a" } ) ) , "" );
	shell.host.people.set_test_role( account , Role::User );

	// An app that is off for them is off for their key.
	let apps = shell.host.apps.in_instance( shell.home() );
	let one = apps.iter().find( |( _ , name , _ )| name == "one" ).unwrap().0.to_string();
	let home = shell.home().to_string();
	let off = |ids: Value| {
		let input = json!( { "instance": home , "app": one , "is_limited": false , "people": [] , "groups": [] , "off": ids } );
		assert_eq!( shell.ask( &shell.owner , "app_rights.save" , &input )[ "error" ] , Value::Null );
	};
	off( json!( [ account.to_string() ] ) );
	assert_eq!(
		( shell.create( &key , "a" ) , shell.create( &key , "c" ) ) ,
		( "not_listed".into() , String::new() )
	);
	off( json!( [] ) );
	assert_eq!( shell.create( &key , "a" ) , "" );

	let set_end = |day: Value| {
		let input = json!( { "instance": home , "account": account.to_string() , "ends": day } );
		assert_eq!( shell.ask( &shell.owner , "members.set_end" , &input )[ "error" ] , Value::Null );
	};
	set_end( json!( "2020-01-01" ) );
	assert_eq!( shell.create( &key , "a" ) , "place_ended" );
	set_end( Value::Null );
	assert_eq!( shell.create( &key , "a" ) , "" );

	let input = json!( { "instance": home , "account": account.to_string() } );
	assert_eq!( shell.ask( &shell.owner , "members.remove" , &input )[ "error" ] , Value::Null );
	assert_eq!( shell.create( &key , "a" ) , "key_ended" );
	let left = shell.host.people.database().view( |tx| tx.all::<Value>( API_KEYS ) ).unwrap();
	assert!( left.is_empty() , "{left:?}" );
}

#[ test ]
fn keys_end_and_start_again() {
	let shell = Shell::open();
	let ( id , key ) = shell.make( &shell.owner , json!( {} ) );
	let listed = || shell.ask( &shell.owner , "api_keys.list" , &json!( {} ) )[ "result" ][ "items" ].take();
	assert_eq!( listed()[ 0 ][ "used_at" ] , Value::Null );
	assert_eq!( shell.create( &key , "a" ) , "" );
	assert!( listed()[ 0 ][ "used_at" ].is_string() );
	// Nowhere is the key itself.
	let secret = key.rsplit( '.' ).next().unwrap();
	assert!( !listed().to_string().contains( secret ) );

	// Its time is over, and then it has more.
	let save = |ends: &str| {
		let place = id.parse::<Uuid>().unwrap();
		shell.host
			.people
			.database()
			.update( |tx| {
				let mut found: Value = tx.get( API_KEYS , place.as_bytes() )?.unwrap();
				found[ "ends" ] = ends.into();
				tx.put( API_KEYS , place.as_bytes() , &found )
			})
			.unwrap();
	};
	save( "2020-01-01T00:00:00Z" );
	assert_eq!( shell.create( &key , "a" ) , "key_ended" );
	assert_eq!( listed()[ 0 ][ "is_over" ] , true );
	assert_eq!(
		shell.ask( &shell.owner , "api_keys.extend" , &json!( { "id": id } ) )[ "error" ] ,
		Value::Null
	);
	assert_eq!( shell.create( &key , "a" ) , "" );

	// Nobody else can see, extend or stop it.
	let ( ada , _ ) = shell.person( "Ada" , Role::InstanceAdmin );
	assert_eq!( shell.ask( &ada , "api_keys.list" , &json!( {} ) )[ "result" ][ "items" ] , json!( [] ) );
	for verb in [ "api_keys.extend" , "api_keys.stop" ] {
		assert_eq!( shell.ask( &ada , verb , &json!( { "id": id } ) )[ "error" ][ "code" ] , "not_found" );
	}
	assert_eq!(
		shell.ask( &shell.owner , "api_keys.stop" , &json!( { "id": id } ) )[ "error" ] ,
		Value::Null
	);
	assert_eq!( shell.create( &key , "a" ) , "key_ended" );

	// The day that is picked is the last one, and one that is over is none.
	for ( day , good ) in
		[ ( "never" , true ) , ( "2999-01-01" , true ) , ( "2020-01-01" , false ) , ( "soon" , false ) ]
	{
		let made =
			shell.ask( &shell.owner , "api_keys.make" , &json!( { "name": "x" , "ends": day } ) );
		assert_eq!( made[ "error" ].is_null() , good , "{day}: {made}" );
	}
}

#[ test ]
fn a_key_works_in_one_way_only() {
	let shell = Shell::open();
	let ( _ , key ) = shell.make( &shell.owner , json!( {} ) );
	let body = json!( { "verb": "docs.list" , "input": { "collection": "a" } } );
	assert_eq!( shell.script( &key , &body ).code() , "" );
	// As a cookie, with one beside it, in the body, and in the address.
	let as_cookie = format!( "__Host-lambda={key}" );
	let json = ( "Content-Type" , "application/json" );
	let post = |path: &str , headers: &[ ( &str , &str ) ] , body: &Value| {
		send( &shell.host , "POST" , path , headers , body.to_string().as_bytes() ).code()
	};
	assert_eq!( post( "/_host/api" , &[ json , ( "Cookie" , &as_cookie ) ] , &body ) , "not_sealed" );
	let beside = shell.owner.cookie_header();
	assert_eq!( shell.script_with( &key , &[ ( "Cookie" , &beside ) ] , &body ).code() , "not_sealed" );
	let mut inside = body.clone();
	inside[ "key" ] = key.clone().into();
	assert_eq!( post( "/_host/api" , &[ json ] , &inside ) , "not_sealed" );
	assert_eq!( post( &format!( "/_host/api?key={key}" ) , &[ json ] , &body ) , "not_signed_in" );
	// Another site.
	let from = [ ( "Origin" , "https://elsewhere.example" ) ];
	assert_eq!( shell.script_with( &key , &from , &body ).code() , "wrong_origin" );
	// Where only lambdas are.
	let bearer = format!( "Bearer {key}" );
	let headers = [ json , ( "Authorization" , bearer.as_str() ) ];
	let answer =
		shell.host.send_as_lambda( "POST" , "/_host/api" , &headers , body.to_string().as_bytes() );
	assert_eq!( answer.code() , "key_expired" );
	// None that opens the shell.
	for verb in [ "session.me" , "members.list" , "api_keys.make" , "releases.list" ] {
		assert_eq!( shell.code( &key , verb , &json!( {} ) ) , "key_not_allowed" , "{verb}" );
	}
}

#[ test ]
fn wrong_keys_all_get_the_same_answer_and_are_counted() {
	let shell = Shell::open();
	let ( _ , key ) = shell.make( &shell.owner , json!( {} ) );
	let ( start , secret ) = key.rsplit_once( '.' ).unwrap();
	let ( scope , id ) = start.split_once( '.' ).unwrap();
	let other = Uuid::random();
	let mut wrong = vec![
		"x".to_owned() ,
		format!( "{scope}.{other}.{secret}" ) ,
		format!( "{other}.{id}.{secret}" ) ,
		format!( "{start}.{}" , URL_SAFE_NO_PAD.encode( [ 7; 32 ] ) ) ,
	];
	wrong.resize_with( 200 , || crate::keys::Credential::new( scope ).reveal() );
	let mut answers = Vec::new();
	for key in &wrong {
		let mut answer = shell
			.script( key , &json!( { "verb": "docs.list" , "input": { "collection": "a" } } ) )
			.envelope();
		answers.push( answer[ "error" ].take() );
	}
	// Signing in at the start of this test was a try too.
	let refused = answers.iter().position( |answer| answer[ "code" ] == "too_many_requests" ).unwrap();
	assert!( ( 50..=shell.host.settings.sign_in_tries as usize ).contains( &refused ) , "{refused}" );
	assert_eq!( answers[ 0 ][ "code" ] , "key_ended" );
	assert!( answers[ ..refused ].iter().all( |answer| *answer == answers[ 0 ] ) );
	assert!( answers[ refused.. ].iter().all( |answer| answer[ "code" ] == "too_many_requests" ) );
	// A good one is not slower for that.
	assert_eq!( shell.create( &key , "a" ) , "" );
}

#[ test ]
fn a_key_for_several_accounts_says_which() {
	let shell = Shell::open();
	let id = Uuid::random().to_string();
	let input = json!( { "id": id , "name": "Second" , "instance": shell.home().to_string() } );
	assert_eq!( shell.ask( &shell.owner , "accounts.make" , &input )[ "error" ] , Value::Null );
	// It has to be said while the key is made too.
	let made = shell.ask( &shell.owner , "api_keys.make" , &json!( { "name": "x" } ) );
	assert_eq!( made[ "error" ][ "details" ][ "field" ] , "accounts" );
	let choices = shell.ask( &shell.owner , "api_keys.choices" , &json!( {} ) );
	let all = choices[ "result" ][ "accounts" ].as_array().unwrap();
	let all: Vec<_> = all.iter().map( |one| one[ "id" ].clone() ).collect();
	assert_eq!( all.len() , 2 );
	let ( _ , key ) = shell.make( &shell.owner , json!( { "accounts": all } ) );
	assert!( key.starts_with( "host." ) );
	let me = |account: Value| {
		let answer = shell.script( &key , &json!( { "verb": "people.me" , "account": account } ) );
		( answer.code() , answer.envelope()[ "result" ][ "id" ].take() )
	};
	assert_eq!( me( Value::Null ).0 , "needs_account" );
	assert_eq!( me( Uuid::random().to_string().into() ).0 , "key_not_allowed" );
	for account in all {
		assert_eq!( me( account.clone() ) , ( String::new() , account ) );
	}
	// Nobody makes one for the account of somebody else.
	let ( ada , _ ) = shell.person( "Ada" , Role::Admin );
	let made = shell.ask( &ada , "api_keys.make" , &json!( { "name": "x" , "accounts": [ id ] } ) );
	assert_eq!( made[ "error" ][ "code" ] , "bad_input" );
}

#[ test ]
fn a_key_that_only_reads_releases() {
	let shell = Shell::open();
	let ( _ , key ) = shell.make( &shell.owner , json!( { "only_releases": true } ) );
	assert_eq!( shell.code( &key , "releases.list" , &json!( {} ) ) , "" );
	for verb in [ "host.describe" , "docs.list" , "releases.go_back" ] {
		assert_eq!(
			shell.code( &key , verb , &json!( { "collection": "a" } ) ) ,
			"key_not_allowed" ,
			"{verb}"
		);
	}
	let ( ada , _ ) = shell.person( "Ada" , Role::InstanceAdmin );
	let made = shell.ask( &ada , "api_keys.make" , &json!( { "name": "x" , "only_releases": true } ) );
	assert_eq!( made[ "error" ][ "code" ] , "not_allowed" );
}

#[ test ]
fn a_service_account_is_nobody() {
	let shell = Shell::open();
	let ( ada , ada_account ) = shell.person( "Ada" , Role::InstanceAdmin );
	let home = shell.home().to_string();
	let make = |who: &Browser , role: &str| {
		let input = json!( { "instance": home , "name": "Robot" , "role": role } );
		shell.ask( who , "service_accounts.make" , &input )
	};
	assert_eq!( make( &ada , "owner" )[ "error" ][ "code" ] , "role_too_low" );
	let made = make( &ada , "user" );
	let account = made[ "result" ][ "id" ].as_str().unwrap_or_else( || panic!( "{made}" ) ).to_owned();
	let ( id , key ) = shell.make( &ada , json!( { "service": account } ) );
	assert_eq!( shell.create( &key , "a" ) , "" );
	let me = shell.script( &key , &json!( { "verb": "people.me" } ) ).envelope();
	assert_eq!( me[ "result" ][ "name" ] , "Robot" );

	// Nobody can be it, and only those who manage the instance see its keys.
	let of = json!( { "instance": home , "account": account } );
	assert_eq!( shell.ask( &shell.owner , "members.make_link" , &of )[ "error" ][ "code" ] , "not_possible" );
	let ( ben , _ ) = shell.person( "Ben" , Role::Admin );
	for verb in [ "api_keys.list" , "api_keys.make" ] {
		let input = json!( { "service": account , "name": "x" } );
		assert_eq!( shell.ask( &ben , verb , &input )[ "error" ][ "code" ] , "role_too_low" );
	}
	// A person is no service account.
	let input = json!( { "service": ada_account.to_string() , "name": "x" } );
	assert_eq!( shell.ask( &shell.owner , "api_keys.make" , &input )[ "error" ][ "code" ] , "not_found" );

	// It stays when its maker leaves, and ends when it is removed.
	let input = json!( { "instance": home , "account": ada_account.to_string() } );
	assert_eq!( shell.ask( &shell.owner , "members.remove" , &input )[ "error" ] , Value::Null );
	assert_eq!( shell.create( &key , "a" ) , "" );
	let stop = json!( { "id": id , "service": account } );
	assert_eq!( shell.ask( &shell.owner , "api_keys.stop" , &stop )[ "error" ] , Value::Null );
	assert_eq!( shell.create( &key , "a" ) , "key_ended" );
	assert_eq!( shell.ask( &shell.owner , "members.remove" , &of )[ "error" ] , Value::Null );
}

#[ test ]
fn undo_keeps_a_key_and_its_owner_apart() {
	let shell = Shell::open();
	let opened = shell.ask( &shell.owner , "session.open_page" , &json!( { "path": "/one" } ) );
	let page = opened[ "result" ][ "key" ].as_str().unwrap();
	let ask = |verb: &str| {
		let body = super::line::with_key(
			&json!( { "verb": verb , "input": { "direction": "undo" } } ).to_string() ,
			page ,
		);
		shell.owner.ask( &shell.host , &[ ( "Origin" , HOME ) ] , &body ).envelope()
	};
	let ( _ , key ) = shell.make( &shell.owner , json!( {} ) );
	let ( _ , other ) = shell.make( &shell.owner , json!( {} ) );
	assert_eq!( shell.create( &key , "a" ) , "" );
	// The person at the page did not do that, so Ctrl+Z does not reach it.
	assert_eq!( ask( "actions.next" )[ "error" ][ "code" ] , "nothing_to_undo" );
	assert_eq!( shell.code( &other , "actions.undo" , &json!( {} ) ) , "nothing_to_undo" );
	// What it did can be undone with the key itself.
	assert_eq!( shell.code( &key , "actions.undo" , &json!( {} ) ) , "" );
	assert_eq!( shell.code( &key , "actions.redo" , &json!( {} ) ) , "" );
	// The history has it, with the name of the key.
	let seen = ask( "actions.list" );
	assert_eq!( seen[ "result" ][ "items" ][ 0 ][ "browser" ] , "Script" , "{seen}" );
}

#[ test ]
fn files_go_both_ways() {
	let shell = Shell::open();
	let ( _ , key ) = shell.make( &shell.owner , json!( {} ) );
	let ( _ , narrow ) = shell.make( &shell.owner , json!( { "collections": { "c": true } } ) );
	let made = json!( { "verb": "docs.create" , "input": { "collection": "a" , "data": {} } } );
	let doc = shell.script( &key , &made ).envelope()[ "result" ][ "id" ].as_str().unwrap().to_owned();
	let about =
		json!( { "collection": "a" , "doc": doc , "name": "a.txt" , "type": "text/plain" } );
	let about = URL_SAFE_NO_PAD.encode( about.to_string() );
	// Larger than anything a stranger can send.
	let contents = vec![ b'x'; 3_000_000 ];
	let post = |key: &str| {
		let bearer = format!( "Bearer {key}" );
		let headers = [ ( "Authorization" , &*bearer ) , ( "Host-File" , &*about ) ];
		send( &shell.host , "POST" , "/_host/file" , &headers , &contents )
	};
	let sent = post( &key ).envelope();
	let id = sent[ "result" ][ "id" ].as_str().unwrap_or_else( || panic!( "{sent}" ) );
	let get = |key: &str| {
		let bearer = format!( "Bearer {key}" );
		send( &shell.host , "GET" , &format!( "/_host/file/{id}" ) , &[ ( "Authorization" , &bearer ) ] , b"" )
	};
	assert!( get( &key ).body == contents );
	assert_ne!( get( &narrow ).status , 200 );
	assert_ne!( get( "x" ).status , 200 );
	assert_ne!( send( &shell.host , "GET" , &format!( "/_host/file/{id}" ) , &[] , b"" ).status , 200 );
}
