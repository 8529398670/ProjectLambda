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

	// What the settings of the host say about signing in.
	signingIn: [ "" , { scope: "worker" , option: true } ],

	// How many requests a person can make in a minute. All tests of a worker are the same person, one
	// after the other, so the usual number is too small for them.
	requests: [ 20_000 , { scope: "worker" , option: true } ],

	// Whether the settings have outside services.
	hasServices: [ false , { scope: "worker" , option: true } ],

	host: [ async ( { isReadable , more , signingIn , requests , hasServices , isAlone: _ } , use ) => {
		const host = await TestHost.start( { isReadable , more , signingIn , requests , hasServices } );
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
	// It has a time of its own, because it may have to wait for the next minute of requests.
	owner: [ async ( { page , host } , use ) => {
		await signIn( page , await host.link() );
		await use( page );
		host.tunnel.meddle = null;
	} , { timeout: 120_000 } ],
});

// forgetNames is for a test that meets a new person with the name of another one from a test before.
// Otherwise the browser asks which of them it is.
export const forgetNames = ( page ) => page.evaluate( async () => {
	Called.doubts.clear();
	await Firsts.keep( "called" , "all" , {} );
});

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
	});
	return page.evaluate( () => Crypt.hashText( Crypt.base64( Owner.secret ) ) );
}

// another runs with a browser that has never been at the host.
export async function another( browser , work ) {
	const context = await browser.newContext();
	try { return await work( await context.newPage() , context ); } finally { await context.close(); }
}

// undoing does what the buttons in the bar do. `asked` says whether the person is asked first, which
// is so for docs that were not done last in this tab. Then it says yes.
export const undoing = ( page , direction = "undo" ) => page.evaluate( async ( direction ) => {
	let isDone = false;
	const done = Undo.press( direction ).finally( () => { isDone = true; } );
	const [ yes , text ] = [ "ask-yes" , "ask-text" ].map( ( id ) => document.getElementById( id ) );
	let asked = "";
	while ( !isDone ) {
		await new Promise( ( resolve ) => { setTimeout( resolve , 20 ); } );
		if ( !yes.checkVisibility() || yes.disabled ) continue;
		asked = text.textContent;
		yes.click();
	}
	return { done: await done , asked };
} , direction );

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

// newPasskeyKey makes the key of a passkey, for fakePasskey.
export async function newPasskeyKey() {
	const { privateKey } = await crypto.subtle.generateKey( { name: "ECDSA" , namedCurve: "P-256" } , true , [ "sign" ] );
	return crypto.subtle.exportKey( "jwk" , privateKey );
}

const usualKey = await newPasskeyKey();

// fakePasskey answers for a passkey with one byte repeated. It says something else each
// time if it is not steady, and nothing if it has no secrets. What it signs is right each time.
export async function fakePasskey( page , kind = "steady" , key = usualKey ) {
	await page.addInitScript( ( { kind , key } ) => {
		const { subtle } = crypto;
		const utf8 = ( text ) => new TextEncoder().encode( text );
		const join = ( ...parts ) => new Uint8Array( parts.flatMap( ( part ) => [ ...part ] ) );
		const read = ( text ) => Uint8Array.from( atob( text.replaceAll( "-" , "+" ).replaceAll( "_" , "/" ) ) , ( letter ) => letter.charCodeAt( 0 ) );
		const write = ( bytes ) => btoa( String.fromCharCode( ...new Uint8Array( bytes ) ) ).replaceAll( "+" , "-" ).replaceAll( "/" , "_" ).replaceAll( "=" , "" );
		const hash = async ( bytes ) => new Uint8Array( await subtle.digest( "SHA-256" , bytes ) );
		// The signature goes as two numbers of any length, each with its size.
		const number = ( bytes ) => {
			const from = bytes.findIndex( ( byte ) => byte !== 0 );
			const own = bytes[ from ] > 127 ? join( [ 0 ] , bytes.slice( from ) ) : bytes.slice( from );
			return join( [ 2 , own.length ] , own );
		};
		const say = async ( type , challenge , flags , more , results ) => {
			const id = ( await hash( read( key.x ) ) ).slice( 0 , 16 );
			const client = utf8( JSON.stringify( { type , challenge: write( challenge ) , origin: location.origin } ) );
			const data = join( await hash( utf8( location.hostname ) ) , [ flags , 0 , 0 , 0 , 0 ] , more( id ) );
			const signer = await subtle.importKey( "jwk" , key , { name: "ECDSA" , namedCurve: "P-256" } , false , [ "sign" ] );
			const signed = new Uint8Array( await subtle.sign( { name: "ECDSA" , hash: "SHA-256" } , signer , join( data , await hash( client ) ) ) );
			const both = join( number( signed.slice( 0 , 32 ) ) , number( signed.slice( 32 ) ) );
			const response = { clientDataJSON: client.buffer , authenticatorData: data.buffer , getAuthenticatorData: () => data.buffer , signature: join( [ 0x30 , both.length ] , both ).buffer };
			return { rawId: id.buffer , response , getClientExtensionResults: () => results };
		};
		let asked = 0;
		window.PublicKeyCredential ??= function PublicKeyCredential() {};
		// WebKit makes the object anew now and then, so what is put on it would get lost.
		const credentials = {};
		Object.defineProperty( Navigator.prototype , "credentials" , { get: () => credentials } );
		const publicKey = ( id ) => join( new Uint8Array( 16 ) , [ 0 , id.length ] , id , [ 0xa5 , 1 , 2 , 3 , 0x26 , 0x20 , 1 , 0x21 , 0x58 , 32 ] , read( key.x ) , [ 0x22 , 0x58 , 32 ] , read( key.y ) );
		credentials.create = ( { publicKey: { challenge } } ) => say( "webauthn.create" , challenge , 0x45 , publicKey , { prf: { enabled: kind !== "none" } } );
		credentials.get = ( { publicKey: { challenge } } ) => {
			asked++;
			const results = kind === "none" ? {} : { prf: { results: { first: new Uint8Array( 32 ).fill( kind === "steady" ? 9 : asked ).buffer } } };
			return say( "webauthn.get" , challenge , 0x05 , () => [] , results );
		};
	} , { kind , key } );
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
				if ( window.isRefused ) return Promise.resolve( Transport.failed( 507 , "no_room" , "There is no room left." , { source: "host" } ) );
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
// shell itself can see. The bell asks for its number whenever it likes, so that is left out.
export async function callsOf( page ) {
	const calls = [];
	await page.exposeFunction( "reportCall" , ( text ) => {
		const call = JSON.parse( text );
		if ( call?.verb !== "notices.count" ) calls.push( call );
	});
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

// refuseCalls has the host say no to them, until mendCalls. A change that is only lost on the way
// waits in the browser.
export async function refuseCalls( page , pattern ) {
	const refuse = () => { window.isRefused = true; };
	await page.addInitScript( refuse );
	await page.evaluate( refuse );
	await breakCalls( page , pattern );
}

export function mendCalls( page ) {
	return page.evaluate( () => { window.broken = ""; window.isRefused = false; } );
}

// invite makes one as the owner's browser does, and gives its link.
export async function invite( owner , host , role = "user" , more = {} ) {
	await owner.goto( `${host.address}/_host/account` );
	await isOpen( owner );
	return owner.evaluate( async ( { role , more } ) => {
		const { items } = await Transport.send( "accounts.list" );
		return ( await Letting.invite( items[ 0 ].id , role , more ) ).link;
	} , { role , more } );
}

// join goes through the screens, and puts off what can wait.
export async function join( page , link , name , pin = "" ) {
	await page.goto( link );
	await page.locator( "#join-name" ).fill( name );
	if ( pin ) await page.locator( "#join-pin" ).fill( pin );
	await page.locator( "#join-form button" ).click();
	// It can wait only where the owner can bring the person back.
	await page.locator( process.env.TEST_LEVEL === "private" ? "#recovery-saved" : "#recovery-later" ).click();
	await page.locator( "#passkey-later" ).click();
	await page.locator( ".shell-app" ).first().waitFor();
	return isOpen( page );
}

// countPresses makes the window count presses as a browser does: one in the shell, such as a
// click on a button of a dialog, starts a while in which the window counts as pressed. What a
// test runs counts as a press in a real browser, and these tests need some without any.
export async function countPresses( page ) {
	await page.evaluate( () => {
		const state = { isActive: false };
		Object.defineProperty( navigator , "userActivation" , { value: state , configurable: true } );
		for ( const name of [ "pointerdown" , "keydown" ] ) addEventListener( name , ( event ) => { if ( event.isTrusted ) state.isActive = true; } , true );
	});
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

// keptFrameOf waits for a page that this browser opened by itself. It is one frame further inside.
export async function keptFrameOf( page ) {
	const find = () => page.frames().find( ( frame ) => frame.url() === "about:srcdoc" && frame.parentFrame()?.parentFrame() === page.mainFrame() );
	const isReady = async () => await find()?.evaluate( () => Boolean( document.documentElement.dataset.started || typeof host === "object" && host.me ) ).catch( () => false ) ?? false;
	await expect.poll( isReady , { timeout: 30_000 } ).toBe( true );
	return find();
}

// afterUndo gives the page once it is there again. One that does not listen is loaded anew by an undo.
export async function afterUndo( page ) {
	await page.waitForFunction( () => !Frame.leaves && !Frame.old && Frame.port );
	return await page.evaluate( () => Away.isAway ) ? keptFrameOf( page ) : frameOf( page );
}

// isKept waits until this browser can open an address by itself.
export async function isKept( page , path ) {
	await expect.poll( () => page.evaluate( ( path ) => SavedPages.find( path ).then( ( found ) => found !== null , () => false ) , path ) , { timeout: 20_000 } ).toBe( true );
}

// openAway opens an address as somebody does who has no connection.
export async function openAway( page , address ) {
	await page.context().setOffline( true );
	await page.goto( address );
	return keptFrameOf( page );
}
