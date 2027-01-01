// Apps with an address of their own: how a browser gets in there from the host's own
// address, what it can do there, and how it ends.
import { another , expect , frameOf , fromMenu , invite , isKept , isOpen , join , openAway , signIn , test as base } from "./fixtures.js";
import { readFile , readdir , writeFile } from "node:fs/promises";
import path from "node:path";
import { MAIN , TEST , NOTES , TestHost } from "./host.js";
import { begin , left , placeOf , second , set } from "./moving.js";
import { answering , make , read as titleOf , run , settle } from "./share.js";

const test = base.extend( {
	named: async ( {} , use ) => {
		const host = await TestHost.start( { hasNames: true } );
		await use( host );
		await host.stop();
	},
	ignoreHTTPSErrors: true,
	// Without that, Chromium takes no service worker from an address with a certificate of a test.
	launchOptions: [ async ( { browserName } , use ) => use( browserName === "chromium" ? { args: [ "--ignore-certificate-errors" ] } : {} ) , { scope: "worker" } ],
	proxy: async ( { named } , use ) => use( { server: named.tunnel.address } ),
	baseURL: MAIN,
	// home is a page that is signed in at the host's own address.
	home: async ( { page , named } , use ) => {
		await signIn( page , await linkOf( named ) );
		await use( page );
	},
});

// Most of these start several browsers, and each has a host of its own.
test.slow();

// linkOf makes a link for a device, after whatever other devices changed.
async function linkOf( named ) {
	await named.client.Owner.catchUp();
	return named.link();
}

// visitsOf writes down where the page goes, without what is after the #.
function visitsOf( page ) {
	const visits = [];
	page.on( "request" , ( request ) => {
		if ( request.isNavigationRequest() && request.frame() === page.mainFrame() ) visits.push( request.url().split( "#" )[ 0 ] );
	});
	return visits;
}

const isAt = ( page , address ) => expect( page ).toHaveURL( address );

const save = ( frame , id ) => frame.evaluate( ( id ) => host.docs.create( "cards" , { title: "Milk" } , { id } ).then( () => "saved" , ( { code } ) => code ) , id );
const read = ( frame , id ) => frame.evaluate( ( id ) => host.docs.get( "cards" , id ).then( ( { data } ) => data.title , ( { code } ) => code ) , id );

// appLink makes a link in My account that opens one app.
async function appLink( page , name ) {
	await page.goto( `${MAIN}/_host/account` );
	await page.locator( "#device-opens" ).selectOption( { label: `Only ${name}` } );
	await page.locator( "#device-button" ).click();
	await page.locator( "#device-qr" ).waitFor();
	return page.locator( "#device-link" ).inputValue();
}

async function useLink( page , link ) {
	await page.goto( link );
	await page.locator( "#sign-in-button" ).click();
	return frameOf( page );
}

// removeDevice removes the first device whose row has this text.
async function removeDevice( page , text ) {
	await page.goto( `${MAIN}/_host/account` );
	const button = page.locator( "#devices-list li" ).filter( { hasText: text } ).getByRole( "button" ).first();
	await button.click();
	await button.click();
	await expect( page.locator( "#devices-list li" ).filter( { hasText: text } ) ).toHaveCount( 0 );
}

test( "a first visit gets in by itself, and later ones do not leave" , async ( { home } ) => {
	const visits = visitsOf( home );
	await home.goto( `${TEST}/some/view` );
	await frameOf( home );
	await isAt( home , `${TEST}/some/view` );
	expect( visits.filter( ( url ) => url.startsWith( MAIN ) ) ).not.toEqual( [] );
	expect( await home.evaluate( () => [ Owner.isOpen , location.hash ] ) ).toEqual( [ false , "" ] );

	visits.length = 0;
	await home.goto( `${TEST}/a/view` );
	const frame = await frameOf( home );
	expect( await save( frame , "milk" ) ).toBe( "saved" );
	await home.reload();
	expect( await read( await frameOf( home ) , "milk" ) ).toBe( "Milk" );
	expect( visits.filter( ( url ) => url.startsWith( MAIN ) ) ).toEqual( [] );

	// Going back never lands on the way there.
	await home.goBack();
	await frameOf( home );
	await isAt( home , `${TEST}/some/view` );
	await home.goBack();
	await home.locator( ".shell-app" ).first().waitFor();
	await isAt( home , `${MAIN}/` );
	await home.goForward();
	await frameOf( home );
	await isAt( home , `${TEST}/some/view` );
});

test( "the host's own address leads to an app's, and the bar leads back" , async ( { home } ) => {
	await home.goto( `${MAIN}/test/some/view` );
	await frameOf( home );
	await isAt( home , `${TEST}/some/view` );
	await home.locator( "#bar a" ).first().click();
	await home.locator( ".shell-app" , { hasText: "Notes" } ).click();
	await frameOf( home );
	await isAt( home , `${NOTES}/` );
	await fromMenu( home , "#bar-account" );
	await home.locator( "#account-devices" ).waitFor();
	await isAt( home , `${MAIN}/_host/account` );
	await expect( home.locator( "#devices-list li" , { hasText: "This device" } ) ).toContainText( "Also in Notes, Test" );
	// Neither has a page that goes nowhere.
	await home.goto( `${NOTES}/_host/sign-in` );
	await frameOf( home );
	await isAt( home , `${NOTES}/` );
});

test( "someone signed out signs in on the way" , async ( { page , named } ) => {
	await page.goto( `${TEST}/some/view` );
	await page.locator( "#paste-link" ).fill( await linkOf( named ) );
	await isAt( page , `${MAIN}/_host/pass` );
	await page.locator( "#paste-form button" ).click();
	await page.locator( "#sign-in-button" ).click();
	await frameOf( page );
	await isAt( page , `${TEST}/some/view` );
	await page.goto( `${TEST}/` );
	expect( await save( await frameOf( page ) , "after" ) ).toBe( "saved" );
});

// goOn leaves a page that stays because something in it is not saved.
async function goOn( page ) {
	await page.locator( "#held-go" ).click();
}

test( "a browser that cannot open docs gets in without them" , async ( { page , named } ) => {
	await page.goto( ( await linkOf( named ) ).split( "&key=" )[ 0 ] );
	await page.locator( "#sign-in-button" ).click();
	await page.locator( "#home-closed" ).waitFor();
	await page.goto( `${TEST}/` );
	const frame = await frameOf( page );
	const saving = save( frame , "closed" ).catch( () => {} );
	await goOn( page );
	await expect( page.locator( "#screen-pass" ) ).toContainText( "Open them in My account at lambda.site-one.test" );
	await saving;
	await page.locator( "#pass-account" ).click();
	await page.locator( "#paste-link" ).fill( await linkOf( named ) );
	await page.locator( "#paste-form button" ).click();
	await page.locator( "#sign-in-button" ).click();
	await page.locator( "#account-devices" ).waitFor();
	await page.goto( `${TEST}/` );
	expect( await save( await frameOf( page ) , "opened" ) ).toBe( "saved" );
});

// stopped goes to an app, and gives the address with the pass. An empty page is there
// instead of the shell, so nothing uses the pass or asks for another.
async function stopped( page , address ) {
	const pattern = `${TEST}/_host/pass`;
	await page.route( pattern , ( route ) => route.fulfill( { contentType: "text/html" , body: "<!doctype html><title>Stopped</title>" } ) );
	await page.goto( address );
	await expect( page ).toHaveTitle( "Stopped" );
	const taken = page.url();
	expect( taken ).toContain( `${pattern}#pass=` );
	await page.unroute( pattern );
	return taken;
}

test( "a pass is of no use to anyone else, and only once" , async ( { home , browser , named } ) => {
	const pass = await stopped( home , `${TEST}/some/view` );
	const sent = [];
	named.tunnel.meddle = ( request , forward ) => { sent.push( request ); return forward(); };
	await another( browser , async ( thief ) => {
		await thief.goto( pass );
		// It asks nobody to use it, and stops at the button.
		await expect( thief.locator( "#pass-button" ) ).toBeVisible();
		await isAt( thief , `${TEST}/` );
		expect( await thief.evaluate( () => Device.read() ) ).toBeUndefined();
	});
	named.tunnel.meddle = null;
	await home.goto( `${TEST}/_host/sign-in` );
	await frameOf( home );
	const session = await home.evaluate( async () => ( await Transport.send( "app_keys.read" ) ).session );
	// Neither does it change anything for a browser that is signed in.
	await home.goto( pass );
	await frameOf( home );
	expect( await home.evaluate( async () => ( await Transport.send( "app_keys.read" ) ).session ) ).toBe( session );
});

test( "keys that waited too long take no pass" , async ( { home } ) => {
	await home.goto( `${MAIN}/` );
	const pass = await stopped( home , `${TEST}/some/view` );
	const aged = await home.evaluate( () => new Promise( ( resolve , reject ) => {
		const opening = indexedDB.open( "lambda" );
		opening.onerror = reject;
		opening.onsuccess = () => {
			const change = opening.result.transaction( "device" , "readwrite" );
			let count = 0;
			change.objectStore( "device" ).openCursor().onsuccess = ( { target: { result } } ) => {
				if ( !result ) return;
				count++;
				result.update( { ...result.value , at: result.value.at - 11 * 60 * 1000 } );
				result.continue();
			};
			change.oncomplete = () => {
				opening.result.close();
				resolve( count );
			};
		};
	}));
	expect( aged ).toBe( 1 );
	// The page is at that address already, and would not be loaded again.
	await home.goto( "about:blank" );
	await home.goto( pass );
	await expect( home.locator( "#pass-button" ) ).toBeVisible();
	await home.locator( "#pass-button" ).click();
	await frameOf( home );
	await isAt( home , `${TEST}/` );
});

test( "the host's own address goes nowhere that no app has" , async ( { home , named } ) => {
	await home.goto( `${TEST}/` );
	await frameOf( home );
	const asked = await home.evaluate( async () => {
		const { box , sign , state } = await Device.preparePass( "/" );
		return { box , sign , state };
	});
	const visits = visitsOf( home );
	for ( const change of [ { app: "https://evil.site-two.test" } , { app: MAIN } , { app: `${TEST}/` } , { app: "javascript:alert(1)" } , { sign: "x" } , { box: "x" } , { box: "" } ] ) {
		await home.goto( `${MAIN}/_host/pass#${new URLSearchParams( { app: TEST , ...asked , ...change } )}` );
		await home.locator( "#screen-nothing" ).waitFor();
		await home.goto( `${MAIN}/` );
		await home.locator( ".shell-app" ).first().waitFor();
	}
	expect( visits.filter( ( url ) => !url.startsWith( MAIN ) ) ).toEqual( [] );
	expect( named.log ).not.toContain( asked.state );
});

test( "a browser that keeps no cookies stops at the button" , async ( { home , named } ) => {
	named.tunnel.loses = new URL( TEST ).host;
	const visits = visitsOf( home );
	await home.goto( `${TEST}/some/view` );
	await expect( home.locator( "#pass-button" ) ).toBeVisible();
	await home.waitForTimeout( 1000 );
	expect( visits.filter( ( url ) => url === `${MAIN}/_host/pass` ).length ).toBe( 1 );
	await isAt( home , `${TEST}/some/view` );
	named.tunnel.loses = null;
	await home.locator( "#pass-button" ).click();
	await frameOf( home );
	await isAt( home , `${TEST}/some/view` );
});

test( "a link for one app opens that app and nothing else" , async ( { home , browser } ) => {
	await home.goto( `${TEST}/` );
	expect( await save( await frameOf( home ) , "milk" ) ).toBe( "saved" );
	const link = await appLink( home , "Test" );
	expect( link.startsWith( `${TEST}/_host/sign-in#link=` ) ).toBe( true );
	await another( browser , async ( device ) => {
		const visits = visitsOf( device );
		const frame = await useLink( device , link );
		expect( await read( frame , "milk" ) ).toBe( "Milk" );
		expect( await save( frame , "bread" ) ).toBe( "saved" );
		expect( visits.filter( ( url ) => url.startsWith( MAIN ) ) ).toEqual( [] );
		const refused = await device.evaluate( async () => {
			const codes = {};
			for ( const verb of [ "apps.list" , "devices.list" , "devices.end" , "session.new_link" , "session.new_pass" , "owner.save" , "session.sign_out" ] ) {
				codes[ verb ] = await Transport.send( verb ).then( () => "done" , ( { code } ) => code );
			}
			return codes;
		});
		expect( new Set( Object.values( refused ) ) ).toEqual( new Set( [ "not_allowed" ] ) );
		// It can make a link for this app, and for no other.
		expect( await device.evaluate( ( address ) => Transport.send( "session.new_app_link" , { address } ).catch( ( { code } ) => code ) , NOTES ) ).toBe( "not_found" );
		await device.goto( `${MAIN}/` );
		await device.locator( "#screen-signed-out" ).waitFor();
		// It works once.
		await device.goto( link );
		await expect( device.locator( "#problem" ) ).toContainText( "does not work any more" );
	});
	await home.goto( `${TEST}/` );
	expect( await read( await frameOf( home ) , "bread" ) ).toBe( "Milk" );
});

test( "a link for one app can be pasted at the host's own address" , async ( { home , browser } ) => {
	const link = await appLink( home , "Notes" );
	await another( browser , async ( device ) => {
		await device.goto( `${MAIN}/` );
		await device.locator( "#paste-link" ).fill( link );
		await device.locator( "#paste-form button" ).click();
		await expect( device ).toHaveURL( `${NOTES}/_host/sign-in` );
		await device.locator( "#sign-in-button" ).click();
		await frameOf( device );
		await isAt( device , `${NOTES}/` );
	});
});

test( "old copies from before a move open at an app's own address" , async ( { home , browser , named } ) => {
	// Otherwise what is saved quickly is one state.
	await settle( home , "cards" , "new_docs: {encryption: end-to-end}\njoin_saves: 0s" );
	const link = await invite( home , named );
	await another( browser , async ( page ) => {
		await join( page , link , "Robin" );
		await page.goto( `${TEST}/` );
		const frame = await frameOf( page );
		expect( await make( frame , "one" ) ).toBe( "" );
		for ( const title of [ "Second" , "Third" ] ) expect( await set( frame , "one" , title ) ).toBe( "" );
		await begin( home , await placeOf( home , "Robin" ) , await second( home , "Elsewhere" ) );
		// Only a browser at the host's own address has the keys to carry anything, and the home screen does it.
		await expect.poll( async () => {
			await page.goto( `${MAIN}/` );
			await isOpen( page );
			return left( home );
		}).toEqual( [] );
		await page.goto( `${TEST}/` );
		// The app there has to get the keys of the new account first, which it does by itself.
		await expect.poll( async () => titleOf( await frameOf( page ) , "one" ).catch( () => "" ) ).toBe( "Third" );
		expect( await page.evaluate( async () => {
			const { result , error } = await Docs.answer( Page.current , { verb: "docs.copies" , input: { collection: "cards" , id: "one" } } );
			return error?.code ?? result.items.map( ( { data } ) => data.title );
		})).toEqual( [ "Second" , "one" ] );
		expect( page.url().startsWith( `${TEST}/` ) ).toBe( true );
	});
});

test( "an app opens at its own address without the host, and says what was written once it is out" , async ( { home , browser , browserName , named } ) => {
	test.skip( browserName !== "chromium" , "the other engines take no service worker with such a certificate" );
	await another( browser , async ( device , context ) => {
		await signIn( device , await linkOf( named ) );
		await device.goto( `${TEST}/` );
		const frame = await frameOf( device );
		expect( await save( frame , "far" ) ).toBe( "saved" );
		await isKept( device , "/" );
		const kept = await openAway( device , `${TEST}/` );
		expect( await read( kept , "far" ) ).toBe( "Milk" );
		await kept.evaluate( () => host.docs.set( "cards" , "far" , { title: "Oat milk" } ) );
		await removeDevice( home , "Also in Test" );
		await context.setOffline( false );
		await device.locator( "#screen-removed" ).waitFor( { timeout: 30_000 } );
		await expect( device.locator( "#removed-text" ) ).toHaveValue( /Oat milk/ );
	});
});

test( "removing a device ends it at every app" , async ( { home , browser , named } ) => {
	await another( browser , async ( device ) => {
		await signIn( device , await linkOf( named ) );
		await device.goto( `${TEST}/` );
		const frame = await frameOf( device );
		expect( await save( frame , "mine" ) ).toBe( "saved" );
		await removeDevice( home , "Also in Test" );
		await frame.evaluate( () => { host.docs.get( "cards" , "other" ).catch( () => {} ); } );
		await device.locator( "#screen-removed" ).waitFor();
		await expect( device ).toHaveURL( `${TEST}/` );
		// It is out at the host's own address too, where a new pass would come from.
		await device.locator( "#removed-again" ).click();
		await expect( device ).toHaveURL( `${MAIN}/_host/pass` );
		await device.locator( "#screen-removed" ).waitFor();
		await expect( device ).toHaveURL( `${MAIN}/_host/pass` );
	});
});

test( "after new keys, a pass is renewed by itself and a link is not" , async ( { home , browser } ) => {
	await home.goto( `${TEST}/` );
	expect( await save( await frameOf( home ) , "before" ) ).toBe( "saved" );
	const [ kept , removed ] = [ await appLink( home , "Test" ) , await appLink( home , "Notes" ) ];
	await another( browser , async ( device ) => {
		const frame = await useLink( device , kept );
		expect( await read( frame , "before" ) ).toBe( "Milk" );
		await another( browser , ( gone ) => useLink( gone , removed ) );
		const number = () => home.evaluate( () => Owner.version?.list.key_number );
		await home.goto( `${MAIN}/_host/account` );
		await expect.poll( number ).toBe( 1 );
		await removeDevice( home , "Only Notes" );
		await expect.poll( number ).toBe( 2 );
		const removeAnother = async ( late ) => {
			await late.goto( `${MAIN}/` );
			await expect.poll( () => late.evaluate( () => Owner.isOpen ) ).toBe( true );
			await late.evaluate( () => Owner.renew( () => false , [] , true ) );
		};

		const visits = visitsOf( home );
		await home.goto( `${TEST}/` );
		read( await frameOf( home ) , "before" ).catch( () => {} );
		await expect.poll( () => visits.filter( ( url ) => url.startsWith( MAIN ) ).length ).toBeGreaterThan( 0 );
		await expect( home ).toHaveURL( `${TEST}/` );
		const again = await frameOf( home );
		expect( await save( again , "after" ) ).toBe( "saved" );
		expect( await read( again , "before" ) ).toBe( "Milk" );

		// Whoever has changed something hears that it is not saved, before anything goes away.
		const late = await home.context().newPage();
		await removeAnother( late );
		const before = visits.length;
		save( again , "late" ).catch( () => {} );
		await expect( home.locator( "#held" ) ).toBeVisible();
		expect( await home.evaluate( () => Sharing.keepUp( Page.current ).then( () => "" , ( { code } ) => code ) ) ).toBe( "docs_closed" );
		await expect( home.locator( "#held" ) ).toBeVisible();
		expect( visits.length ).toBe( before );
		await goOn( home );
		await expect.poll( () => visits.length ).toBeGreaterThan( before );
		await expect( home ).toHaveURL( `${TEST}/` );
		expect( await read( await frameOf( home ) , "late" ) ).toBe( "not_found" );

		await device.goto( `${TEST}/` );
		save( await frameOf( device ) , "link" ).catch( () => {} );
		await goOn( device );
		await expect( device.locator( "#screen-pass" ) ).toContainText( "Make a new link for the app" );
		await expect( device.locator( "#pass-button" ) ).toBeHidden();
		await device.locator( "#paste-link" ).fill( await appLink( home , "Test" ) );
		await device.locator( "#paste-form button" ).click();
		await device.locator( "#sign-in-button" ).click();
		expect( await read( await frameOf( device ) , "before" ) ).toBe( "Milk" );
	});
});

test( "the keys held at an app open no other collection" , async ( { home } ) => {
	await home.goto( `${NOTES}/` );
	await frameOf( home );
	const [ held , listed , all ] = await home.evaluate( async () => {
		const page = Page.current;
		const { all } = await Keys.of( page.me.id );
		return [ [ ...all.get( 1 ).collections.keys() ].sort() , page.collections.map( ( { id } ) => id ).sort() , [ ...all.values() ].map( ( { own } ) => own ) ];
	});
	expect( held ).toEqual( listed );
	expect( all ).toEqual( [ null ] );
});

test( "signing out at the host's own address ends it at every app" , async ( { home , context } ) => {
	await home.goto( `${TEST}/` );
	await frameOf( home );
	const main = await context.newPage();
	await main.goto( `${MAIN}/_host/account` );
	await main.getByRole( "button" , { name: "Sign out" } ).click();
	await main.locator( "#screen-signed-out" ).waitFor();
	await home.goto( `${TEST}/` );
	await home.locator( "#screen-signed-out" ).waitFor();
	await isAt( home , `${MAIN}/_host/pass` );
});

test( "an app at its own address has the account that it was opened with" , async ( { home } ) => {
	await home.evaluate( async () => {
		const { items } = await Transport.send( "instances.all" );
		await InstanceList.makeAccount( items[ 0 ].id , "Play" );
	});
	const nameIn = () => home.evaluate( () => Page.current?.me.name );
	for ( const name of [ "Play" , "Sam" , "Play" ] ) {
		await home.goto( MAIN );
		await home.locator( "#home-apps" ).getByRole( "button" , { name: `Test as ${name}` } ).click();
		const frame = await frameOf( home );
		await isAt( home , new RegExp( `^${TEST}/` ) );
		await expect.poll( nameIn ).toBe( name );
		if ( await read( frame , `of-${name}` ) !== "Milk" ) expect( await save( frame , `of-${name}` ) ).toBe( "saved" );
	}
	await home.reload();
	await expect.poll( nameIn ).toBe( "Play" );
	const frame = await frameOf( home );
	expect( [ await read( frame , "of-Play" ) , await read( frame , "of-Sam" ) ] ).toEqual( [ "Milk" , "not_found" ] );
});

test( "somebody else gets into an app at its own address with their own keys" , async ( { home , named , browser } ) => {
	await home.waitForFunction( () => Owner.isOpen );
	const invited = await named.command( "invite" , "home" );
	const context = await browser.newContext( { proxy: { server: named.tunnel.address } , ignoreHTTPSErrors: true } );
	const page = await context.newPage();
	await page.goto( invited );
	await page.locator( "#join-name" ).fill( "Alex" );
	await page.locator( "#join-form button" ).click();
	await page.locator( "#recovery-later" ).click();
	await page.locator( "#passkey-later" ).click();
	await page.locator( ".shell-app" ).first().waitFor();
	await page.goto( `${TEST}/` );
	expect( await save( await frameOf( page ) , "of-alex" ) ).toBe( "saved" );
	expect( await page.evaluate( () => Owner.isOpen ) ).toBe( false );
	await home.goto( `${TEST}/` );
	expect( await read( await frameOf( home ) , "of-alex" ) ).toBe( "not_found" );

	// New keys of theirs come along with another pass.
	await page.goto( `${MAIN}/_host/account` );
	await page.waitForFunction( () => Owner.isOpen );
	await page.evaluate( () => Owner.renew( undefined , [] , true ) );
	await page.goto( `${TEST}/` );
	// The page is loaded again on the way, which ends what was asked there.
	await expect.poll( async () => read( await frameOf( page ) , "of-alex" ).catch( () => "on the way" ) ).toBe( "Milk" );
	await context.close();
});

// Whoever had more devices was here before. Then somebody else signs in with a link for that app.
for ( const way of [ "over the session" , "after the session ended" ] ) test( `another person's link for the app, ${way}` , async ( { home , browser , named } ) => {
	const invited = await home.evaluate( async () => {
		const { items } = await Transport.send( "accounts.list" );
		return ( await Letting.invite( items[ 0 ].id , "user" , {} ) ).link;
	});
	const context = await browser.newContext( { ignoreHTTPSErrors: true , proxy: { server: named.tunnel.address } } );
	const other = await context.newPage();
	await join( other , invited , "Alex" );
	await isOpen( other );
	// Each link makes the list of devices longer once somebody used it.
	await home.evaluate( async () => { for ( let left = 3; left > 0; left-- ) await Owner.save( async () => ( { next: await Owner.write( Owner.after( Owner.version.list.holders ) , Owner.secret ) , secret: Owner.secret , holders: [] , accounts: [] } ) ); } );
	await home.goto( `${TEST}/` );
	expect( await save( await frameOf( home ) , "sams" ) ).toBe( "saved" );
	const listOf = () => home.evaluate( async () => ( await Device.read() ).list );
	const before = await listOf();
	const link = await appLink( other , "Test" );
	if ( way.startsWith( "after" ) ) await home.context().clearCookies( { domain: new URL( TEST ).hostname } );
	expect( await save( await useLink( home , link ) , "alexs" ) ).toBe( "saved" );
	const now = await listOf();
	expect( now.person ).not.toBe( before.person );
	expect( now.number ).toBeLessThan( before.number );
	await home.goto( `${TEST}/` );
	expect( await read( await frameOf( home ) , "alexs" ) ).toBe( "Milk" );
	await context.close();
});

// Such a link says nothing of who came, so the next one here counts as somebody else.
test( "a link for the app without keys leaves nothing of who was here before" , async ( { home } ) => {
	const link = await appLink( home , "Test" );
	await home.goto( `${TEST}/` );
	const frame = await frameOf( home );
	expect( await save( frame , "sams" ) ).toBe( "saved" );
	const place = await home.evaluate( () => `${Page.current.collections.find( ( { name } ) => name === "cards" ).id} ${Page.current.me.id}` );
	const bodies = () => home.evaluate( async ( place ) => ( ( await Store.read( place ) )?.docs ?? [] ).filter( ( { sealed } ) => sealed?.body ).length , place );
	await home.reload();
	expect( await read( await frameOf( home ) , "sams" ) ).toBe( "Milk" );
	await expect.poll( bodies ).toBe( 1 );
	await home.context().clearCookies( { domain: new URL( TEST ).hostname } );
	await home.goto( link.split( "&key=" )[ 0 ] );
	await home.locator( "#sign-in-button" ).click();
	await expect.poll( () => home.evaluate( async () => ( await Device.read() )?.list ?? "none" ).catch( () => "on the way" ) ).toBe( "none" );
	expect( await bodies() ).toBe( 0 );
});

// move gives the app Test another line for its address, and starts the host again.
async function move( named , from , to ) {
	await named.halt();
	let count = 0;
	for ( const file of await readdir( named.folder , { recursive: true } ) ) {
		if ( !file.endsWith( ".yaml" ) ) continue;
		const place = path.join( named.folder , file );
		const text = await readFile( place , "utf8" );
		if ( !text.includes( from ) ) continue;
		await writeFile( place , text.replace( from , to ) );
		count++;
	}
	expect( count ).toBeGreaterThan( 0 );
	await named.relaunch();
}

test( "a view link opens where it was made, and its key goes nowhere else" , async ( { home , named , browser } ) => {
	await move( named , `address: ${TEST}` , "# no address" );
	await home.goto( `${MAIN}/test` );
	const mine = await frameOf( home );
	expect( await make( mine , "plan" ) ).toBe( "" );
	const { address } = await answering( home , "yes" , () => run( mine , () => host.links.make( { collection: "cards" , id: "plan" } ) ) );
	expect( address ).toContain( `${MAIN}/test/_view/` );
	await move( named , "# no address" , `address: ${TEST}` );
	await another( browser , async ( page ) => {
		const visits = visitsOf( page );
		await page.goto( address );
		expect( await titleOf( await frameOf( page ) , "plan" ) ).toBe( "plan" );
		expect( visits.filter( ( url ) => !url.startsWith( MAIN ) ) ).toEqual( [] );
	});
	// The host names another address, as one that wants the key would.
	await another( browser , async ( page ) => {
		await page.addInitScript( ( to ) => { if ( window === top ) addEventListener( "DOMContentLoaded" , () => {
			const { ask } = Transport;
			Transport.ask = async function( request , ...rest ) {
				const answer = await ask.call( this , request , ...rest );
				return request.verb === "links.open" ? { ...answer , result: { address: to } } : answer;
			};
		} , { once: true } ); } , NOTES );
		const visits = visitsOf( page );
		await page.goto( address );
		await expect( page.locator( "#screen-link" ) ).toBeVisible();
		expect( visits.filter( ( url ) => !url.startsWith( MAIN ) ) ).toEqual( [] );
	});
});

test( "two tabs of a new browser get in at once" , async ( { home , context } ) => {
	const tabs = [ await context.newPage() , await context.newPage() ];
	// Each leaves again by itself for the pass.
	await Promise.all( tabs.map( ( tab ) => tab.goto( `${TEST}/` ).catch( () => {} ) ) );
	const frames = await Promise.all( tabs.map( ( tab ) => frameOf( tab ) ) );
	expect( await save( frames[ 0 ] , "both" ) ).toBe( "saved" );
	await expect.poll( () => read( frames[ 1 ] , "both" ) ).toBe( "Milk" );
	for ( const tab of tabs ) {
		await tab.reload();
		expect( await read( await frameOf( tab ) , "both" ) ).toBe( "Milk" );
	}
	await isAt( home , `${MAIN}/` );
});
