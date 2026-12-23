import { test as base } from "@playwright/test";
import { OtherSite , TestHost } from "./host.js";

export { expect } from "@playwright/test";

export const test = base.extend( {
	host: [ async ( {} , use ) => {
		const host = await TestHost.start();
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
	await page.locator( "#home-empty" ).waitFor();
	await isOpen( page );
	return key;
}

// startSetup goes as far as the recovery key.
export async function startSetup( page , host ) {
	await page.goto( await host.link() );
	await page.locator( "#sign-in-button" ).click();
	await page.locator( "#setup-name" ).fill( "Sam" );
	await page.locator( "#setup-form button" ).click();
	await page.locator( "#recovery-saved" ).waitFor();
}

// isOpen waits until a browser has the owner secret, and gives what stands for it.
export async function isOpen( page ) {
	await page.waitForFunction( () => typeof Owner === "object" && Owner.isOpen );
	return page.evaluate( () => Crypt.hashText( Crypt.base64( Owner.secret ) ) );
}

// frameOf waits for the page in the frame and gives its frame.
export async function frameOf( page ) {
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
		Connection.exchange = function ( attempt , bytes ) {
			const request = JSON.parse( new TextDecoder().decode( bytes ) );
			// The first one goes along with the opening.
			const inside = request.verb === "connection.open" ? request.input.request : JSON.stringify( request );
			if ( inside ) window.reportCall?.( inside );
			if ( inside && window.broken && new RegExp( window.broken ).test( JSON.parse( inside ).verb ) ) {
				throw new NotConnected( Transport.failed( 0 , "offline" , Text.get( "errors.offline" ) , { source: "browser" } ) );
			}
			return exchange.call( this , attempt , bytes );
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

// openBoard starts with these cards and no others. The board itself is never
// deleted, because the ID of a deleted doc cannot be used again.
export async function openBoard( page , cards = [] , view = "" ) {
	await page.goto( "/todo" );
	let frame = await frameOf( page );
	const ids = await frame.evaluate( async ( cards ) => {
		for ( const { id } of await host.docs.list( "cards" ) ) await host.docs.delete( "cards" , id );
		const ids = [];
		for ( const card of cards ) {
			const made = await host.docs.create( "cards" , { note: "" , list: "todo" , done: false , order: ( ids.length + 1 ) * 1024 , ...card } );
			ids.push( made.id );
		}
		return ids;
	} , cards );
	await page.goto( "/todo" + view.replace( "ID" , ids[ 0 ] ) );
	frame = await frameOf( page );
	return { frame , ids };
}
