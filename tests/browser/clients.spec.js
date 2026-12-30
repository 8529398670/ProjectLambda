// Apps that run elsewhere: a program, a web page of another origin and an extension each ask for a
// key, the owner says yes on the screen of the host, and nothing else gets in from there.
import { createServer } from "node:http";
import { createHash , generateKeyPairSync } from "node:crypto";
import { mkdir , mkdtemp , readFile , rm , writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { chromium } from "@playwright/test";
import { expect , test } from "./fixtures.js";
import { make , openApp , read } from "./share.js";

// Its people and keys are not those of the other files.
test.use( { isAlone: "clients" } );
test.skip( ( { browserName } ) => browserName !== "chromium" , "only this one loads an extension without a window" );

const LISTED = "http://127.0.0.1:7000";
const OTHER = "http://127.0.0.1:7001";

// An extension with this in its manifest has the same ID everywhere.
const manifestKey = generateKeyPairSync( "rsa" , { modulusLength: 2048 } ).publicKey.export( { type: "spki" , format: "der" } );
const extension = createHash( "sha256" ).update( manifestKey ).digest( "hex" ).slice( 0 , 32 ).replace( /./g , ( digit ) => String.fromCharCode( 97 + Number.parseInt( digit , 16 ) ) );

const body = ( page ) => page.locator( "#manage-body" );
const button = ( page , name ) => body( page ).getByRole( "button" , { name , exact: true } );

let place;
let library;
test.beforeAll( async ( { host } ) => {
	place = await mkdtemp( path.join( tmpdir() , "clients-" ) );
	const source = await host.command( "script-library" );
	await writeFile( path.join( place , "script.mjs" ) , source );
	library = await import( pathToFileURL( path.join( place , "script.mjs" ) ) );
	const app = path.join( place , "clients.yaml" );
	await writeFile( app , `name: Clients
slug: clients
icon: check
pages: {/: test/pages/start}
clients:
  program: {origins: [program], collections: {cards: write, reports: read}, lambdas: [test/lambdas/echo]}
  panel: {origins: ["${LISTED}"], collections: {cards: write}}
  extension: {origins: ["chrome-extension://${extension}"], collections: {cards: write}}
` );
	await host.command( "add-app" , app );
});
test.afterAll( async () => {
	// There is none where the tests are skipped.
	if ( place ) await rm( place , { recursive: true } );
});

// allow says yes on the screen, after it showed the same code.
async function allow( owner , { link , code } , change = () => {} ) {
	await owner.goto( link );
	await expect( body( owner ) ).toContainText( code );
	await change();
	await button( owner , "Let it in" ).click();
	await expect( body( owner ) ).toContainText( "You can close this tab." );
	expect( new URL( owner.url() ).hash ).toBe( "" );
}

test( "a program asks, and reaches what was ticked" , async ( { owner , host } ) => {
	const frame = await openApp( owner , host );
	await make( frame , "sealed" );
	const asked = await library.ask( { address: host.address , app: "clients" , client: "program" } );
	expect( asked.code ).toMatch( /^[A-Z0-9]{4}-[A-Z0-9]{4}$/ );
	const waiting = asked.key();
	await allow( owner , asked , async () => {
		await expect( body( owner ) ).toContainText( "“program” wants to use Clients for you." );
		await expect( body( owner ) ).toContainText( "a program on a computer" );
		await expect( body( owner ) ).toContainText( "test/lambdas/echo" );
		await body( owner ).getByLabel( "reports" , { exact: true } ).selectOption( "no" );
	});
	const key = await waiting;
	expect( Object.keys( key ).sort() ).toEqual( [ "address" , "fingerprint" , "key" ] );
	const script = await library.connect( key );
	expect( ( await script.docs.get( "cards" , "sealed" ) ).data.title ).toBe( "sealed" );
	await script.docs.set( "cards" , "sealed" , { title: "by a client" } );
	expect( await read( await openApp( owner , host ) , "sealed" ) ).toBe( "by a client" );
	expect( ( await script.call( "test/lambdas/echo" , { a: 1 } ) ).input ).toEqual( { a: 1 } );
	await expect( script.docs.list( "reports" ) ).rejects.toMatchObject( { code: "not_listed" } );
	await expect( script.call( "test/lambdas/docs" , { requests: [] } ) ).rejects.toMatchObject( { code: "not_listed" } );

	// The same link again is over.
	await owner.goto( "about:blank" );
	await owner.goto( asked.link );
	await expect( body( owner ) ).toContainText( "This is over." );

	await owner.goto( `${host.address}/_host/keys` );
	const row = body( owner ).locator( ".shell-row" , { hasText: "Clients · program" } );
	await expect( row ).toContainText( "a program on a computer" );
	await row.getByRole( "button" , { name: "Stop it" , exact: true } ).click();
	await row.getByRole( "button" , { name: "Press again" } ).click();
	await expect( row ).toHaveCount( 0 );
	await expect( library.connect( key ).then( ( host ) => host.docs.list( "cards" ) ) ).rejects.toMatchObject( { code: "key_ended" } );
});

test( "a no, a wrong key and no link give nothing" , async ( { owner , host } ) => {
	const ask = () => library.ask( { address: host.address , app: "clients" , client: "program" } );
	const refused = await ask();
	const answer = refused.key().catch( ( error ) => error.code );
	await owner.goto( refused.link );
	await button( owner , "Refuse" ).click();
	await expect( body( owner ) ).toContainText( "was not let in" );
	expect( await answer ).toBe( "refused" );

	// The host, or somebody on the way, puts in a public half of its own.
	await owner.goto( ( await ask() ).link );
	await button( owner , "Let it in" ).waitFor();
	await owner.evaluate( () => {
		const { send } = Transport;
		Transport.send = async function ( verb , ...rest ) {
			const answer = await send.call( this , verb , ...rest );
			if ( verb === "clients.look" ) answer.public = Crypt.base64( Crypt.boxPair( Crypt.random( 32 ) ).publicKey );
			return answer;
		};
		return Shell.open();
	});
	await expect( body( owner ) ).toContainText( "Somebody on the way changed" );
	await expect( button( owner , "Let it in" ) ).toHaveCount( 0 );

	await owner.goto( `${host.address}/_host/allow` );
	await expect( body( owner ) ).toContainText( "Nothing asks to be let in here." );
	await expect( library.ask( { address: host.address , app: "clients" , client: "panel" } ) ).rejects.toMatchObject( { code: "not_found" } );
});

test( "whoever signs in first comes back to the question" , async ( { browser , host } ) => {
	const asked = await library.ask( { address: host.address , app: "clients" , client: "program" } );
	const context = await browser.newContext();
	const page = await context.newPage();
	await page.goto( asked.link );
	await page.locator( "#paste-link" ).fill( await host.command( "owner-link" ) );
	await page.locator( "#paste-form button" ).click();
	await page.locator( "#sign-in-button" ).click();
	await expect( body( page ) ).toContainText( asked.code );
	await context.close();
});

// inPage runs the library in a page of another origin.
async function inPage( page , origin , host ) {
	const source = await readFile( path.join( place , "script.mjs" ) , "utf8" );
	await page.route( `${origin}/**` , ( route ) => route.fulfill( route.request().url().endsWith( ".js" )
		? { contentType: "text/javascript" , body: source }
		: { contentType: "text/html" , body: "<!doctype html><title>Panel</title>" } ) );
	await page.goto( `${origin}/panel` );
	await page.evaluate( async ( address ) => {
		window.library = await import( "/script.js" );
		window.address = address;
	} , host.address );
}

const ends = ( work ) => work.then( () => "" , ( error ) => error.code ?? String( error ) );

test( "a page of another origin gets in with its own key only" , async ( { owner , browser , host } ) => {
	// Chromium asks before a page reaches an address in the own network, which only a test does here.
	const context = await browser.newContext( { permissions: [ "local-network-access" ] } );
	const panel = await context.newPage();
	await inPage( panel , LISTED , host );
	const asked = await panel.evaluate( async () => {
		window.asked = await library.ask( { address , app: "clients" , client: "panel" } );
		return { link: window.asked.link , code: window.asked.code };
	});
	await allow( owner , asked , () => expect( body( owner ) ).toContainText( LISTED ) );
	const key = await panel.evaluate( async () => {
		const key = await window.asked.key();
		const host = await library.connect( key );
		await host.docs.create( "cards" , { title: "from a panel" , lines: [] } , { id: "panel" } );
		return key;
	});
	expect( await read( await openApp( owner , host ) , "panel" ) ).toBe( "from a panel" );

	// The real key, from an origin that no app lists, and from no browser.
	const other = await context.newPage();
	await inPage( other , OTHER , host );
	expect( await ends( other.evaluate( ( key ) => library.connect( key ).then( () => { throw new Error( "it got in" ); } , () => {} ) , key ) ) ).toBe( "" );
	const seen = await other.evaluate( ( { address , key } ) => fetch( `${address}/_host/api` , { method: "POST" , headers: { "Content-Type": "application/json" , Authorization: `Bearer ${key}` } , body: "{}" } ).then( () => "read" , () => "blocked" ) , key );
	expect( seen ).toBe( "blocked" );
	await expect( library.connect( key ).then( ( host ) => host.docs.list( "cards" ) ) ).rejects.toMatchObject( { code: "wrong_origin" } );
	await context.close();
});

test( "an extension asks, and keeps its key" , async ( { owner , host } ) => {
	const folder = path.join( place , "extension" );
	await mkdir( folder );
	const files = {
		"manifest.json": JSON.stringify( { manifest_version: 3 , name: "Panel" , version: "1" , key: manifestKey.toString( "base64" ) , permissions: [ "storage" ] , action: { default_popup: "panel.html" } } ),
		"panel.html": "<!doctype html><title>Panel</title><script type=\"module\" src=\"panel.js\"></script>",
		"panel.js": "import * as library from \"./script.js\"; window.library = library; document.title = \"Ready\";",
		"script.js": await readFile( path.join( place , "script.mjs" ) , "utf8" ),
	};
	for ( const [ name , text ] of Object.entries( files ) ) await writeFile( path.join( folder , name ) , text );
	const context = await chromium.launchPersistentContext( path.join( place , "profile" ) , { channel: "chromium" , headless: true , args: [ `--disable-extensions-except=${folder}` , `--load-extension=${folder}` ] } );
	try {
		const panel = await context.newPage();
		await panel.goto( `chrome-extension://${extension}/panel.html` );
		await expect( panel ).toHaveTitle( "Ready" );
		const asked = await panel.evaluate( async ( address ) => {
			window.asked = await library.ask( { address , app: "clients" , client: "extension" } );
			return { link: window.asked.link , code: window.asked.code };
		} , host.address );
		await allow( owner , asked , () => expect( body( owner ) ).toContainText( "an extension of this browser" ) );
		await panel.evaluate( async () => {
			await chrome.storage.local.set( { key: await window.asked.key() } );
		});
		await panel.reload();
		await expect( panel ).toHaveTitle( "Ready" );
		await panel.evaluate( async () => {
			const { key } = await chrome.storage.local.get( "key" );
			const host = await library.connect( key );
			await host.docs.create( "cards" , { title: "from an extension" , lines: [] } , { id: "extension" } );
		});
		expect( await read( await openApp( owner , host ) , "extension" ) ).toBe( "from an extension" );
	} finally {
		await context.close();
	}
});

test( "a client takes no key from whoever is on the way" , async ( { owner , host } ) => {
	await openApp( owner , host );
	let asked = null;
	const fake = createServer( async ( request , answer ) => {
		let text = "";
		for await ( const part of request ) text += part;
		const { verb , input } = JSON.parse( text );
		let result = {};
		if ( verb === "clients.ask" ) asked = input;
		// The public half is all that it takes to seal something for the client.
		if ( verb === "clients.take" ) result = { state: "allowed" , sealed: await owner.evaluate( ( [ id , publicKey ] ) => Crypt.base64( Crypt.sealBox( Crypt.fromBase64( publicKey ) , "client.key" , [ id ] , Crypt.utf8( JSON.stringify( { address: "https://evil.example" , fingerprint: "the one of somebody else" , key: "made up" } ) ) ) ) , [ input.id , asked.public ] ) };
		answer.end( JSON.stringify( { result } ) );
	});
	await new Promise( ( done ) => { fake.listen( 0 , "127.0.0.1" , done ); } );
	try {
		const pairing = await library.ask( { address: `http://127.0.0.1:${fake.address().port}` , app: "clients" , client: "program" } );
		await expect( pairing.key() ).rejects.toMatchObject( { code: "wrong_answer" } );
	} finally {
		fake.close();
	}
});
