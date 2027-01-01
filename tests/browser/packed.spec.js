// A host that came with one app: nothing leads to another one, and an export brings the docs.
import { readFile , writeFile , mkdir , rm } from "node:fs/promises";
import path from "node:path";
import { execFileSync } from "node:child_process";
import { Client } from "./client.js";
import { PHRASE , choose , exportSealed , fill , read } from "./exporting.js";
import { get , list , openTest } from "./files.js";
import { expect , frameOf , test } from "./fixtures.js";
import { TestHost } from "./host.js";

const program = path.join( import.meta.dirname , "../../target/debug/host" );

// packed starts a host with an app of another one, which nobody has used yet.
async function packed( from ) {
	const tar = execFileSync( program , [ "pack" , "test" ] , { cwd: from.folder , maxBuffer: 64 * 1024 * 1024 } );
	const host = await TestHost.start( { isSetUp: false } );
	await host.halt();
	await rm( path.join( host.folder , "data" ) , { recursive: true } );
	await mkdir( path.join( host.folder , "pack" ) );
	execFileSync( "tar" , [ "-x" , "-C" , path.join( host.folder , "pack" ) ] , { input: tar } );
	const file = path.join( host.folder , "config/config.yaml" );
	await writeFile( file , ( await readFile( file , "utf8" ) ).split( "\nrepos:" )[ 0 ] );
	await host.launch();
	return host;
}

async function setUp( host ) {
	const client = await Client.open( host.address , `http://127.0.0.1:${host.port}` );
	await client.signIn( await host.command( "owner-link" ) );
	await client.setUp( "Sam" , "Home" );
	host.client = client;
}

test( "a packed app is all that its host has" , async ( { host , browser } ) => {
	const own = await packed( host );
	try {
		await setUp( own );
		const page = await browser.newPage( { baseURL: own.address } );
		await page.goto( await own.link() );
		await page.getByRole( "button" , { name: "Sign in" } ).click();
		// The address of the host leads to the app.
		await expect( page ).toHaveURL( "/test" );
		const frame = await frameOf( page );
		await expect( frame.locator( "h1" ) ).toHaveText( "Start" );
		await expect( page.locator( "#bar-app" ) ).toHaveText( "Test" );

		await page.goto( "/_host/apps" );
		await expect( page.locator( "#manage-heading" ) ).toHaveText( "Export and import" );
		await expect( page.locator( "#manage-nav a:visible" ) ).toHaveText( [ "Export and import" , "Collections" , "People" , "Security" , "Logs" , "Jobs and schedules" , "Host" , "Activity" , "Announcements" , "Reports" ] );
		await expect( page.getByRole( "button" , { name: "Add an app" } ) ).toHaveCount( 0 );
		await page.goto( "/_host/usage" );
		await expect( page.getByText( "They share the kernel of this machine" ) ).toBeVisible();
		await page.goto( "/_host/attention" );
		await expect( page.locator( "#manage-heading" ) ).toHaveText( "What needs you" );
		await expect( page.locator( "#manage-body" ) ).not.toContainText( "ackup" );
		await page.close();

		// There is nothing at the address of an app that is not there, nor anything of a portal.
		for ( const [ path , status ] of [ [ "/" , 200 ] , [ "/test/a" , 200 ] , [ "/_host/usage" , 200 ] , [ "/other" , 404 ] , [ "/api/me" , 404 ] , [ "/login/" , 404 ] ] ) {
			expect( ( await fetch( own.address + path ) ).status , path ).toBe( status );
		}
		for ( const verb of [ "apps.save" , "repos.add" , "releases.build" ] ) {
			await expect( own.client.send( verb , { text: "name: Other\n" } ) , verb ).rejects.toThrow( /only the app that it came with/ );
		}
		await expect( own.command( "add-app" , path.join( import.meta.dirname , "app.yaml" ) ) ).rejects.toThrow( /only the app that it came with/ );
		// A restart leaves all of it as it is.
		await own.halt();
		await own.relaunch();
		expect( ( await own.client.send( "apps.all" ) ).items.map( ( { slug , problem } ) => [ slug , problem ] ) ).toEqual( [ [ "test" , null ] ] );
	} finally {
		await own.stop();
	}
});

test( "a packed app takes over the owner and the docs of an export" , async ( { owner , host , browser } , info ) => {
	test.slow();
	await fill( owner );
	const file = info.outputPath( "test.export" );
	await exportSealed( owner , file );
	const recovery = await owner.evaluate( ( hex ) => Recovery.write( Uint8Array.from( hex.match( /../g ) , ( one ) => Number.parseInt( one , 16 ) ) ) , Buffer.from( host.client.recovery ).toString( "hex" ) );
	const own = await packed( host );
	const context = await browser.newContext( { baseURL: own.address } );
	try {
		const page = await context.newPage();
		page.setDefaultTimeout( 30_000 );
		await page.goto( await own.link() );
		await page.locator( "#sign-in-button" ).click();
		await page.locator( "#setup-import" ).click();
		const place = page.locator( "#take-over-body" );
		await choose( page , place , file );
		await place.getByRole( "button" , { name: "Continue" } ).click();
		await page.locator( "#paste-link" ).fill( recovery );
		await page.locator( "#paste-form button" ).click();
		await expect( page.locator( "#ask" ) ).toContainText( "this host is new" );
		await page.locator( "#ask-yes" ).click();
		// The app is there already, and nobody asks for keys of backups.
		await expect( page ).toHaveURL( "/test" );
		await page.goto( "/_host/apps" );
		await page.locator( ".shell-row" , { hasText: "Import: test.export" } ).click();
		const body = page.locator( "#manage-body" );
		await expect( body.getByLabel( "App" , { exact: true } ) ).toHaveCount( 0 );
		await body.getByRole( "button" , { name: "Import" , exact: true } ).click();
		await expect( body ).toContainText( "Everything is in." );
		const frame = await openTest( page );
		expect( ( await read( frame , "both" ) ).title ).toBe( "The both one" );
		const [ back ] = await list( frame , "gone" );
		expect( ( await get( frame , back.id ) ).text ).toContain( "A text in a file." );
	} finally {
		await context.close();
		await own.stop();
	}
});
