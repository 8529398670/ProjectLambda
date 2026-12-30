// A host that is put back from its backups, with real browsers that knew the one before, and the
// test that another machine does with the real rclone.
import { spawn } from "node:child_process";
import { copyFile , cp , mkdir , readdir , readFile , rm , writeFile } from "node:fs/promises";
import path from "node:path";
import { Client } from "./client.js";
import { expect , frameOf , holdersOf , isOpen , signIn , test as base } from "./fixtures.js";
import { MAIN , TEST , TestHost } from "./host.js";
import { root , run , sender } from "./sender.js";

const program = path.join( root , "target/debug/host" );

const lone = base.extend( {
	alone: async ( {} , use ) => {
		const host = await TestHost.start();
		await use( host );
		await host.stop();
	},
});

const test = base.extend( {
	named: async ( {} , use ) => {
		const host = await TestHost.start( { hasNames: true } );
		await use( host );
		await host.stop();
	},
	ignoreHTTPSErrors: true,
	proxy: async ( { named } , use ) => use( { server: named.tunnel.address } ),
	baseURL: MAIN,
});

// It starts many programs.
test.slow();
test.use( { userAgent: "Mozilla/5.0 (Macintosh) Chrome/140 Safari/537.36" } );

const save = ( frame , id , title ) => frame.evaluate( ( [ id , title ] ) => host.docs.set( "cards" , id , { title } ).then( () => "saved" , () => host.docs.create( "cards" , { title } , { id } ).then( () => "saved" , ( { code } ) => code ) ) , [ id , title ] );
const read = ( frame , id ) => frame.evaluate( ( id ) => host.docs.get( "cards" , id ).then( ( doc ) => doc?.data.title ?? null , ( { code } ) => code ) , id );

// withInput runs a program that gets this text.
function withInput( text , words , options ) {
	return new Promise( ( resolve , reject ) => {
		const child = spawn( ...words , { ...options , stdio: [ "pipe" , "pipe" , "pipe" ] } );
		let said = "";
		for ( const stream of [ child.stdout , child.stderr ] ) stream.on( "data" , ( data ) => { said += data; } );
		child.on( "error" , reject ).on( "exit" , ( code ) => resolve( { code , said } ) );
		child.stdin.on( "error" , () => {} );
		child.stdin.end( text );
	});
}

// restore puts the host back in place of the one that runs.
async function restore( host ) {
	await host.halt();
	const files = path.join( host.folder , "saved" );
	await rm( files , { recursive: true , force: true } );
	await cp( path.join( host.folder , "drive" ) , files , { recursive: true } );
	for ( const name of [ "data" , "config" ] ) await rm( path.join( host.folder , name ) , { recursive: true } );
	const { code , said } = await withInput( host.keys , [ program , [ "restore" , files ] ] , { cwd: host.folder } );
	expect( code , said ).toBe( 0 );
	expect( await host.command( "try-data" ) ).toContain( "All of it is right" );
	await host.launch();
	return said;
}

test( "a browser that knew more asks once, and then works" , async ( { page , browser , named } ) => {
	const send = await sender( named );
	await mkdir( path.join( named.folder , "drive" ) );
	await signIn( page , await named.link() );
	await page.goto( `${TEST}/` );
	let frame = await frameOf( page );
	expect( await save( frame , "milk" , "Milk" ) ).toBe( "saved" );
	const link = await named.link();
	const context = { proxy: { server: named.tunnel.address } , ignoreHTTPSErrors: true , userAgent: "Mozilla/5.0 (Macintosh) Chrome/140 Safari/537.36" };
	const removed = await browser.newContext( context );
	const device = await removed.newPage();
	await signIn( device , link );
	await send();

	// All of this is later than the backup. Only who has access is known.
	expect( await save( frame , "milk" , "Oat milk" ) ).toBe( "saved" );
	expect( await save( frame , "eggs" , "Eggs" ) ).toBe( "saved" );
	await page.goto( `${MAIN}/_host/account` );
	await isOpen( page );
	const before = await holdersOf( page );
	// This browser itself has no button there.
	const rows = page.locator( "#devices-list li" ).filter( { hasText: "Chrome" } ).filter( { has: page.getByRole( "button" ) } );
	await expect( rows ).toHaveCount( 1 );
	await rows.getByRole( "button" ).click();
	await rows.getByRole( "button" ).click();
	await expect( rows ).toHaveCount( 0 );
	const after = await holdersOf( page );
	expect( after.length ).toBeLessThan( before.length );
	await send();

	await restore( named );
	// Nobody is signed in, and a removed device cannot come back by itself.
	await device.goto( `${MAIN}/` );
	await device.locator( "#screen-signed-out" ).waitFor();
	await removed.close();

	// The recovery key gets in, on a browser that knows nothing too.
	const recovery = Buffer.from( named.client.recovery ).toString( "hex" );
	const signInAgain = async ( page ) => {
		await page.goto( `${MAIN}/` );
		await page.locator( "#screen-signed-out" ).waitFor();
		const key = await page.evaluate( ( hex ) => Recovery.write( Uint8Array.from( hex.match( /../g ) , ( one ) => Number.parseInt( one , 16 ) ) ) , recovery );
		await page.locator( "#paste-link" ).fill( key );
		await page.locator( "#paste-form button" ).click();
	};
	const ask = page.locator( "#ask" );
	const [ yes , no ] = [ "#ask-yes" , "#ask-no" ].map( ( id ) => page.locator( id ) );
	await signInAgain( page );
	await expect( ask ).toContainText( "The host was restored" );
	await no.click();
	await expect( page.locator( "#problem" ) ).toContainText( "put back from a backup" );
	// It asks until the answer is yes, wherever that is.
	await page.goto( `${MAIN}/hostile` );
	await expect( ask ).toContainText( "The host was restored" );
	await yes.click();
	await page.locator( "#frame-place iframe" ).waitFor();
	await page.goto( `${MAIN}/_host/account` );
	await isOpen( page );
	expect( ( await holdersOf( page ) ).filter( ( kind ) => kind !== "device" ) ).toEqual( after.filter( ( kind ) => kind !== "device" ) );

	// The app's own address remembers things of its own, so it asks too.
	await page.goto( `${TEST}/` );
	await expect( ask ).toContainText( "The host was restored" );
	await yes.click();
	await expect( ask ).toBeHidden();
	frame = await frameOf( page );
	expect( [ await read( frame , "milk" ) , await read( frame , "eggs" ) ] ).toEqual( [ "Milk" , "not_found" ] );
	expect( await save( frame , "milk" , "Soy milk" ) ).toBe( "saved" );
	await page.reload();
	frame = await frameOf( page );
	await expect( ask ).toBeHidden();
	expect( await read( frame , "milk" ) ).toBe( "Soy milk" );

	const fresh = await browser.newContext( context );
	const other = await fresh.newPage();
	await signInAgain( other );
	// It never knew the one before, so there is nothing to ask.
	await other.locator( ".shell-app" ).first().waitFor();
	await expect( other.locator( "#ask" ) ).toBeHidden();
	await other.goto( `${TEST}/` );
	expect( await read( await frameOf( other ) , "milk" ) ).toBe( "Soy milk" );
	await fresh.close();
});

lone( "somebody else gets back in with the keys they have now, and not with those from before" , async ( { alone } ) => {
	lone.slow();
	const { client } = alone;
	const start = () => Client.open( alone.address , `http://127.0.0.1:${alone.port}` );
	const join = async ( name ) => {
		const { items: [ { id } ] } = await client.send( "accounts.list" );
		const parts = new URLSearchParams( ( await client.Letting.invite( id ) ).link.split( "#" )[ 1 ] );
		const one = await start();
		await one.Joining.ask( Object.fromEntries( parts ) );
		await one.Joining.join( name );
		return one;
	};
	const newKey = async ( one , fill ) => {
		const key = new Uint8Array( 32 ).fill( fill );
		await one.Owner.replaceRecovery( key.slice() );
		return key;
	};
	const send = await sender( alone );
	await mkdir( path.join( alone.folder , "drive" ) );
	const alex = await join( "Alex" );
	const old = await newKey( alex , 1 );
	const doc = async ( one , verb , input ) => one.doc( await one.page( "/test" ) , verb , { collection: "cards" , ...input } );
	await doc( alex , "docs.create" , { id: "of-alex" , data: { title: "Before" } } );
	await send();

	// All of this is later than the backup of the docs. New keys go to the backup at once.
	const kept = await newKey( alex , 2 );
	await alex.Owner.renew( undefined , [] , true );
	const bo = await join( "Bo" );
	const ofBo = await newKey( bo , 3 );
	expect( await client.Letting.vouch() ).toEqual( [] );
	await send();
	// It also looks at every list and every signature.
	await restore( alone );

	const back = async ( key ) => {
		const one = await start();
		await one.recover( key );
		one.Connection.end( one.Connection.current );
		one.Transport.csrf = ( await one.send( "session.me" ) ).csrf;
		return one;
	};
	const again = await back( kept );
	expect( ( await doc( again , "docs.get" , { id: "of-alex" } ) ).data.title ).toBe( "Before" );
	await doc( again , "docs.set" , { id: "of-alex" , fields: { title: "After" } } );
	await expect( back( old ) ).rejects.toMatchObject( { code: "not_found" } );
	// Who came later than the backup has to be invited again.
	await expect( back( ofBo ) ).rejects.toMatchObject( { code: "not_found" } );
});

base( "another machine tests the backup and tells the host" , async ( { owner , host } ) => {
	base.slow();
	const send = await sender( host );
	await mkdir( path.join( host.folder , "drive" ) , { recursive: true } );
	await owner.goto( "/test" );
	expect( await save( await frameOf( owner ) , "rare" , "Quillwort" ) ).toBe( "saved" );
	await send();

	const folder = path.join( host.folder , "tester" );
	await mkdir( folder );
	await copyFile( program , path.join( folder , "host" ) );
	await copyFile( path.join( root , "scripts/restore-test.sh" ) , path.join( folder , "restore-test.sh" ) );
	const settings = async ( more = "" ) => writeFile( path.join( folder , "settings" ) , `address=${host.address}\nbackups_to=${path.join( host.folder , "drive" )}\nrestore_test_every=604800\nrestore_test_keep=1\n${more}` );
	await settings();
	const env = { ...process.env , HOME: folder , RCLONE_CONFIG: "/dev/null" };
	const start = ( text , ...words ) => withInput( text , [ path.join( folder , "restore-test.sh" ) , words ] , { cwd: folder , env } );
	const shown = async () => ( await host.client.send( "backups.list" ) ).tested;
	const left = async () => ( await readdir( folder ) ).filter( ( name ) => name === "opened" );

	// Without keys there is nothing to do, and something else is no key.
	expect( ( await start( "" , "run" , "now" ) ).code ).toBe( 0 );
	expect( ( await start( "nothing" , "save-keys" ) ).code ).toBe( 1 );
	expect( ( await start( host.keys , "save-keys" ) ).said ).toContain( host.keys.split( "code: " ).at( -1 ) );

	const first = await start( "" , "run" );
	expect( first.code , first.said ).toBe( 0 );
	expect( await shown() ).toMatchObject( { problem: null } );
	expect( await left() ).toEqual( [] );
	// It is not time again.
	const { at } = await shown();
	expect( ( await start( "" , "run" ) ).code ).toBe( 0 );
	expect( ( await shown() ).at ).toBe( at );

	// One that is ended in the middle leaves nothing open for longer than until the next one.
	const ended = spawn( path.join( folder , "restore-test.sh" ) , [ "run" , "now" ] , { cwd: folder , env , stdio: "ignore" , detached: true } );
	await expect.poll( left , { intervals: [ 5 ] } ).toEqual( [ "opened" ] );
	process.kill( -ended.pid , "SIGKILL" );
	expect( ( await start( "" , "run" , "now" ) ).code ).toBe( 0 );
	expect( await left() ).toEqual( [] );

	// A file that was changed at the place is named, and the screen says so.
	const versions = path.join( host.folder , "drive/versions" );
	const [ name ] = await readdir( versions );
	const bytes = await readFile( path.join( versions , name ) );
	bytes[ bytes.length - 20 ] ^= 1;
	await writeFile( path.join( versions , name ) , bytes );
	await rm( path.join( folder , "files/versions" , name ) );
	const bad = await start( "" , "run" , "now" );
	expect( bad.code ).toBe( 1 );
	expect( ( await shown() ).problem ).toContain( name );
	expect( await left() ).toEqual( [] );
	await owner.goto( "/_host/backups" );
	await expect( owner.locator( "#manage-body" ) ).toContainText( "Test" );
	expect( ( await run( "grep" , [ "-rl" , "Quillwort" , folder ] ).catch( () => ( { stdout: "" } ) ) ).stdout ).toBe( "" );
});
