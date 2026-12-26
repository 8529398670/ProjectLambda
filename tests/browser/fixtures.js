import { expect , test as base } from "@playwright/test";
import { OtherSite , TestHost } from "./host.js";

export { expect };

export const test = base.extend( {
	// Whether the host can read what the pages save.
	isReadable: [ false , { scope: "worker" , option: true } ],

	// The apps of another repo, as TestHost.start takes them.
	more: [ null , { scope: "worker" , option: true } ],

	// Whether a file changes the host too much for others to use the same one.
	isAlone: [ false , { scope: "worker" , option: true } ],

	host: [ async ( { isReadable , more , isAlone: _ } , use ) => {
		const host = await TestHost.start( { isReadable , more } );
		await use( host );
		await host.stop();
	} , { scope: "worker" , timeout: 60_000 } ],

	// fresh is a host that is not set up yet, for one test alone.
	fresh: async ( {} , use ) => {
		const host = await TestHost.start( { isSetUp: false } );
		await use( host );
		await host.stop();
	},

	other: async ( {} , use ) => {
		const site = await OtherSite.start();
		await use( site );
		await site.stop();
	},

	baseURL: async ( { host } , use ) => use( host.address ),

	// owner is a page whose browser is signed in.
	owner: async ( { page , host } , use ) => {
		await signIn( page , await host.link() );
		await use( page );
		host.tunnel.meddle = null;
	},
} );

// signIn uses a link as a person does, and waits for home.
export async function signIn( page , link ) {
	await page.goto( link );
	await page.locator( "#sign-in-button" ).click();
	await page.locator( ".shell-app" ).first().waitFor();
}

// setUp does the setup of a fresh host as its owner does, without a passkey, and gives
// the recovery key.
export async function setUp( page , host ) {
	await startSetup( page , host );
	const key = await page.evaluate( () => Recovery.shown );
	await page.locator( "#recovery-saved" ).click();
	await page.locator( "#passkey-later" ).click();
	await confirmKeys( page , host );
	await page.locator( "#home-empty" ).waitFor();
	await isOpen( page );
	return key;
}

// confirmKeys does the last step of the setup.
export async function confirmKeys( page , host ) {
	await page.locator( "#keys-code input" ).fill( await host.saveKeys() );
	await page.locator( "#keys-code button" ).click();
}

// startSetup goes as far as the recovery key.
export async function startSetup( page , host ) {
	await page.goto( await host.link() );
	await page.locator( "#sign-in-button" ).click();
	await page.locator( "#setup-name" ).fill( "Sam" );
	await page.locator( "#setup-form button" ).click();
	await page.locator( "#recovery-saved" ).waitFor();
}

// isOpen waits until a browser has the owner secret, and gives what stands for it. A page
// that signs in has it for a moment too, and is then loaded again.
export async function isOpen( page ) {
	await page.waitForFunction( () => {
		const isSigningIn = [ "screen-sign-in" , "screen-signed-out" ].some( ( id ) => document.getElementById( id )?.hidden === false );
		return !isSigningIn && typeof Owner === "object" && Owner.isOpen;
	} );
	return page.evaluate( () => Crypt.hashText( Crypt.base64( Owner.secret ) ) );
}

// another runs with a browser that has never been at the host.
export async function another( browser , work ) {
	const context = await browser.newContext();
	try { return await work( await context.newPage() , context ); } finally { await context.close(); }
}

export async function typeKey( page , address , key ) {
	await page.goto( address );
	await page.locator( "#paste-link" ).fill( key );
	await page.locator( "#paste-form button" ).click();
}

// fromMenu presses something in the menu of the bar.
export async function fromMenu( page , item ) {
	await page.locator( "#bar-menu" ).click();
	await page.locator( item ).click();
}

// linkOf makes a link for another device.
export async function linkOf( page , host ) {
	await page.goto( `${host.address}/_host/account` );
	await page.locator( "#device-button" ).click();
	await page.locator( "#device-qr" ).waitFor();
	return page.locator( "#device-link" ).inputValue();
}

export const holdersOf = ( page ) => page.evaluate( () => Owner.version.list.holders.map( ( { kind } ) => kind ).sort() );

// fakePasskey answers for a passkey with one byte repeated. It says something else each
// time if it is not steady, and nothing if it has no secrets.
export async function fakePasskey( page , kind = "steady" ) {
	await page.addInitScript( ( kind ) => {
		const say = ( results ) => ( { rawId: new Uint8Array( [ 1 , 2 , 3 ] ).buffer , getClientExtensionResults: () => results } );
		let asked = 0;
		window.PublicKeyCredential ??= function PublicKeyCredential() {};
		// WebKit makes the object anew now and then, so what is put on it would get lost.
		const credentials = {};
		Object.defineProperty( Navigator.prototype , "credentials" , { get: () => credentials } );
		credentials.create = async () => say( { prf: { enabled: kind !== "none" } } );
		credentials.get = async () => {
			asked++;
			if ( kind === "none" ) return say( {} );
			return say( { prf: { results: { first: new Uint8Array( 32 ).fill( kind === "steady" ? 9 : asked ).buffer } } } );
		};
	} , kind );
}

// addPasskey goes through all the steps in My account.
export async function addPasskey( page , host ) {
	await page.goto( `${host.address}/_host/account` );
	const [ button , text ] = [ page.locator( "#passkey-button" ) , page.locator( "#passkey-text" ) ];
	await button.click();
	await expect( text ).toContainText( "This is the first" );
	await button.click();
	await expect( text ).toContainText( "Once more" );
	await button.click();
}

// appFrameOf does the same as frameOf for the page of any app, which has no mark that it started.
export async function appFrameOf( page ) {
	let found;
	const isReady = async () => {
		found = page.frames().find( ( frame ) => frame.parentFrame() === page.mainFrame() );
		// While it loads, there is nothing to ask.
		return await found?.evaluate( () => Boolean( host.me ) ).catch( () => false ) ?? false;
	};
	await expect.poll( isReady , { timeout: 30_000 } ).toBe( true );
	return found;
}

// frameOf waits for the page in the frame and gives its frame. It is for those in repo/.
export async function frameOf( page ) {
	// After an undo or a step in the history the page from before is asked where it is, and is there
	// until the next one is drawn.
	await page.waitForFunction( () => typeof Frame === "object" && !Frame.leaves && !Frame.old && Frame.port && !document.getElementById( "past-older" ).disabled );
	await page.frameLocator( "#frame-place iframe" ).locator( "html[data-started]" ).waitFor();
	return page.frames().find( ( frame ) => frame.parentFrame() === page.mainFrame() );
}

// watch runs in the shell. It reports every request before it is sealed, and breaks
// the ones that the test wants broken.
function watch( pattern ) {
	const install = () => {
		if ( typeof Connection !== "object" || window.broken !== undefined ) return;
		window.broken = pattern;
		const exchange = Connection.exchange;
		Connection.exchange = function ( attempt , bytes , beside ) {
			const request = JSON.parse( new TextDecoder().decode( bytes ) );
			// The first one goes along with the opening.
			const inside = request.verb === "connection.open" ? request.input.request : JSON.stringify( request );
			if ( inside ) window.reportCall?.( inside );
			if ( inside && window.broken && new RegExp( window.broken ).test( JSON.parse( inside ).verb ) ) {
				throw new NotConnected( Transport.failed( 0 , "offline" , Text.get( "errors.offline" ) , { source: "browser" } ) );
			}
			return exchange.call( this , attempt , bytes , beside );
		};
	};
	if ( window !== top ) return;
	if ( document.readyState === "loading" ) addEventListener( "DOMContentLoaded" , install , { once: true } );
	else install();
}

// callsOf collects every request that the shell sends from now on, which only the
// shell itself can see.
export async function callsOf( page ) {
	const calls = [];
	await page.exposeFunction( "reportCall" , ( text ) => { calls.push( JSON.parse( text ) ); } );
	await page.addInitScript( watch , "" );
	await page.evaluate( watch , "" );
	return calls;
}

// breakCalls makes requests fail whose verb fits the pattern, as if they were lost on
// the way, until mendCalls.
export async function breakCalls( page , pattern ) {
	await page.addInitScript( watch , pattern );
	await page.evaluate( watch , pattern );
}

export function mendCalls( page ) {
	return page.evaluate( () => { window.broken = ""; } );
}

// countPresses makes the window count presses as a browser does: one in the shell, such as a
// click on a button of a dialog, starts a while in which the window counts as pressed. What a
// test runs counts as a press in a real browser, and these tests need some without any.
export async function countPresses( page ) {
	await page.evaluate( () => {
		const state = { isActive: false };
		Object.defineProperty( navigator , "userActivation" , { value: state , configurable: true } );
		for ( const name of [ "pointerdown" , "keydown" ] ) addEventListener( name , ( event ) => { if ( event.isTrusted ) state.isActive = true; } , true );
	} );
}

// setPressed says whether the window counts as pressed. The browser does that for a press in
// a page too, which the shell cannot see.
export function setPressed( page , isPressed ) {
	return page.evaluate( ( isPressed ) => { navigator.userActivation.isActive = isPressed; } , isPressed );
}

// pressAgain lets the window count as not pressed, which the browser does after a while, and then
// as pressed by a new press.
export async function pressAgain( page ) {
	await setPressed( page , false );
	await page.waitForFunction( () => !Press.isActive );
	await setPressed( page , true );
}
