// Screens that somebody else can lead to at a time of their choosing. The second press of a double
// press lands on them, and must not let anything in.
import { mkdtemp , writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { another , expect , frameOf , invite , isOpen , join , linkOf , test } from "./fixtures.js";
import { make , openApp } from "./share.js";

test.use( { isAlone: "presses" , hasServices: true } );
test.setTimeout( 120_000 );

test( "a double press lets no client in" , async ( { owner , host } ) => {
	const place = await mkdtemp( path.join( tmpdir() , "presses-" ) );
	await writeFile( path.join( place , "script.mjs" ) , await host.command( "script-library" ) );
	const library = await import( pathToFileURL( path.join( place , "script.mjs" ) ) );
	const app = path.join( place , "clients.yaml" );
	await writeFile( app , "name: Clients\nslug: clients\nicon: check\npages: {/: test/pages/start}\nclients:\n  program: {origins: [program], collections: {cards: write}}\n" );
	await host.command( "add-app" , app );
	await make( await openApp( owner , host ) , "sealed" );
	const ask = () => library.ask( { address: host.address , app: "clients" , client: "program" } );
	const button = owner.locator( "#manage-body" ).getByRole( "button" , { name: "Let it in" , exact: true } );
	// Where the button will be is the same for everybody with the same window.
	await owner.goto( ( await ask() ).link );
	await button.waitFor();
	const box = await button.boundingBox();
	const [ x , y ] = [ box.x + box.width / 2 , box.y + box.height / 2 ];

	// A page of a stranger has a link in the same place. The person presses there twice.
	const asked = await ask();
	const key = asked.key().then( ( key ) => key , ( error ) => error.code );
	await owner.context().route( "http://stranger.example/**" , ( route ) => route.fulfill( { contentType: "text/html" , body: `<!doctype html><a style="position:fixed;inset:0" href="${asked.link}">Press twice</a>` } ) );
	await owner.goto( "http://stranger.example/" );
	await owner.mouse.click( x , y );
	await button.waitFor();
	await owner.mouse.click( x , y );
	const got = await Promise.race( [ key , new Promise( ( done ) => { setTimeout( () => done( "no key" ) , 2000 ); } ) ] );
	expect( got ).toBe( "no key" );
	// After a moment it does what it says.
	await button.click();
	expect( typeof await key ).toBe( "object" );
});

const body = ( page ) => page.locator( "#manage-body" );
const button = ( page , name ) => body( page ).getByRole( "button" , { name , exact: true } );
const given = ( frame ) => frame.evaluate( () => host.call( "lambdas/post" ) );

async function opened( owner , path = "/test/deep/view" ) {
	if ( path ) await owner.goto( path );
	return frameOf( owner );
}

test( "a double press gives no account at a service" , async ( { owner } ) => {
	const connect = ( frame , verb = "connect" ) => frame.evaluate( ( verb ) => { host.services[ verb ]( "mail" ); } , verb );
	await connect( await opened( owner ) );
	await button( owner , "Go on to Example Mail" ).click();
	await owner.getByRole( "link" , { name: "All" , exact: true } ).click();
	await owner.waitForURL( "**/test/deep/view" );
	// The person took it from the app again.
	await connect( await opened( owner , "" ) , "disconnect" );
	await button( owner , "Disconnect" ).click();
	await owner.waitForURL( "**/test/deep/view" );
	expect( ( await given( await opened( owner , "" ) ) ).mail ).toBe( "needs_connect" );
	// Where the button is.
	await connect( await opened( owner ) );
	await button( owner , "Allow" ).waitFor();
	const box = await button( owner , "Allow" ).boundingBox();
	const [ x , y ] = [ box.x + box.width / 2 , box.y + box.height / 2 ];
	await body( owner ).getByRole( "button" ).filter( { hasNotText: "Allow" } ).last().click();
	await owner.waitForURL( "**/test/deep/view" );

	const frame = await opened( owner );
	await frame.evaluate( () => addEventListener( "pointerdown" , () => { host.services.connect( "mail" ); } , true ) );
	await owner.mouse.click( x , y );
	await button( owner , "Allow" ).waitFor();
	await owner.mouse.click( x , y );
	await owner.waitForURL( "**/test/deep/view" , { timeout: 2000 } ).catch( () => {} );
	const now = await given( await opened( owner ) );
	expect( now.mail ).toBe( "needs_connect" );
});

test( "a double press signs nobody in" , async ( { owner , browser , host } ) => {
	const link = await invite( owner , host );
	await another( browser , async ( page ) => {
		await join( page , link , "Mallory" );
		await isOpen( page );
		const links = [ await linkOf( page , host ) , await linkOf( page , host ) ];
		const button = owner.locator( "#sign-in-button" );
		await openApp( owner , host );
		await owner.goto( "about:blank" );
		await owner.goto( links[ 0 ] );
		await button.waitFor();
		const box = await button.boundingBox();
		const [ x , y ] = [ box.x + box.width / 2 , box.y + box.height / 2 ];
		await owner.context().route( "http://stranger.example/**" , ( route ) => route.fulfill( { contentType: "text/html" , body: `<!doctype html><a style="position:fixed;inset:0" href="${links[ 1 ].replaceAll( "&" , "&amp;" )}">Press twice</a>` } ) );
		await owner.goto( "http://stranger.example/" );
		await owner.mouse.click( x , y );
		await button.waitFor();
		await owner.mouse.click( x , y );
		await owner.waitForTimeout( 2000 );
		await openApp( owner , host );
		const now = await owner.evaluate( () => Page.current.me.name );
		expect( now ).toBe( "Sam" );
	});
});

test( "a screen that rests can be used with the keyboard" , async ( { owner , host } ) => {
	const link = await linkOf( owner , host );
	await openApp( owner , host );
	await owner.goto( link );
	const button = owner.locator( "#sign-in-button" );
	await button.waitFor();
	const found = await button.evaluate( ( button ) => {
		const heard = [];
		button.addEventListener( "click" , () => heard.push( "click" ) );
		button.focus();
		Screen.rest();
		const hasFocus = document.activeElement === button;
		button.click();
		return { hasFocus , said: button.getAttribute( "aria-disabled" ) , heard };
	});
	expect( found ).toEqual( { hasFocus: true , said: "true" , heard: [] } );
	await expect( button ).toBeEnabled();
	await expect( button ).toBeFocused();
	await owner.keyboard.press( "Enter" );
	await expect( button ).toBeHidden();
});
