// Fills the disk under a host that runs. What was saved can still be read then, and once there
// is room again everything goes on without a new start.
import { execFileSync } from "node:child_process";
import { closeSync , mkdtempSync , openSync , rmSync , writeSync } from "node:fs";
import { appendFile } from "node:fs/promises";
import path from "node:path";
import { isDeepStrictEqual } from "node:util";
import { TestHost } from "./browser/host.js";
import { allowFor , begin , carried , fill , joined , second , seen } from "./browser/mover.js";

if ( process.platform !== "darwin" ) {
	console.log( "ok     left out, because it needs a small disk of its own" );
	process.exit( 0 );
}
const disk = execFileSync( "hdiutil" , [ "attach" , "-nomount" , "ram://1228800" ] ).toString().trim();
const name = `host-full-${process.pid}`;
const filler = `/Volumes/${name}/filler`;

// fillDisk leaves no room at all.
function fillDisk() {
	const file = openSync( filler , "a" );
	for ( let size = 1 << 20; size >= 1; size >>= 1 ) {
		try {
			for ( ;; ) writeSync( file , Buffer.alloc( size , 1 ) );
		} catch ( error ) {
			if ( error.code !== "ENOSPC" ) throw error;
		}
	}
	closeSync( file );
}

let host = null;
let isGood = true;
const check = ( what , isRight , more = "" ) => {
	console.log( `${isRight ? "ok    " : "WRONG "} ${what}${isRight ? "" : ` ${more}`}` );
	isGood &&= isRight;
};
try {
	execFileSync( "diskutil" , [ "quiet" , "erasevolume" , "APFS" , name , disk ] );
	process.env.TMPDIR = mkdtempSync( path.join( "/Volumes" , name , "t-" ) );
	host = await TestHost.start( { isReadable: true , requests: 1_000_000 } );
	const page = await host.client.page( "/test" );
	const doc = async ( verb , input ) => {
		const { result , error } = await host.client.answer( page , { verb , input: { collection: "cards" , ...input } } );
		return error ? error.code : result;
	};
	const text = "x".repeat( 200_000 );
	for ( let number = 0; number < 10; number++ ) await doc( "docs.create" , { id: `a${number}` , data: { text } } );
	for ( let round = 1; round <= 3; round++ ) {
		fillDisk();
		const answer = await doc( "docs.create" , { id: `r${round}` , data: { text } } );
		check( `round ${round}: a full disk is told` , answer === "out_of_space" , answer );
		// Deleting is still allowed, but it has to write too.
		const deleted = [];
		for ( let number = 2; number < 10; number++ ) {
			const answer = await doc( "docs.delete" , { id: `a${number}` } );
			if ( typeof answer !== "string" ) deleted.push( `a${number}` );
		}
		const read = await doc( "docs.get" , { id: "a1" } );
		check( `round ${round}: a doc can be read while the disk is full` , read.data?.text === text , read );
		rmSync( filler );
		const after = await doc( "docs.set" , { id: "a1" , fields: { round } } );
		check( `round ${round}: it goes on once there is room` , typeof after !== "string" , after );
		const { items } = await doc( "docs.list" , { limit: 500 , fields: [ "round" ] } );
		check( `round ${round}: what was said to be deleted is` , !!items && !items.some( ( { id } ) => deleted.includes( id ) ) );
		for ( const id of deleted ) await doc( "docs.restore" , { id } );
	}

	// A move that runs out of room goes on with the same docs once there is some again.
	// Files need a share of all that the data can take, and the usual 20 GB are more than this disk has.
	await host.halt();
	await appendFile( path.join( host.folder , "config/config.yaml" ) , "\ndisk: 500MB\n" );
	await host.relaunch();
	const { other , account } = await joined( host , "Robin" );
	await allowFor( other , account );
	await fill( other , account , "readable" , 600 );
	const before = await seen( other , account );
	const there = await second( host.client , "Elsewhere" );
	const into = await begin( host.client , account , there );
	await new Promise( ( resolve ) => { setTimeout( resolve , 50 ); } );
	fillDisk();
	await new Promise( ( resolve ) => { setTimeout( resolve , 3000 ); } );
	const { items: [ stuck ] } = await host.client.send( "carry.list" );
	check( "a move waits while the disk is full" , stuck !== undefined , "it was over already" );
	rmSync( filler );
	await carried( host , other , account );
	check( "and brings everything once there is room" , isDeepStrictEqual( await seen( other , into ) , before ) );
} catch ( error ) {
	console.log( error.stack , host?.log.split( "\n" ).slice( -15 ).join( "\n" ) );
	isGood = false;
} finally {
	rmSync( filler , { force: true } );
	await host?.stop().catch( () => {} );
	execFileSync( "hdiutil" , [ "detach" , "-quiet" , "-force" , disk ] );
}
process.exit( isGood ? 0 : 1 );
