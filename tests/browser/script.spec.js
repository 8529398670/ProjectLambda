// The library for scripts and the commands that ask a host elsewhere: the same script in Node and in
// a page, what somebody on the way sees and can do, and what comes back after a break.
import { spawn } from "node:child_process";
import { chmod , mkdtemp , rm , writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { expect , test } from "./fixtures.js";
import { useAll , wanted } from "./script.js";
import { make , openApp , read , run } from "./share.js";

// Its people and keys are not those of the other files.
test.use( { isAlone: "script" } );

const program = path.join( import.meta.dirname , "../../target/debug/host" );

// command starts one somewhere else, where no host is, and gives what it said.
function command( words , input = "" , cwd = tmpdir() ) {
	return new Promise( ( resolve ) => {
		const child = spawn( program , words , { cwd , stdio: "pipe" } );
		const said = { out: "" , error: "" };
		child.stdout.on( "data" , ( part ) => { said.out += part; } );
		child.stderr.on( "data" , ( part ) => { said.error += part; } );
		child.on( "close" , ( code ) => resolve( { code , ...said } ) );
		child.stdin.on( "error" , () => {} );
		child.stdin.end( input );
	});
}

// fileOf makes a key on the screen, and gives what that says to save as a file.
async function fileOf( page , host , name , { kind , can } = {} ) {
	await page.goto( `${host.address}/_host/keys` );
	const body = page.locator( "#manage-body" );
	const button = body.getByRole( "button" , { name: "Make a key" , exact: true } );
	await button.click();
	await body.getByLabel( "Name" , { exact: true } ).fill( name );
	if ( kind ) await body.getByLabel( "What it can open" ).selectOption( kind );
	if ( can ) await body.getByLabel( "cards" , { exact: true } ).selectOption( can );
	await button.click();
	const field = body.getByLabel( "For the library and host call" );
	await field.waitFor();
	return JSON.parse( await field.inputValue() );
}

let place;
let library;
test.beforeAll( async () => {
	place = await mkdtemp( path.join( tmpdir() , "script-" ) );
	const file = path.join( place , "script.mjs" );
	await writeFile( file , ( await command( [ "script-library" ] ) ).out );
	library = await import( pathToFileURL( file ) );
});
test.afterAll( () => rm( place , { recursive: true } ) );

// saved puts a key into a file that others can read or not.
async function saved( key , mode = 0o600 ) {
	const file = path.join( place , `${mode}-${key.key.split( "." )[ 1 ]}.json` );
	await writeFile( file , JSON.stringify( key ) );
	await chmod( file , mode );
	return file;
}

// passing carries what a script sends, and keeps all of it. `change` can do something to it.
function passing( change = async ( to , options , go ) => go() ) {
	const heard = [];
	const go = async ( to , options ) => {
		if ( options.body ) heard.push( Buffer.from( options.body ) );
		const answer = await change( to , options , () => fetch( to , options ) );
		if ( !to.endsWith( "stream" ) ) heard.push( Buffer.from( await answer.clone().arrayBuffer() ) );
		return answer;
	};
	return { go , heard };
}

test( "the same script works in Node and in a page" , async ( { owner , host } ) => {
	const key = await fileOf( owner , host , "Both" );
	expect( Object.keys( key ).sort() ).toEqual( [ "address" , "fingerprint" , "key" ] );
	const { go , heard } = passing();
	expect( await useAll( library.connect , { ...key , fetch: go } , "from-node" ) ).toEqual( wanted( "from-node" ) );
	// Whoever listens finds neither the key, nor a doc, nor the name of a file or a verb.
	const all = Buffer.concat( heard );
	expect( all.length ).toBeGreaterThan( 9_000_000 );
	for ( const secret of [ key.key , key.key.split( "." )[ 2 ] , "from-node" , "docs.create" , "idempotency_key" ] ) expect( all.includes( secret ) , secret ).toBe( false );
	// The bytes of the file go up and down in the clear nowhere.
	expect( all.includes( Buffer.from( new Uint8Array( 64 ).map( ( _ , at ) => at * 31 % 251 ) ) ) ).toBe( false );

	// A page of its own at the same address, without the shell.
	await owner.route( `${host.address}/_host/empty` , ( route ) => route.fulfill( { contentType: "text/html" , body: "<!doctype html><title>Script</title>" } ) );
	await owner.goto( `${host.address}/_host/empty` );
	const found = await owner.evaluate( async ( { key , source } ) => {
		const { connect } = await import( "/_host/lib/script.js" );
		const { useAll } = await import( URL.createObjectURL( new Blob( [ source ] , { type: "text/javascript" } ) ) );
		return useAll( connect , key , "from-page" );
	} , { key , source: `export ${useAll.toString()}` } );
	expect( found ).toEqual( wanted( "from-page" ) );
});

test( "end-to-end docs open for a script, and in the page after it" , async ( { owner , host } ) => {
	const frame = await openApp( owner , host );
	await make( frame , "sealed" );
	const script = await library.connect( await fileOf( owner , host , "Sealed" , { kind: "ticked" , can: "write" } ) );
	expect( ( await script.docs.get( "cards" , "sealed" ) ).data.title ).toBeTruthy();
	await script.docs.set( "cards" , "sealed" , { title: "by the library" } );
	const file = await script.files.put( "cards" , "sealed" , new Blob( [ "sealed file" ] , { type: "text/plain" } ) , { name: "note.txt" } );
	const again = await openApp( owner , host );
	expect( await read( again , "sealed" ) ).toBe( "by the library" );
	expect( await run( again , ( id ) => host.files.get( id ).then( async ( { name , blob } ) => [ name , await blob.text() ] ) , file.id ) ).toEqual( [ "note.txt" , "sealed file" ] );
});

test( "another host gets nothing" , async ( { owner , host } ) => {
	const key = await fileOf( owner , host , "Right one" );
	const other = { ...key , fingerprint: `${key.fingerprint[ 0 ] === "A" ? "B" : "A"}${key.fingerprint.slice( 1 )}` };
	const { go , heard } = passing();
	await expect( library.connect( { ...other , fetch: go } ) ).rejects.toMatchObject( { code: "other_host" } );
	// Only the key of the host was asked for.
	expect( heard.length ).toBe( 1 );
	const said = await command( [ "call" , "people.me" , "--with" , await saved( { ...other , key: `${key.key}` } ) ] );
	expect( said ).toMatchObject( { code: 1 , out: "" } );
	expect( said.error ).toContain( "not the host with that fingerprint" );
	// One that says it is the right one, and has another secret key, cannot answer.
	const swapped = passing( async ( to , options , go ) => {
		const answer = await go();
		if ( !to.endsWith( "/_host/connect" ) ) return answer;
		const bytes = new Uint8Array( await answer.arrayBuffer() );
		bytes[ 40 ] ^= 1;
		return new Response( bytes , { status: 200 } );
	});
	const quick = new Promise( ( resolve ) => { setTimeout( () => resolve( "waits" ) , 3000 ); } );
	expect( await Promise.race( [ library.connect( { ...key , fetch: swapped.go } ).catch( () => "refused" ) , quick ] ) ).toMatch( /^(refused|waits)$/ );
	await expect( library.connect( { ...key , key: `${key.key}x` } ) ).rejects.toMatchObject( { code: "key_ended" } );
});

test( "whoever is in between can only break it, and a change is made once" , async ( { owner , host } ) => {
	const key = await fileOf( owner , host , "Broken line" );
	let lost = 0;
	const { go } = passing( async ( to , options , go ) => {
		const answer = await go();
		// Every third answer is lost or changed on the way.
		if ( !to.includes( "/_host/sealed" ) || ++lost % 3 !== 0 ) return answer;
		if ( lost % 2 === 0 ) throw new TypeError( "lost" );
		const bytes = new Uint8Array( await answer.arrayBuffer() );
		bytes[ bytes.length - 1 ] ^= 1;
		return new Response( bytes , { status: 200 } );
	});
	const script = await library.connect( { ...key , fetch: go } );
	await script.docs.create( "cards" , { title: "Counted" , n: 0 } , { id: "counted" } );
	for ( let at = 0; at < 6; at++ ) await script.docs.addToNumber( "cards" , "counted" , "n" , 1 );
	expect( ( await script.docs.get( "cards" , "counted" ) ).data.n ).toBe( 6 );
	expect( lost ).toBeGreaterThan( 8 );
	const file = await script.files.put( "cards" , "counted" , new Blob( [ new Uint8Array( 5_000_000 ).fill( 7 ) ] ) , { name: "big" } );
	expect( ( await script.files.get( file.id ) ).blob.size ).toBe( 5_000_000 );

	// The host is started again, so it knows neither the connection nor what it was asked.
	await host.halt();
	await host.relaunch();
	expect( ( await script.docs.get( "cards" , "counted" ) ).data.n ).toBe( 6 );
	await owner.goto( `${host.address}/_host/keys` );
	const row = owner.locator( "#manage-body .shell-row" , { hasText: "Broken line" } );
	await row.getByRole( "button" , { name: "Stop it" , exact: true } ).click();
	await row.getByRole( "button" , { name: "Press again" } ).click();
	await expect( owner.locator( "#manage-said" ) ).toContainText( "The key is stopped." );
	await expect( script.docs.get( "cards" , "counted" ) ).rejects.toMatchObject( { code: "key_ended" } );
});

test( "host call from a shell script" , async ( { owner , host } ) => {
	const key = await fileOf( owner , host , "Shell" );
	const file = await saved( key );
	const call = ( verb , input , ...more ) => command( [ "call" , verb , "--with" , file , ...more ] , input && JSON.stringify( input ) );
	const made = await call( "docs.create" , { collection: "cards" , id: "called" , data: { title: "From a shell" } } );
	expect( [ made.code , made.error , JSON.parse( made.out ).id ] ).toEqual( [ 0 , "" , "called" ] );
	expect( JSON.parse( ( await call( "docs.get" , { collection: "cards" , id: "called" } ) ).out ).data.title ).toBe( "From a shell" );
	expect( JSON.parse( ( await call( "people.me" ) ).out ).id ).toBeTruthy();
	const refused = await call( "docs.get" , { collection: "cards" , id: "nothing" } );
	expect( [ refused.code , refused.out ] ).toEqual( [ 1 , "" ] );
	expect( refused.error ).toContain( "not_found" );
	expect( ( await command( [ "call" , "people.me" , "--with" , file ] , "[1]" ) ).error ).toContain( "must be a JSON object" );

	const open = await command( [ "call" , "people.me" , "--with" , await saved( key , 0o644 ) ] );
	expect( open ).toMatchObject( { code: 1 , out: "" } );
	expect( open.error ).toContain( "chmod 600" );
	// Nothing says what the key is.
	for ( const said of [ made , refused , open ] ) expect( said.error + said.out ).not.toContain( key.key.split( "." )[ 2 ] );
});

test( "a key for releases checks names and waits" , async ( { owner , host } ) => {
	const file = await saved( await fileOf( owner , host , "Releases" , { kind: "releases" } ) );
	const repo = path.join( place , "repo" );
	const files = {
		"pages/one/index.html": "<!doctype html><html lang=\"en\"><title>One</title><script src=\"/_host/lib/host.js\"></script></html>",
		"pages/one/config.yaml": "lambdas: [test/lambdas/echo, test/lambdas/none]\n",
	};
	const { mkdir } = await import( "node:fs/promises" );
	for ( const [ name , text ] of Object.entries( files ) ) {
		await mkdir( path.dirname( path.join( repo , name ) ) , { recursive: true } );
		await writeFile( path.join( repo , name ) , text );
	}
	const alone = await command( [ "check" , repo ] );
	expect( alone.out ).toContain( "not checked: test/lambdas/echo" );
	const asked = await command( [ "check" , repo , "--with" , file ] );
	expect( asked.out ).not.toContain( "test/lambdas/echo" );
	expect( asked.out ).toContain( "the host has no lambda test/lambdas/none" );
	expect( ( await command( [ "releases" , "--wait" , "nonsense" , "--with" , file ] ) ).error ).toContain( "is not a commit" );
	expect( ( await command( [ "call" , "docs.list" , "--with" , file ] , "{\"collection\":\"cards\"}" ) ).code ).toBe( 1 );
});
