//! Who may use which verb. Every verb is called as each role, as someone from another instance and
//! with nobody signed in, and has to answer as the table says.

use std::collections::BTreeMap;

use serde_json::{ Value , json };

use super::client::send;
use super::line::with_key;
use super::sign_in::{ Browser , secret_of , with_app , with_app_and };
use super::{ HOME , Host };
use crate::encryption::Uuid;
use crate::keys::CallKey;
use crate::people::roles::Role;
use crate::wire::{ Access , Callers as _ , Kind , Reach , Site };

/// The least that somebody has to be.
#[ derive( Clone , Copy , Debug , PartialEq , Eq ) ]
enum Who {
	/// Also someone who is not signed in.
	Anyone ,
	/// Whoever is signed in, with an account or without.
	Person ,
	/// Who manages the people of the instance that it is about.
	Admin ,
	/// The same, and its settings too.
	InstanceAdmin ,
	/// The owner of the host.
	Owner ,
	/// A page or lambda of anyone in the instance.
	Viewer ,
	/// A page or lambda of someone who may change something.
	User ,
}

/// Every verb there is. The groups are as they are in the code.
const RIGHTS: &[ ( Who , &[ &str ] ) ] = &[
	(
		Who::Anyone ,
		&[
			"clients.ask" ,
			"clients.take" ,
			"holders.sign_in" ,
			"invites.join" ,
			"invites.look" ,
			"invites.return" ,
			"links.look" ,
			"links.open" ,
			"links.use" ,
			"passes.use" ,
			"passkeys.sign_in" ,
			"passwords.sign_in" ,
			"session.ways" ,
		] ,
	) ,
	(
		Who::Person ,
		&[
			"accounts.last" ,
			"accounts.list" ,
			"api_keys.choices" ,
			"api_keys.extend" ,
			"api_keys.list" ,
			"api_keys.make" ,
			"api_keys.page" ,
			"api_keys.stop" ,
			"clients.give" ,
			"clients.look" ,
			"clients.refuse" ,
			"app_keys.read" ,
			"app_keys.save" ,
			"apps.list" ,
			"attention.mine" ,
			"connected.allow" ,
			"connected.begin" ,
			"connected.finish" ,
			"connected.list" ,
			"connected.remove" ,
			"connected.save_key" ,
			"devices.end" ,
			"devices.list" ,
			"devices.push" ,
			"devices.stop_push" ,
			"invites.accept" ,
			"invites.make" ,
			"invites.waiting" ,
			"jobs.cancel" ,
			"jobs.list" ,
			"jobs.log" ,
			"jobs.result" ,
			"look.save" ,
			"merges.apart" ,
			"merges.due" ,
			"merges.put" ,
			"unions.give" ,
			"unions.list" ,
			"unions.look" ,
			"unions.refuse" ,
			"unions.return" ,
			"unions.take" ,
			"my_schedules.choices" ,
			"my_schedules.delete" ,
			"my_schedules.list" ,
			"my_schedules.pause" ,
			"my_schedules.resume" ,
			"my_schedules.run" ,
			"my_schedules.save" ,
			"my_schedules.times" ,
			"reports.answer" ,
			"reports.list" ,
			"reports.picture" ,
			"reports.send" ,
			"asking.ask" ,
			"asking.drop" ,
			"asking.let_in" ,
			"asking.list" ,
			"notes.close" ,
			"notices.choices" ,
			"notices.choose" ,
			"notices.count" ,
			"notices.list" ,
			"notices.open" ,
			"notices.read" ,
			"notices.test" ,
			"accounts.save_key" ,
			"carry.due" ,
			"copies.agree" ,
			"copies.file" ,
			"exports.mine" ,
			"exports.person" ,
			"copies.list" ,
			"copies.offer" ,
			"copies.part" ,
			"copies.people" ,
			"copies.prepare" ,
			"copies.put" ,
			"copies.ready" ,
			"copies.refuse" ,
			"copies.sign" ,
			"copies.took" ,
			"mirrors.accept" ,
			"mirrors.due" ,
			"mirrors.end" ,
			"mirrors.file" ,
			"mirrors.ids" ,
			"mirrors.list" ,
			"mirrors.offer" ,
			"mirrors.people" ,
			"carry.list" ,
			"carry.put" ,
			"carry.went" ,
			"everyone.undo" ,
			"members.places" ,
			"owner.read" ,
			"owner.save" ,
			"passkeys.add" ,
			"passkeys.remove" ,
			"passwords.remove" ,
			"passwords.set" ,
			"person.read_help" ,
			"people.trust" ,
			"person.publish" ,
			"person.vouch" ,
			"pins.remove" ,
			"pins.set" ,
			"second.begin" ,
			"second.end" ,
			"second.finish" ,
			"second.look" ,
			"second.new_codes" ,
			"session.me" ,
			"session.new_app_link" ,
			"session.new_icon" ,
			"session.new_link" ,
			"session.new_pass" ,
			"session.open_page" ,
			"session.sign_out" ,
			"setup.finish" ,
			"shortcuts.save" ,
			"signed.link" ,
			"signed.read" ,
			"sites.go_back" ,
			"sites.settings" ,
			"sites.versions" ,
		] ,
	) ,
	(
		Who::Admin ,
		&[
			"app_rights.list" ,
			"app_rights.save" ,
			"everyone.do" ,
			"everyone.list" ,
			"everyone.preview" ,
			"everyone.rename" ,
			"instances.limits" ,
			"invites.cancel" ,
			"invites.extend" ,
			"invites.list" ,
			"members.end_device" ,
			"members.hand_over" ,
			"members.left" ,
			"members.list" ,
			"everyone.look" ,
			"why.look" ,
			"members.make_link" ,
			"members.remove" ,
			"members.reset_second" ,
			"members.set_end" ,
			"members.set_role" ,
			"members.unlock" ,
		] ,
	) ,
	(
		Who::InstanceAdmin ,
		&[
			"always.list" ,
			"always.save" ,
			"app_usage.list" ,
			"errors.list" ,
			"notes.list" ,
			"notes.remove" ,
			"notes.save" ,
			"exports.code" ,
			"instances.set_limits" ,
			"members.set_limits" ,
			"service_accounts.make" ,
			"webhooks.list" ,
			"webhooks.remove" ,
			"webhooks.save" ,
			"webhooks.test" ,
		] ,
	) ,
	(
		Who::Owner ,
		&[
			"accounts.make" ,
			"hooks.address" ,
			"hooks.list" ,
			"hooks.remove" ,
			"hooks.renew" ,
			"hooks.save" ,
			"app_usage.unused" ,
			"maintenance.end" ,
			"maintenance.plan" ,
			"carry.groups" ,
			"carry.plan" ,
			"carry.rest" ,
			"carry.start" ,
			"carry.stop" ,
			"copies.switch" ,
			"merges.list" ,
			"merges.plan" ,
			"merges.start" ,
			"unions.plan" ,
			"unions.start" ,
			"unions.part" ,
			"owner.publish" ,
			"restores.make" ,
			"restores.read" ,
			"sites.allow" ,
			"sites.test" ,
		] ,
	) ,
	(
		Who::Viewer ,
		&[
			"actions.list" ,
			"actions.look_back" ,
			"actions.next" ,
			"always.alive" ,
			"channels.listen" ,
			"docs.changes" ,
			"docs.watch" ,
			"docs.copies" ,
			"docs.get" ,
			"docs.key" ,
			"docs.list" ,
			"docs.query" ,
			"docs.since" ,
			"docs.trash" ,
			"groups.joined" ,
			"docs.shared_before" ,
			"groups.list" ,
			"boxes.list" ,
			"entries.list" ,
			"links.list" ,
			"live.join" ,
			"live.leave" ,
			"live.open" ,
			"channels.send" ,
			"escrow.save" ,
			"escrow.wanted" ,
			"lists.due" ,
			"rights.read" ,
			"rights.save" ,
			"people.find" ,
			"files.arrived" ,
			"files.details" ,
			"files.list" ,
			"files.read" ,
			"files.trash" ,
			"host.describe" ,
			"lambdas.call" ,
			"lambdas.cancel" ,
			"lambdas.describe" ,
			"lambdas.follow" ,
			"lambdas.jobs" ,
			"lambdas.log" ,
			"lambdas.result" ,
			"lambdas.start" ,
			"lambdas.status" ,
			"locks.release" ,
			"locks.renew" ,
			"locks.take" ,
			"logs.write" ,
			"lists.read" ,
			"lists.save" ,
			"people.keys" ,
			"people.me" ,
			"run.cancelled" ,
			"run.outside" ,
			"run.progress" ,
			"run.save" ,
			"run.send" ,
			"secrets.get" ,
			"schedules.delete" ,
			"schedules.list" ,
			"schedules.pause" ,
			"schedules.resume" ,
			"schedules.run" ,
			"schedules.save" ,
			"services.key" ,
			"services.list" ,
			"services.token" ,
			"sites.list" ,
		] ,
	) ,
	(
		Who::User ,
		&[
			"actions.go_back" ,
			"actions.redo" ,
			"actions.undo" ,
			"collections.sign_mode" ,
			"docs.add_to_list" ,
			"docs.add_to_number" ,
			"docs.batch" ,
			"docs.create" ,
			"docs.delete" ,
			"docs.go_back" ,
			"docs.purge" ,
			"docs.remove" ,
			"docs.remove_from_list" ,
			"docs.replace" ,
			"docs.restore" ,
			"docs.set" ,
			"docs.share" ,
			"docs.waited" ,
			"files.cancel" ,
			"files.delete" ,
			"files.finish" ,
			"files.purge" ,
			"files.rename" ,
			"files.restore" ,
			"files.send" ,
			"files.start" ,
			"files.trim" ,
			"docs.give" ,
			"docs.move" ,
			"docs.open_up" ,
			"groups.join" ,
			"groups.join_due" ,
			"groups.part" ,
			"groups.parted" ,
			"docs.forget_before" ,
			"groups.delete" ,
			"lists.keys" ,
			"groups.move" ,
			"groups.rename" ,
			"notices.send" ,
			"boxes.close" ,
			"boxes.make" ,
			"entries.add" ,
			"entries.delete" ,
			"links.keys" ,
			"links.make" ,
			"links.stop" ,
			"sites.begin" ,
			"sites.cancel" ,
			"sites.finish" ,
			"sites.forget" ,
			"sites.put" ,
			"sites.redirect" ,
			"sites.remove" ,
		] ,
	) ,
];

/// What is refused to everybody at the host's own address.
const ONLY_AT_AN_APP: [ &str; 3 ] = [ "app_keys.read" , "app_keys.save" , "passes.use" ];

/// The name of every verb, in order.
pub fn every_verb() -> Vec<&'static str> {
	table().into_keys().collect()
}

/// The line of each verb. The settings screens are all for the owner.
fn table() -> BTreeMap<&'static str , Who> {
	let mut table = BTreeMap::new();
	let settings = crate::manage::verb_names().map( |verb| ( verb , Who::Owner ) );
	#[ cfg( feature = "portal" ) ]
	let settings = settings.chain(
		[ "portal.connect" , "portal.disconnect" , "portal.let_in" , "portal.show" ]
			.map( |verb| ( verb , Who::Owner ) ) ,
	);
	let rest = RIGHTS.iter().flat_map( |( who , verbs )| verbs.iter().map( |verb| ( *verb , *who ) ) );
	for ( verb , who ) in settings.chain( rest ) {
		assert_eq!( table.insert( verb , who ) , None , "{verb} has two lines" );
	}
	table
}

/// Someone who is signed in, with a key for a page, one for a lambda and one for scripts.
struct Someone {
	name: String ,
	role: Role ,
	browser: Browser ,
	page: String ,
	lambda: CallKey ,
	script: String ,
}

impl Someone {
	fn new( host: &Host , instance: Uuid , name: &str , role: Role , browser: Browser ) -> Self {
		let site = Site::main( HOME.to_owned() );
		let signed_in = host.people.by_cookie( &browser.cookie , &site ).unwrap().unwrap();
		let account = host.people.member( signed_in.person , instance , None ).unwrap().unwrap().id;
		if role != Role::Owner {
			host.people.set_test_role( account , role );
		}
		let collections = [ ( "cards".to_owned() , Access::Write ) ].into();
		let reach = Reach { collections , ..Reach::nothing( instance , account ) };
		let ( page , _ ) = host.people.new_page_key( signed_in.session , reach.clone() );
		let lambda = host.people.new_call_key( Uuid::random() , reach );
		let made = browser.send( host , HOME , "api_keys.make" , &json!( { "name": "Script" } ) );
		let made = made.envelope();
		let script = made[ "result" ][ "key" ].as_str().unwrap_or_else( || panic!( "{made}" ) );
		let script = script.to_owned();
		Self { name: name.to_owned() , role , browser , page , lambda , script }
	}

	fn shell( &self , host: &Host , verb: &str , input: &Value ) -> Value {
		let body =
			json!( { "verb": verb , "input": input , "csrf": self.browser.csrf } ).to_string();
		self.ask( host , &body )
	}

	/// Each of them comes from an address of their own, which has its own number of requests.
	fn ask( &self , host: &Host , body: &str ) -> Value {
		let last = self.browser.cookie.bytes().fold( 0_u8 , u8::wrapping_add );
		let address = format!( "203.0.{}.{last}" , self.name.len() );
		let headers = [ ( "Origin" , HOME ) , ( "CF-Connecting-IP" , address.as_str() ) ];
		self.browser.ask( host , &headers , body ).envelope()
	}

	fn page( &self , host: &Host , verb: &str , input: &Value ) -> Value {
		let body = with_key( &json!( { "verb": verb , "input": input } ).to_string() , &self.page );
		self.ask( host , &body )
	}

	/// Over plain HTTPS, as a script does it.
	fn script( &self , host: &Host , verb: &str , input: &Value ) -> Value {
		let body = json!( { "verb": verb , "input": input } ).to_string();
		let key = format!( "Bearer {}" , self.script );
		let last = self.browser.cookie.bytes().fold( 0_u8 , u8::wrapping_add );
		let address = format!( "198.51.{}.{last}" , self.name.len() );
		let headers = [
			( "Content-Type" , "application/json" ) ,
			( "Authorization" , key.as_str() ) ,
			( "CF-Connecting-IP" , address.as_str() ) ,
		];
		send( host , "POST" , "/_host/api" , &headers , body.as_bytes() ).envelope()
	}

	fn lambda( &self , host: &Host , verb: &str , input: &Value ) -> Value {
		let body = with_key(
			&json!( { "verb": verb , "input": input } ).to_string() ,
			&self.lambda.reveal() ,
		);
		let headers = [ ( "Content-Type" , "application/json" ) ];
		host.send_as_lambda( "POST" , "/_host/api" , &headers , body.as_bytes() ).envelope()
	}
}

/// The role that a verb about people needs in their instance.
fn least_of( who: Who ) -> Option<Role> {
	match who {
		Who::Admin => Some( Role::Admin ) ,
		Who::InstanceAdmin => Some( Role::InstanceAdmin ) ,
		_ => None ,
	}
}

fn code( answer: &Value ) -> &str {
	answer[ "error" ][ "code" ].as_str().unwrap_or_default()
}

/// What a verb needs before it looks at anything else.
fn input_of( verb: &str , doc: &str ) -> Value {
	let changes =
		json!( [ { "verb": "docs.delete" , "input": { "collection": "cards" , "id": doc } } ] );
	let mut input = json!( { "collection": "cards" , "id": doc , "changes": changes } );
	match verb {
		"session.open_page" => input[ "path" ] = "/test".into() ,
		"setup.finish" => input = json!( { "name": "Sam" , "instance": "Home" } ) ,
		_ => {}
	}
	input
}

/// Invites need that the owner has a key, whatever it is.
fn give_owner_key( host: &Host ) {
	let version = json!( { "text": "{}" , "signature": "AAAA" } );
	let save = |tx: &crate::store::WriteTx| {
		( 0..3_u64 ).try_for_each( |number| {
			tx.put( crate::store::OWNER_RECOVERY , &number.to_be_bytes() , &version )
		})
	};
	host.people.database().update( save ).unwrap();
}

/// What a verb about people needs: a new person in the instance, and an invite into it.
fn input_about_people( host: &Host , instance: Uuid , owner: &Someone , verb: &str ) -> Value {
	// Nobody else has this name.
	let name = format!( "Target {}" , Uuid::random() );
	host.people.add_test_person( instance , &name );
	let mut all = host.people.accounts_of_instance( instance ).unwrap().into_iter();
	let account = all.find( |( _ , own )| *own == name ).unwrap().0;
	let app = host.apps.in_instance( instance )[ 0 ].0;
	let mut input = json!( {
		"instance": instance.to_string() , "account": account.to_string() , "app": app.to_string() ,
		"role": "viewer" , "limits": {} , "days": 3 , "name": "Robot" , "ends": "2999-01-01" , "trash": true ,
		"text": "Hello" ,
		"id": Uuid::random().to_string() ,
	});
	if verb.starts_with( "webhooks." ) {
		( input[ "name" ] , input[ "address" ] ) = ( "there".into() , "https://127.0.0.1/".into() );
	}
	if verb == "webhooks.test" {
		let saved = owner.shell( host , "webhooks.save" , &input );
		assert_eq!( code( &saved ) , "" , "{saved}" );
	}
	if verb == "notes.save" {
		input[ "ends" ] = Value::Null;
	}
	if verb == "exports.code" {
		input[ "app" ] = "test".into();
	}
	if verb.starts_with( "invites." ) {
		let short_name = host.people.instance( instance ).unwrap().short_name();
		let link = host.people.invite( &short_name , Some( "user" ) ).unwrap().address;
		let secret = link.split_once( "#invite=" ).unwrap().1.split_once( "&host=" ).unwrap().0;
		input[ "id" ] = crate::keys::Credential::parse_host( secret ).unwrap().id.to_string().into();
	}
	if [ "everyone.preview" , "everyone.do" ].contains( &verb ) {
		input[ "accounts" ] = json!( [ account.to_string() ] );
		input[ "change" ] = json!( { "what": "role" , "role": "viewer" } );
		let seen = owner.shell( host , "everyone.preview" , &input );
		input[ "hash" ] = seen[ "result" ][ "hash" ].clone();
	}
	if verb == "always.save" {
		( input[ "lambda" ] , input[ "is_on" ] ) = ( "test/lambdas/none".into() , false.into() );
	}
	if verb == "members.hand_over" {
		let removed = owner.shell( host , "members.remove" , &input );
		assert_eq!( code( &removed ) , "" , "{removed}" );
	}
	input
}

#[ test ]
fn every_verb_answers_as_the_table_says() {
	// Everybody asks for everything within a minute.
	let host = with_app_and( |settings| settings.people.requests = 100_000 );
	let table = table();
	let known: Vec<_> = host
		.dispatcher
		.verbs()
		.into_iter()
		.filter( |verb| !verb.name.starts_with( "test." ) )
		.collect();
	for verb in &known {
		assert!(
			table.contains_key( verb.name ) ,
			"{} has no line in the table of rights" ,
			verb.name
		);
	}
	for name in table.keys() {
		assert!( known.iter().any( |verb| verb.name == *name ) , "{name} is gone" );
	}

	let home = *host.people.instance_names().values().next().unwrap();
	let owner = Someone::new( &host , home , "the owner" , Role::Owner , Browser::signed_in( &host ) );
	let person = |instance , name: &str , role| {
		let link = host.people.add_test_person( instance , name );
		let browser = Browser::signed_in_with( &host , secret_of( &link.address ) );
		Someone::new( &host , instance , name , role , browser )
	};
	let mut everyone: Vec<_> =
		Role::ALL[ ..4 ].iter().map( |role| person( home , role.as_str() , *role ) ).collect();
	let far = host.people.add_test_instance().id;
	for role in &Role::ALL[ ..4 ] {
		everyone.push( person( far , &format!( "{role} elsewhere" ) , *role ) );
	}
	everyone.push( owner );
	let owner = everyone.last().unwrap();
	give_owner_key( &host );

	let stranger = Browser::default();
	for verb in &known {
		let ( name , who ) = ( verb.name , table[ verb.name ] );
		let input = input_of( name , "none" );
		let is_for = |kind| verb.is_for( kind );
		let nobody = stranger.send( &host , HOME , name , &input ).envelope();
		let is_elsewhere = ONLY_AT_AN_APP.contains( &name );
		if is_elsewhere {
			assert_eq!( code( &nobody ) , "not_allowed" , "{name}: {nobody}" );
		} else {
			let is_out = code( &nobody ) == "not_signed_in";
			assert_eq!( is_out , who != Who::Anyone , "{name}: {nobody}" );
		}
		for someone in &everyone {
			let what = format!( "{name} as {}" , someone.name );
			// The one key that reads releases is not this one.
			let by_key = someone.script( &host , name , &input );
			let want = if who == Who::Anyone {
				"not_sealed"
			} else if !is_for( Kind::Key ) || name == "releases.list" {
				"key_not_allowed"
			} else if who == Who::User && someone.role == Role::Viewer {
				"read_only"
			} else {
				""
			};
			let found = code( &by_key );
			if want.is_empty() {
				let is_refused = [ "read_only" , "key_ended" , "key_not_allowed" ].contains( &found );
				assert!( !is_refused , "{what} by a key: {by_key}" );
			} else {
				assert_eq!( found , want , "{what} by a key: {by_key}" );
			}
			if let Some( least ) = least_of( who ) {
				let input = input_about_people( &host , home , owner , name );
				let answer = someone.shell( &host , name , &input );
				let is_far = someone.name.ends_with( "elsewhere" );
				let want = match someone.role >= least {
					_ if is_far => "not_found" ,
					// This person has no device yet, and there is no such lambda.
					true if [ "members.end_device" , "always.save" ].contains( &name ) => {
						"not_found"
					}
					true => "" ,
					false => "role_too_low" ,
				};
				assert_eq!( code( &answer ) , want , "{what}: {answer}" );
				let by_page = someone.page( &host , name , &input );
				assert_eq!( code( &by_page ) , "not_allowed" , "{what} by a page: {by_page}" );
				continue;
			}
			// It ends the session, so whoever does it cannot do anything else.
			if name != "session.sign_out" && ( is_for( Kind::Session ) || is_for( Kind::Anyone ) ) {
				let answer = someone.shell( &host , name , &input );
				let is_refused = code( &answer ) == "not_allowed";
				let is_owner = someone.role == Role::Owner;
				// Setup is over, and some are only for the address of an app.
				let is_closed = is_elsewhere || name == "setup.finish";
				let want = is_closed || ( who == Who::Owner && !is_owner );
				if want || !is_owner {
					assert_eq!( is_refused , want , "{what}: {answer}" );
				}
			}
			for ( kind , answer ) in [
				( Kind::Page , someone.page( &host , name , &input ) ) ,
				( Kind::Lambda , someone.lambda( &host , name , &input ) ) ,
			] {
				let code = code( &answer );
				if !is_for( kind ) {
					assert_eq!( code , "not_allowed" , "{what} by a {kind:?}: {answer}" );
				} else if who == Who::User && someone.role == Role::Viewer {
					assert_eq!( code , "read_only" , "{what} by a {kind:?}: {answer}" );
				} else {
					// No call runs that these could be about.
					let has_no_call = name.starts_with( "run." ) && code == "key_expired";
					let is_refused =
						[ "read_only" , "not_signed_in" , "key_expired" ].contains( &code );
					assert!( has_no_call || !is_refused , "{what} by a {kind:?}: {answer}" );
				}
			}
		}
	}
}

#[ test ]
fn a_viewer_reads_and_nobody_reaches_another_instance() {
	let host = with_app();
	let home = *host.people.instance_names().values().next().unwrap();
	let far = host.people.add_test_instance();
	far.collections
		.add( "name: cards\nnew_docs: {encryption: host-readable}\n" , &far.database )
		.unwrap();
	let person = |instance , name: &str , role| {
		let link = host.people.add_test_person( instance , name );
		let browser = Browser::signed_in_with( &host , secret_of( &link.address ) );
		Someone::new( &host , instance , name , role , browser )
	};
	let kim = person( home , "Kim" , Role::User );
	let elsewhere = person( far.id , "Lee" , Role::InstanceAdmin );
	let data = json!( { "collection": "cards" , "id": "one" , "data": { "title": "Private" } } );
	assert_eq!( code( &kim.page( &host , "docs.create" , &data ) ) , "" );
	let doc = kim.page( &host , "docs.get" , &input_of( "docs.get" , "one" ) );
	let whole = doc[ "result" ].to_string();
	assert!( whole.contains( "Private" ) , "{doc}" );

	// Nothing that they ask for names it, or changes it.
	let uuid = doc[ "result" ][ "uuid" ].as_str().unwrap();
	for verb in host.dispatcher.verbs() {
		let input = input_of( verb.name , "one" );
		if verb.name.starts_with( "test." ) || verb.name == "session.sign_out" {
			continue;
		}
		let shell = elsewhere.shell( &host , verb.name , &input );
		for answer in [ shell , elsewhere.page( &host , verb.name , &input ) ] {
			let text = answer.to_string();
			assert!( !text.contains( "Private" ) && !text.contains( uuid ) , "{}: {text}" , verb.name );
		}
	}
	let path = json!( { "path": "/test" } );
	assert_eq!( code( &elsewhere.shell( &host , "session.open_page" , &path ) ) , "not_found" );
	assert_eq!( elsewhere.shell( &host , "apps.list" , &json!( {} ) )[ "result" ][ "items" ] , json!( [] ) );
	let now = kim.page( &host , "docs.get" , &input_of( "docs.get" , "one" ) );
	assert_eq!( now[ "result" ].to_string() , whole );

	// A role that somebody loses ends at once, also for a page that is open, and they still
	// read what is theirs.
	let site = Site::main( HOME.to_owned() );
	let signed_in = host.people.by_cookie( &kim.browser.cookie , &site ).unwrap().unwrap();
	let account = host.people.member( signed_in.person , home , None ).unwrap().unwrap().id;
	host.people.set_test_role( account , Role::Viewer );
	assert_eq!(
		code( &kim.page( &host , "docs.delete" , &input_of( "docs.delete" , "one" ) ) ) ,
		"read_only"
	);
	assert_eq!(
		code( &kim.lambda( &host , "docs.delete" , &input_of( "docs.delete" , "one" ) ) ) ,
		"read_only"
	);
	assert_eq!(
		kim.page( &host , "docs.get" , &input_of( "docs.get" , "one" ) )[ "result" ].to_string() ,
		whole
	);
}
