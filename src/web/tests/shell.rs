//! The shell's parts name each other by text, and nothing compiles them.

use std::collections::BTreeSet;

use regex::Regex;

use crate::language;
use crate::web::headers::{ PathKind , kind_of };
use crate::web::{ Files , OWN_FILES };
use crate::wire::Site;

fn find( name: &str ) -> &'static [ u8 ] {
	OWN_FILES.iter().find( |( found , _ )| *found == name ).expect( name ).1
}

fn read( name: &str ) -> &'static str {
	str::from_utf8( find( name ) ).unwrap()
}

/// Everything that the first group finds.
fn all( pattern: &str , text: &str ) -> BTreeSet<String> {
	let pattern = Regex::new( pattern ).unwrap();
	pattern.captures_iter( text ).map( |found| found[ 1 ].to_owned() ).collect()
}

#[ test ]
fn the_shell_fits_together() {
	Files::read( OWN_FILES ).unwrap();
	let texts = language::read( read( "config/language.yaml" ) ).unwrap();
	let page = read( "shell/index.html" );
	let blocked = r#"(?i)(<style|\sstyle=|\son[a-z]+=|<script(?:\s+[^>]*)?>[^<]|(?:src|href)="(?:https?:)?//)"#;
	assert_eq!( all( blocked , page ) , BTreeSet::new() , "the page's policy blocks these" );
	for name in all( r#"(?:src|href)="/_host/((?:shell|lib)/[^"]+)""# , page ) {
		// The host makes this one from config/language.yaml.
		if name != "shell/language.json" {
			find( &name );
		}
	}

	// What is sealed or signed has labels that look like the names of texts.
	let labels = all( r#"(?m)^\t\t"([a-z-]+(?:\.[a-z-]+)+)": \["# , read( "shell/js/crypto.js" ) );
	assert!( labels.contains( "doc.body" ) && labels.contains( "owner.list" ) );
	let mut used = all( r#"data-i18n="([^"]+)""# , page );
	// What a script puts the end of a name to, such as the ID of a theme.
	let mut begun = BTreeSet::new();
	let crypto = Regex::new( r"\b(sodium|crypto\.subtle)\b" ).unwrap();
	let scripts = OWN_FILES.iter().map( |( name , _ )| *name );
	// They share one place for their names, and the second of two would not run at all.
	let mut globals = all( r"(?m)^(?:const|class|let) (\w+)" , read( "lib/strokes.js" ) );
	for name in scripts.filter( |name| name.starts_with( "shell/js/" ) ) {
		let script = read( name );
		for global in all( r"(?m)^(?:const|class|let) (\w+)" , script ) {
			assert!( globals.insert( global.clone() ) , "{name} makes a second {global}" );
		}
		assert_eq!( crypto.is_match( script ) , name == "shell/js/crypto.js" , "{name} and crypto" );
		assert!( page.contains( &format!( "\"/_host/{name}\"" ) ) , "the page does not load {name}" );
		if name != "shell/js/known_answers.js" {
			used.extend( all( r#""([a-z_]+\.[a-z_]+)""# , script ) );
		}
		begun.extend( all( r"`([a-z_]+\.[a-z_]*)\$\{" , script ) );
		for id in all( r#"getElementById\( "([^"]+)" \)"# , script ) {
			assert!( page.contains( &format!( "id=\"{id}\"" ) ) , "{name} wants #{id}" );
		}
		assert!( !script.contains( "innerHTML" ) , "{name} writes HTML" );
		let sends = [ "/_host/sealed" , "/_host/connect\"" , "Connection." ]
			.map( |text| script.contains( text ) );
		let is_line = name == "shell/js/connection.js";
		let want = [ is_line , is_line , name == "shell/js/transport.js" ];
		assert_eq!( sends , want , "{name} and the connection" );
		assert!( !script.contains( "/_host/api" ) , "{name} sends without sealing" );
	}
	// The host gives the shell's page at the address of each screen.
	let site = Site::main( String::new() );
	for path in all( r#""(/_host/[a-z]+)": \(\) =>"# , read( "shell/js/manage.js" ) ) {
		assert!( matches!( kind_of( &path , &site ) , PathKind::ShellPage ) , "no page at {path}" );
	}
	// The pieces are in pages too, so they name their words without the part in front.
	let pieces = read( "lib/pieces.js" );
	used.extend(
		all( r#""([a-z_]+)""# , pieces )
			.into_iter()
			.map( |word| format!( "pieces.{word}" ) )
			.filter( |name| texts.contains_key( name ) ) ,
	);
	for word in all( r#"\bword\( "([a-z_]+)""# , pieces ) {
		assert!( texts.contains_key( &format!( "pieces.{word}" ) ) , "there is no text pieces.{word}" );
	}
	let verbs = [
		"accounts.last" ,
		"accounts.list" ,
		"accounts.make" ,
		"actions.go_back" ,
		"actions.list" ,
		"actions.look_back" ,
		"actions.next" ,
		"actions.redo" ,
		"actions.undo" ,
		"always.list" ,
		"always.save" ,
		"api_keys.choices" ,
		"api_keys.extend" ,
		"api_keys.list" ,
		"api_keys.make" ,
		"api_keys.page" ,
		"api_keys.stop" ,
		"activity.list" ,
		"alerts.show" ,
		"alerts.test" ,
		"app_keys.read" ,
		"app_keys.save" ,
		"app_rights.list" ,
		"app_rights.save" ,
		"apps.all" ,
		"apps.go_back" ,
		"apps.list" ,
		"apps.look" ,
		"apps.remove" ,
		"apps.save" ,
		"attention.list" ,
		"attention.mine" ,
		"attention.put_off" ,
		"backups.list" ,
		"backups.start" ,
		"clients.ask" ,
		"clients.give" ,
		"clients.look" ,
		"clients.refuse" ,
		"clients.take" ,
		"collections.all" ,
		"collections.count" ,
		"collections.look" ,
		"collections.remove" ,
		"collections.restore" ,
		"collections.save" ,
		"collections.set_mode" ,
		"collections.sign_mode" ,
		"collections.trash" ,
		"connection.open" ,
		"data.key" ,
		"devices.end" ,
		"devices.list" ,
		"devices.push" ,
		"devices.stop_push" ,
		"docs.add_to_list" ,
		"docs.add_to_number" ,
		"docs.batch" ,
		"docs.changes" ,
		"docs.copies" ,
		"docs.create" ,
		"docs.delete" ,
		"docs.forget_before" ,
		"docs.get" ,
		"docs.give" ,
		"docs.go_back" ,
		"docs.key" ,
		"docs.list" ,
		"docs.move" ,
		"docs.open_up" ,
		"docs.purge" ,
		"docs.put" ,
		"docs.query" ,
		"docs.remove" ,
		"docs.remove_from_list" ,
		"docs.replace" ,
		"docs.restore" ,
		"docs.set" ,
		"docs.shared_before" ,
		"docs.since" ,
		"docs.trash" ,
		"docs.undo" ,
		"docs.waited" ,
		"escrow.save" ,
		"escrow.wanted" ,
		"exports.all" ,
		"exports.code" ,
		"exports.make" ,
		"exports.mine" ,
		"exports.person" ,
		"exports.remove" ,
		"files.arrived" ,
		"files.cancel" ,
		"files.delete" ,
		"files.details" ,
		"files.finish" ,
		"files.get" ,
		"files.list" ,
		"files.purge" ,
		"files.put" ,
		"files.read" ,
		"files.rename" ,
		"files.restore" ,
		"files.send" ,
		"files.start" ,
		"files.trash" ,
		"files.trim" ,
		"groups.delete" ,
		"groups.join" ,
		"groups.join_due" ,
		"groups.joined" ,
		"groups.list" ,
		"groups.part" ,
		"groups.parted" ,
		"groups.rename" ,
		"holders.sign_in" ,
		"host.describe" ,
		"host.usage" ,
		"imports.all" ,
		"imports.begin" ,
		"imports.done" ,
		"imports.open" ,
		"imports.read" ,
		"imports.remove" ,
		"imports.send" ,
		"imports.show" ,
		"imports.take" ,
		"imports.take_over" ,
		"imports.waiting" ,
		"hooks.address" ,
		"hooks.list" ,
		"hooks.remove" ,
		"hooks.renew" ,
		"hooks.save" ,
		"instances.all" ,
		"instances.limits" ,
		"instances.bring_apps" ,
		"instances.make" ,
		"instances.remove" ,
		"instances.rename" ,
		"instances.set_limits" ,
		"links_between.end" ,
		"links_between.list" ,
		"links_between.preview" ,
		"links_between.save" ,
		"invites.accept" ,
		"invites.cancel" ,
		"invites.extend" ,
		"invites.join" ,
		"invites.list" ,
		"invites.look" ,
		"invites.return" ,
		"invites.make" ,
		"invites.waiting" ,
		"jobs.cancel" ,
		"jobs.list" ,
		"jobs.log" ,
		"jobs.result" ,
		"keys.confirm" ,
		"lambdas.call" ,
		"lambdas.cancel" ,
		"lambdas.follow" ,
		"lambdas.jobs" ,
		"lambdas.log" ,
		"lambdas.result" ,
		"lambdas.start" ,
		"lambdas.status" ,
		"live.join" ,
		"live.leave" ,
		"live.open" ,
		"channels.send" ,
		"boxes.close" ,
		"boxes.list" ,
		"boxes.make" ,
		"entries.add" ,
		"entries.delete" ,
		"entries.list" ,
		"links.keys" ,
		"links.list" ,
		"links.look" ,
		"links.make" ,
		"links.open" ,
		"links.stop" ,
		"signed.link" ,
		"signed.read" ,
		"lists.due" ,
		"lists.keys" ,
		"lists.read" ,
		"lists.save" ,
		"links.use" ,
		"logs.dismiss" ,
		"logs.read" ,
		"logs.sources" ,
		"logs.times" ,
		"logs.write" ,
		"look.save" ,
		"connected.allow" ,
		"connected.begin" ,
		"connected.finish" ,
		"connected.list" ,
		"connected.remove" ,
		"connected.save_key" ,
		"my_schedules.choices" ,
		"my_schedules.delete" ,
		"my_schedules.list" ,
		"my_schedules.pause" ,
		"my_schedules.resume" ,
		"my_schedules.run" ,
		"my_schedules.save" ,
		"my_schedules.times" ,
		"app_usage.list" ,
		"app_usage.unused" ,
		"asking.ask" ,
		"asking.drop" ,
		"asking.let_in" ,
		"asking.list" ,
		"errors.list" ,
		"maintenance.end" ,
		"notes.close" ,
		"notes.list" ,
		"notes.remove" ,
		"notes.save" ,
		"reports.answer" ,
		"reports.list" ,
		"reports.picture" ,
		"reports.send" ,
		"maintenance.plan" ,
		"members.end_device" ,
		"members.hand_over" ,
		"members.left" ,
		"members.list" ,
		"accounts.save_key" ,
		"carry.due" ,
		"carry.groups" ,
		"carry.list" ,
		"carry.plan" ,
		"carry.put" ,
		"carry.rest" ,
		"carry.start" ,
		"carry.stop" ,
		"carry.went" ,
		"merges.apart" ,
		"merges.due" ,
		"merges.list" ,
		"merges.plan" ,
		"merges.put" ,
		"merges.start" ,
		"copies.agree" ,
		"copies.file" ,
		"copies.list" ,
		"copies.offer" ,
		"copies.part" ,
		"copies.people" ,
		"copies.prepare" ,
		"copies.put" ,
		"copies.ready" ,
		"copies.refuse" ,
		"copies.sign" ,
		"copies.switch" ,
		"copies.took" ,
		"mirrors.accept" ,
		"mirrors.due" ,
		"mirrors.end" ,
		"mirrors.file" ,
		"mirrors.ids" ,
		"mirrors.list" ,
		"mirrors.offer" ,
		"mirrors.people" ,
		"everyone.add" ,
		"everyone.do" ,
		"everyone.list" ,
		"everyone.look" ,
		"everyone.preview" ,
		"everyone.rename" ,
		"everyone.undo" ,
		"groups.move" ,
		"why.look" ,
		"members.make_link" ,
		"members.places" ,
		"members.remove" ,
		"members.reset_second" ,
		"members.set_end" ,
		"members.set_limits" ,
		"members.set_role" ,
		"members.unlock" ,
		"owner.publish" ,
		"owner.read" ,
		"owner.save" ,
		"page.announce" ,
		"page.ask" ,
		"page.ask_text" ,
		"page.back" ,
		"page.bar" ,
		"page.forward" ,
		"page.go" ,
		"page.history" ,
		"page.listen" ,
		"page.redo" ,
		"page.save_file" ,
		"page.say" ,
		"page.shortcuts" ,
		"page.step" ,
		"page.undo" ,
		"passes.use" ,
		"passkeys.add" ,
		"passkeys.remove" ,
		"passkeys.sign_in" ,
		"passwords.remove" ,
		"passwords.set" ,
		"passwords.sign_in" ,
		"people.find" ,
		"people.keys" ,
		"people.me" ,
		"people.trust" ,
		"person.publish" ,
		"person.read_help" ,
		"person.vouch" ,
		"pins.remove" ,
		"pins.set" ,
		"releases.build" ,
		"releases.follow" ,
		"releases.go_back" ,
		"releases.list" ,
		"releases.log" ,
		"repos.add" ,
		"repos.all" ,
		"repos.change" ,
		"repos.is_done" ,
		"repos.look" ,
		"repos.remove" ,
		"repos.show" ,
		"restores.make" ,
		"restores.read" ,
		"rights.read" ,
		"rights.save" ,
		"schedules.delete" ,
		"schedules.list" ,
		"schedules.pause" ,
		"schedules.resume" ,
		"schedules.run" ,
		"schedules.save" ,
		"services.connect" ,
		"services.disconnect" ,
		"services.list" ,
		"webhooks.list" ,
		"webhooks.remove" ,
		"webhooks.save" ,
		"webhooks.test" ,
		"second.begin" ,
		"second.end" ,
		"second.finish" ,
		"second.look" ,
		"second.new_codes" ,
		"security.preview" ,
		"security.read" ,
		"security.save" ,
		"service_accounts.make" ,
		"session.me" ,
		"session.new_app_link" ,
		"session.new_icon" ,
		"session.new_link" ,
		"session.new_pass" ,
		"session.open_page" ,
		"session.sign_out" ,
		"session.ways" ,
		"settings.changes" ,
		"settings.undo" ,
		"notices.choices" ,
		"notices.choose" ,
		"notices.count" ,
		"notices.list" ,
		"notices.open" ,
		"notices.read" ,
		"notices.send" ,
		"notices.test" ,
		"setup.finish" ,
		"shortcuts.save" ,
		"sites.allow" ,
		"sites.go_back" ,
		"sites.settings" ,
		"sites.test" ,
		"sites.versions" ,
		"trash.list" ,
		"trash.purge" ,
		"trash.restore" ,
		"trash.shorten" ,
		"unions.give" ,
		"unions.list" ,
		"unions.look" ,
		"unions.part" ,
		"unions.plan" ,
		"unions.refuse" ,
		"unions.return" ,
		"unions.start" ,
		"unions.take" ,
	];
	// Keys and UUIDs that follow from something else have such names too.
	let subkeys = [
		"account.box" ,
		"account.collection" ,
		"account.invites" ,
		"account.lists" ,
		"account.sign" ,
		"collection.proof" ,
		"collection.waiting" ,
		"doc.channel" ,
		"key.box" ,
		"key.sign" ,
		"doc.made" ,
		"doc.copy" ,
		"file.again" ,
		"file.copy" ,
		"file.id" ,
		"holder.anchor" ,
		"holder.box" ,
		"holder.id" ,
		"holder.sign" ,
		"owner.accounts" ,
		"owner.sign" ,
		"invite.proof" ,
		"list.box" ,
		"list.channel" ,
		"list.check" ,
		"list.collection" ,
		"list.everyone" ,
		"list.doc" ,
		"list.shared" ,
		"mirror.copy" ,
		"recovery.check" ,
	];
	// What a page asks for and the shell does itself, out of other verbs.
	let of_shell = [
		"awake.off" ,
		"awake.on" ,
		"camera.code" ,
		"camera.photo" ,
		"camera.video" ,
		"channels.close" ,
		"channels.open" ,
		"docs.access" ,
		"docs.leave" ,
		"docs.put_in_group" ,
		"docs.share" ,
		"groups.change" ,
		"groups.create" ,
		"groups.leave" ,
		"groups.members" ,
		"page.ask_access" ,
		"page.copies" ,
		"page.groups" ,
		"page.report" ,
		"page.share" ,
		"page.waiting" ,
		"place.follow" ,
		"place.once" ,
		"screen.full" ,
		"screen.part" ,
		"sound.record" ,
	];
	let portal: &[ &str ] = if cfg!( feature = "portal" ) { &[ "portal.show" ] } else { &[] };
	for name in &used {
		let known = texts.contains_key( name )
			|| labels.contains( name )
			|| subkeys.contains( &name.as_str() )
			|| of_shell.contains( &name.as_str() );
		let known = known || portal.contains( &name.as_str() );
		assert!( known || verbs.contains( &name.as_str() ) , "no text {name}" );
	}
	// Each kind of message has its text, and each line of the activity log too.
	let mut said: BTreeSet<_> = crate::alerts::TOLD.map( |kind| format!( "alerts.{kind}" ) ).into();
	let alone = [ "new_secret_key" , "owner_link" , "start_over" , "test" ];
	said.extend( alone.map( |kind| format!( "alerts.{kind}" ) ) );
	#[ cfg( feature = "portal" ) ]
	said.insert( "alerts.portal_connect".to_owned() );
	// What the host itself tells people.
	let told = [
		"added" ,
		"asks" ,
		"asks_doc" ,
		"copy_asked" ,
		"copy_offered" ,
		"copy_refused" ,
		"let_in" ,
		"merge_apart" ,
		"merge_asked" ,
		"merge_done" ,
		"merge_given" ,
		"merge_parting" ,
		"merge_refused" ,
		"mirror_accepted" ,
		"mirror_behind" ,
		"mirror_ended" ,
		"mirror_offered" ,
		"mirror_paused" ,
		"mirror_refused" ,
		"note" ,
		"report" ,
		"report_answer" ,
		"report_closed" ,
		"report_host" ,
		"ends" ,
		"group" ,
		"invite_over" ,
		"key_ends" ,
		"left_behind" ,
		"link" ,
		"list_waits" ,
		"own_storage_full" ,
		"place_ended" ,
		"place_ends" ,
		"placed" ,
		"renamed" ,
		"reset" ,
		"schedule_closed" ,
		"schedule_failed" ,
		"schedule_failing" ,
		"schedule_flood" ,
		"schedule_key" ,
		"schedule_paused" ,
		"service" ,
		"shared" ,
		"storage_nearly_full" ,
		"test" ,
		"unlock" ,
	];
	said.extend( told.map( |kind| format!( "told.{kind}" ) ) );
	let verbs_told = crate::manage::told_verbs().chain( crate::people::NOTED );
	let verbs_told = verbs_told
		.chain( crate::api_keys::NOTED )
		.chain( crate::sites::NOTED )
		.chain( crate::asking::NOTED )
		.chain( crate::carry::NOTED )
		.chain( crate::reports::NOTED );
	let commands = [
		"add_app" ,
		"add_repo" ,
		"build" ,
		"invite" ,
		"export" ,
		"follow" ,
		"go_back" ,
		"import" ,
		"new_secret_key" ,
		"owner_link" ,
		"owner_link_reset_2fa" ,
		"owner_link_sign_out" ,
		"pack" ,
		"restored" ,
		"save_keys" ,
		"signed_in" ,
		"start_over" ,
		"start_over_back" ,
		"updated" ,
		"went_back" ,
	];
	let done = verbs_told.chain( commands ).map( |name| name.replace( '.' , "_" ) );
	// The command and the button have the same name in it.
	#[ cfg( feature = "portal" ) ]
	let done = done.chain( crate::portal::NOTED.map( |name| name.replace( '.' , "_" ) ) );
	let done: BTreeSet<_> = done.map( |name| format!( "activity.did_{name}" ) ).collect();
	for name in texts.keys().filter( |name| name.starts_with( "activity.did_" ) ) {
		assert!( done.contains( name ) , "nothing does {name}" );
	}
	said.extend( done );
	for name in &said {
		assert!( texts.contains_key( name ) , "no text {name}" );
	}
	for name in texts.keys() {
		// The page of a host that is closed is made without the shell.
		let is_used = used.contains( name )
			|| include_str!( "../files.rs" ).contains( &format!( "\"{name}\"" ) )
			|| name == "alerts.title"
			|| said.contains( name )
			|| begun.iter().any( |start| name.starts_with( start ) );
		assert!( is_used || name.starts_with( "errors." ) , "nothing uses {name}" );
	}
}
