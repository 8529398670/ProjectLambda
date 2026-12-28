//! What an app and the host tell people, from the page that sends it to what a push service gets.

use std::path::Path;
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use jiff::{ SignedDuration , Timestamp };
use serde_json::{ Value , json };

use super::accounts::Someone;
use super::sign_in::{ Browser , finish , link , secret_of };
use super::{ HOME , Host , Setup };
use crate::config::{ Hidden , Sender };
use crate::notices::carry::Carried;
use crate::notices::tests::Got;
use crate::people::roles::Role;

/// The owner, and Kim, who both have the app open.
struct Two {
	host: Host ,
	owner: Someone ,
	kim: Someone ,
	kim_id: String ,
	owner_id: String ,
}

impl Two {
	fn new() -> Self {
		Self::with( 60 )
	}

	fn with( from_one_app: u64 ) -> Self {
		let host = finish( Host::start_with( Setup::New , |settings| {
			settings.notifications.from_one_app = from_one_app;
			settings.notifications.senders.push( Sender {
				kind: "pushover".to_owned() ,
				address: "https://api.example.com".to_owned() ,
				token: Hidden::new( "token".to_owned() ) ,
				user: Hidden::new( String::new() ) ,
			});
		}));
		let id = *host.people.instance_names().values().next().unwrap();
		let instance = host.people.instance( id ).unwrap();
		for name in [ "cards" , "notes" , "reports" ] {
			let text = format!( "name: {name}\nnew_docs: {{encryption: host-readable}}\n" );
			instance.collections.add( &text , &instance.database ).unwrap();
		}
		let app = include_str!( "../../../tests/browser/app.yaml" );
		host.apps.add( app ).unwrap().unwrap();
		let owner = Someone::new( &host , &link( &host ) );
		let kim = host.people.add_test_person( id , "Kim" );
		let kim = Someone::new( &host , secret_of( &kim.address ) );
		let id_of = |who: &Someone| {
			who.page( &host , "people.me" , &json!( {} ) )[ "result" ][ "id" ].as_str().unwrap().to_owned()
		};
		let ( owner_id , kim_id ) = ( id_of( &owner ) , id_of( &kim ) );
		Self { host , owner , kim , kim_id , owner_id }
	}

	fn send( &self , who: &Someone , input: Value ) -> Value {
		who.page( &self.host , "notices.send" , &input )
	}

	/// The titles in the list of somebody, with the newest first.
	fn list( &self , who: &Someone ) -> Vec<String> {
		let all = who.shell( &self.host , "notices.list" , &json!( {} ) );
		let all = all[ "result" ][ "items" ].as_array().unwrap_or_else( || panic!( "{all}" ) );
		all.iter().map( |one| one[ "title" ].as_str().unwrap().to_owned() ).collect()
	}

	fn unread( &self , who: &Someone ) -> u64 {
		who.shell( &self.host , "notices.count" , &json!( {} ) )[ "result" ][ "unread" ].as_u64().unwrap()
	}

	fn heard( &self ) -> Vec<Got> {
		self.heard_at( Timestamp::now() )
	}

	fn heard_at( &self , now: Timestamp ) -> Vec<Got> {
		self.host.notices.send_due( now ).unwrap();
		self.host.postman.heard()
	}

	fn push( &self , who: &Browser , name: &str ) -> Value {
		who.send( &self.host , HOME , "devices.push" , &device( name ) ).envelope()
	}
}

/// What a browser says of itself.
fn device( name: &str ) -> Value {
	let secret = p256::SecretKey::from_slice( &[ 7; 32 ] ).unwrap();
	json!( {
		"endpoint": endpoint( name ) ,
		"public": URL_SAFE_NO_PAD.encode( p256::elliptic_curve::sec1::ToSec1Point::to_sec1_point( &secret.public_key() , false ).as_bytes() ) ,
		"auth": URL_SAFE_NO_PAD.encode( [ 9; 16 ] ) ,
	})
}

fn endpoint( name: &str ) -> String {
	format!( "https://web.push.apple.com/{name}" )
}

fn no_error( answer: &Value ) -> &Value {
	assert_eq!( answer[ "error" ] , Value::Null , "{answer}" );
	&answer[ "result" ]
}

fn code( answer: &Value ) -> &str {
	answer[ "error" ][ "code" ].as_str().unwrap_or_default()
}

#[ test ]
fn from_a_page_to_a_phone() {
	let two = Two::new();
	let card = json!( { "to": two.kim_id , "title": "Card due" , "text": "Buy milk" , "link": "/card/k7" } );
	// With nothing set up it is in the list.
	assert_eq!( no_error( &two.send( &two.owner , card.clone() ) )[ "senders" ] , json!( [] ) );
	assert_eq!( ( two.list( &two.kim ) , two.unread( &two.kim ) ) , ( vec![ "Test: Card due".to_owned() ] , 1 ) );
	assert!( two.list( &two.owner ).is_empty() && two.heard().is_empty() );

	no_error( &two.push( &two.kim.browser , "kim" ) );
	let choose = json!( { "pushover": "kims-key" } );
	no_error( &two.kim.shell( &two.host , "notices.choose" , &choose ) );
	assert_eq!( no_error( &two.send( &two.owner , card ) )[ "senders" ] , json!( [ "device" , "pushover" ] ) );
	let heard = two.heard();
	assert_eq!(
		heard.iter().map( |one| &one.to[ .. ] ).collect::<Vec<_>>() ,
		[ &endpoint( "kim" )[ .. ] , "pushover kims-key" ]
	);
	let shown: Value = serde_json::from_str( &heard[ 0 ].text ).unwrap();
	assert_eq!( shown[ "web_push" ] , 8030 );
	let shown = &shown[ "notification" ];
	assert_eq!(
		( &shown[ "title" ] , &shown[ "body" ] , &shown[ "app_badge" ] ) ,
		( &json!( "Test: Card due" ) , &json!( "Buy milk" ) , &json!( "2" ) )
	);
	let link = shown[ "navigate" ].as_str().unwrap();
	assert_eq!( heard[ 1 ].text , format!( "Test: Card due|Buy milk|{link}" ) );
	assert!( two.heard().is_empty() , "one was sent twice" );

	// A tap opens the view, with the account that it was for, and is read on every device.
	let id = link.strip_prefix( &format!( "{HOME}/_host/notices/" ) ).unwrap();
	assert_eq!(
		code( &two.owner.shell( &two.host , "notices.open" , &json!( { "id": id } ) ) ) ,
		"not_found"
	);
	let opened = two.kim.shell( &two.host , "notices.open" , &json!( { "id": id } ) );
	assert_eq!(
		*no_error( &opened ) ,
		json!( { "path": "/test/card/k7" , "account": two.kim_id , "app": opened[ "result" ][ "app" ] } )
	);
	assert_eq!( two.unread( &two.kim ) , 1 );
	no_error( &two.kim.shell( &two.host , "notices.read" , &json!( { "all": true } ) ) );
	assert_eq!( two.unread( &two.kim ) , 0 );

	// What was read before it was sent is not sent.
	no_error( &two.send( &two.owner , json!( { "to": two.kim_id , "title": "Late" } ) ) );
	no_error( &two.kim.shell( &two.host , "notices.read" , &json!( { "all": true } ) ) );
	assert!( two.heard().is_empty() );
}

#[ test ]
fn only_who_may_know() {
	let two = Two::new();
	let mine =
		json!( { "collection": "cards" , "id": "mine" , "create": true , "fields": { "n": 1 } } );
	no_error( &two.owner.page( &two.host , "docs.set" , &mine ) );
	let about = |who: &str| json!( { "to": [ who , "me" ] , "title": "Hi" , "doc": { "collection": "cards" , "id": "mine" } } );
	no_error( &two.push( &two.kim.browser , "kim" ) );
	let answer = two.send( &two.owner , about( &two.kim_id ) );
	// Kim cannot read it, and the answer does not say so.
	assert_eq!( *no_error( &answer ) , json!( { "senders": [] } ) );
	assert_eq!( ( two.list( &two.kim ).len() , two.list( &two.owner ).len() ) , ( 0 , 1 ) );
	assert_eq!( code( &two.send( &two.kim , about( &two.owner_id ) ) ) , "not_found" );

	// Nobody has this ID, and that is no news either.
	let nobody = json!( { "to": "0b0e0d0c-0000-4000-8000-000000000000" , "title": "Hi" } );
	assert_eq!( *no_error( &two.send( &two.owner , nobody ) ) , json!( { "senders": [] } ) );

	// Between the sending and the bringing the right can go.
	no_error( &two.send( &two.owner , json!( { "to": two.kim_id , "title": "Hi" } ) ) );
	let instance = *two.host.people.instance_names().values().next().unwrap();
	let app = two.host.apps.in_instance( instance )[ 0 ].0;
	let nobody = json!( { "app": app.to_string() , "instance": instance.to_string() , "is_limited": true } );
	no_error( &two.owner.shell( &two.host , "app_rights.save" , &nobody ) );
	assert!( two.heard().is_empty() );
	let again = json!( { "to": two.kim_id , "title": "Hi" } );
	assert_eq!( *no_error( &two.send( &two.owner , again ) ) , json!( { "senders": [] } ) );
}

#[ test ]
fn what_is_refused() {
	let two = Two::new();
	for ( input , field ) in [
		( json!( {} ) , "title" ) ,
		( json!( { "title": " " } ) , "title" ) ,
		( json!( { "title": "a".repeat( 251 ) } ) , "title" ) ,
		( json!( { "title": "a" , "link": "https://example.com" } ) , "link" ) ,
		( json!( { "title": "a" , "link": "//example.com" } ) , "link" ) ,
		( json!( { "title": "a" , "link": "/../_host/keys" } ) , "link" ) ,
		( json!( { "title": "a" , "link": "/_host/keys" } ) , "link" ) ,
		( json!( { "title": "a" , "link": "/~other/x" } ) , "link" ) ,
		( json!( { "title": "a" , "urgency": "very" } ) , "urgency" ) ,
		( json!( { "title": "a" , "until": "soon" } ) , "until" ) ,
		( json!( { "title": "a" , "to": "Kim" } ) , "to" ) ,
		( json!( { "title": "a" , "doc": "mine" } ) , "doc" ) ,
	] {
		let answer = two.send( &two.owner , input.clone() );
		assert_eq!(
			( code( &answer ) , &answer[ "error" ][ "details" ][ "field" ] ) ,
			( "bad_input" , &json!( field ) ) ,
			"{input}: {answer}"
		);
	}
	let mut far = device( "a" );
	for bad in [ "https://example.com/a" , "https://127.0.0.1/a" , "http://web.push.apple.com/a" ] {
		far[ "endpoint" ] = bad.into();
		let answer = two.kim.shell( &two.host , "devices.push" , &far );
		assert_eq!( code( &answer ) , "bad_input" , "{bad}" );
	}
	// Somebody who can only look sends nothing to anybody.
	two.host.people.set_test_role( two.kim_id.parse().unwrap() , Role::Viewer );
	assert_eq!(
		code( &two.send( &two.kim , json!( { "to": two.owner_id , "title": "Hi" } ) ) ) ,
		"read_only"
	);
	assert_eq!( two.list( &two.kim ) , Vec::<String>::new() );
}

#[ test ]
fn one_app_cannot_flood_anybody() {
	let two = Two::with( 3 );
	no_error( &two.push( &two.kim.browser , "kim" ) );
	let send = |at: usize| {
		two.send( &two.owner , json!( { "to": two.kim_id , "title": format!( "{at}" ) } ) )
	};
	for at in 0..30 {
		let want = if at < 3 { json!( [ "device" ] ) } else { json!( [] ) };
		assert_eq!( no_error( &send( at ) )[ "senders" ] , want , "{at}" );
	}
	assert_eq!( code( &send( 30 ) ) , "too_many_requests" );
	assert_eq!( ( two.heard().len() , two.unread( &two.kim ) ) , ( 3 , 30 ) );
}

#[ test ]
fn a_text_of_ten_thousand_emoji() {
	let two = Two::new();
	no_error( &two.push( &two.kim.browser , "kim" ) );
	no_error( &two.kim.shell( &two.host , "notices.choose" , &json!( { "pushover": "kims-key" } ) ) );
	let text = "🦋".repeat( 10_000 );
	no_error( &two.send(
		&two.owner ,
		json!( { "to": two.kim_id , "title": "🌸".repeat( 200 ) , "text": text } ) ,
	));
	let heard = two.heard();
	// A push service takes 4096 bytes with the seal, and Pushover 1024 characters.
	assert!( heard[ 0 ].text.len() < 4000 , "{}" , heard[ 0 ].text.len() );
	let shown: Value = serde_json::from_str( &heard[ 0 ].text ).unwrap();
	let body = shown[ "notification" ][ "body" ].as_str().unwrap();
	assert!( body.starts_with( "🦋🦋🦋" ) && body.ends_with( "🦋…" ) );
	assert_eq!( heard[ 1 ].text.split( '|' ).nth( 1 ).unwrap().chars().count() , 1024 );
	let all = two.kim.shell( &two.host , "notices.list" , &json!( {} ) );
	assert_eq!( all[ "result" ][ "items" ][ 0 ][ "text" ] , json!( text ) );
}

#[ test ]
fn a_newer_one_takes_the_place() {
	let two = Two::new();
	no_error( &two.push( &two.kim.browser , "kim" ) );
	for title in [ "First" , "Second" ] {
		no_error( &two.send(
			&two.owner ,
			json!( { "to": two.kim_id , "title": title , "tag": "card:k7" } ) ,
		));
	}
	assert_eq!( ( two.list( &two.kim ) , two.unread( &two.kim ) ) , ( vec![ "Test: Second".to_owned() ] , 1 ) );
	let heard = two.heard();
	assert!( heard.len() == 1 && heard[ 0 ].text.contains( "Second" ) , "{heard:?}" );
}

#[ test ]
fn what_somebody_chose() {
	let two = Two::new();
	no_error( &two.push( &two.kim.browser , "kim" ) );
	let send = |urgency: &str| {
		let sent = two.send(
			&two.owner ,
			json!( { "to": two.kim_id , "title": "Hi" , "urgency": urgency } ) ,
		);
		no_error( &sent )[ "senders" ].as_array().unwrap().len()
	};
	let choose = |input: Value| two.kim.shell( &two.host , "notices.choose" , &input );
	let shown = two.kim.shell( &two.host , "notices.choices" , &json!( {} ) );
	let shown = no_error( &shown );
	let ( app , device ) = ( &shown[ "apps" ][ 0 ][ "id" ] , &shown[ "devices" ][ 0 ][ "id" ] );
	assert_eq!(
		( &shown[ "can_push" ] , &shown[ "devices" ][ 0 ][ "is_this" ] ) ,
		( &json!( true ) , &json!( true ) )
	);
	assert!( !shown.to_string().contains( "web.push" ) , "it says where to send to" );

	no_error( &choose( json!( { "of": app , "sender": device , "lowest": "high" } ) ) );
	assert_eq!( [ "low" , "normal" , "high" ].map( send ) , [ 0 , 0 , 1 ] );
	no_error( &choose( json!( { "of": app , "sender": device , "lowest": "low" } ) ) );
	no_error( &choose( json!( { "quiet": { "from": "00:00" , "to": "23:59" , "zone": "UTC" } } ) ) );
	// The last minute of the day is not quiet.
	if !Timestamp::now().to_string().contains( "T23:59" ) {
		assert_eq!( [ "low" , "normal" , "high" ].map( send ) , [ 0 , 0 , 1 ] );
	}
	no_error( &choose( json!( { "quiet": false } ) ) );
	assert_eq!( send( "low" ) , 1 );

	// They look at the app now.
	let looks = |looks: bool| {
		let input = json!( { "app": app , "looks": looks } );
		no_error( &two.kim.shell( &two.host , "notices.count" , &input ) );
	};
	looks( true );
	assert_eq!( send( "high" ) , 0 );
	no_error( &choose( json!( { "also_looking": true } ) ) );
	assert_eq!( send( "high" ) , 1 );
	no_error( &choose( json!( { "also_looking": false } ) ) );
	looks( false );
	assert_eq!( send( "high" ) , 1 );

	for bad in [
		json!( { "quiet": { "from": "25:00" , "to": "07:00" , "zone": "UTC" } } ) ,
		json!( { "quiet": { "from": "22:00" , "to": "07:00" , "zone": "Nowhere" } } ) ,
		json!( { "of": app , "sender": device , "lowest": "some" } ) ,
		json!( { "pushover": "a key\nurl = b" } ) ,
	] {
		assert_eq!( code( &choose( bad.clone() ) ) , "bad_input" , "{bad}" );
	}
	let other = json!( { "of": app , "sender": two.kim_id , "lowest": "low" } );
	assert_eq!( code( &choose( other ) ) , "not_found" );
}

#[ test ]
fn a_service_that_is_down_and_a_host_that_stops() {
	let two = Two::with( 1000 );
	no_error( &two.push( &two.kim.browser , "kim" ) );
	two.host.postman.say( Some( Carried::NotNow( "down".to_owned() ) ) );
	for at in 0..100 {
		no_error(
			&two.send( &two.owner , json!( { "to": two.kim_id , "title": format!( "{at:03}" ) } ) ) ,
		);
	}
	let now = Timestamp::now();
	assert!( two.heard_at( now ).is_empty() );
	let Two { host , .. } = two;
	let host = host.restart( &Path::new( env!( "CARGO_MANIFEST_DIR" ) ).join( "tests/browser/repo" ) );
	let later = |after: i64| {
		host.notices.send_due( now + SignedDuration::from_secs( after ) ).unwrap();
		host.postman.heard().len()
	};
	// It waits a minute first, and then each goes out once.
	assert_eq!( [ 30 , 61 , 3600 ].map( later ) , [ 0 , 100 , 0 ] );
}

#[ test ]
fn it_is_tried_again_and_then_given_up() {
	let two = Two::new();
	no_error( &two.push( &two.kim.browser , "kim" ) );
	let send = |more: Value| {
		let mut input = json!( { "to": two.kim_id , "title": "Hi" } );
		input.as_object_mut().unwrap().extend( more.as_object().unwrap().clone() );
		no_error( &two.send( &two.owner , input ) );
	};
	let now = Timestamp::now();
	let after = |minutes: i64| now + SignedDuration::from_mins( minutes );
	send( json!( {} ) );
	two.host.postman.say( Some( Carried::NotNow( "down".to_owned() ) ) );
	two.heard_at( after( 0 ) + SignedDuration::from_secs( 1 ) );
	two.heard_at( after( 2 ) );
	two.host.postman.say( None );
	// The second wait is two minutes long.
	assert!( two.heard_at( after( 3 ) ).is_empty() );
	assert_eq!( two.heard_at( after( 5 ) ).len() , 1 );

	send( json!( { "until": after( 10 ).to_string() } ) );
	assert!( two.heard_at( after( 11 ) ).is_empty() , "nobody needs it any more" );
	send( json!( {} ) );
	assert!( two.heard_at( after( 25 * 60 ) ).is_empty() , "a day is over" );

	// The push service does not know the browser any more.
	send( json!( {} ) );
	two.host.postman.say( Some( Carried::Gone ) );
	two.heard();
	two.host.postman.say( None );
	let shown = two.kim.shell( &two.host , "notices.choices" , &json!( {} ) );
	assert_eq!( no_error( &shown )[ "devices" ] , json!( [] ) );
}

#[ test ]
fn whoever_signs_out_hears_nothing_more() {
	let two = Two::new();
	no_error( &two.push( &two.kim.browser , "kim" ) );
	no_error( &two.send( &two.owner , json!( { "to": two.kim_id , "title": "Hi" } ) ) );
	no_error( &two.kim.shell( &two.host , "session.sign_out" , &json!( {} ) ) );
	assert!( two.heard().is_empty() );
	let sent = two.send( &two.owner , json!( { "to": two.kim_id , "title": "Hi" } ) );
	assert_eq!( no_error( &sent )[ "senders" ] , json!( [] ) );
}

/// A sign-in link that somebody else makes is told on the devices that the person has.
#[ test ]
fn what_the_host_itself_tells() {
	let two = Two::new();
	no_error( &two.push( &two.kim.browser , "kim" ) );
	no_error( &two.push( &two.owner.browser , "owner" ) );
	let made =
		two.owner.shell( &two.host , "members.make_link" , &json!( { "account": two.kim_id } ) );
	no_error( &made );
	let heard = two.heard();
	assert!( heard.len() == 1 && heard[ 0 ].to == endpoint( "kim" ) , "{heard:?}" );
	assert!( heard[ 0 ].text.contains( "signs in as you" ) , "{heard:?}" );
	assert_eq!( two.unread( &two.kim ) , 1 );

	// An end date is told once, to the person and to whoever manages people there.
	let day =
		( Timestamp::now() + Duration::from_secs( 3 * 24 * 60 * 60 ) ).to_string()[ ..10 ].to_owned();
	no_error( &two.owner.shell(
		&two.host ,
		"members.set_end" ,
		&json!( { "account": two.kim_id , "ends": day } ) ,
	));
	two.host.told.look( Timestamp::now() ).unwrap();
	let heard = two.heard();
	assert_eq!(
		heard.iter().map( |one| &one.to[ .. ] ).collect::<Vec<_>>() ,
		[ endpoint( "kim" ) , endpoint( "owner" ) ]
	);
	assert!( heard.iter().all( |one| one.text.contains( &day ) ) , "{heard:?}" );
	two.host.told.look( Timestamp::now() ).unwrap();
	assert!( two.heard().is_empty() , "it was told twice" );
}
