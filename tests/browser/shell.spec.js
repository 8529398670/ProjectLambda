// The shell, and a page that behaves.
import { callsOf , expect , frameOf , test } from "./fixtures.js";
import { useAllVerbs } from "./verbs.js";

const viewIn = ( page ) => page.frameLocator( "#frame-place iframe" ).locator( "#view" );

test( "home shows the apps, and one opens and closes without loading the shell again" , async ( { owner } ) => {
	await owner.goto( "/" );
	await owner.evaluate( () => { window.sameShell = true; } );
	await owner.getByRole( "link" , { name: "Test" , exact: true } ).click();
	await frameOf( owner );
	await expect( owner ).toHaveURL( "/test" );
	await expect( owner ).toHaveTitle( "Test" );
	await expect( owner.locator( "#bar-app" ) ).toHaveText( "Test" );
	await expect( owner.locator( "#bar-name" ) ).toHaveText( "Sam" );
	await owner.getByRole( "link" , { name: "Home" } ).click();
	await expect( owner.locator( "#home-apps" ) ).toBeVisible();
	await expect( owner.locator( "iframe" ) ).toHaveCount( 0 );
	await expect( owner ).toHaveTitle( "Lambda" );
	await owner.goBack();
	await frameOf( owner );
	expect( await owner.evaluate( () => window.sameShell ) ).toBe( true );
});

test( "keys go to the page that was opened" , async ( { owner } ) => {
	await owner.goto( "/" );
	await owner.getByRole( "link" , { name: "Test" , exact: true } ).click();
	await expect.poll( () => owner.evaluate( () => document.activeElement.tagName ) ).toBe( "IFRAME" );
});

test( "a page loads all it needs and saves a doc" , async ( { owner } ) => {
	const problems = [];
	owner.on( "console" , ( message ) => { if ( message.type() === "error" ) problems.push( message.text() ); } );
	owner.on( "pageerror" , ( error ) => problems.push( error.message ) );
	await owner.goto( "/test" );
	const frame = await frameOf( owner );
	await expect( frame.locator( "h1" ) ).toHaveText( "Start" );
	await expect( frame.locator( "#no-text" ) ).toBeHidden();
	const seen = await frame.evaluate( async () => {
		await document.fonts.load( "16px bootstrap-icons" );
		return {
			ownStyle: getComputedStyle( document.querySelector( "h1" ) ).fontSize,
			hostStyle: getComputedStyle( document.documentElement ).getPropertyValue( "--host-accent" ),
			icons: document.fonts.check( "16px bootstrap-icons" ),
			picture: document.getElementById( "picture" ).naturalWidth,
			me: host.me.name,
			role: host.me.role,
			instance: host.instance.short_name,
			app: host.app.slug,
		};
	});
	expect( seen ).toEqual( { ownStyle: "24px" , hostStyle: "#1f5fd6" , icons: true , picture: 30 , me: "Sam" , role: "owner" , instance: "home" , app: "test" } );

	await useAllVerbs( frame , "end-to-end" );
	// The browser writes down each answer with an error status, and nothing else.
	expect( problems.filter( ( text ) => !/status of 4\d\d/.test( text ) ) ).toEqual( [] );
});

test( "texts fill elements that come later" , async ( { owner } ) => {
	await owner.goto( "/test" );
	const frame = await frameOf( owner );
	await frame.evaluate( () => {
		const box = document.createElement( "div" );
		const inner = document.createElement( "button" );
		inner.id = "later";
		inner.dataset.i18n = "board.add";
		box.append( inner );
		document.body.append( box );
	});
	await expect( frame.locator( "#later" ) ).toHaveText( "Add a card" );
	await frame.evaluate( () => { document.getElementById( "later" ).dataset.i18n = "title"; } );
	await expect( frame.locator( "#later" ) ).toHaveText( "Start" );
	// What the page hides stays hidden, also when it moves. What had no text comes back with one.
	await frame.evaluate( () => {
		const later = document.getElementById( "later" );
		later.hidden = true;
		document.body.append( later );
		later.dataset.i18n = "board.add";
		document.getElementById( "no-text" ).dataset.i18n = "title";
	});
	await expect( frame.locator( "#later" ) ).toHaveText( "Add a card" );
	await expect( frame.locator( "#later" ) ).toBeHidden();
	await expect( frame.locator( "#no-text" ) ).toHaveText( "Start" );
	await expect( frame.locator( "#no-text" ) ).toBeVisible();
	await frame.evaluate( () => { document.getElementById( "no-text" ).dataset.i18n = "board.none"; } );
	await expect( frame.locator( "#no-text" ) ).toBeHidden();
});

test( "views: back, forward, reload and a copied address" , async ( { owner , context } ) => {
	await owner.goto( "/test" );
	let frame = await frameOf( owner );
	await expect( viewIn( owner ) ).toHaveText( "/" );
	const go = ( view , options ) => frame.evaluate( ( [ view , options ] ) => host.go( view , options ).then( () => host.view ) , [ view , options ] );
	expect( await go( "/card/k7" ) ).toBe( "/card/k7" );
	await expect( owner ).toHaveURL( "/test/card/k7" );
	await go( "/card/k8" , { replace: true } );
	await go( "/card/k9/" );
	await expect( owner ).toHaveURL( "/test/card/k9" );

	await frame.evaluate( () => { window.sameFrame = true; } );
	await owner.goBack();
	await expect( viewIn( owner ) ).toHaveText( "/card/k8" );
	await owner.goBack();
	await expect( viewIn( owner ) ).toHaveText( "/" );
	await owner.goForward();
	await expect( viewIn( owner ) ).toHaveText( "/card/k8" );
	expect( await frame.evaluate( () => [ window.sameFrame , host.view ] ) ).toEqual( [ true , "/card/k8" ] );

	await owner.reload();
	frame = await frameOf( owner );
	await expect( viewIn( owner ) ).toHaveText( "/card/k8" );
	const copy = await context.newPage();
	await copy.goto( owner.url() );
	await frameOf( copy );
	await expect( viewIn( copy ) ).toHaveText( "/card/k8" );
});

test( "a view cannot leave its page" , async ( { owner } ) => {
	await owner.goto( "/test/card/k7" );
	const frame = await frameOf( owner );
	const refused = await frame.evaluate( async () => {
		const views = [
			"card" , "" , "//other.example" , "/a//b" , "/a?b" , "/a#b" , "/a%20b" , "/a b" , "/é" , "/../hostile" , "/a/.." , "/./a" , "/\\other.example",
			"/a\n" , "/reports" , "/reports/k7" , "/~home" , "/" + "a".repeat( 2000 ) , 7 , null,
		];
		const codes = await Promise.all( views.map( ( view ) => host.go( view ).then( () => view , ( error ) => error.code ) ) );
		return codes.filter( ( code ) => code !== "bad_input" );
	});
	expect( refused ).toEqual( [] );
	await expect( owner ).toHaveURL( "/test/card/k7" );
	expect( await frame.evaluate( () => host.go( "/reportsk7" ).then( () => host.view ) ) ).toBe( "/reportsk7" );
});

test( "an address is written in one way" , async ( { owner } ) => {
	await owner.goto( "/test/~home/card/k7/" );
	await frameOf( owner );
	await expect( owner ).toHaveURL( "/test/card/k7" );
	await expect( viewIn( owner ) ).toHaveText( "/card/k7" );
});

test( "every address that leads nowhere looks the same" , async ( { owner , browser , host } ) => {
	for ( const path of [ "/none" , "/Test" , "/test/%61" , "/test/~none" , "/_host/none-such" ] ) {
		const answer = await owner.goto( path );
		if ( path.startsWith( "/_host/" ) ) { expect( answer.status() ).toBe( 404 ); continue; }
		await expect( owner.getByRole( "heading" , { name: "Nothing here" } ) ).toBeVisible();
		await expect( owner.locator( "iframe" ) ).toHaveCount( 0 );
	}
	// Someone signed out cannot tell which of them is an app.
	const stranger = await ( await browser.newContext( { baseURL: host.address } ) ).newPage();
	for ( const path of [ "/test" , "/none" ] ) {
		await stranger.goto( path );
		await expect( stranger.getByRole( "heading" , { name: "Sign in" , exact: true } ) ).toBeVisible();
		await expect( stranger.locator( "#bar" ) ).toBeHidden();
	}
	await stranger.context().close();
});

test( "a key is replaced before it ends" , async ( { owner } ) => {
	await owner.clock.install();
	const calls = await callsOf( owner );
	await owner.goto( "/test" );
	const frame = await frameOf( owner );
	const list = () => frame.evaluate( () => host.docs.list( "cards" ).then( () => "fine" , ( error ) => error.code ) );
	const opened = () => calls.filter( ( call ) => call.verb === "session.open_page" ).length;
	expect( [ await list() , opened() ] ).toEqual( [ "fine" , 1 ] );
	await owner.clock.fastForward( "08:30" );
	expect( await list() ).toBe( "fine" );
	await expect.poll( opened ).toBe( 2 );
	await expect.poll( async () => {
		await list();
		return new Set( calls.filter( ( call ) => call.verb === "docs.changes" ).map( ( call ) => call.key ) ).size;
	}).toBe( 2 );
	expect( opened() ).toBe( 2 );
});

test( "a restart of the host goes unnoticed" , async ( { owner , host } ) => {
	await owner.goto( "/test" );
	const frame = await frameOf( owner );
	await host.halt();
	const offline = await frame.evaluate( () => host.docs.list( "cards" ).catch( ( error ) => [ error.code , error.status ] ) );
	expect( offline ).toEqual( [ "offline" , 0 ] );
	const calls = await callsOf( owner );
	await host.launch();
	const saved = await frame.evaluate( () => Promise.all( [ 1 , 2 , 3 , 4 , 5 ].map( ( n ) => host.docs.create( "cards" , { n } ) ) ).then( ( all ) => all.length ) );
	expect( saved ).toBe( 5 );
	// They wait for a moment if the page did not hear yet that the host is back.
	await expect.poll( () => frame.evaluate( () => host.docs.list( "cards" ).then( ( docs ) => docs.filter( ( { data } ) => data.n ).length ) ) ).toBe( 5 );
	await expect.poll( () => calls.filter( ( call ) => call.verb === "session.open_page" ).length ).toBe( 1 );
});

test( "a session that ends closes the page" , async ( { owner , context } ) => {
	await owner.goto( "/test" );
	const frame = await frameOf( owner );
	const account = await context.newPage();
	await account.goto( "/_host/account" );
	await account.getByRole( "button" , { name: "Sign out" } ).click();
	await expect( account.getByRole( "heading" , { name: "Sign in" , exact: true } ) ).toBeVisible();
	// The page can be closed already, because the host says so too.
	await frame.evaluate( () => { host.docs.list( "cards" ).catch( () => {} ); } ).catch( () => {} );
	await expect( owner.getByRole( "heading" , { name: "Sign in" , exact: true } ) ).toBeVisible();
	await expect( owner.locator( "iframe" ) ).toHaveCount( 0 );
	await expect( owner ).toHaveURL( "/test" );
});

test( "the link for another device signs in another browser" , async ( { owner , browser , host } ) => {
	await owner.goto( "/_host/account" );
	await owner.locator( "#device-button" ).click();
	await expect( owner.locator( "#device-qr" ) ).toBeVisible();
	const context = await browser.newContext( { baseURL: host.address } );
	const device = await context.newPage();
	await device.goto( await owner.locator( "#device-link" ).inputValue() );
	await device.locator( "#sign-in-button" ).click();
	await expect( device.locator( ".shell-app" ).first() ).toBeVisible();
	await context.close();
});

test( "at most 100 requests of a page wait at once, and the others go later" , async ( { owner } ) => {
	await owner.goto( "/test" );
	const frame = await frameOf( owner );
	let asked = 0;
	let release;
	const released = new Promise( ( resolve ) => { release = resolve; } );
	// The route does not see every request in Safari's engine once the first ones went on.
	owner.on( "request" , ( request ) => { if ( request.url().endsWith( "/_host/sealed" ) ) asked++; } );
	await owner.route( "**/_host/sealed" , async ( route ) => { await released; await route.continue(); } );
	const codes = frame.evaluate( () => {
		const all = Array.from( { length: 105 } , () => host.send( "people.me" ).then( () => "fine" , ( error ) => error.code ) );
		return Promise.all( all );
	});
	await expect.poll( () => asked ).toBe( 100 );
	// Time for the others to try once more.
	await owner.waitForTimeout( 1500 );
	expect( asked ).toBe( 100 );
	release();
	expect( new Set( await codes ) ).toEqual( new Set( [ "fine" ] ) );
	// The shell can have asked for something of its own meanwhile.
	expect( asked ).toBeGreaterThanOrEqual( 105 );
});

test( "on a phone the page has the whole window below the bar" , async ( { owner } ) => {
	await owner.setViewportSize( { width: 375 , height: 667 } );
	await owner.goto( "/test" );
	await frameOf( owner );
	const [ bar , frame ] = [ await owner.locator( "#bar" ).boundingBox() , await owner.locator( "iframe" ).boundingBox() ];
	expect( frame ).toEqual( { x: 0 , y: bar.height , width: 375 , height: 667 - bar.height } );
	expect( await owner.evaluate( () => document.documentElement.scrollHeight ) ).toBe( 667 );
});

test( "a page that is writing keeps the tab from closing, and Home waits for its writes" , async ( { owner , host } ) => {
	// isAsked says whether the browser would ask before the tab is closed.
	const isAsked = () => owner.evaluate( () => {
		const event = new Event( "beforeunload" , { cancelable: true } );
		dispatchEvent( event );
		return event.defaultPrevented;
	});
	await owner.goto( "/test" );
	let frame = await frameOf( owner );
	expect( await isAsked() ).toBe( false );
	const title = `late ${Date.now()}`;
	host.tunnel.delay = 300;
	// The writes are handed to the shell, and the page does not wait for them.
	await frame.evaluate( ( title ) => { for ( let at = 0 ; at < 4 ; at++ ) host.docs.create( "cards" , { title: `${title} ${at}` } ).catch( () => {} ); } , title );
	// They take a moment to get there.
	await expect.poll( isAsked , { intervals: [ 10 ] } ).toBe( true );
	await owner.getByRole( "link" , { name: "Home" } ).click();
	await owner.locator( ".shell-app" ).first().waitFor();
	host.tunnel.delay = 0;
	expect( await isAsked() ).toBe( false );
	await owner.goto( "/test" );
	frame = await frameOf( owner );
	const found = await frame.evaluate( async ( title ) => ( await host.docs.list( "cards" ) ).filter( ( card ) => card.data?.title?.startsWith( title ) ).length , title );
	expect( found ).toBe( 4 );
});
