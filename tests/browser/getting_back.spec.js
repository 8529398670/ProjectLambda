// What the owner is told, and the ways back in: another secret.key, a new start without the
// recovery key, and the machine that watches the host.
import { spawn } from "node:child_process";
import { copyFile , mkdir , readFile , writeFile } from "node:fs/promises";
import { createServer } from "node:http";
import path from "node:path";
import { another , expect , frameOf , fromMenu , isOpen , signIn , test as base } from "./fixtures.js";
import { MAIN , TEST , TestHost } from "./host.js";
import { root } from "./sender.js";

const named = base.extend( {
	named: async ( {} , use ) => {
		const host = await TestHost.start( { hasNames: true } );
		await use( host );
		await host.stop();
	},
	ignoreHTTPSErrors: true,
	proxy: async ( { named } , use ) => use( { server: named.tunnel.address } ),
	baseURL: MAIN,
});
const alone = base.extend( {
	alone: async ( {} , use ) => {
		const host = await TestHost.start();
		await use( host );
		await host.stop();
	},
});

const save = ( frame , id , title ) => frame.evaluate( ( [ id , title ] ) => host.docs.create( "cards" , { title } , { id } ).then( () => "saved" , ( { code } ) => code ) , [ id , title ] );
const read = ( frame , id ) => frame.evaluate( ( id ) => host.docs.get( "cards" , id ).then( ( doc ) => doc?.data.title ?? null , ( { code } ) => code ) , id );
const body = ( page ) => page.locator( "#manage-body" );

// recoveryOf gives the recovery key that the setup of the tests made.
const recoveryOf = ( page , host ) => page.evaluate( ( hex ) => Recovery.write( Uint8Array.from( hex.match( /../g ) , ( one ) => Number.parseInt( one , 16 ) ) ) , Buffer.from( host.client.recovery ).toString( "hex" ) );

async function typeRecovery( page , key ) {
	await page.locator( "#paste-link" ).fill( key );
	await page.locator( "#paste-form button" ).click();
}

base.slow();

alone( "an owner without any way in starts over, and can go back" , async ( { page , browser , alone } ) => {
	const { address } = alone;
	await signIn( page , await alone.link() );
	const recovery = await recoveryOf( page , alone );
	await page.goto( `${address}/test` );
	expect( await save( await frameOf( page ) , "milk" , "Milk" ) ).toBe( "saved" );
	await expect( alone.command( "start-over" , "--back" ) ).rejects.toThrow( "no older owner list" );
	expect( await alone.command( "start-over" ) ).toContain( "owner-link" );
	await page.goto( `${address}/` );
	await page.locator( "#screen-signed-out" ).waitFor();

	let kept;
	await another( browser , async ( device ) => {
		await device.goto( await alone.command( "owner-link" ) );
		await device.locator( "#sign-in-button" ).click();
		await expect( device.locator( "#recovery-starts-over" ) ).toBeVisible();
		kept = await device.evaluate( () => Recovery.shown );
		await device.locator( "#recovery-saved" ).click();
		await device.locator( "#passkey-later" ).click();
		// The apps are still there, and nothing that only the old keys open.
		await device.locator( ".shell-app" ).first().waitFor();
		await isOpen( device );
		await device.goto( `${address}/test` );
		const frame = await frameOf( device );
		expect( await read( frame , "milk" ) ).toBe( "not_found" );
		expect( await save( frame , "eggs" , "Eggs" ) ).toBe( "saved" );
		await device.reload();
		expect( await read( await frameOf( device ) , "eggs" ) ).toBe( "Eggs" );
		await device.goto( `${address}/_host/trash` );
		await body( device ).locator( "select" ).selectOption( { label: "Test" } );
		await expect( device.locator( "#problem" ) ).toBeHidden();
	});
	await another( browser , async ( device ) => {
		await device.goto( `${address}/` );
		await typeRecovery( device , recovery );
		await expect( device.locator( "#problem" ) ).toContainText( "does not know" );
	});

	// The old key turned up.
	expect( await alone.command( "start-over" , "--back" ) ).toContain( "older recovery key" );
	await typeRecovery( page , recovery );
	await page.locator( ".shell-app" ).first().waitFor();
	await page.goto( `${address}/test` );
	let frame = await frameOf( page );
	expect( [ await read( frame , "milk" ) , await read( frame , "eggs" ) ] ).toEqual( [ "Milk" , "not_found" ] );
	await alone.command( "start-over" , "--back" );
	await page.goto( `${address}/` );
	await typeRecovery( page , kept );
	// This browser never saw that list, and knew one with a higher number.
	await expect( page.locator( "#ask-text" ) ).toContainText( "Devices that you removed can be on it again" );
	await page.locator( "#ask-yes" ).click();
	await page.locator( ".shell-app" ).first().waitFor();
	await page.goto( `${address}/test` );
	frame = await frameOf( page );
	expect( [ await read( frame , "milk" ) , await read( frame , "eggs" ) ] ).toEqual( [ "not_found" , "Eggs" ] );
});

named( "after another secret.key a link says which host is right" , async ( { page , browser , named } ) => {
	await signIn( page , await named.link() );
	const recovery = await recoveryOf( page , named );
	await page.goto( `${TEST}/` );
	expect( await save( await frameOf( page ) , "milk" , "Milk" ) ).toBe( "saved" );
	await expect( named.command( "new-secret-key" ) ).rejects.toThrow();
	await named.halt();
	const said = await named.command( "new-secret-key" );
	const [ , fingerprint ] = said.match( /fingerprint: (\S+)/ );
	expect( await named.command( "try-data" ) ).toContain( "All of it is right" );
	await named.relaunch();

	// Without a link nobody can tell if that is right.
	await page.goto( `${MAIN}/` );
	await expect( page.locator( "#problem" ) ).toContainText( "not the host that this browser knows" );
	const context = { proxy: { server: named.tunnel.address } , ignoreHTTPSErrors: true };
	const fresh = async ( work ) => {
		const opened = await browser.newContext( context );
		await work( await opened.newPage() );
		await opened.close();
	};
	await fresh( async ( device ) => {
		await device.goto( `${MAIN}/` );
		await typeRecovery( device , recovery );
		await expect( device.locator( "#problem" ) ).toContainText( "sign in with a link" );
	});

	const link = await named.command( "owner-link" );
	expect( link ).toContain( fingerprint );
	await signIn( page , link );
	await page.locator( "#home-closed a" ).click();
	await typeRecovery( page , recovery );
	await expect( page.locator( "#ask-text" ) ).toContainText( fingerprint );
	await page.locator( "#ask-yes" ).click();
	await expect( page.locator( "#account-closed" ) ).toBeHidden();
	// The app has an address of its own, which gets a new pass by itself.
	await page.goto( `${TEST}/` );
	const frame = await frameOf( page );
	expect( await read( frame , "milk" ) ).toBe( "Milk" );
	expect( await save( frame , "eggs" , "Eggs" ) ).toBe( "saved" );

	// The recovery key knows the host again.
	await fresh( async ( device ) => {
		await device.goto( `${MAIN}/` );
		await typeRecovery( device , recovery );
		await device.locator( ".shell-app" ).first().waitFor();
		await isOpen( device );
	});
});

alone( "the owner sees what happened, and puts off what can wait" , async ( { page , alone } ) => {
	await signIn( page , await alone.link() );
	await alone.command( "owner-link" );
	await page.goto( `${alone.address}/_host/activity` );
	const lines = body( page ).locator( ".shell-row" );
	await expect( lines.first() ).toContainText( "Made a sign-in link for the owner" );
	await expect( lines.first() ).toContainText( "A command on its machine" );
	await expect( body( page ) ).toContainText( "Set up the host" );
	await expect( body( page ) ).toContainText( "Added an app: test" );

	const count = page.locator( "#bar-count" );
	const before = Number( await count.textContent() );
	expect( before ).toBeGreaterThan( 1 );
	await fromMenu( page , "#bar-attention" );
	const row = lines.filter( { hasText: "Nobody is told" } );
	await row.getByRole( "button" , { name: "Later" } ).click();
	await row.getByRole( "menuitem" , { name: "In a week" } ).click();
	await expect( row ).toHaveCount( 0 );
	await expect( body( page ) ).toContainText( "Put off for later: 1" );
	await expect( count ).toHaveText( String( before - 1 ) );

	await page.goto( `${alone.address}/_host/usage` );
	await expect( body( page ) ).toContainText( "Fill in alerts.to" );
	await expect( body( page ).getByRole( "button" , { name: "Send a test" } ) ).toHaveCount( 0 );
	expect( await alone.command( "owner-link" , "--sign-out" ) ).toContain( "#link=" );
	await page.goto( `${alone.address}/` );
	await page.locator( "#screen-signed-out" ).waitFor();
});

// answering is a small site that says what a test wants.
async function answering( say ) {
	const server = createServer( async ( request , answer ) => {
		let got = "";
		for await ( const part of request ) got += part;
		const [ status , text ] = say( request.url , got );
		answer.writeHead( status ).end( text );
	});
	await new Promise( ( resolve ) => server.listen( 0 , "127.0.0.1" , resolve ) );
	return { address: `http://127.0.0.1:${server.address().port}` , close: () => { server.closeAllConnections(); server.close(); } };
}

alone( "messages arrive, and another machine tells when the host is down" , async ( { page , alone } ) => {
	const got = [];
	let takes = true;
	const phone = await answering( ( _ , text ) => {
		if ( takes ) got.push( Object.fromEntries( new URLSearchParams( text ) ) );
		return [ takes ? 200 : 500 , "" ];
	});
	const file = path.join( alone.folder , "config/config.yaml" );
	const settings = await readFile( file , "utf8" );
	await alone.halt();
	await writeFile( file , `${settings}\nalerts: {to: {ipb: {address: "${phone.address}", token: "a-token", user: "a-user"}}, watched_by: other}\n` );
	await alone.relaunch();
	await signIn( page , await alone.link() );
	await page.goto( `${alone.address}/_host/usage` );
	await expect( body( page ) ).toContainText( "other looks every 5 minutes" );
	await body( page ).getByRole( "button" , { name: "Send a test" } ).click();
	await expect( page.locator( "#manage-said" ) ).toContainText( "The test was sent" );
	expect( got ).toEqual( [ expect.objectContaining( { token: "a-token" , user: "a-user" , title: "Your host" } ) ] );
	takes = false;
	await body( page ).getByRole( "button" , { name: "Send a test" } ).click();
	await expect( body( page ) ).toContainText( "It answered with 500" );
	takes = true;

	let says = [ 200 , "ok" ];
	const watched = await answering( () => says );
	const folder = path.join( alone.folder , "watcher" );
	await mkdir( folder );
	await copyFile( path.join( root , "scripts/watch.sh" ) , path.join( folder , "watch.sh" ) );
	await writeFile( path.join( folder , "settings" ) , `address='${watched.address}'\nsender='${phone.address}/pushover'\ntoken='the-token'\nuser='the-user'\n` );
	const look = () => new Promise( ( resolve ) => { spawn( path.join( folder , "watch.sh" ) , [ "run" ] , { stdio: "ignore" } ).on( "exit" , resolve ); } );
	const heard = async ( answer ) => {
		says = answer;
		got.length = 0;
		await look();
		return got.map( ( { message } ) => message );
	};
	const [ up , down ] = [ [ "The host is up again." ] , [ "The host does not answer." ] ];
	expect( await heard( [ 200 , "ok" ] ) ).toEqual( [] );
	// A single failure is nothing, and a page of somebody else is one.
	expect( await heard( [ 502 , "Bad gateway" ] ) ).toEqual( [] );
	expect( await heard( [ 200 , "ok" ] ) ).toEqual( [] );
	expect( await heard( [ 200 , "<h1>ok</h1>" ] ) ).toEqual( [] );
	expect( await heard( [ 502 , "Bad gateway" ] ) ).toEqual( down );
	expect( await heard( [ 502 , "Bad gateway" ] ) ).toEqual( [] );
	takes = false;
	expect( await heard( [ 200 , "ok" ] ) ).toEqual( [] );
	takes = true;
	expect( await heard( [ 200 , "ok" ] ) ).toEqual( up );
	expect( await heard( [ 200 , "ok" ] ) ).toEqual( [] );
	watched.close();
	expect( await heard( [ 200 , "ok" ] ) ).toEqual( [] );
	expect( await heard( [ 200 , "ok" ] ) ).toEqual( down );
	phone.close();
});
