// Exports and imports of docs that only the owner's devices open, a new host that gets its owner from
// one, and an upload that was stopped.
import { copyFile , writeFile } from "node:fs/promises";
import { confirmKeys , expect , isOpen , test } from "./fixtures.js";
import { PHRASE , body , button , choose , exportSealed , fill , read , row , testExports } from "./exporting.js";
import { get , list , openTest } from "./files.js";
import { TestHost } from "./host.js";

testExports( { isReadable: false } );

test( "a new host takes over the owner, and a file goes on after a break" , async ( { owner , host , browser } , info ) => {
	await fill( owner );
	const file = info.outputPath( "test.export" );
	await exportSealed( owner , file );
	const recovery = await owner.evaluate( ( hex ) => Recovery.write( Uint8Array.from( hex.match( /../g ) , ( one ) => Number.parseInt( one , 16 ) ) ) , Buffer.from( host.client.recovery ).toString( "hex" ) );
	const fresh = await TestHost.start( { isSetUp: false } );
	const context = await browser.newContext();
	try {
		const page = await context.newPage();
		page.setDefaultTimeout( 30_000 );
		await page.goto( await fresh.link() );
		await page.locator( "#sign-in-button" ).click();
		await page.locator( "#setup-import" ).click();
		const place = page.locator( "#take-over-body" );
		await choose( page , place , file );
		await expect( place ).toContainText( "Test from Home" );
		await place.getByRole( "button" , { name: "Continue" } ).click();
		await page.locator( "#paste-link" ).waitFor();
		await page.locator( "#paste-link" ).fill( recovery );
		await page.locator( "#paste-form button" ).click();
		// The recovery key knows the host before.
		await expect( page.locator( "#ask" ) ).toContainText( "this host is new" );
		await page.locator( "#ask-yes" ).click();
		await page.locator( "#keys-code input" ).waitFor();
		await confirmKeys( page , fresh );
		await isOpen( page );
		// Its own repo has the code, once that is checked.
		await fresh.command( "releases" , "--wait" );
		await page.goto( `${fresh.address}/_host/apps` );
		await row( page , "Import: test.export" ).click();
		await button( page , "Import" ).click();
		await expect( body( page ) ).toContainText( "Everything is in." );
		await page.goto( `${fresh.address}/test` );
		const frame = await openTest( page , fresh.address );
		expect( ( await read( frame , "both" ) ).title ).toBe( "The both one" );
		const [ back ] = await list( frame , "gone" );
		expect( ( await get( frame , back.id ) ).text ).toContain( "A text in a file." );
	} finally {
		await context.close();
		await fresh.stop();
	}
} );

test( "an upload that was stopped goes on with the same file" , async ( { owner , host } , info ) => {
	const file = info.outputPath( "large.export" );
	await writeFile( file , Buffer.alloc( 10_000_000 , 7 ) );
	await owner.goto( "/_host/apps" );
	await button( owner , "Import" ).click();
	let count = 0;
	host.tunnel.meddle = async ( { path } , forward ) => path === "/_host/sealed-bytes" && ++count > 1 ? null : forward();
	await body( owner ).locator( "input[type=file]" ).setInputFiles( file );
	await expect.poll( () => count ).toBeGreaterThan( 2 );
	await owner.goto( "/_host/apps" );
	// Only now, or the page before would still have finished it.
	host.tunnel.meddle = null;
	await row( owner , "Import: large.export" ).click();
	const other = info.outputPath( "other.export" );
	await copyFile( file , other );
	await body( owner ).locator( "input[type=file]" ).setInputFiles( other );
	await expect( owner.locator( "#problem" ) ).toContainText( "This is another file" );
	await body( owner ).locator( "input[type=file]" ).setInputFiles( file );
	await body( owner ).getByLabel( "Passphrase" , { exact: true } ).fill( PHRASE );
	await button( owner , "Open" ).click();
	await expect( body( owner ).locator( ".alert-warning" ) ).toBeVisible();
	await button( owner , "Remove this file" ).click();
	await button( owner , "Press again" ).click();
	await expect( row( owner , "Import: large.export" ) ).toHaveCount( 0 );
} );
