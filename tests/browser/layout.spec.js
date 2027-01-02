// The layout of every screen at the sizes of phones, a tablet and a computer, so
// that nobody has to look at each device after a change. Each test also leaves a
// picture of every screen in test-results/.
import { confirmKeys , expect , frameOf , startSetup , test } from "./fixtures.js";
import { checkOf , LONG , SIZES } from "./fits.js";

for ( const [ name , { touch , ...viewport } ] of Object.entries( SIZES ) ) {
	test.describe( `on ${name}` , () => {
		test.use( { viewport , hasTouch: touch , isMobile: ( { browserName } , use ) => use( touch && browserName !== "firefox" ) } );

		test( "the screens of the shell fit" , async ( { owner , browser , host } , info ) => {
			// It looks at every screen in every theme, which takes Safari's engine nearly a minute.
			test.slow();
			const check = checkOf( owner , info , touch , { scrolls: "#bar [role=menu]" } );
			await owner.goto( "/" );
			await owner.locator( ".shell-app" ).first().waitFor();
			await owner.evaluate( () => { document.getElementById( "home-icon" ).hidden = false; } );
			await check( "home" );
			await owner.goto( "/_host/account" );
			await owner.locator( "#device-button" ).click();
			await owner.locator( "#device-qr" ).waitFor();
			// No app of this host has an address of its own, so their names are put in.
			await owner.evaluate( ( name ) => {
				document.getElementById( "device-opens" ).add( new Option( Text.get( "account.device_app" , { name } ) , "x" , true , true ) );
				document.getElementById( "device-choice" ).hidden = false;
				const line = document.querySelector( "#devices-list p:last-child" );
				line.textContent = Text.get( "devices.also" , { names: `${name}, ${name}, Todo` } );
			} , LONG );
			await check( "account" );
			await owner.goto( "/nothing-here" );
			await owner.locator( "#screen-nothing" ).waitFor();
			await check( "nothing" );
			await owner.goto( "/test" );
			await frameOf( owner );
			await owner.locator( "#bar-menu" ).click();
			await owner.evaluate( () => Object.assign( document.getElementById( "bell-count-menu" ) , { hidden: false , textContent: "12" } ) );
			await check( "menu" );
			await owner.keyboard.press( "Escape" );
			// As full as the list can be.
			await owner.evaluate( ( name ) => {
				Shortcuts.page.text[ "shortcuts.long" ] = name;
				Shortcuts.answer( { add: { id: "long" , keys: [ "Mod+Shift+ArrowDown" , "Mod+Alt+Shift+ArrowLeft" , "x" ] } } );
				Shortcuts.showList();
			} , LONG );
			await check( "shortcuts" );
			await owner.keyboard.press( "Escape" );
			await owner.evaluate( ( name ) => {
				const doc = { collection: "cards" , id: "long" , name };
				const item = { action: "long" , at: new Date().toISOString() , browser: name , is_here: false , label: name , docs: [ doc ] , doc_count: 1 , file_count: 0 , undoes: null , back_to: null , is_undone: true , can_visit: true , what: name };
				Past.list = { page: Page.current , filter: { doc } , items: [ item , { ...item , docs: [ doc , doc ] , doc_count: 2 } ] , people: new Map( [ [ "long" , name ] ] ) , next: 5 };
				Past.draw();
				document.getElementById( "history" ).show();
			} , LONG );
			await check( "history" );
			await owner.keyboard.press( "Escape" );
			await owner.evaluate( ( name ) => {
				Page.current.past = { action: "long" , at: new Date().toISOString() , what: name };
				Past.showLine();
			} , LONG );
			await check( "past" );
			await owner.evaluate( () => Past.forget() );
			await owner.evaluate( ( name ) => {
				Ask.show( Text.get( "ask.mode_heading" ) , Text.get( "ask.mode" , { name , app: "Test" } ) , Text.get( "ask.allow" ) , Text.get( "ask.not_now" ) );
			} , LONG );
			await owner.locator( "#ask" ).waitFor();
			await check( "ask" );
			await owner.goto( "/nothing-here" );
			await owner.locator( "#screen-nothing" ).waitFor();
			// The host of the tests is set up already, so these two are only shown.
			await owner.evaluate( ( text ) => {
				document.getElementById( "removed-wrote" ).hidden = false;
				document.getElementById( "removed-text" ).value = text;
			} , LONG );
			for ( const screen of [ "setup" , "not-set-up" , "sign-in" , "removed" ] ) {
				await owner.evaluate( ( screen ) => {
					for ( const section of document.querySelectorAll( "#main > section" ) ) section.hidden = section.id !== `screen-${screen}`;
				} , screen );
				await check( screen );
			}
			for ( const why of [ "signed_out" , "closed" , "link" ] ) {
				await owner.evaluate( ( [ why , name ] ) => {
					Shell.main = `https://${name.toLowerCase()}.example.com`;
					Pass.show( why );
				} , [ why , LONG ] );
				await check( `pass-${why}` );
			}
			const context = await browser.newContext( { viewport , hasTouch: touch , baseURL: host.address } );
			const visitor = await context.newPage();
			await visitor.goto( "/" );
			await visitor.locator( "#screen-signed-out" ).waitFor();
			await checkOf( visitor , info , touch )( "signed-out" );
			await context.close();
		});

		test( "the settings fit" , async ( { owner } , info ) => {
			// Every screen in all themes takes more than a minute in some browsers.
			test.setTimeout( 300_000 );
			const check = checkOf( owner , info , touch );
			const body = owner.locator( "#manage-body" );
			await owner.goto( "/test" );
			const frame = await frameOf( owner );
			await frame.evaluate( async ( long ) => {
				await host.log( "error" , `${long} ${long}` , { [ long ]: long } );
				await host.result( await host.start( "lambdas/echo" , { a: long } ) );
			} , LONG );
			// The bar is as full as it can be.
			await owner.evaluate( ( name ) => {
				Attention.look = () => Attention.count( 12 );
				const { showBar } = Shell;
				Shell.showBar = function () { showBar.call( this , name , "" ); };
			} , LONG );
			const open = async ( path , shown = `#manage-nav a[href$="${path}"][aria-current]` ) => {
				await owner.evaluate( ( path ) => Manage.goTo( path ) , path );
				await owner.locator( shown ).waitFor();
			};
			await open( "/_host/apps" );
			await check( "apps" );
			await body.locator( "button.shell-row" ).first().click();
			await owner.locator( ".shell-form" ).waitFor();
			await check( "app-form" );
			await body.getByRole( "tab" , { name: "Text" , exact: true } ).click();
			await body.locator( ".shell-form textarea" ).fill( `name: ${LONG}${LONG}\n${LONG}: 1\n` );
			await body.getByRole( "button" , { name: "Save" , exact: true } ).click();
			await body.locator( ".alert-danger" ).waitFor();
			await check( "app-text" );
			await open( "/_host/collections" );
			await check( "collections" );
			await body.locator( "button.shell-row" ).first().click();
			await owner.locator( ".shell-form" ).waitFor();
			await check( "collection" );
			await open( "/_host/instances" );
			await check( "instances" );
			await owner.evaluate( ( name ) => {
				const { send } = Transport;
				const answers = { "carry.groups": { items: [ { id: "g" , name } ] } , "members.places": { items: [ { id: "x" , name } , { id: "z" , name } ] } };
				Transport.send = async function ( verb , input ) { return answers[ verb ] ?? send.call( this , verb , input ); };
				const one = { id: "x" , name , short_name: name.toLowerCase() , people: 3 , docs: 40 , apps: [ { id: "a" , name } ] , collections: [ name ] };
				const own = [ { id: "y" , name , role: "instance-admin" , instance: one } ];
				return Manage.enter( () => InstanceList.one( one , own , true ) );
			} , LONG );
			await check( "instance" );
			const docs = [ { collection: LONG , host: 1000 , browser: 1000 } ];
			await owner.evaluate( ( [ name , docs ] ) => {
				const plan = { name , into: "n" , members: [ "a" , "b" ].map( ( account ) => ( { account , name , place: "both" } ) ) , docs , missing: [ name ] , apps: [ name ] , shared: 3 };
				const { send } = Transport;
				Transport.send = async function ( verb , input ) { return verb === "carry.plan" ? plan : send.call( this , verb , input ); };
				return Manage.enter( () => CarryGroup.preview( { members: [] } , { name } ) );
			} , [ LONG , docs ] );
			await check( "carry-group" );
			await owner.evaluate( ( [ name , docs ] ) => {
				const shared = [ { list: "1" , group: null , what: "go" } , { list: "2" , group: name , what: "copy" } , { list: "3" , group: null , what: "stay" } ].map( ( one ) => ( { ...one , collection: name , docs: 1000 , names: [ name , name ] , with: [ name , name ] } ) );
				const plan = { into: "n" , is_new: true , docs , schedules: 3 , missing: [ name ] , shared };
				const { send } = Transport;
				Transport.send = async function ( verb , input ) { return verb === "carry.plan" ? plan : send.call( this , verb , input ); };
				return Manage.enter( () => Carry.preview( { name } , { role: "user" } , { name } ) );
			} , [ LONG , docs ] );
			await check( "carry-person" );
			await owner.evaluate( ( name ) => {
				const at = new Date().toISOString();
				const side = { id: "a" , name , instance: { id: "x" , name } };
				const one = ( id , more ) => ( { id , at , ends_at: at , from: side , to: { ...side , id: "b" } , name , what: "{\"kind\":\"all\"}" , docs: 1000 , parts: 3 , size: 9 , state: "ready" , takes: false , gives: false , ...more } );
				const { send } = Transport;
				const answers = { "exports.mine": { items: [] } , "copies.list": { items: [ one( "1" , { takes: true } ) , one( "2" , { gives: true } ) , one( "3" , { gives: true , state: "asked" } ) , one( "4" , { state: "sealing" } ) ] } };
				Transport.send = async function ( verb , input ) { return answers[ verb ] ?? send.call( this , verb , input ); };
				Copies.choices = async () => [ { label: Text.get( "copies.group" , { name } ) , name , what: { kind: "all" } } ];
				Copies.people = async () => [ { ...side , reads: [] } ];
			} , LONG );
			await open( "/_host/copies" , "#manage-body .shell-row >> nth=0" );
			await check( "copies" );
			await owner.evaluate( ( name ) => {
				const one = { id: "x" , name , apps: [ { id: "a" , name } ] , collections: [ name ] };
				return Manage.enter( () => InstanceList.add( [ one ] , [] ) );
			} , LONG );
			await body.getByLabel( "Settings to start with" ).selectOption( "x" );
			await check( "instance-add" );
			await open( "/_host/repos" );
			await body.locator( "details" ).first().evaluate( ( all ) => { for ( const one of [ all , ...all.querySelectorAll( "details" ) ] ) one.open = true; } );
			await check( "repos" );
			await body.locator( "button.shell-row" ).first().click();
			await owner.locator( ".shell-back" ).waitFor();
			await check( "versions" );
			await owner.evaluate( ( name ) => Manage.enter( () => RepoList.settings( { name , address: `https://example.com/${name}` , has_token: true , has_webhook_secret: true , check_every: 300 , hook: `https://${name}.example.com/hook` } ) ) , LONG );
			await check( "repo-settings" );
			await owner.evaluate( () => Manage.enter( () => RepoList.add() ) );
			await check( "repo-add" );
			await open( "/_host/logs" );
			await body.locator( ".shell-line details" ).first().evaluate( ( one ) => { one.open = true; } );
			await check( "logs" );
			await body.getByRole( "tab" , { name: "Times of lambdas" } ).click();
			await body.locator( ".card" ).first().waitFor();
			await check( "times" );
			await open( "/_host/keys" , "#screen-manage.is-own" );
			await body.getByRole( "button" , { name: "Connect Claude" } ).click();
			await body.getByLabel( "What it can open" ).selectOption( "ticked" );
			await check( "claude" );
			await body.getByLabel( "What it is for" ).selectOption( "app" );
			await check( "claude-app" );
			await owner.evaluate( ( name ) => Manage.enter( () => [ name , Connectors.result( { key: `${name}.${name}` } , name , `https://${name}.example.com/_host/mcp/${name}` , false ) ] ) , LONG );
			await check( "claude-result" );
			await owner.evaluate( ( name ) => Manage.enter( () => {
				const accounts = [ "1" , "2" ].map( ( id ) => ( { id , name , instance: name , apps: [ { collections: { [ name ]: true , cards: false } , lambdas: [ `${name}/lambdas/${name}` ] } ] } ) );
				return [ name , AllowClient.form( { id: "A".repeat( 22 ) , key: null , proof: null } , { name , app: name , origin: `https://${name}.example.com` , accounts } ) ];
			}) , LONG );
			await check( "allow-client" );
			await owner.evaluate( ( name ) => {
				const at = new Date().toISOString();
				const app = { id: "app" , name , wants: [ `https://${name}.example.com/${name}` ] , hosts: [ `${name}.example.com` , "example.com" ] , is_allowed: true };
				const one = { service: name , name , kind: "sign_in" , account: "1" , account_name: name , instance: name , apps: [ app , app ] , at , can: [] , is_broken: false , a_day: null , level: "own" , fields: [] , get_it_at: null };
				const key = { ...one , service: "key" , kind: "key" , account: "2" , at: null , level: null , fields: [ { field: "key" , name: "" } , { field: "other" , name } ] , get_it_at: "https://example.com/" };
				const all = [ one , { ...one , is_broken: true } , { ...key , level: "instance" } , { ...key , level: "host" } , key ];
				const about = ( more ) => new URLSearchParams( { app: "app" , view: "/" , ...more } );
				return Manage.enter( () => [ name , Build.card( "" , Build.rows( all.map( ( one ) => Services.row( one , all ) ) , "" ) ) , Services.forOwner( `https://${name}.example.com/_host/connected` ) , Services.question( one , about() ) , ...Services.question( key , about() ) , Services.question( one , about( { disconnect: "x" } ) ) ] );
			} , LONG );
			await body.locator( "details" ).evaluateAll( ( all ) => all.forEach( ( one ) => { one.open = true; } ) );
			await check( "services" );
			await owner.evaluate( ( name ) => {
				const made = new Date().toISOString();
				const wanted = { address: `https://${name}.example.com` , instance: name , published_by: [ `${name}/lambdas/${name}` ] , allowed_hosts: [ `${name}.example.com` ] , framed_by: [ `https://${name}.example.com` ] };
				const one = { app: "app" , app_name: name , name , is_owner: true , allowed: wanted , wanted , sum: "x" , used: 1e9 , times: [ made , made ] , live: { version: 1 , made , files: 1000 } , problem: null };
				return Manage.enter( () => [ name , Build.card( "" , Build.rows( [ one , { ...one , wanted: undefined , problem: name } , { ...one , allowed: null , live: null } ].map( ( one ) => Sites.row( one ) ) , "" ) ) , Sites.question( one ) ] );
			} , LONG );
			await check( "sites" );
			await owner.evaluate( () => Bell.showNumber( 1234 ) ?? Notices.put( "bell" , Text.get( "bell.asks" ) , "bell.choose" , () => {} , () => {} ) );
			await check( "bell" );
			await owner.evaluate( ( name ) => {
				Notices.close( "bell" );
				Bell.showNumber( 0 );
				const [ id , at ] = [ "x" , new Date().toISOString() ];
				const list = Build.make( "div" , "shell-rows" , ...[ true , false ].map( ( is_read ) => Bell.row( { id , title: name , text: `${name} `.repeat( 20 ) , instance: name , at , is_read } ) ) );
				const lowest = { x: "low" , pushover: "none" };
				const now = { can_push: true , push_key: "" , devices: [ { id , name , app: name , is_this: false } ] , services: [ { kind: "pushover" , is_set: true } , { kind: "ipb" , is_set: false } ] , quiet: { from: "22:00" , to: "07:00" } , apps: [ { id , name , lowest } ] , host: lowest };
				return Manage.enter( () => [ name , Build.card( "" , list ) , NoticeChoices.device( now ) , ...now.services.map( ( one ) => NoticeChoices.service( one ) ) , NoticeChoices.quiet( now ) , NoticeChoices.what( now ) ] );
			} , LONG );
			await body.locator( "details" ).evaluateAll( ( all ) => all.forEach( ( one ) => { one.open = true; } ) );
			await check( "notices" );
			await open( "/_host/home-screen" , "#manage-body ol" );
			await check( "home-screen" );
			await open( "/_host/jobs" );
			await check( "jobs" );
			await body.getByRole( "button" , { name: "Result" } ).first().click();
			await body.locator( "pre" ).waitFor();
			await check( "job-result" );
			await open( "/_host/jobs" );
			await body.getByRole( "button" , { name: "Add a schedule" } ).click();
			await body.locator( "host-field select" ).first().waitFor();
			await body.locator( "details" ).evaluateAll( ( all ) => all.forEach( ( one ) => { one.open = true; } ) );
			await check( "schedule" );
			await owner.evaluate( ( name ) => {
				const at = new Date().toISOString();
				const one = ( more ) => ( { id: "1" , name , label: null , lambda: `repo/lambdas/${name}` , cron: "0 8 * * 1-5" , zone: "America/Argentina/Buenos_Aires" , app: name , account: "a" , next_at: at , ran_at: at , skipped_at: at , paused: null , by_person: true , ...more } );
				const accounts = [ { id: "a" , name , is_over: false , instance: { id: "x" , name } } ];
				const row = ( more ) => Schedules.row( one( more ) , accounts );
				return Manage.enter( () => [ name , Build.card( "" , Build.rows( [ row() , row( { paused: "failed" } ) , row( { cron: undefined , changes: name , paused: "flood" } ) ] , "" ) ) ] );
			} , LONG );
			await check( "schedules" );
			await owner.evaluate( ( name ) => {
				const at = new Date().toISOString();
				const place = { instance: { id: "x" , name } };
				const one = { lambda: `repo/lambdas/${name}` , description: name , memory: 256e6 , is_on: true , person: name , since: at , can: { [ name ]: "change" } , collections: { [ name ]: "change" } };
				const list = Build.make( "div" , "shell-rows" );
				AlwaysOn.fill( list , place , { items: [ { ...one , state: "runs" } , { ...one , state: "waits" , failures: 12 , reason: name , next_at: at } , { ...one , state: "no_person" } ] } );
				return Manage.enter( () => [ name , Build.card( name , list ) , AlwaysOn.form( place , one )[ 1 ] ] );
			} , LONG );
			await check( "always" );
			await owner.evaluate( ( name ) => Manage.enter( () => [ name , Build.card( "" , Build.rows( [ Webhooks.row( { name , address: `https://example.com/${name}` , at: new Date().toISOString() , wrong: name } , { id: "x" } ) ] , "" ) ) , Webhooks.secret( `whsec_${name}` ) ] ) , LONG );
			await check( "webhooks" );
			await open( "/_host/security" );
			await body.getByRole( "radio" , { name: /^Convenient/ } ).first().check();
			await body.getByText( "Details" , { exact: true } ).first().click();
			await body.locator( "select" ).last().selectOption( { index: 1 } );
			await body.getByText( /The host can open everything of|The host can open nothing of/ ).first().waitFor();
			await check( "security" );
			await owner.evaluate( () => { Manage.draft = null; } );
			await open( "/_host/usage" );
			await check( "usage" );
			await open( "/_host/backups" );
			await check( "backups" );
			await open( "/_host/apps" );
			await body.getByRole( "button" , { name: "Export" , exact: true } ).click();
			await body.getByLabel( "App" , { exact: true } ).waitFor();
			await check( "export" );
			// Every state of an import, with as much to say as there can be.
			for ( const state of [ "arriving" , "opening" , "ready" , "taking" , "taken" , "undone" ] ) {
				await owner.evaluate( ( [ state , name ] ) => {
					const collection = { name , is_new: true , new: 10 , same: 10 , waiting: 10 , clashes: 10 , closed: 10 };
					const one = { id: "x" , name , size: 10 , arrived: state === "opening" ? 10 : 5 , state , problem: `it is ${name} ${name}` , from: name , made_at: new Date().toISOString() , added: 10 , people: [] , secrets: [ name , name ] , app: { name , slug: name.toLowerCase().replaceAll( /\W+/g , "-" ) , is_here: true , missing: [ name , name ] , problem: `it is ${name}` } , collections: [ collection , { ...collection , is_blocked: true } ] };
					const { send } = Transport;
					Transport.send = async ( verb , input ) => verb === "imports.show" ? one : send.call( Transport , verb , input );
					const box = Build.make( "div" , "shell-manage" );
					document.getElementById( "manage-body" ).replaceChildren( box );
					return Imports.draw( box , "x" ).finally( () => { Transport.send = send; } );
				} , [ state , LONG ] );
				await check( `import-${state}` );
			}
			await owner.evaluate( async ( title ) => {
				const page = await Page.openApart( "/test" );
				const { id } = await Trash.ask( page , Docs , "docs.create" , { collection: "cards" , data: { title } } );
				await Trash.ask( page , Docs , "docs.delete" , { collection: "cards" , id } );
				Trash.path = "/test";
			} , LONG );
			await open( "/_host/trash" , "#manage-body select" );
			await body.locator( "select" ).selectOption( { label: "Test" } );
			await body.locator( ".shell-row" , { hasText: LONG } ).first().waitFor();
			await check( "trash" );
			await open( "/_host/look" , "#manage-body .shell-theme[aria-pressed=true]" );
			await check( "look" );
			await body.getByRole( "button" , { name: "Make my own" } ).click();
			await body.locator( ".shell-sample" ).waitFor();
			// A color that nothing can be read on, for every line of the list.
			await body.getByLabel( "Background" ).fill( "#000000" );
			await body.locator( ".alert-warning" ).waitFor();
			await check( "look-own" );
			await body.getByLabel( "Name" ).fill( LONG );
			await owner.evaluate( () => { Manage.draft = null; } );
			await owner.evaluate( ( name ) => {
				const { send } = Transport;
				Transport.send = async function ( verb , input ) {
					const items = [ "app" , "backup_late" , "restore_test_late" , "config" , "disk" , "keys" , "release" , "repo" , "secret" , "slow" ].map( ( kind ) => ( { kind , name , reason: `it is ${name} ${name}` } ) );
					const of = [ "place_ends" , "place_ended" , "left_behind" , "invite_over" , "storage_nearly_full" ].map( ( kind ) => ( { kind , name , reason: kind.startsWith( "place" ) ? "2030-12-31" : "95" , account: "x" , instance: { id: "x" , name } } ) );
					if ( verb === "attention.mine" ) return { items: of , manages: true , is_owner: true , helped: [] , ending: [] };
					return verb === "attention.list" ? { items } : send.call( this , verb , input );
				};
			} , LONG );
			await owner.evaluate( () => Manage.goTo( "/_host/attention" ) );
			await body.locator( ".shell-row" ).nth( 14 ).waitFor();
			await check( "attention" );
			await owner.evaluate( ( name ) => { Ask.show( name , `${name} `.repeat( 30 ) , name.slice( 0 , 30 ) , name.slice( 0 , 30 ) , { value: name } ); } , LONG );
			await check( "ask-text" );
		});

		test( "the screens for sharing fit" , async ( { owner } , info ) => {
			const check = checkOf( owner , info , touch );
			await owner.goto( "/test" );
			const frame = await frameOf( owner );
			await owner.evaluate( ( name ) => {
				const at = "2030-12-31T10:00:00Z";
				const me = Page.current.me.id;
				const members = [
					{ account: me , name , can: "change" , manages: true , until: null },
					{ account: "b" , name , can: "add" , manages: false , until: at , is_waiting: true , is_unchecked: true },
					{ account: "c" , name , can: "change" , manages: true , until: null },
					{ group: "g" , name , can: "read" , manages: false , until: at , count: 1000 },
				];
				Object.assign( Sharing , {
					access: async () => ( { owner: { account: me , name } , can: "change" , manages: true , members } ),
					groups: async () => ( { items: [ { id: "g" , name , members: 1000 , can: "change" , manages: true , is_everyone: false } ] } ),
					groupMembers: async () => ( { items: members.slice( 0 , 2 ) } ),
					keysOf: async () => ( { isShut: true , names: [ name , name ] } ),
					find: async () => ( { items: [ { id: "x" , kind: "person" , name } , { id: "z" , kind: "person" , name } , { id: "y" , kind: "group" , name } ] } ),
				});
				Object.assign( Links , {
					list: async () => ( { items: [ { id: "l" , kind: "view" , name , made: at , ends: at , works: true } , { id: "m" , kind: "view" , name , made: at , ends: null , works: false } ] } ),
				});
			} , LONG );
			const panel = owner.locator( "#sharing" );
			const pick = async () => {
				await panel.locator( "host-people input" ).fill( "d" );
				await panel.locator( ".host-people-one" ).first().click();
				await panel.locator( "host-people input" ).fill( "d" );
				await panel.locator( ".host-people-one" ).first().waitFor();
			};
			const closed = frame.evaluate( () => host.share( "cards" , "any" ).then( () => "" ) );
			await panel.locator( "details" ).first().waitFor();
			await panel.locator( "details" ).evaluateAll( ( all ) => { for ( const one of all ) one.open = true; } );
			await pick();
			await check( "sharing" );
			await panel.getByRole( "button" , { name: "All groups" } ).or( panel.getByRole( "button" , { name: "Groups" , exact: true } ) ).click();
			await panel.locator( "button.shell-row" ).waitFor();
			await check( "sharing-groups" );
			await panel.locator( "button.shell-row" ).click();
			await panel.locator( "details" ).first().waitFor();
			await panel.locator( "details" ).evaluateAll( ( all ) => { for ( const one of all ) one.open = true; } );
			await pick();
			await check( "sharing-group" );
			await panel.locator( "[data-close]" ).click();
			await closed;
		});

		test( "the list of what waits fits" , async ( { owner } , info ) => {
			const check = checkOf( owner , info , touch );
			await owner.goto( "/test" );
			await frameOf( owner );
			await owner.evaluate( ( name ) => {
				const { app , me } = Page.current;
				const at = new Date().toISOString();
				const change = { verb: "docs.set" , input: { collection: "cards" , id: "x" , fields: { title: name } } , collection: "cards" , of: "c" , id: "x" , name };
				const one = ( once , more ) => ( { once , at , order: 1 , account: me.id , app , kind: "docs" , path: "/" , act: {} , changes: [ change ] , questions: [] , ...more } );
				const about = { collection: "cards" , of: "c" , id: "x" , name };
				const value = ( text ) => ( { value: text } );
				const all = [
					one( "a" , { state: "waiting" , changes: [ change , { ...change , name: "Other" } ] } ),
					one( "b" , { state: "refused" , why: "read_only" , said: name } ),
					one( "c" , { state: "old" } ),
					one( "d" , { state: "waiting" , kind: "start" , name: `lambdas/${name}` , changes: [] } ),
					one( "e" , { state: "asks" , questions: [
						{ ...about , kind: "field" , path: `/${name}` , mine: value( `${name} `.repeat( 60 ) ) , theirs: value( name ) },
						{ ...about , kind: "told" , path: "/title" , mine: value( [ name ] ) , theirs: null },
						...[ "gone" , "delete" , "taken" ].map( ( kind ) => ( { ...about , kind , path: "" } ) ),
					]}),
				];
				// The real one would look for them on the disk.
				Waiting.load = async () => {};
				Waiting.renew = async () => {};
				Waiting.due = () => [];
				Waiting.entries = new Map( all.map( ( entry ) => [ entry.once , entry ] ) );
				document.getElementById( "updating" ).hidden = false;
				WaitingPanel.show();
			} , LONG );
			await owner.locator( "#waiting-line" ).waitFor();
			await check( "waiting-line" );
			await owner.evaluate( () => { document.getElementById( "updating" ).hidden = true; } );
			await owner.locator( "#waiting-line" ).click();
			await owner.locator( "#waiting .shell-waiting-question" ).nth( 4 ).waitFor();
			await check( "waiting" );
		});

		test( "the screens for people fit" , async ( { owner } , info ) => {
			const check = checkOf( owner , info , touch );
			const body = owner.locator( "#manage-body" );
			await owner.goto( "/" );
			await owner.waitForFunction( () => Owner.isOpen );
			// Everything that can be there at once, with as much to say as there can be.
			await owner.evaluate( ( name ) => {
				const at = new Date().toISOString();
				const place = { id: "x" , name , short_name: name.toLowerCase() , role: "owner" };
				const one = ( id , role , more ) => ( { id , person: id , name: `${name} ${id}` , role , ends: "2030-12-31" , ends_soon: false , is_over: false , used_at: at , is_self: false , is_service: false , may_change: true , ...more } );
				const members = [ one( "a" , "owner" , { is_self: true } ) , one( "b" , "instance-admin" ) , one( "c" , "user" , { is_over: true } ) , ..."defghi".split( "" ).map( ( id ) => one( id , "user" ) ) , one( "r" , "user" , { is_service: true , ends: null } ) , one( "s" , "instance-admin" , { is_service: true , is_over: true } ) ];
				const invite = { id: "i" , state: "open" , may_change: true , role: "instance-admin" , name , by: name , made_at: at , ends_at: at , places: null , count: 0 , joined: [] };
				const limits = { storage: null , requests: null , running: 5 , queue: null , memory: null , cpu: null };
				const usual = { storage: 10_000_000_000 , requests: 6000 , running: 10 , queue: 1000 , memory: 2_000_000_000 , cpu: 4 };
				const own = { id: "a" , name , role: "owner" , is_over: false , instance: { id: "x" , name } };
				const answers = {
					"members.places": { items: [ place , { ...place , id: "y" } ] },
					"members.list": { items: members , role: "owner" },
					"everyone.list": { items: members.filter( ( { is_service } ) => !is_service ).map( ( { id , name , role , ends , is_over , may_change , ...rest } ) => ( { ...rest , name , places: [ "x" , "y" ].map( ( at ) => ( { account: id + ( at === "x" ? "" : "2" ) , instance: { id: at , name } , name , role , groups: [ { id: "g" , name } ] , ends , is_over , may_change } ) ) } ) ) , next: "more" , count: 1000 },
					"everyone.preview": { will: members.slice( 1 , 4 ).map( ( { id , name } ) => ( { account: id , name , instance: { id: "x" , name } } ) ) , not: [ "role_too_low" , "above" ].map( ( why ) => ( { account: why , name , instance: { id: "x" , name } , why } ) ) , hash: "h" },
					"why.look": { why: "no_key" , app: "a" , name , owner: name },
					"members.left": { items: [ { account: "z" , name , at , docs: 1000 , sealed: 1000 , apps: [ { name , docs: 1000 } , { name , docs: 1000 } ] } ] },
					"everyone.look": { ...members[ 1 ] , joined_at: at , invited_by: name , devices: [ { id: "1" , name , used_at: at } , { id: "2" , name: "Safari on iPhone" , used_at: at } ] , groups: [ { id: "g" , name } ] , keys: [ { name , used_at: at } , { name , used_at: null } ] , schedules: [ { name , is_trigger: true , is_paused: true , ran_at: at } , { name , is_trigger: false , is_paused: false , ran_at: null } ] , always: [ { name , since: at } ] , pick: { host_access: "chosen" , key_access: "none" , owner_recovery: "on" , is_own: true } , places: [ { account: "q" , instance: { id: "z" , name } , role: "instance-admin" , groups: [ { id: "g" , name } ] , ends: "2030-12-31" , is_over: false , apps: [ { id: "a" , name , may_open: true } ] , use: { used: 9e9 } } ] , may_help: true , second: { codes: true , passkeys: 20 , is_locked: true } , own_role: "owner" , apps: [ { id: "a" , name , opened_at: at , may_open: true } , { id: "b" , name , opened_at: null , may_open: false } ] , use: { limits , usual , used: 9e9 , docs: 4e9 , files: 2e9 , trash: 1e9 , copies: 1e9 , jobs: 1e9 } , instance: { id: "x" , name } },
					"invites.list": { items: [ invite , { ...invite , id: "j" , places: 1000 , count: 999 , joined: [ name , name , name ] } , { ...invite , id: "k" , state: "stopped" } , { ...invite , id: "l" , state: "over" } , { ...invite , id: "m" , state: "full" , places: 7 , count: 7 } ] },
					"app_rights.list": { items: [ { id: "a" , name , is_limited: true , people: [ "d" ] , groups: [ "g" ] , off: [] } , { id: "b" , name , is_limited: false , people: [] , groups: [] , off: [ "c" ] } ] , groups: [ { id: "g" , name } ] },
					"instances.limits": { limits , usual },
					"carry.list": { items: [] },
					"exports.mine": { items: [] },
					"copies.people": { items: [ { id: "b" , name , instance: { id: "x" , name } , reads: [] } ] },
					"accounts.list": { items: [ own ] },
					"hooks.list": { items: [ { name: "mail" , account: "a" , lambda: `test/lambdas/${name}` , app_name: name , is_off: true , came_at: at , old_until: at } , { name: "form" , account: "b" , lambda: "test/lambdas/hook" , app_name: null , is_off: false , came_at: null , old_until: null } ] },
					"webhooks.list": { items: [ { name: "there" , address: `https://example.com/${name}` , at , wrong: null } ] },
				};
				Attention.asked = Infinity;
				const { send } = Transport;
				Transport.send = async function ( verb , input ) {
					if ( verb === "everyone.look" ) return { ...answers[ verb ] , id: input.account };
					return answers[ verb ] ?? send.call( this , verb , input );
				};
				Letting.invite = async () => ( { link: `https://${name}.example.com/_host/join#invite=${"x".repeat( 400 )}` , expires_at: at } );
				Notices.show( { helped: [ { by: name , at , what: "link" } , { by: `${name} b` , at , what: "link" } , { by: name , at , what: "reset" } , { by: name , at , what: "unlock" } , { by: name , at , what: "added" } ] , ending: [ { instance: name , ends: "2030-12-31" , is_over: false } , { instance: name , ends: "2020-12-31" , is_over: true } ] } );
				Notices.put( "key" , Text.get( "notices.key" ) , "notices.look" , () => {} );
			} , LONG );
			const open = () => owner.evaluate( () => Manage.goTo( "/_host/people" ) );
			await open();
			await body.getByLabel( "Find somebody" ).waitFor();
			await body.locator( "details" ).evaluateAll( ( all ) => { for ( const one of all ) one.open = true; } );
			await check( "people" );
			await body.locator( "button.shell-row" , { hasText: " b" } ).first().click();
			await body.getByLabel( "Until" ).waitFor();
			await body.getByRole( "button" , { name: "Remove from the whole host" } ).click();
			await check( "person" );
			await body.getByRole( "button" , { name: "Find out" } ).click();
			await expect( body ).toContainText( "no device of theirs has its key yet" );
			await check( "person-why" );
			await open();
			await body.getByRole( "button" , { name: "Choose all 1000" } ).click();
			await body.getByRole( "button" , { name: "Change 1000" } ).click();
			for ( const what of [ "groups" , "limits" ] ) {
				await body.getByLabel( "What to change" ).selectOption( what );
				await body.getByRole( "button" , { name: "See who will change" } ).click();
				await expect( body ).toContainText( "Will not change: 2" );
				await check( `people-change-${what}` );
			}
			await open();
			await body.getByRole( "button" , { name: "Invite somebody" } ).click();
			await body.getByLabel( "Who is it for" ).selectOption( "group" );
			await check( "invite-add" );
			await body.getByRole( "button" , { name: "Make a link" } ).click();
			await body.locator( "canvas" ).waitFor();
			await check( "invite-link" );
			await open();
			await body.locator( "button.shell-row" , { hasText: "999 of 1000" } ).click();
			await body.getByLabel( "From now on" ).waitFor();
			await check( "invite" );
			await open();
			await body.locator( "button.shell-row" , { hasText: "Only admins" } ).click();
			await body.getByLabel( "Who comes later" ).waitFor();
			await check( "app-people" );
			await open();
			await body.locator( "details" ).evaluateAll( ( all ) => { for ( const one of all ) one.open = true; } );
			await body.locator( "button.shell-row" , { hasText: "7 of 7" } ).click();
			await expect( body ).toContainText( "All places are taken" );
			await check( "invite-full" );
		});

		test( "the screens of joining fit" , async ( { owner , browser , host } , info ) => {
			await owner.goto( "/" );
			await owner.waitForFunction( () => Owner.isOpen );
			const context = await browser.newContext( { viewport , hasTouch: touch } );
			const page = await context.newPage();
			const check = checkOf( page , info , touch );
			await page.goto( await host.command( "invite" , "home" ) );
			await page.locator( "#join-name" ).waitFor();
			await page.evaluate( ( name ) => {
				document.getElementById( "join-heading" ).textContent = Text.get( "join.heading" , { instance: name } );
				document.getElementById( "join-body" ).textContent = Text.get( "join.body_by" , { name } );
				const other = document.getElementById( "join-switch" );
				other.textContent = Text.get( "join.switch" , { name } );
				other.hidden = false;
				document.getElementById( "join-with" ).textContent = Text.get( "join.with" , { name } );
				document.getElementById( "join-there" ).textContent = Text.get( "join.there" , { name , instance: name } );
				for ( const id of [ "join-own" , "join-there" , "join-pin-field" , "join-return" ] ) document.getElementById( id ).hidden = false;
				document.getElementById( "join-return" ).open = true;
			} , LONG );
			await check( "join" );
			await page.locator( "#join-name" ).fill( "Alex" );
			await page.locator( "#join-form button" ).click();
			await page.locator( "#recovery-later" ).waitFor();
			await check( "join-recovery" );
			await page.locator( "#recovery-later" ).click();
			await page.locator( "#passkey-later" ).click();
			await page.locator( ".shell-app" ).first().waitFor();
			await page.evaluate( ( name ) => {
				const line = document.getElementById( "home-wrong" );
				line.textContent = Text.get( "home.wrong_keys" , { names: name } );
				line.hidden = false;
			} , LONG );
			await check( "home-wrong" );
			await page.goto( `${host.address}/_host/account` );
			await page.locator( "#account-recovery" ).waitFor();
			await check( "account-no-recovery" );
			await context.close();
		});

		test( "the screens of a second step fit" , async ( { owner , browser , host } , info ) => {
			const check = checkOf( owner , info , touch );
			await owner.goto( "/_host/account" );
			await owner.locator( "#account-devices" ).waitFor();
			const at = new Date( 2026 , 11 , 30 , 23 , 55 ).toISOString();
			const look = { codes: null , passkeys: [] , waits: null , passwords: true , password: null , pin: null , can_have_pin: true };
			const show = ( more ) => owner.evaluate( ( look ) => Second.showAccount( look ) , { ...look , ...more } );
			await show( {} );
			await check( "second-off" );
			await show( { codes: { since: at , left: 10 } , waits: 900 , password: { name: LONG , at } , pin: { at } } );
			await check( "second-on" );
			await show( {} );
			await owner.locator( "#account-second" ).getByRole( "button" , { name: "Set up codes" } ).click();
			await owner.locator( "#second-secret" ).waitFor();
			await check( "second-secret" );
			await owner.evaluate( () => Second.showEmergency( document.getElementById( "account-second" ).querySelector( ".card-body > div" ) , Array( 10 ).fill( "mmmm-wwww-mmmm-wwww" ) , () => {} ) );
			await check( "second-emergency" );
			await owner.evaluate( () => Second.require() );
			await owner.locator( "#second-passkey button" ).waitFor();
			await check( "second-required" );

			const context = await browser.newContext( { viewport , hasTouch: touch } );
			const page = await context.newPage();
			const checkOut = checkOf( page , info , touch );
			await page.goto( host.address );
			await page.locator( "#screen-signed-out" ).waitFor();
			await page.evaluate( () => {
				document.getElementById( "password-form" ).hidden = false;
				document.getElementById( "signed-out-body" ).textContent = Text.get( "signed_out.body_password" );
			});
			await checkOut( "signed-out-password" );
			for ( const codes of [ true , false ] ) {
				await page.evaluate( ( codes ) => { Second.ask( "links.use" , {} , { codes , passkey: true } ); } , codes );
				await checkOut( codes ? "code" : "code-passkey" );
			}
			await context.close();
		});

		test( "the screens of the owner key fit" , async ( { page , browser , fresh } , info ) => {
			const check = checkOf( page , info , touch );
			await startSetup( page , fresh );
			await check( "recovery" );
			await page.locator( "#recovery-saved" ).click();
			await page.locator( "#passkey-button" ).waitFor();
			for ( const step of [ "make" , "first" , "second" , "simple" ] ) {
				await page.evaluate( ( step ) => Passkey.go( step ) , step );
				await check( `passkey-${step}` );
			}
			await page.goto( `${fresh.address}/_host/account` );
			await page.locator( "#keys-code input" ).waitFor();
			await check( "keys" );
			await confirmKeys( page , fresh );
			await page.locator( "#home-empty" ).waitFor();
			await page.goto( `${fresh.address}/_host/account` );
			await page.locator( "#account-passkey" ).waitFor();
			await page.locator( "#account-devices" ).waitFor();
			await check( "account-open" );
			await page.getByRole( "button" , { name: "Replace" } ).click();
			await page.locator( "#recovery-keep" ).waitFor();
			await check( "recovery-replace" );

			const context = await browser.newContext( { viewport , hasTouch: touch } );
			const closed = await context.newPage();
			await closed.goto( await fresh.link() );
			await closed.locator( "#sign-in-closed" ).waitFor();
			await checkOf( closed , info , touch )( "sign-in-closed" );
			await closed.locator( "#sign-in-button" ).click();
			await closed.locator( "#home-closed" ).waitFor();
			await checkOf( closed , info , touch )( "home-closed" );
			await closed.locator( "#home-closed a" ).click();
			await closed.locator( "#ways-account #ways" ).waitFor();
			await closed.locator( "#devices-others" ).waitFor();
			await checkOf( closed , info , touch )( "account-closed" );
			await page.goto( `${fresh.address}/_host/account` );
			await page.locator( "#devices-others" ).click();
			// A name can be this long.
			await page.locator( "#devices-list p" ).nth( 3 ).evaluate( ( line , long ) => { line.textContent = long; } , LONG );
			await check( "account-devices" );
			await context.close();
		});
	});
}

// What a page writes in a dialog cannot push the name of the app, the field or the buttons out of the window.
for ( const [ size , width , height ] of [ [ "phone" , 360 , 640 ] , [ "phone on its side" , 640 , 360 ] , [ "computer" , 1280 , 800 ] ] ) {
	test( `a long dialog of a page keeps its heading, field and buttons in view on a ${size}` , async ( { owner } ) => {
		await owner.setViewportSize( { width , height } );
		await owner.goto( "/test" );
		const frame = await frameOf( owner );
		const texts = { lines: "line\n".repeat( 399 ) , word: "W".repeat( 2000 ) , both: "line of words\n".repeat( 60 ) + "W".repeat( 1000 ) };
		const long = ( letter ) => letter.repeat( 30 );
		for ( const [ name , text ] of Object.entries( texts ) ) {
			const answer = frame.evaluate( ( [ text , yes , no ] ) => host.askText( text , { yes , no } ) , [ text , long( "W" ) , long( "M" ) ] );
			await expect( owner.locator( "#ask-text" ) ).toBeVisible();
			await expect( owner.locator( "#ask-yes" ) ).toBeEnabled();
			const seen = await owner.evaluate( () => Object.fromEntries( [ "ask-heading" , "ask-input" , "ask-yes" , "ask-no" , "ask" ].map( ( id ) => {
				const element = document.getElementById( id );
				const box = ( id === "ask" ? element.firstElementChild : element ).getBoundingClientRect();
				return [ id , { top: box.top , bottom: box.bottom , left: box.left , right: box.right , height: box.height } ];
			})));
			for ( const [ id , box ] of Object.entries( seen ) ) {
				expect( [ name , id , box.top >= 0 , box.left >= 0 , box.bottom <= height , box.right <= width ] , JSON.stringify( box ) ).toEqual( [ name , id , true , true , true , true ] );
			}
			for ( const id of [ "ask-yes" , "ask-no" ] ) expect( seen[ id ].height , `${name} ${id}` ).toBeGreaterThanOrEqual( 44 );
			await expect( owner.locator( "#ask-heading" ) ).toHaveText( "Test" );
			// Only the text scrolls.
			const scrolls = await owner.locator( "#ask-text" ).evaluate( ( text ) => text.scrollHeight > text.clientHeight );
			expect( scrolls , name ).toBe( true );
			expect( await owner.evaluate( () => document.documentElement.scrollWidth - innerWidth ) ).toBeLessThanOrEqual( 0 );
			expect( await owner.locator( "#ask dialog" ).evaluate( ( ask ) => ask.scrollWidth - ask.clientWidth ) , `${name} sideways` ).toBeLessThanOrEqual( 0 );
			await owner.locator( "#ask-no" ).click();
			expect( await answer ).toBe( null );
		}
	});
}
