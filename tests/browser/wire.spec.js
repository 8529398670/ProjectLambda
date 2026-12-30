// Everything that goes over the line, with addresses, headers and streams, of the library for scripts
// and of host call.
import { spawn } from "node:child_process";
import { chmod , mkdtemp , writeFile } from "node:fs/promises";
import { connect , createServer } from "node:net";
import { tmpdir } from "node:os";
import path from "node:path";
import { pathToFileURL } from "node:url";
import { expect , test } from "./fixtures.js";
import { useAll , wanted } from "./script.js";

test.use( { isAlone: "wire" } );
const program = path.join( import.meta.dirname , "../../target/debug/host" );
const command = ( words , input = "" ) => new Promise( ( resolve ) => {
	const child = spawn( program , words , { cwd: tmpdir() , stdio: "pipe" } );
	const said = { out: "" , error: "" };
	child.stdout.on( "data" , ( part ) => { said.out += part; } );
	child.stderr.on( "data" , ( part ) => { said.error += part; } );
	child.on( "close" , ( code ) => resolve( { code , ...said } ) );
	child.stdin.end( input );
});

test( "whoever carries the traffic of a script learns nothing" , async ( { owner , host } ) => {
	await owner.goto( `${host.address}/_host/keys` );
	const body = owner.locator( "#manage-body" );
	const button = body.getByRole( "button" , { name: "Make a key" , exact: true } );
	await button.click();
	await body.getByLabel( "Name" , { exact: true } ).fill( "Wire" );
	await button.click();
	const field = body.getByLabel( "For the library and host call" );
	await field.waitFor();
	const key = JSON.parse( await field.inputValue() );
	const to = new URL( host.address );
	const heard = [];
	const line = createServer( ( socket ) => {
		const on = connect( Number( to.port ) , "127.0.0.1" );
		socket.on( "data" , ( part ) => { heard.push( part ); on.write( Buffer.from( part.toString( "latin1" ).replaceAll( `localhost:${line.address().port}` , to.host ) , "latin1" ) ); } ).on( "close" , () => on.destroy() ).on( "error" , () => {} );
		on.on( "data" , ( part ) => { heard.push( part ); socket.write( part ); } ).on( "close" , () => socket.destroy() ).on( "error" , () => {} );
	});
	await new Promise( ( resolve ) => line.listen( 0 , "localhost" , resolve ) );
	const mine = { ...key , address: `http://localhost:${line.address().port}` };
	const place = await mkdtemp( path.join( tmpdir() , "wire-" ) );
	await writeFile( path.join( place , "s.mjs" ) , ( await command( [ "script-library" ] ) ).out );
	const library = await import( pathToFileURL( path.join( place , "s.mjs" ) ) );
	const check = ( more ) => {
		const raw = Buffer.concat( heard.splice( 0 ) );
		const text = raw.toString( "latin1" );
		const events = Buffer.concat( [ ...text.matchAll( /data: ([A-Za-z0-9+/=_-]+)/g ) ].map( ( [ , one ] ) => Buffer.from( one , "base64" ) ) );
		const secret = key.key.split( "." )[ 2 ];
		const found = [ key.key , secret , "docs." , "lambdas." , "jobs" , "idempotency_key" , "Bearer" , ...more ].filter( ( one ) => raw.includes( one ) || events.includes( one ) );
		return { size: raw.length , found };
	};
	expect( await useAll( library.connect , mine , "marker-library" ) ).toEqual( wanted( "marker-library" ) );
	const first = check( [ "marker-library" , "test/lambdas" , "video/mp4" ] );
	const file = path.join( place , "key.json" );
	await writeFile( file , JSON.stringify( mine ) );
	await chmod( file , 0o600 );
	const made = await command( [ "call" , "docs.create" , "--with" , file ] , JSON.stringify( { collection: "cards" , id: "wired" , data: { title: "marker-command" } } ) );
	expect( [ made.code , made.error ] ).toEqual( [ 0 , "" ] );
	const second = check( [ "marker-command" , "wired" , "cards" ] );
	line.close();
	expect( [ first.found , second.found ] ).toEqual( [ [] , [] ] );
	expect( second.size ).toBeGreaterThan( 500 );
});
