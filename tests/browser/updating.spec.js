// What people see while another version of the host takes over.
import { appendFile } from "node:fs/promises";
import path from "node:path";
import { expect , frameOf , test } from "./fixtures.js";

async function openTest( page ) {
	await page.goto( "/test" );
	return frameOf( page );
}

const codeOf = ( frame , id ) => frame.evaluate( ( id ) => host.result( id ).then( () => "" , ( error ) => error.code ) , id );
const start = ( frame , steps , doc ) => frame.evaluate( ( [ steps , doc ] ) => host.start( "lambdas/worker" , { steps } , { docs: [ { collection: "cards" , ids: [ doc ] } ] } ) , [ steps , doc ] );

test( "a page that saves all the time loses nothing" , async ( { owner , host } ) => {
	test.setTimeout( 120_000 );
	const frame = await openTest( owner );
	host.tunnel.answersAlone = true;
	// The page goes on during all of it, and never sees an error.
	const saving = frame.evaluate( async () => {
		const made = [];
		globalThis.goesOn = true;
		for ( let n = 0; globalThis.goesOn; n++ ) {
			const id = `update-${n}`;
			await host.docs.create( "cards" , { n } , { id } );
			await host.docs.addToNumber( "cards" , id , "n" , 1 );
			made.push( id );
			await new Promise( ( resolve ) => { setTimeout( resolve , 20 ); } );
		}
		return made;
	} );
	const line = owner.locator( "#updating" );
	try {
		await owner.waitForTimeout( 500 );
		await host.command( "backup" , "local" );
		await host.command( "stop-soon" );
		await host.command( "close" );
		const closed = await owner.request.get( "/test" );
		const said = await closed.text();
		expect( [ closed.status() , closed.headers().refresh ] ).toEqual( [ 503 , "3" ] );
		expect( said ).toContain( "The host is being updated" );
		await expect( line ).toBeHidden();
		await host.halt();
		await expect( line ).toBeVisible( { timeout: 15_000 } );
		await host.launch( "two" );
		expect( await host.command( "try-live" ) ).toMatch( /^Tried a doc, a file and / );
		await expect( line ).toBeVisible();
		await host.command( "open" );
		await expect( line ).toBeHidden( { timeout: 15_000 } );
		// After that it is open after each start.
		await host.halt();
		await host.launch( "two" );
		expect( ( await owner.request.get( "/test" ) ).status() ).toBe( 200 );
		await owner.waitForTimeout( 1000 );
	} finally {
		host.tunnel.answersAlone = false;
		await frame.evaluate( () => { globalThis.goesOn = false; } );
	}
	const made = await saving;
	expect( made.length ).toBeGreaterThan( 5 );
	const wrong = await frame.evaluate( async ( made ) => {
		const docs = await Promise.all( made.map( ( id ) => host.docs.get( "cards" , id ) ) );
		return docs.filter( ( { data } , n ) => data.n !== n + 1 ).length;
	} , made );
	expect( wrong ).toBe( 0 );
} );

test( "a screen that could not open does so after the update" , async ( { owner , host } ) => {
	await owner.goto( "/_host/account" );
	host.tunnel.answersAlone = true;
	try {
		await host.halt();
		await owner.evaluate( () => Shell.open() );
		await expect( owner.locator( "#again" ) ).toBeVisible();
		await host.launch();
		await expect( owner.locator( "#again" ) ).toBeHidden( { timeout: 15_000 } );
		await expect( owner.locator( "#problem" ) ).toBeHidden();
	} finally {
		host.tunnel.answersAlone = false;
	}
} );

test( "private jobs before an update" , async ( { owner , host } ) => {
	test.setTimeout( 90_000 );
	await host.halt();
	await appendFile( path.join( host.folder , "config/config.yaml" ) , "\nupdating: {private_jobs: 15s, jobs: 2s}\n" );
	await host.launch();
	const frame = await openTest( owner );
	const doc = `private-${Date.now()}`;
	await frame.evaluate( ( id ) => host.docs.create( "cards" , {} , { id } ) , doc );
	const short = await start( frame , [ { sleep: 3 } ] , doc );
	const long = await start( frame , [ { until_cancelled: true } ] , doc );
	const soon = host.command( "stop-soon" );
	await owner.waitForTimeout( 500 );
	// Everything else goes on.
	await frame.evaluate( () => host.docs.list( "cards" ) );
	const refused = await owner.evaluate( async ( doc ) => {
		const input = { lambda: "lambdas/worker" , input: { steps: [] } , docs: [ { collection: "cards" , ids: [ doc ] } ] };
		return ( await Page.answer( Page.current , { verb: "lambdas.start" , input , idempotency_key: Transport.newId() } ) ).error;
	} , doc );
	expect( refused ).toMatchObject( { code: "updating" , source: "host" } );
	expect( await soon ).toBe( "1 private jobs still run, and will fail" );
	expect( await codeOf( frame , short ) ).toBe( "" );
	await host.command( "close" );
	await host.halt();
	await host.launch();
	expect( await codeOf( frame , long ) ).toBe( "keys_lost" );
} );
